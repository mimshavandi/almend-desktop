#!/usr/bin/env python3
"""ADR-0009 and ADR-0019 §2: who may contain `unsafe` code.

- Every crate uses the workspace lints (`unsafe_code = "forbid"`), except `dn-mobile`.
- `dn-mobile` sets `unsafe_code = "deny"`, so only UniFFI's generated scaffolding (which
  allows it inside the macro expansion) gets through. Its own sources contain no `unsafe`
  and no `allow(unsafe_code)`.
- `dn-sandbox` sets `unsafe_code = "deny"` too, for two calls in its launcher binary,
  `src/bin/dn-sandbox-launch.rs`, and nowhere else. Each has a plain `#[allow(unsafe_code)]`
  directly on its function and exactly one `unsafe {` block inside it:
  - `fn close_inherited_fds` (ADR-0021 §2, approved by the owner, 2026-11-28);
  - `fn unshare_user_and_net` (ADR-0021 Amendment A3, a tool server's network namespace;
    approved by the owner, 2026-11-29). Its whole body, without whitespace and comments, must
    be the one call `::rustix::thread::unshare_unsafe(::rustix::thread::UnshareFlags::NEWUSER
    | ::rustix::thread::UnshareFlags::NEWNET)` in its `unsafe` block. The leading `::` can
    only name the external crate (edition 2018 and later), so no local module or import can
    stand in for it; `crates/dn-sandbox/Cargo.toml` must not rename rustix (`package =`).
    Other flags (`FILES` in particular) fail. As a second line, the launcher may not define,
    alias or import `UnshareFlags` or a `rustix` of its own, glob-import from `dn_sandbox`, or
    use `extern crate` or `macro_rules!`, and no dn-sandbox file may declare `mod rustix`.
  No other dn-sandbox file has `unsafe` or lowers the lint. dn-sandbox and dn-mobile use no
  `#[path]`, `include!` or `include_str!`, which would pull in code this check doesn't read.
- rustix's deprecated *safe* `unshare` (`rustix::thread::unshare`, sound only without
  `CLONE_FILES`) isn't used anywhere, so it can't carry flags past this check, except in the
  sandbox's probe, which calls it with `NEWUSER` only, to check that it's refused.
- `dn-models` sets `unsafe_code = "deny"` too, for one Windows function (#471, the owner's
  decision, 2026-11-30): `windows_file_identity` in `src/winfile.rs`, which reads a file's
  volume serial number, 128-bit file id and change time with two
  `GetFileInformationByHandleEx` calls. The whole file, without comment lines and
  whitespace, must be exactly the approved text (`WINFILE_PINNED`), so any change to it
  fails until this check is updated with it. No other dn-models file has `unsafe` or lowers
  the lint, none uses `#[path]` or `include!` (data through `include_str!` is fine), and
  `crates/dn-models/Cargo.toml` must not rename windows-sys (`package =`).
- No other source file anywhere lowers the lint (`allow`, `expect` or `warn` naming
  `unsafe_code`), and dn-mobile uses no `#[path]`.

`--self-test` checks the patterns against known bypasses.

Exits 1 and names every problem. Run from the repository root.
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
EXCEPTION = "crates/dn-mobile"
SANDBOX = "crates/dn-sandbox"
LAUNCHER = SANDBOX + "/src/bin/dn-sandbox-launch.rs"
MODELS = "crates/dn-models"
WINFILE = MODELS + "/src/winfile.rs"
# src/winfile.rs, comment lines dropped and whitespace removed (#471, approved 2026-11-30).
WINFILE_PINNED = 'usestd::os::windows::io::AsRawHandle;usewindows_sys::Win32::Storage::FileSystem::{FILE_BASIC_INFO,FILE_ID_INFO,FileBasicInfo,FileIdInfo,GetFileInformationByHandleEx,};pub(crate)structWindowsFileId{pubvolume:u64,pubfile_id:u128,pubchanged:i64,}#[allow(unsafe_code)]pub(crate)fnwindows_file_identity(file:&std::fs::File)->std::io::Result<WindowsFileId>{lethandle=file.as_raw_handle();letmutid=FILE_ID_INFO::default();letmutbasic=FILE_BASIC_INFO::default();letok=unsafe{GetFileInformationByHandleEx(handle,FileIdInfo,(&rawmutid).cast(),size_of::<FILE_ID_INFO>()asu32,)!=0&&GetFileInformationByHandleEx(handle,FileBasicInfo,(&rawmutbasic).cast(),size_of::<FILE_BASIC_INFO>()asu32,)!=0};if!ok{returnErr(std::io::Error::last_os_error());}Ok(WindowsFileId{volume:id.VolumeSerialNumber,file_id:u128::from_le_bytes(id.FileId.Identifier),changed:basic.ChangeTime,})}'
PROBE = SANDBOX + "/src/bin/dn-sandbox-probe.rs"
problems = []

def models_manifest_problems(rel, text):
    """dn-models' manifest: `windows-sys` is the registry crate, never renamed or redirected,
    and nothing points the crate at source files this check doesn't read."""
    found = []
    for n, line in enumerate(text.splitlines(), 1):
        if re.match(r"\s*windows-sys\s*=", line) and re.search(r"\b(package|path|git|registry)\s*=", line):
            found.append(f"{rel}/Cargo.toml:{n}: windows-sys must be the registry crate (no package, path, git or registry)")
        if re.search(r'package\s*=\s*"windows-sys"', line) and not re.match(r"\s*windows-sys\s*=", line):
            found.append(f"{rel}/Cargo.toml:{n}: another name for windows-sys isn't allowed")
        if re.match(r"\s*\[[^\]]*dependencies\.windows-sys\s*\]", line):
            found.append(f"{rel}/Cargo.toml:{n}: windows-sys only as an inline entry, so its source can be checked")
        if re.match(r"\s*\[\s*(lib|\[\s*(bin|test|bench|example)\s*\])", line) or re.match(r"\s*build\s*=", line):
            found.append(f"{rel}/Cargo.toml:{n}: no [lib], targets or build script that could point at unchecked files")
    return found


def workspace_problems(text):
    """The workspace manifest: no [patch] or [replace] that could swap in another windows-sys."""
    return [f"Cargo.toml:{n}: [patch] or [replace] isn't allowed (it could replace windows-sys)"
            for n, line in enumerate(text.splitlines(), 1) if re.match(r"\s*\[\s*(patch|replace)\b", line)]


def winfile_problems(rel, text):
    """dn-models' src/winfile.rs: exactly the approved text, comment lines and whitespace aside."""
    body = "".join(re.sub(r"\s+", "", l) for l in text.splitlines() if not l.lstrip().startswith("//"))
    if body != WINFILE_PINNED:
        return [f"{rel}: differs from the approved windows_file_identity (#471); update WINFILE_PINNED only with an approved change"]
    return []


def manifest_problems(rel, text):
    """dn-sandbox's manifest: its `rustix` dependency is the real crate, never renamed, so
    `::rustix` in the launcher means rustix."""
    found = []
    for n, line in enumerate(text.splitlines(), 1):
        if re.match(r"\s*rustix\s*=", line) and "package" in line:
            found.append(f"{rel}/Cargo.toml:{n}: rustix may not be renamed (package =)")
        if re.search(r'package\s*=\s*"rustix"', line) and not re.match(r"\s*rustix\s*=", line):
            found.append(f"{rel}/Cargo.toml:{n}: another name for rustix isn't allowed")
    return found


manifests = sorted(ROOT.glob("crates/*/Cargo.toml")) + sorted(ROOT.glob("apps/*/Cargo.toml"))
for manifest in manifests:
    rel = manifest.parent.relative_to(ROOT).as_posix()
    text = manifest.read_text()
    if rel in (EXCEPTION, SANDBOX, MODELS):
        if not re.search(r'^\[lints\.rust\]\s*\nunsafe_code\s*=\s*"deny"', text, re.M):
            problems.append(f'{rel}/Cargo.toml: [lints.rust] must set unsafe_code = "deny"')
    elif not re.search(r"^\[lints\]\s*\nworkspace\s*=\s*true", text, re.M):
        problems.append(f"{rel}/Cargo.toml: must use the workspace lints ([lints] workspace = true)")
    if rel == SANDBOX:
        problems.extend(manifest_problems(rel, text))
    if rel == MODELS:
        problems.extend(models_manifest_problems(rel, text))

problems.extend(workspace_problems((ROOT / "Cargo.toml").read_text()))

# The lint lowered anywhere: allow, expect or warn, alone or in a list, also inside cfg_attr.
LOWERED = re.compile(r"\b(allow|expect|warn)\s*\([^)]*\bunsafe_code\b")
UNSAFE = re.compile(r"\bunsafe\b")
# A module path attribute, also inside cfg_attr (`#[cfg_attr(all(), path = "x.txt")]`).
MODULE_PATH = r"#\s*!?\s*\[\s*(?:path\b|cfg_attr\b[^\]]*\bpath\s*=)"
PATH_ATTR = re.compile(MODULE_PATH + r"|\binclude(_str)?\s*!")
# Code pulled in from another file; `include_str!` is data and is fine in dn-models.
CODE_INCLUDE = re.compile(MODULE_PATH + r"|\binclude\s*!")
# A `rustix` module of dn-sandbox's own, which a launcher import could put in scope.
OWN_RUSTIX = re.compile(r"\bmod\s+(?:r#)?rustix\b")
# rustix's deprecated safe `unshare`: the word on its own (not `unshare_unsafe`, not
# `unshare_user_and_net`), as a call, an import or a path.
SAFE_UNSHARE = re.compile(r"\bunshare\b(?!_)")


def problems_in(rel, text):
    """The problems in one source file. Only whole-line `//` comments are skipped, so a
    string such as "//" can't hide code; a comment after code is checked too (a false
    alarm there is cheap)."""
    found = []
    in_mobile = rel.startswith(EXCEPTION + "/")
    in_sandbox = rel.startswith(SANDBOX + "/")
    if rel == LAUNCHER:
        return launcher_problems(rel, text)
    if rel == WINFILE:
        return winfile_problems(rel, text)
    in_models = rel.startswith(MODELS + "/")
    for n, line in enumerate(text.splitlines(), 1):
        if line.lstrip().startswith("//"):
            continue
        if rel != PROBE and SAFE_UNSHARE.search(line):
            found.append(f"{rel}:{n}: rustix's deprecated safe `unshare` isn't allowed (only the probe may call it)")
        if LOWERED.search(line):
            found.append(f"{rel}:{n}: lowering the unsafe_code lint isn't allowed")
        if in_mobile and UNSAFE.search(line):
            found.append(f"{rel}:{n}: hand-written `unsafe` in dn-mobile (only UniFFI's generated code may use it)")
        if in_sandbox and UNSAFE.search(line):
            found.append(f"{rel}:{n}: `unsafe` in dn-sandbox outside the launcher's two approved functions")
        if (in_mobile or in_sandbox) and PATH_ATTR.search(line):
            found.append(f"{rel}:{n}: #[path], include! or include_str! could pull in code this check doesn't see")
        if in_models and UNSAFE.search(line):
            found.append(f"{rel}:{n}: `unsafe` in dn-models outside src/winfile.rs")
        if in_models and CODE_INCLUDE.search(line):
            found.append(f"{rel}:{n}: #[path] or include! could pull in code this check doesn't see")
        if in_sandbox and OWN_RUSTIX.search(line):
            found.append(f"{rel}:{n}: dn-sandbox may not declare a module named rustix")
    return found


# The launcher's allowed functions, and the one `unsafe` block each may hold (None: any
# block starting `unsafe {`).
LAUNCHER_FNS = {
    "close_inherited_fds": None,
    # The whole function, whitespace and comments removed (the trailing comma is rustfmt's).
    "unshare_user_and_net": re.compile(
        r"^fnunshare_user_and_net\(\)->::rustix::io::Result<\(\)>\{unsafe\{"
        r"::rustix::thread::unshare_unsafe\(::rustix::thread::UnshareFlags::NEWUSER\|"
        r"::rustix::thread::UnshareFlags::NEWNET,?\)\}\}$"
    ),
}
# In the launcher: anything that could stand in for the names the approved call uses.
SHADOWING = re.compile(
    r"\b(struct|enum|union|type|trait|const|static|mod|fn)\s+UnshareFlags\b"
    r"|\bas\s+UnshareFlags\b|\buse\b[^;]*\bUnshareFlags\b"
    r"|\bmod\s+(?:r#)?rustix\b|\bas\s+(?:r#)?rustix\b|\bextern\s+crate\b|\bmacro_rules!"
    # An import that brings in a `rustix` that isn't the crate: `use x::rustix`, `use x::{rustix}`.
    r"|\buse\b[^;]*(::|\{|,)\s*(?:r#)?rustix\b"
    # A glob import from dn-sandbox could bring its items, a `rustix` among them, into scope.
    r"|\buse\s+(::)?dn_sandbox\b[^;]*\*"
)


def launcher_problems(rel, text):
    """The launcher: a plain `#[allow(unsafe_code)]` directly on each function in
    `LAUNCHER_FNS`, once each, and exactly one `unsafe {` block inside each (matching its
    pattern where it has one); nothing else."""
    found = []
    lines = text.splitlines()
    code = [(n, l) for n, l in enumerate(lines, 1) if not l.lstrip().startswith("//")]
    allows = [(n, l) for n, l in code if LOWERED.search(l)]
    unsafes = [(n, l) for n, l in code if UNSAFE.search(l)]
    if any(PATH_ATTR.search(l) for _, l in code):
        found.append(f"{rel}: #[path], include! or include_str! could pull in code this check doesn't see")
    for n, l in code:
        if SHADOWING.search(l):
            found.append(f"{rel}:{n}: nothing in the launcher may define or alias UnshareFlags or rustix")
        if SAFE_UNSHARE.search(l):
            found.append(f"{rel}:{n}: rustix's deprecated safe `unshare` isn't allowed (only the probe may call it)")
    if len(allows) != len(LAUNCHER_FNS) or any(l.strip() != "#[allow(unsafe_code)]" for _, l in allows):
        found.append(f"{rel}: exactly {len(LAUNCHER_FNS)} plain `#[allow(unsafe_code)]` lines are allowed")
        return found
    bodies = {}
    for n, _ in allows:
        after = lines[n:]  # the lines after the allow
        name = next((f for f in LAUNCHER_FNS if after and after[0].strip().startswith(f"fn {f}(")), None)
        if name is None:
            found.append(f"{rel}:{n}: `#[allow(unsafe_code)]` must sit directly on one of: {', '.join(LAUNCHER_FNS)}")
            continue
        if name in bodies:
            found.append(f"{rel}:{n}: `#[allow(unsafe_code)]` on {name} twice")
            continue
        # The function's body: from its line to the first line that is just "}".
        start = n + 1
        end = next((start + i for i, l in enumerate(lines[start - 1:]) if l == "}"), len(lines))
        bodies[name] = (start, end)
    if found:
        return found
    if len(unsafes) != len(LAUNCHER_FNS):
        found.append(f"{rel}: exactly {len(LAUNCHER_FNS)} `unsafe` blocks are allowed, found {len(unsafes)}")
    seen = set()
    for n, l in unsafes:
        owner = next((f for f, (a, b) in bodies.items() if a < n < b), None)
        pattern = LAUNCHER_FNS.get(owner)
        if owner is None or not l.strip().startswith("unsafe {"):
            found.append(f"{rel}:{n}: `unsafe` only as one `unsafe {{` block inside {' or '.join(LAUNCHER_FNS)}")
        elif owner in seen:
            found.append(f"{rel}:{n}: a second `unsafe` block in {owner}")
        seen.add(owner)
    for name, pattern in LAUNCHER_FNS.items():
        if pattern is None or name not in bodies:
            continue
        a, b = bodies[name]
        # `a` is the function's line and `b` its closing brace (1-based, inclusive).
        body = "".join(re.sub(r"\s+", "", l) for l in lines[a - 1:b] if not l.lstrip().startswith("//"))
        if not pattern.match(body):
            found.append(f"{rel}:{a}: {name} must be exactly the approved call (::rustix::thread::unshare_unsafe "
                         "with ::rustix::thread::UnshareFlags::NEWUSER | NEWNET), nothing else")
    return found


if len(sys.argv) > 1 and sys.argv[1] == "--self-test":
    bad = {
        "a": "#[allow(dead_code, unsafe_code)]",
        "b": "#[expect(unsafe_code)]",
        "c": '#![cfg_attr(test, allow(unsafe_code))]',
        "d": 'fn f() { let _ = "//"; unsafe { } }',
        "e": '#[path = "../../dn-sync/src/x.rs"] mod x;',
        "f": "/* x */ unsafe fn g() {}",
    }
    for key, line in bad.items():
        assert problems_in(EXCEPTION + "/src/lib.rs", line), f"missed {key}: {line}"
    assert problems_in("crates/dn-sync/src/lib.rs", bad["a"]), "lowering outside dn-mobile"
    assert not problems_in(EXCEPTION + "/src/lib.rs", "//! No `unsafe` is written here.")
    assert not problems_in("crates/dn-sync/src/lib.rs", "// the word unsafe in a comment")
    close = (
        "#[cfg(unix)]\n#[allow(unsafe_code)]\nfn close_inherited_fds() -> Result<(), String> {\n"
        "    for n in open_fds()? {\n        // SAFETY: ...\n        unsafe { rustix::io::close(n) };\n    }\n    Ok(())\n}\n"
    )
    approved = (
        "    unsafe {\n        ::rustix::thread::unshare_unsafe(\n"
        "            ::rustix::thread::UnshareFlags::NEWUSER | ::rustix::thread::UnshareFlags::NEWNET,\n"
        "        )\n    }\n"
    )
    unshare = (
        '#[cfg(target_os = "linux")]\n#[allow(unsafe_code)]\nfn unshare_user_and_net() -> ::rustix::io::Result<()> {\n'
        "    // SAFETY: ...\n" + approved + "}\n"
    )
    good = "fn main() {}\n" + close + unshare
    assert not launcher_problems(LAUNCHER, good), launcher_problems(LAUNCHER, good)
    # Each allowed function alone, or a third block anywhere, fails.
    assert problems_in(LAUNCHER, "fn main() {}\n" + close), "the unshare function is missing"
    assert problems_in(LAUNCHER, good + "fn x() { unsafe { } }\n"), "a third unsafe block"
    assert problems_in(LAUNCHER, good.replace("Ok(())\n}", "unsafe { }\n    Ok(())\n}")), "a second block in close_inherited_fds"
    assert problems_in(LAUNCHER, good.replace("fn close_inherited_fds", "fn other")), "allow on another fn"
    assert problems_in(LAUNCHER, good.replace("fn unshare_user_and_net", "fn other")), "allow on another fn (unshare)"
    assert problems_in(LAUNCHER, good + "#[allow(unsafe_code)]\nfn y() {}\n"), "a third allow"
    assert problems_in(LAUNCHER, good.replace("fn unshare_user_and_net", "fn close_inherited_fds")), "the same fn twice"
    assert problems_in(LAUNCHER, good.replace("#[allow(unsafe_code)]", "#![allow(unsafe_code)]", 1)), "an inner allow"
    assert problems_in(LAUNCHER, good.replace("unsafe { rustix::io", "unsafe fn z() {} unsafe { rustix::io")), "unsafe fn"
    # The unshare block: exactly the approved call, with exactly these flags.
    flags = "::rustix::thread::UnshareFlags::NEWUSER | ::rustix::thread::UnshareFlags::NEWNET"
    for other in [
        flags + " | ::rustix::thread::UnshareFlags::FILES",
        "::rustix::thread::UnshareFlags::FILES",
        "::rustix::thread::UnshareFlags::NEWUSER | ::rustix::thread::UnshareFlags::NEWNS",
        "UnshareFlags::NEWUSER | UnshareFlags::NEWNET",
        # The old unprefixed form: a local `rustix` could stand in for it.
        "rustix::thread::UnshareFlags::NEWUSER | rustix::thread::UnshareFlags::NEWNET",
        "flags",
        "::rustix::thread::UnshareFlags::all()",
    ]:
        assert problems_in(LAUNCHER, good.replace(flags, other)), f"other flags: {other}"
    assert problems_in(LAUNCHER, good.replace("::rustix::thread::unshare_unsafe(", "rustix::thread::unshare_unsafe(")), "unprefixed call"
    assert problems_in(LAUNCHER, good.replace("-> ::rustix::io::Result", "-> rustix::io::Result")), "unprefixed return type"
    assert problems_in(LAUNCHER, good.replace("rustix::thread::unshare_unsafe(", "rustix::io::close(")), "another call"
    assert problems_in(LAUNCHER, good.replace("    // SAFETY: ...\n    unsafe {", "    // SAFETY: ...\n    let _ = 1;\n    unsafe {")), "more in the body"
    # Bypass 1: rustix's deprecated safe unshare, anywhere but the probe.
    safe = "fn f() { let _ = rustix::thread::unshare(rustix::thread::UnshareFlags::FILES); }"
    assert problems_in(LAUNCHER, good + safe + "\n"), "safe unshare in the launcher"
    assert problems_in(SANDBOX + "/src/linux.rs", safe), "safe unshare in dn-sandbox"
    assert problems_in("apps/desktop/src/x.rs", "use rustix::thread::{unshare, UnshareFlags};"), "safe unshare imported"
    assert not problems_in(PROBE, "    let ns = rustix::thread::unshare(rustix::thread::UnshareFlags::NEWUSER);"), "the probe may"
    # Bypass 2: a local UnshareFlags or rustix standing in for the real names.
    for shadow in [
        "use dn_sandbox::rustix;",
        "use dn_sandbox::{rustix, spec};",
        "use dn_sandbox::*;",
        "use ::dn_sandbox::linux::*;",
        "use dn_sandbox::stuff as rustix;",
        "mod r#rustix {}",
        "mod rustix { pub mod thread { pub use super::super::real::*; } }",
        "use other_crate as rustix;",
        "extern crate rustix as rustix;",
        "type UnshareFlags = Fake;",
        "struct UnshareFlags;",
        "use rustix::thread::UnshareFlags;",
        "use rustix::thread::UnshareFlags as U;",
        "macro_rules! m { () => {} }",
    ]:
        assert problems_in(LAUNCHER, good + shadow + "\n"), f"shadowing: {shadow}"
    # dn-sandbox's own `rustix` module (what a launcher import would bring in), and code
    # pulled in without this check seeing it.
    assert problems_in(SANDBOX + "/src/lib.rs", "pub mod rustix { pub mod thread {} }"), "a rustix module in dn-sandbox"
    for inc in ['include!("x.txt");', 'const S: &str = include_str!("x.rs");', "include ! (\"y\");"]:
        assert problems_in(SANDBOX + "/src/lib.rs", inc), f"include in dn-sandbox: {inc}"
        assert problems_in(LAUNCHER, good + inc + "\n"), f"include in the launcher: {inc}"
        assert problems_in(EXCEPTION + "/src/lib.rs", inc), f"include in dn-mobile: {inc}"
    # The manifest: rustix is the real crate, not renamed.
    assert not manifest_problems(SANDBOX, 'rustix = { version = "1.1", features = ["fs"] }')
    assert manifest_problems(SANDBOX, 'rustix = { package = "evil", version = "1" }'), "rustix renamed"
    assert manifest_problems(SANDBOX, 'rx = { package = "rustix", version = "1.1" }'), "another name for rustix"
    assert problems_in(SANDBOX + "/src/lib.rs", "unsafe { }"), "unsafe elsewhere in dn-sandbox"
    assert problems_in(SANDBOX + "/src/lib.rs", "#[allow(unsafe_code)]"), "allow elsewhere in dn-sandbox"
    assert problems_in(SANDBOX + "/src/linux.rs", approved), "the approved call outside the launcher"
    # dn-models: the approved Windows function and nothing else.
    win = (ROOT / WINFILE).read_text()
    assert not winfile_problems(WINFILE, win), winfile_problems(WINFILE, win)
    assert not winfile_problems(WINFILE, win.replace("    let handle", "    // a comment\n    let handle")), "a comment line is fine"
    for change in [
        ("FileIdInfo,\n", "FileIdInfo,\n            "),  # whitespace only: fine
    ]:
        assert not winfile_problems(WINFILE, win.replace(*change)), f"whitespace: {change}"
    for change in [
        ("size_of::<FILE_ID_INFO>() as u32", "64"),
        ("FileBasicInfo,", "FileNameInfo,"),
        ("(&raw mut basic).cast()", "core::ptr::null_mut()"),
        ("    if !ok {", "    unsafe { core::ptr::null_mut::<u8>().write(0) };\n    if !ok {"),
        ("#[allow(unsafe_code)]\n", "#[allow(unsafe_code)]\n#[inline]\n"),
        ("use std::os::windows::io::AsRawHandle;", "use std::os::windows::io::AsRawHandle;\nmod m {}"),
        ("GetFileInformationByHandleEx,\n};", "GetFileInformationByHandleEx, SetFileInformationByHandle,\n};"),
    ]:
        assert winfile_problems(WINFILE, win.replace(*change)), f"changed winfile accepted: {change}"
    assert problems_in(WINFILE, win + "\nfn extra() {}\n"), "an extra function"
    assert problems_in(MODELS + "/src/check.rs", "    let x = unsafe { f() };"), "unsafe elsewhere in dn-models"
    assert problems_in(MODELS + "/src/check.rs", "#[allow(unsafe_code)]"), "allow elsewhere in dn-models"
    assert problems_in(MODELS + "/src/lib.rs", '#[path = "winfile2.rs"] mod w;'), "#[path] in dn-models"
    assert problems_in(MODELS + "/src/lib.rs", 'include!("x.rs");'), "include! in dn-models"
    assert not problems_in(MODELS + "/src/catalog.rs", 'serde_json::from_str(include_str!("../catalog.json"))'), "include_str! data"
    for attr in ['#[cfg_attr(all(), path = "x.txt")] mod m;', '#[cfg_attr(windows, path="w.txt")]', '#![path = "x"]']:
        assert problems_in(MODELS + "/src/lib.rs", attr), f"module path: {attr}"
        assert problems_in(SANDBOX + "/src/lib.rs", attr), f"module path in dn-sandbox: {attr}"
        assert problems_in(EXCEPTION + "/src/lib.rs", attr), f"module path in dn-mobile: {attr}"
    for m in ['windows-sys = { path = "../evil", version = "0.61" }', 'windows-sys = { git = "https://x", version = "0.61" }',
              "[target.'cfg(windows)'.dependencies.windows-sys]", '[lib]', '[[bin]]', 'build = "build.rs"']:
        assert models_manifest_problems(MODELS, m), f"manifest: {m}"
    assert workspace_problems("[patch.crates-io]\nwindows-sys = { path = 'x' }"), "a [patch]"
    assert not workspace_problems("[workspace]\nmembers = []"), "no patch"
    assert models_manifest_problems(MODELS, 'windows-sys = { package = "evil", version = "0.61" }'), "windows-sys renamed"
    assert models_manifest_problems(MODELS, 'ws = { package = "windows-sys", version = "0.61" }'), "another name"
    assert not models_manifest_problems(MODELS, 'windows-sys = { version = "0.61", features = ["Win32_Storage_FileSystem"] }')
    print("check-unsafe self-test: ok")
    sys.exit(0)

for source in sorted(ROOT.glob("crates/**/*.rs")) + sorted(ROOT.glob("apps/**/src/**/*.rs")):
    rel = source.relative_to(ROOT).as_posix()
    if "/target/" in rel or "/node_modules/" in rel:
        continue
    problems.extend(problems_in(rel, source.read_text()))

if problems:
    print("Unsafe-code check failed:")
    for p in problems:
        print("  " + p)
    sys.exit(1)
print(f"unsafe-code check: ok ({len(manifests)} crates)")
