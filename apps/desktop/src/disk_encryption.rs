//! Whether the disk Almend's data folder is on is encrypted (ADR-0038, option A), shown in
//! Settings › About. It only reads: it asks the system, never changes anything, and never
//! blocks anything. It says "encrypted" or "not encrypted" only when the system said so, and
//! "can't tell" otherwise, with the reason.
//!
//! - macOS: the volume the data folder is on (`df`), then `diskutil info -plist <volume>`
//!   (FileVault on or off for that volume, which may not be the startup disk). `fdesetup status` is read only to see
//!   that encryption or decryption is still running, which is "can't tell" and not "encrypted".
//!   Neither needs administrator rights.
//! - Linux: the device behind the data folder (`findmnt`), and whether `lsblk` finds a
//!   `crypt` layer (LUKS or plain dm-crypt) under it. No such layer is **not** "not encrypted":
//!   an encrypted home folder (ecryptfs, fscrypt) or a self-encrypting drive can't be seen.
//! - Windows: BitLocker's state can't be read without administrator rights, so it says so.
//!
//! Programs are started by absolute path with a short time limit, so a hung or replaced
//! program on `PATH` can't stall or steer the check.

use std::path::Path;

use serde::Serialize;

use crate::error::{IpcError, IpcResult};

/// How long one program may take.
#[cfg(any(target_os = "macos", target_os = "linux"))]
const PROGRAM_TIME: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// macOS FileVault.
    FileVault,
    /// Linux LUKS or plain dm-crypt.
    DmCrypt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// Windows: BitLocker can't be read without administrator rights.
    WindowsNeedsAdmin,
    /// Linux: no dm-crypt layer under the data folder; other kinds of encryption can't be seen.
    NoLuksFound,
    /// The system's program was missing, timed out or said something unexpected.
    NoAnswer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DiskEncryption {
    Encrypted { method: Method },
    NotEncrypted { method: Method },
    Unknown { why: Why },
}

/// Reads the answer for the disk that holds `dir`. Blocking: it starts programs.
pub fn check(dir: &Path) -> DiskEncryption {
    #[cfg(target_os = "macos")]
    {
        mac(dir)
    }
    #[cfg(target_os = "linux")]
    {
        linux(dir)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = dir;
        DiskEncryption::Unknown {
            why: Why::WindowsNeedsAdmin,
        }
    }
}

#[cfg(target_os = "macos")]
fn mac(dir: &Path) -> DiskEncryption {
    let no_answer = DiskEncryption::Unknown { why: Why::NoAnswer };
    let Some(path) = dir.to_str() else {
        return no_answer;
    };
    // The startup disk's progress: while FileVault is turning on or off, "On" doesn't yet
    // mean the data is encrypted. (It says nothing of another volume, which is answered
    // as "can't tell" too: the safe side.)
    if run(&["/usr/bin/fdesetup"], &["status"]).is_some_and(|out| filevault_is_changing(&out)) {
        return no_answer;
    }
    // `diskutil` takes a volume or a mount point, not any folder: the folder's volume first.
    run(&["/bin/df"], &["-P", path])
        .and_then(|out| parse_df_device(&out))
        .and_then(|device| {
            run(
                &["/usr/sbin/diskutil"],
                &["info", "-plist", device.as_str()],
            )
        })
        .and_then(|out| parse_diskutil_filevault(&out))
        .map_or(no_answer, |on| {
            if on {
                DiskEncryption::Encrypted {
                    method: Method::FileVault,
                }
            } else {
                DiskEncryption::NotEncrypted {
                    method: Method::FileVault,
                }
            }
        })
}

/// The device `df -P <folder>` names on its second line: a `/dev/...` node. A network share or
/// anything else has no volume `diskutil` can answer for.
#[cfg(any(target_os = "macos", test))]
fn parse_df_device(out: &str) -> Option<String> {
    let device = out.lines().nth(1)?.split_whitespace().next()?;
    device.starts_with("/dev/").then(|| device.to_string())
}

/// `fdesetup status` says "Encryption in progress", "Decryption in progress" or "Deferred
/// enablement" on a line of its own while FileVault is changing.
#[cfg(any(target_os = "macos", test))]
fn filevault_is_changing(out: &str) -> bool {
    out.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.contains("in progress") || l.contains("deferred")
    })
}

/// The `FileVault` key of `diskutil info -plist`: true or false for the volume asked about,
/// `None` when it isn't there (a volume that can't be FileVault-encrypted, or another answer).
#[cfg(any(target_os = "macos", test))]
fn parse_diskutil_filevault(out: &str) -> Option<bool> {
    let rest = out.split("<key>FileVault</key>").nth(1)?;
    let value = rest.trim_start();
    if value.starts_with("<true/>") {
        Some(true)
    } else if value.starts_with("<false/>") {
        Some(false)
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn linux(dir: &Path) -> DiskEncryption {
    let Some(dir) = dir.to_str() else {
        return DiskEncryption::Unknown { why: Why::NoAnswer };
    };
    let Some(mount) = run(
        &["/usr/bin/findmnt", "/bin/findmnt"],
        &["-n", "-o", "SOURCE", "--target", dir],
    ) else {
        return DiskEncryption::Unknown { why: Why::NoAnswer };
    };
    let Some(device) = parse_findmnt_source(&mount) else {
        return DiskEncryption::Unknown { why: Why::NoAnswer };
    };
    let Some(chain) = run(
        &["/usr/bin/lsblk", "/bin/lsblk"],
        &["-s", "-n", "-o", "TYPE", device.as_str()],
    ) else {
        return DiskEncryption::Unknown { why: Why::NoAnswer };
    };
    parse_lsblk_types(&chain)
}

/// The block device a mount's source names: a `/dev/...` path, without the `[/subvolume]`
/// suffix `findmnt` adds for Btrfs. Anything else (a network share, an overlay, tmpfs) is not
/// a device lsblk can look under.
#[cfg(any(target_os = "linux", test))]
fn parse_findmnt_source(out: &str) -> Option<String> {
    let line = out.lines().next()?.trim();
    let device = line.split('[').next()?.trim();
    (device.starts_with("/dev/") && !device.contains(char::is_whitespace))
        .then(|| device.to_owned())
}

/// `lsblk -s -n -o TYPE` lists the device and everything under it, one type per line
/// (`lvm`, `crypt`, `part`, `disk`). A `crypt` line means dm-crypt (LUKS) is in the stack.
#[cfg(any(target_os = "linux", test))]
fn parse_lsblk_types(out: &str) -> DiskEncryption {
    if out.lines().any(|l| l.trim() == "crypt") {
        DiskEncryption::Encrypted {
            method: Method::DmCrypt,
        }
    } else if out.lines().any(|l| !l.trim().is_empty()) {
        DiskEncryption::Unknown {
            why: Why::NoLuksFound,
        }
    } else {
        DiskEncryption::Unknown { why: Why::NoAnswer }
    }
}

/// Runs the first of `programs` that exists, with `args`, and returns what it printed on
/// success. `None` when none exists, it fails, it can't be read or it takes longer than
/// `limit` (it is then killed).
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run(programs: &[&str], args: &[&str]) -> Option<String> {
    run_for(programs, args, PROGRAM_TIME)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_for(programs: &[&str], args: &[&str], limit: std::time::Duration) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let program = programs.iter().find(|p| Path::new(p).is_file())?;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let mut out = String::new();
    // The answers are a few lines: they fit the pipe, so reading after the exit can't stall.
    child
        .stdout
        .take()?
        .take(64 * 1024)
        .read_to_string(&mut out)
        .ok()?;
    Some(out)
}

/// Settings › General › Stored on this computer: how the disk is protected.
#[tauri::command]
pub async fn disk_encryption() -> IpcResult<DiskEncryption> {
    let Some(dir) = crate::data_dir() else {
        return Ok(DiskEncryption::Unknown { why: Why::NoAnswer });
    };
    tauri::async_runtime::spawn_blocking(move || check(&dir))
        .await
        .map_err(|e| {
            tracing::warn!("disk encryption check failed: {e}");
            IpcError::new("internal", "Something went wrong. Try again.")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filevault_is_read_from_the_volume_asked_about() {
        let plist = |v: &str| {
            format!(
                "<dict>\n\t<key>Encryption</key>\n\t<true/>\n\t<key>FileVault</key>\n\t{v}\n\t<key>Locked</key>\n\t<false/>\n</dict>"
            )
        };
        assert_eq!(parse_diskutil_filevault(&plist("<true/>")), Some(true));
        assert_eq!(parse_diskutil_filevault(&plist("<false/>")), Some(false));
        // No key (a volume that can't be FileVault-encrypted), or something else: no answer.
        for out in [
            "",
            "<dict><key>Encryption</key><true/></dict>",
            "<key>FileVault</key><string>Yes</string>",
            "Error: could not find disk",
        ] {
            assert_eq!(parse_diskutil_filevault(out), None, "{out:?}");
        }
    }

    #[test]
    fn df_names_the_volume_or_nothing() {
        let df = "Filesystem 512-blocks Used Available Capacity iused ifree %iused Mounted on\n/dev/disk3s5 7805330720 7160793928 601817536 93% 10634007 3009087680 0% /System/Volumes/Data\n";
        assert_eq!(parse_df_device(df).as_deref(), Some("/dev/disk3s5"));
        for out in [
            "",
            "Filesystem\n",
            "Filesystem x\n//server/share 1 1 1 1% /Volumes/share\n",
            "Filesystem x\nmap auto_home 0 0 0 100% /System/Volumes/Data/home\n",
        ] {
            assert_eq!(parse_df_device(out), None, "{out:?}");
        }
    }

    #[test]
    fn filevault_still_turning_on_or_off_is_not_an_answer() {
        for out in [
            "FileVault is On.\nEncryption in progress: Percent completed = 12\n",
            "FileVault is Off.\nDecryption in progress: Percent completed = 40\n",
            "FileVault is Off.\nDeferred enablement appears to be active for user 'bob'.\n",
        ] {
            assert!(filevault_is_changing(out), "{out:?}");
        }
        for out in ["FileVault is On.\n", "FileVault is Off.\n", ""] {
            assert!(!filevault_is_changing(out), "{out:?}");
        }
    }

    #[test]
    fn findmnt_gives_a_device_or_nothing() {
        let device = |s: &str| parse_findmnt_source(s);
        assert_eq!(
            device("/dev/nvme0n1p2\n").as_deref(),
            Some("/dev/nvme0n1p2")
        );
        assert_eq!(
            device("/dev/mapper/luks-1234\n").as_deref(),
            Some("/dev/mapper/luks-1234")
        );
        // Btrfs adds the subvolume.
        assert_eq!(
            device("/dev/mapper/cryptroot[/@home]\n").as_deref(),
            Some("/dev/mapper/cryptroot")
        );
        for other in ["", "tmpfs\n", "overlay\n", "server:/export\n", "/dev/a b\n"] {
            assert_eq!(device(other), None, "{other:?}");
        }
    }

    #[test]
    fn a_crypt_layer_is_encryption_and_none_is_not_a_no() {
        assert_eq!(
            parse_lsblk_types("crypt\npart\ndisk\n"),
            DiskEncryption::Encrypted {
                method: Method::DmCrypt
            }
        );
        assert_eq!(
            parse_lsblk_types("lvm\ncrypt\npart\ndisk\n"),
            DiskEncryption::Encrypted {
                method: Method::DmCrypt
            }
        );
        // No dm-crypt: an encrypted home folder or a self-encrypting drive wouldn't show.
        assert_eq!(
            parse_lsblk_types("part\ndisk\n"),
            DiskEncryption::Unknown {
                why: Why::NoLuksFound
            }
        );
        assert_eq!(
            parse_lsblk_types(""),
            DiskEncryption::Unknown { why: Why::NoAnswer }
        );
    }

    #[test]
    fn the_wire_form_is_tagged_and_snake_case() {
        let json = |d: DiskEncryption| serde_json::to_string(&d).unwrap();
        assert_eq!(
            json(DiskEncryption::Encrypted {
                method: Method::DmCrypt
            }),
            r#"{"state":"encrypted","method":"dm_crypt"}"#
        );
        assert_eq!(
            json(DiskEncryption::NotEncrypted {
                method: Method::FileVault
            }),
            r#"{"state":"not_encrypted","method":"file_vault"}"#
        );
        assert_eq!(
            json(DiskEncryption::Unknown {
                why: Why::WindowsNeedsAdmin
            }),
            r#"{"state":"unknown","why":"windows_needs_admin"}"#
        );
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn a_program_that_hangs_is_killed_and_one_that_fails_or_is_missing_says_nothing() {
        use std::time::{Duration, Instant};
        let sleep = ["/bin/sleep", "/usr/bin/sleep"];
        let t = Instant::now();
        assert_eq!(run_for(&sleep, &["30"], Duration::from_millis(150)), None);
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "it was not waited for"
        );
        assert_eq!(run(&["/definitely/not/here"], &[]), None);
        assert_eq!(run(&["/usr/bin/false", "/bin/false"], &[]), None);
        assert_eq!(
            run(&["/bin/echo", "/usr/bin/echo"], &["hello"]).as_deref(),
            Some("hello\n")
        );
    }
}
