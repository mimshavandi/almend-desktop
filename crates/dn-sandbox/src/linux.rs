//! Linux (ADR-0021 §2): Landlock for files, seccomp for sockets, processes and the rest.
//! Applied by the launcher to itself, right before it `exec`s the runtime.

use crate::spec::LaunchSpec;
use landlock::{
    ABI, Access, AccessFs, CompatLevel, Compatible, LandlockStatus, PathBeneath, PathFd, Ruleset,
    RulesetAttr, RulesetCreatedAttr, RulesetStatus, Scope,
};
#[cfg(target_arch = "x86_64")]
use seccompiler::sock_filter;
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, TargetArch,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What a runtime reads on every distribution we support (missing entries are skipped):
/// libraries, the loader cache, the time zone, certificates, fonts, and this process's own
/// `/proc` entry. No execute right: only [`loaders`] and the runtime get that.
pub fn system_reads() -> Vec<PathBuf> {
    [
        "/usr/lib",
        "/usr/lib64",
        "/usr/share/zoneinfo",
        "/usr/share/fonts",
        "/usr/share/fontconfig",
        "/lib",
        "/lib64",
        "/etc/ld.so.cache",
        "/etc/localtime",
        "/etc/ssl/certs",
        "/etc/fonts",
        "/dev/urandom",
        "/proc/self",
    ]
    .iter()
    .map(PathBuf::from)
    .filter(|p| p.exists())
    .collect()
}

/// The dynamic loaders a runtime is started through (needs the execute right).
pub fn loaders() -> Vec<PathBuf> {
    ["/lib64/ld-linux-x86-64.so.2", "/lib/ld-linux-aarch64.so.1"]
        .iter()
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .collect()
}

pub fn devices() -> Vec<PathBuf> {
    vec![PathBuf::from("/dev/null")]
}

/// The kernel's Landlock ABI when it's 3 or later, or why the sandbox can't be set up on this
/// computer, in the person's words. Run by the launcher in a throwaway process: it restricts
/// itself to find out, then exits.
pub fn check() -> Result<u32, String> {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_owned())
        .unwrap_or_else(|_| "unknown".into());
    let status = Ruleset::default()
        .set_compatibility(CompatLevel::BestEffort)
        .handle_access(AccessFs::from_all(ABI::V1))
        .and_then(|r| r.create())
        .and_then(|r| r.restrict_self())
        .map_err(|e| format!("Landlock couldn't be checked: {e}"))?;
    match status.landlock {
        LandlockStatus::NotEnabled => Err(format!(
            "Linux's Landlock is off: it isn't in the kernel's lsm= list (kernel {kernel})"
        )),
        LandlockStatus::NotImplemented => Err(format!(
            "this Linux kernel ({kernel}) is built without Landlock"
        )),
        LandlockStatus::Available {
            effective_abi,
            kernel_abi,
        } => {
            let abi = kernel_abi.unwrap_or(effective_abi as i32);
            if abi < 3 {
                let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
                Err(format!(
                    "Landlock ABI 3 is needed (Linux 6.2 or later); this kernel ({kernel}) has \
                     ABI {abi}. {}",
                    kernel_fix(&os)
                ))
            } else {
                Ok(abi as u32)
            }
        }
    }
}

/// How to get a kernel with Landlock ABI 3, for the system `os_release` (`/etc/os-release`)
/// describes. Both named kernels come from the distribution itself, and the #515 spike ran
/// the sandbox's tests on them (ABI 4 and 6).
fn kernel_fix(os_release: &str) -> &'static str {
    let field = |key: &str| {
        os_release.lines().find_map(|l| {
            l.strip_prefix(key)
                .and_then(|v| v.strip_prefix('='))
                .map(|v| v.trim().trim_matches('"'))
        })
    };
    match (field("ID"), field("VERSION_ID")) {
        (Some("ubuntu"), Some("22.04")) => {
            "Ubuntu 22.04's hardware enablement kernel has it: \
             `sudo apt install linux-generic-hwe-22.04`, then restart."
        }
        (Some("debian"), Some("12")) => {
            "Debian 12's backports kernel has it: add bookworm-backports to your apt \
             sources, run `sudo apt install -t bookworm-backports linux-image-$(dpkg \
             --print-architecture)`, then restart."
        }
        _ => "Install a Linux kernel 6.2 or later from your distribution, then restart.",
    }
}

fn err(what: &str) -> impl Fn(landlock::RulesetError) -> String + '_ {
    move |e| format!("Landlock: {what}: {e}")
}

/// Every path given the execute right must be a regular file: Landlock's execute right on a
/// folder is execute and read for everything beneath it. The library checks this too
/// ([`crate::program_file`]); the launcher checks again, since it's the one granting.
fn execs_are_files(execs: &[PathBuf]) -> Result<(), String> {
    for p in execs {
        if !std::fs::metadata(p).is_ok_and(|m| m.is_file()) {
            return Err(format!(
                "{} isn't a program file: only a file can be run in the sandbox",
                p.display()
            ));
        }
    }
    Ok(())
}

/// Files: deny by default; the reads, writes, executables and devices in `spec`. A hard
/// requirement: anything below ABI 3 fails, and so does a ruleset that isn't enforced.
pub fn landlock(spec: &LaunchSpec) -> Result<(), String> {
    execs_are_files(&spec.execs)?;
    let read = AccessFs::ReadFile | AccessFs::ReadDir;
    let exec = AccessFs::Execute | AccessFs::ReadFile;
    let write = read
        | AccessFs::WriteFile
        | AccessFs::RemoveDir
        | AccessFs::RemoveFile
        | AccessFs::MakeDir
        | AccessFs::MakeReg
        | AccessFs::MakeSym
        | AccessFs::Truncate;
    let device = AccessFs::ReadFile | AccessFs::WriteFile;
    let ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI::V3))
        .map_err(err("ABI 3 is required"))?
        // Newer rights (device ioctls) and scopes (abstract Unix sockets, signals) where the
        // kernel has them; seccomp already denies every socket but `socketpair`.
        .set_compatibility(CompatLevel::BestEffort)
        .handle_access(AccessFs::from_all(ABI::V5))
        .map_err(err("ioctl rights"))?
        .scope(Scope::from_all(ABI::V6))
        .map_err(err("scopes"))?;
    let mut created = ruleset.create().map_err(err("create"))?;
    let rules = spec
        .reads
        .iter()
        .map(|p| (p, read))
        .chain(spec.writes.iter().map(|p| (p, write)))
        .chain(spec.execs.iter().map(|p| (p, exec)))
        .chain(spec.devices.iter().map(|p| (p, device)));
    for (path, access) in rules {
        let access = if Path::new(path).is_dir() {
            access
        } else {
            access & AccessFs::from_file(ABI::V3)
        };
        let fd = PathFd::new(path).map_err(|e| format!("Landlock: {}: {e}", path.display()))?;
        created = created
            .add_rule(PathBeneath::new(fd, access))
            .map_err(err("add a rule"))?;
    }
    let status = created.restrict_self().map_err(err("restrict"))?;
    if status.ruleset == RulesetStatus::NotEnforced || !status.no_new_privs {
        return Err(format!("Landlock wasn't enforced: {status:?}"));
    }
    Ok(())
}

// Syscall numbers (include/uapi/asm-generic/unistd.h for aarch64, arch/x86/entry/syscalls
// for x86_64).
#[cfg(target_arch = "x86_64")]
mod nr {
    pub const SOCKET: i64 = 41;
    pub const PTRACE: i64 = 101;
    pub const UNSHARE: i64 = 272;
    pub const SETNS: i64 = 308;
    pub const PROCESS_VM_READV: i64 = 310;
    pub const PROCESS_VM_WRITEV: i64 = 311;
    pub const ADD_KEY: i64 = 248;
    pub const REQUEST_KEY: i64 = 249;
    pub const KEYCTL: i64 = 250;
    pub const PERF_EVENT_OPEN: i64 = 298;
    pub const BPF: i64 = 321;
    pub const USERFAULTFD: i64 = 323;
    pub const IOCTL: i64 = 16;
    pub const CLONE: i64 = 56;
    pub const KILL: i64 = 62;
    pub const RT_SIGQUEUEINFO: i64 = 129;
    pub const TKILL: i64 = 200;
    pub const TGKILL: i64 = 234;
    pub const RT_TGSIGQUEUEINFO: i64 = 297;
    pub const FORK: Option<i64> = Some(57);
    pub const VFORK: Option<i64> = Some(58);
}
#[cfg(target_arch = "aarch64")]
mod nr {
    pub const SOCKET: i64 = 198;
    pub const PTRACE: i64 = 117;
    pub const UNSHARE: i64 = 97;
    pub const SETNS: i64 = 268;
    pub const PROCESS_VM_READV: i64 = 270;
    pub const PROCESS_VM_WRITEV: i64 = 271;
    pub const ADD_KEY: i64 = 217;
    pub const REQUEST_KEY: i64 = 218;
    pub const KEYCTL: i64 = 219;
    pub const PERF_EVENT_OPEN: i64 = 241;
    pub const BPF: i64 = 280;
    pub const USERFAULTFD: i64 = 282;
    pub const IOCTL: i64 = 29;
    pub const CLONE: i64 = 220;
    pub const KILL: i64 = 129;
    pub const TKILL: i64 = 130;
    pub const TGKILL: i64 = 131;
    pub const RT_SIGQUEUEINFO: i64 = 138;
    pub const RT_TGSIGQUEUEINFO: i64 = 240;
    pub const FORK: Option<i64> = None;
    pub const VFORK: Option<i64> = None;
}
const CLONE3: i64 = 435;
// The same number on every architecture.
const PIDFD_SEND_SIGNAL: i64 = 424;
const PIDFD_OPEN: i64 = 434;
const PIDFD_GETFD: i64 = 438;
const IO_URING: [i64; 3] = [425, 426, 427];

const EPERM: u32 = 1;
const ENOSYS: u32 = 38;
const TIOCSTI: u64 = 0x5412;
const TIOCLINUX: u64 = 0x541C;
const CLONE_THREAD: u64 = 0x0001_0000;
/// CLONE_NEWNS, NEWCGROUP, NEWUTS, NEWIPC, NEWUSER, NEWPID, NEWNET, NEWTIME.
const CLONE_NEW: [u64; 8] = [
    0x0002_0000,
    0x0200_0000,
    0x0400_0000,
    0x0800_0000,
    0x1000_0000,
    0x2000_0000,
    0x4000_0000,
    0x0000_0080,
];

fn cond(arg: u8, len: SeccompCmpArgLen, op: SeccompCmpOp, v: u64) -> Result<SeccompRule, String> {
    SeccompCondition::new(arg, len, op, v)
        .and_then(|c| SeccompRule::new(vec![c]))
        .map_err(|e| format!("seccomp: {e}"))
}

/// A rule matching when every condition holds.
fn all(cs: &[(u8, SeccompCmpOp, u64)]) -> Result<SeccompRule, String> {
    let conds = cs
        .iter()
        .map(|(arg, op, v)| SeccompCondition::new(*arg, SeccompCmpArgLen::Dword, op.clone(), *v))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("seccomp: {e}"))?;
    SeccompRule::new(conds).map_err(|e| format!("seccomp: {e}"))
}

fn compile(
    rules: BTreeMap<i64, Vec<SeccompRule>>,
    action: SeccompAction,
) -> Result<BpfProgram, String> {
    let arch: TargetArch = std::env::consts::ARCH
        .try_into()
        .map_err(|e| format!("seccomp: {e:?}"))?;
    let filter = SeccompFilter::new(rules, SeccompAction::Allow, action, arch)
        .map_err(|e| format!("seccomp: {e}"))?;
    filter.try_into().map_err(|e| format!("seccomp: {e:?}"))
}

/// x86_64's x32 syscalls carry the same audit arch with bit 30 set in the number, so rules
/// keyed by number would miss them: kill any such call.
#[cfg(target_arch = "x86_64")]
fn deny_x32() -> Option<BpfProgram> {
    const LD_W_ABS: u16 = 0x20;
    const JGE_K: u16 = 0x35;
    const RET_K: u16 = 0x06;
    let prog: BpfProgram = vec![
        sock_filter {
            code: LD_W_ABS,
            jt: 0,
            jf: 0,
            k: 0,
        },
        sock_filter {
            code: JGE_K,
            jt: 0,
            jf: 1,
            k: 0x4000_0000,
        },
        sock_filter {
            code: RET_K,
            jt: 0,
            jf: 0,
            k: 0x8000_0000, // SECCOMP_RET_KILL_PROCESS
        },
        sock_filter {
            code: RET_K,
            jt: 0,
            jf: 0,
            k: 0x7fff_0000, // SECCOMP_RET_ALLOW
        },
    ];
    Some(prog)
}
#[cfg(not(target_arch = "x86_64"))]
fn deny_x32() -> Option<BpfProgram> {
    None
}

const AF_INET: u64 = 2;
const AF_INET6: u64 = 10;
const SOCK_RAW: u64 = 3;
/// The socket type's low bits (`SOCK_NONBLOCK` and `SOCK_CLOEXEC` are above them).
const SOCK_TYPE_MASK: u64 = 0xf;

/// Which `socket()` calls are denied: all of them, or, for a service with a network, all
/// but non-raw `AF_INET` and `AF_INET6`.
fn socket_rules(network: bool) -> Result<Vec<SeccompRule>, String> {
    use SeccompCmpOp::{MaskedEq, Ne};
    if !network {
        return Ok(vec![]);
    }
    Ok(vec![
        all(&[(0, Ne, AF_INET), (0, Ne, AF_INET6)])?,
        all(&[(1, MaskedEq(SOCK_TYPE_MASK), SOCK_RAW)])?,
    ])
}

/// Writes this process's user namespace maps: the person's own uid and gid, mapped to
/// themselves and nothing else, with `setgroups` denied (needed to map a gid without
/// privileges). The server runs as the same unprivileged user inside, so `exec` drops the
/// namespace's capabilities the launcher had.
pub fn map_ids(uid: u32, gid: u32) -> Result<(), String> {
    let w = |path: &str, s: String| std::fs::write(path, s).map_err(|e| format!("{path}: {e}"));
    w("/proc/self/setgroups", "deny".into())?;
    w("/proc/self/uid_map", format!("{uid} {uid} 1"))?;
    w("/proc/self/gid_map", format!("{gid} {gid} 1"))
}

/// Brings up `lo` in this (new) network namespace: one rtnetlink `RTM_NEWLINK` with
/// `IFF_UP`, then its acknowledgement.
pub fn loopback_up() -> Result<(), String> {
    use rustix::net::netlink::SocketAddrNetlink;
    use rustix::net::{AddressFamily, RecvFlags, SendFlags, SocketType, recv, sendto, socket};
    const RTM_NEWLINK: u16 = 16;
    const NLM_F_REQUEST: u16 = 1;
    const NLM_F_ACK: u16 = 4;
    const NLMSG_ERROR: u16 = 2;
    const IFF_UP: u32 = 1;
    let e = |what: &'static str| move |err: rustix::io::Errno| format!("loopback: {what}: {err}");
    // `None` is NETLINK_ROUTE, the protocol's default.
    let fd = socket(AddressFamily::NETLINK, SocketType::RAW, None).map_err(e("netlink socket"))?;
    let index = rustix::net::netdevice::name_to_index(&fd, "lo").map_err(e("find lo"))?;
    // nlmsghdr (len, type, flags, seq, pid) and ifinfomsg (family, pad, type, index, flags,
    // change), native byte order.
    let mut msg = Vec::with_capacity(32);
    msg.extend_from_slice(&32u32.to_ne_bytes());
    msg.extend_from_slice(&RTM_NEWLINK.to_ne_bytes());
    msg.extend_from_slice(&(NLM_F_REQUEST | NLM_F_ACK).to_ne_bytes());
    msg.extend_from_slice(&1u32.to_ne_bytes());
    msg.extend_from_slice(&0u32.to_ne_bytes());
    msg.extend_from_slice(&[0, 0]);
    msg.extend_from_slice(&0u16.to_ne_bytes());
    msg.extend_from_slice(&(index as i32).to_ne_bytes());
    msg.extend_from_slice(&IFF_UP.to_ne_bytes());
    msg.extend_from_slice(&IFF_UP.to_ne_bytes());
    sendto(&fd, &msg, SendFlags::empty(), &SocketAddrNetlink::new(0, 0)).map_err(e("send"))?;
    let mut buf = [0u8; 256];
    let (n, _) = recv(&fd, &mut buf, RecvFlags::empty()).map_err(e("receive"))?;
    let field = |at: usize| buf.get(at..at + 4).map(|b| [b[0], b[1], b[2], b[3]]);
    let kind = buf.get(4..6).map(|b| u16::from_ne_bytes([b[0], b[1]]));
    match (n >= 20, kind, field(16).map(i32::from_ne_bytes)) {
        (true, Some(NLMSG_ERROR), Some(0)) => Ok(()),
        (true, Some(NLMSG_ERROR), Some(code)) => Err(format!(
            "loopback: the kernel refused: {}",
            std::io::Error::from_raw_os_error(-code)
        )),
        _ => Err("loopback: no acknowledgement from the kernel".into()),
    }
}

/// Sockets (all but `socketpair`), new processes (threads only), ptrace, namespaces, keys,
/// BPF, io_uring (it could open sockets past these rules), terminal injection, and signals to
/// any process but the run itself. `pid` is the launcher's, which the runtime keeps across
/// `exec`. Landlock's signal scope needs ABI 6 (kernel 6.12), so on older kernels these rules
/// are what stops a script from freezing the app's watchdog or killing the person's processes.
///
/// `network`: a service in its own network namespace (Amendment A3) may also open `AF_INET`
/// and `AF_INET6` sockets, never raw ones: inside the namespace the only address is the
/// proxy's listener on loopback. Every other family stays denied (no `AF_UNIX`, so not the
/// handoff socket either; no `AF_NETLINK`). So do new namespaces: the AppArmor profile that
/// lets the launcher make one is inherited across `exec` (#572), and these rules are what
/// keep it from the server.
pub fn seccomp(pid: u32, network: bool) -> Result<(), String> {
    for prog in programs(pid, network)? {
        seccompiler::apply_filter(&prog).map_err(|e| format!("seccomp: {e}"))?;
    }
    Ok(())
}

/// The filters [`seccomp`] installs, in order (the kernel runs them all; the most restrictive
/// answer wins). Separate so the tests can check exactly what's installed.
fn programs(pid: u32, network: bool) -> Result<Vec<BpfProgram>, String> {
    use SeccompCmpArgLen::{Dword, Qword};
    use SeccompCmpOp::{Eq, MaskedEq, Ne};
    let pid = u64::from(pid);
    let mut progs: Vec<BpfProgram> = deny_x32().into_iter().collect();
    // clone3 passes its flags behind a pointer, where a filter can't read them: ENOSYS makes
    // libc fall back to clone, which the rules below check.
    progs.push(compile(
        BTreeMap::from([(CLONE3, vec![])]),
        SeccompAction::Errno(ENOSYS),
    )?);
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = [
        nr::PTRACE,
        nr::UNSHARE,
        nr::SETNS,
        nr::PROCESS_VM_READV,
        nr::PROCESS_VM_WRITEV,
        nr::ADD_KEY,
        nr::REQUEST_KEY,
        nr::KEYCTL,
        nr::PERF_EVENT_OPEN,
        nr::BPF,
        nr::USERFAULTFD,
    ]
    .into_iter()
    .chain(IO_URING)
    .chain([PIDFD_OPEN, PIDFD_SEND_SIGNAL, PIDFD_GETFD])
    .chain(nr::FORK)
    .chain(nr::VFORK)
    .map(|n| (n, vec![]))
    .collect();
    rules.insert(nr::SOCKET, socket_rules(network)?);
    rules.insert(
        nr::IOCTL,
        vec![cond(1, Dword, Eq, TIOCSTI)?, cond(1, Dword, Eq, TIOCLINUX)?],
    );
    // No new processes: a clone without CLONE_THREAD, or with any CLONE_NEW* flag.
    let mut clone = vec![cond(0, Qword, MaskedEq(CLONE_THREAD), 0)?];
    for f in CLONE_NEW {
        clone.push(cond(0, Qword, MaskedEq(f), f)?);
    }
    rules.insert(nr::CLONE, clone);
    // Signals: kill, tkill and rt_sigqueueinfo only to this process (or 0, its own group,
    // which is the run); tgkill and rt_tgsigqueueinfo only within this process.
    for n in [nr::KILL, nr::TKILL, nr::RT_SIGQUEUEINFO] {
        rules.insert(n, vec![all(&[(0, Ne, pid), (0, Ne, 0)])?]);
    }
    for n in [nr::TGKILL, nr::RT_TGSIGQUEUEINFO] {
        rules.insert(n, vec![all(&[(0, Ne, pid)])?]);
    }
    progs.push(compile(rules, SeccompAction::Errno(EPERM))?);
    Ok(progs)
}

#[cfg(test)]
mod filter_tests {
    //! The installed seccomp programs, evaluated as the kernel would for a given syscall and
    //! arguments: for the calls a probe can't make without `unsafe` (clone with namespace
    //! flags, clone3, io_uring_setup), and for the rest as a second check.
    use super::*;

    const RET_KILL_PROCESS: u32 = 0x8000_0000;
    const RET_ERRNO: u32 = 0x0005_0000;
    const RET_ALLOW: u32 = 0x7fff_0000;
    const RET_ACTION_FULL: u32 = 0xffff_0000;

    #[cfg(target_arch = "aarch64")]
    const AUDIT_ARCH: u32 = 0xC000_00B7;
    #[cfg(target_arch = "x86_64")]
    const AUDIT_ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const IO_URING_SETUP: i64 = 425;
    #[cfg(target_arch = "x86_64")]
    const IO_URING_SETUP: i64 = 425;

    /// `struct seccomp_data`: nr, arch, instruction pointer, six arguments.
    fn data(nr: i64, args: [u64; 6]) -> Vec<u8> {
        let mut d = Vec::with_capacity(64);
        d.extend_from_slice(&(nr as u32).to_ne_bytes());
        d.extend_from_slice(&AUDIT_ARCH.to_ne_bytes());
        d.extend_from_slice(&0u64.to_ne_bytes());
        for a in args {
            d.extend_from_slice(&a.to_ne_bytes());
        }
        d
    }

    /// Runs one classic BPF program (the opcodes seccompiler and `deny_x32` emit).
    fn run(prog: &BpfProgram, d: &[u8]) -> u32 {
        let (mut a, mut pc) = (0u32, 0usize);
        loop {
            let i = &prog[pc];
            let k = i.k;
            pc += 1;
            match i.code {
                0x20 => {
                    let at = k as usize;
                    a = u32::from_ne_bytes(d[at..at + 4].try_into().unwrap());
                }
                0x00 => a = k,
                0x54 => a &= k,
                0x05 => pc += k as usize,
                0x15 | 0x25 | 0x35 | 0x45 => {
                    let hit = match i.code {
                        0x15 => a == k,
                        0x25 => a > k,
                        0x35 => a >= k,
                        _ => a & k != 0,
                    };
                    pc += usize::from(if hit { i.jt } else { i.jf });
                }
                0x06 => return k,
                other => panic!("an opcode this test doesn't know: {other:#x}"),
            }
        }
    }

    /// The kernel's answer over every installed program: the most restrictive one.
    fn verdict(network: bool, nr: i64, args: [u64; 6]) -> u32 {
        let d = data(nr, args);
        let rank = |r: u32| match r & RET_ACTION_FULL {
            RET_KILL_PROCESS => 0,
            RET_ERRNO => 1,
            RET_ALLOW => 3,
            _ => 2,
        };
        programs(4242, network)
            .unwrap()
            .iter()
            .map(|p| run(p, &d))
            .min_by_key(|r| rank(*r))
            .unwrap()
    }

    fn errno(v: u32) -> Option<u32> {
        (v & RET_ACTION_FULL == RET_ERRNO).then_some(v & 0xffff)
    }

    #[test]
    fn namespaces_processes_and_io_uring_are_refused_for_a_service() {
        for network in [false, true] {
            // clone with each namespace flag, with and without CLONE_THREAD: EPERM.
            for f in CLONE_NEW {
                for thread in [0, CLONE_THREAD] {
                    let v = verdict(network, nr::CLONE, [f | thread, 0, 0, 0, 0, 0]);
                    assert_eq!(errno(v), Some(EPERM), "clone {f:#x} (network {network})");
                }
            }
            // A new process (no CLONE_THREAD): EPERM. A thread: allowed.
            assert_eq!(
                errno(verdict(network, nr::CLONE, [0x11, 0, 0, 0, 0, 0])),
                Some(EPERM)
            );
            let thread = CLONE_THREAD | 0x0000_0100 | 0x0000_0800; // THREAD | VM | SIGHAND
            assert_eq!(
                verdict(network, nr::CLONE, [thread, 0, 0, 0, 0, 0]),
                RET_ALLOW
            );
            // clone3: ENOSYS, whatever it points at.
            assert_eq!(
                errno(verdict(network, CLONE3, [0x1000, 88, 0, 0, 0, 0])),
                Some(ENOSYS)
            );
            // unshare, setns, io_uring_setup, ptrace, bpf: EPERM.
            for n in [nr::UNSHARE, nr::SETNS, IO_URING_SETUP, nr::PTRACE, nr::BPF] {
                assert_eq!(
                    errno(verdict(network, n, [0x1000_0000, 0, 0, 0, 0, 0])),
                    Some(EPERM),
                    "{n}"
                );
            }
        }
    }

    #[test]
    fn a_service_may_open_inet_sockets_only() {
        const SOCK_STREAM: u64 = 1;
        const SOCK_DGRAM: u64 = 2;
        const SOCK_CLOEXEC_NONBLOCK: u64 = 0x80000 | 0x800;
        const AF_UNIX: u64 = 1;
        const AF_NETLINK: u64 = 16;
        const AF_PACKET: u64 = 17;
        const AF_VSOCK: u64 = 40;
        let sock = |network, domain, ty| verdict(network, nr::SOCKET, [domain, ty, 0, 0, 0, 0]);
        for d in [AF_INET, AF_INET6] {
            for t in [SOCK_STREAM, SOCK_DGRAM, SOCK_STREAM | SOCK_CLOEXEC_NONBLOCK] {
                assert_eq!(sock(true, d, t), RET_ALLOW, "{d} {t:#x}");
                assert_eq!(
                    errno(sock(false, d, t)),
                    Some(EPERM),
                    "no network: {d} {t:#x}"
                );
            }
            assert_eq!(errno(sock(true, d, SOCK_RAW)), Some(EPERM), "raw {d}");
            assert_eq!(
                errno(sock(true, d, SOCK_RAW | SOCK_CLOEXEC_NONBLOCK)),
                Some(EPERM)
            );
        }
        for d in [AF_UNIX, AF_NETLINK, AF_PACKET, AF_VSOCK] {
            assert_eq!(errno(sock(true, d, SOCK_STREAM)), Some(EPERM), "family {d}");
        }
        // The domain is an int: high bits set don't make AF_UNIX pass as something else.
        assert_eq!(
            errno(sock(true, (1 << 32) | AF_UNIX, SOCK_STREAM)),
            Some(EPERM)
        );
    }
}

#[cfg(test)]
mod exec_tests {
    use super::execs_are_files;
    use std::path::PathBuf;

    #[test]
    fn a_folder_never_gets_the_execute_right() {
        assert!(execs_are_files(&[PathBuf::from("/bin/sh")]).is_ok());
        let e = execs_are_files(&[PathBuf::from("/bin/sh"), PathBuf::from("/usr")]).unwrap_err();
        assert!(e.contains("/usr isn't a program file"), "{e}");
        assert!(execs_are_files(&[PathBuf::from("/nonexistent/x")]).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::kernel_fix;

    #[test]
    fn the_refusal_names_the_kernel_to_install() {
        let jammy = "NAME=\"Ubuntu\"\nVERSION_ID=\"22.04\"\nID=ubuntu\nID_LIKE=debian\n";
        assert!(kernel_fix(jammy).contains("linux-generic-hwe-22.04"));
        let bookworm =
            "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nVERSION_ID=\"12\"\nID=debian\n";
        assert!(kernel_fix(bookworm).contains("bookworm-backports"));
        // ID_LIKE=debian on Ubuntu isn't mistaken for Debian, and an unknown system gets the
        // general advice.
        assert!(!kernel_fix(jammy).contains("backports"));
        assert!(kernel_fix("ID=fedora\nVERSION_ID=38\n").contains("6.2 or later"));
        assert!(kernel_fix("").contains("6.2 or later"));
    }
}
