//! The sandbox for local tool servers (ADR-0021 Amendment A, #515): finds the launcher that
//! ships with the app and checks this computer can sandbox.
//!
//! The launcher (`dn-sandbox-launch`) sits next to the app's own executable (macOS
//! `Contents/MacOS`, `/usr/bin` for the .deb and .rpm, `usr/bin` in the AppImage). A
//! development build finds the one `cargo build -p dn-sandbox` puts in the same `target`
//! folder.
//!
//! There is no unsandboxed fallback. Where the sandbox can't be set up, [`Setup::problem`]
//! says why in words for the person, and a sandboxed server's row shows it. A server the
//! person chose to run without the sandbox doesn't need it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The launcher's file name on this OS.
pub const LAUNCHER: &str = if cfg!(windows) {
    "dn-sandbox-launch.exe"
} else {
    "dn-sandbox-launch"
};

/// Where each sandboxed server keeps its own folder (`<data folder>/mcp/<id>/`).
pub const STATE_DIR: &str = "mcp";

/// The sandbox on this computer, or why there isn't one.
pub struct Setup {
    /// Set when the sandbox can be used.
    pub sandbox: Option<Arc<dn_sandbox::Sandbox>>,
    /// Why not, in words for the person. Always set when `sandbox` is `None`.
    pub problem: Option<String>,
    /// The folder the servers' own folders live under.
    pub state_root: Option<PathBuf>,
}

impl Setup {
    fn unavailable(problem: impl Into<String>) -> Self {
        Self {
            sandbox: None,
            problem: Some(problem.into()),
            state_root: None,
        }
    }
}

impl std::fmt::Debug for Setup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Setup")
            .field("available", &self.sandbox.is_some())
            .field("problem", &self.problem)
            .finish()
    }
}

/// The launcher next to this program's executable.
pub fn launcher_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(LAUNCHER)))
}

/// Checks the sandbox with the launcher at `launcher`, keeping its files under `data_dir`.
pub fn open(launcher: Option<&Path>, data_dir: Option<&Path>) -> Setup {
    if cfg!(windows) {
        return Setup::unavailable("The sandbox isn't available on Windows yet.");
    }
    let Some(data_dir) = data_dir else {
        return Setup::unavailable("There is no data folder to keep the sandbox's files in.");
    };
    let Some(launcher) = launcher.filter(|l| l.is_file()) else {
        return Setup::unavailable(
            "The sandbox helper (dn-sandbox-launch) isn't installed with this copy of Almend.",
        );
    };
    match dn_sandbox::Sandbox::new(launcher.to_path_buf(), data_dir) {
        Ok(sb) => Setup {
            sandbox: Some(Arc::new(sb)),
            problem: None,
            state_root: Some(data_dir.join(STATE_DIR)),
        },
        Err(e) => Setup::unavailable(reason(&e)),
    }
}

/// Places inside the home folder that hold credentials, keys, cookies or history, as paths
/// below home and what is in them. A sandboxed server is never given one to read, as a read
/// folder, as its program's folder or as another program (equal to or under an entry is
/// refused with the reason). A folder that holds one is allowed, and the start prompt says it
/// does. This is a safety net for a mistaken choice, not a guarantee: it is a fixed list, and
/// a secret kept anywhere else isn't covered (docs/user/tools-and-approvals.md).
pub const SENSITIVE: &[(&str, &str)] = &[
    (".ssh", "your SSH keys"),
    (".gnupg", "your GPG keys"),
    (".aws", "your AWS credentials"),
    (".azure", "your Azure credentials"),
    (".config/gcloud", "your Google Cloud credentials"),
    (".kube", "your Kubernetes credentials"),
    (".docker", "your Docker credentials"),
    (".netrc", "saved logins (netrc)"),
    (".git-credentials", "saved Git passwords"),
    (".npmrc", "npm access tokens"),
    (".pypirc", "PyPI access tokens"),
    (".cargo/credentials", "your crates.io token"),
    (".cargo/credentials.toml", "your crates.io token"),
    (".password-store", "your password store"),
    ("Library/Keychains", "your keychains"),
    ("Library/Cookies", "browser cookies"),
    (".mozilla", "your Firefox profile"),
    (
        "Library/Application Support/Firefox",
        "your Firefox profile",
    ),
    (
        "Library/Application Support/Google/Chrome",
        "your Chrome profile",
    ),
    (
        "Library/Application Support/Chromium",
        "your Chromium profile",
    ),
    (
        "Library/Application Support/Microsoft Edge",
        "your Edge profile",
    ),
    (
        "Library/Application Support/BraveSoftware",
        "your Brave profile",
    ),
    ("Library/Safari", "your Safari data"),
    (".config/google-chrome", "your Chrome profile"),
    (".config/chromium", "your Chromium profile"),
    (".config/microsoft-edge", "your Edge profile"),
    (".config/BraveSoftware", "your Brave profile"),
    ("Library/Application Support/Arc", "your Arc profile"),
    (
        "Library/Application Support/Vivaldi",
        "your Vivaldi profile",
    ),
    ("snap/firefox/common/.mozilla", "your Firefox profile"),
    ("snap/chromium/common/chromium", "your Chromium profile"),
    (".var/app/org.mozilla.firefox", "your Firefox profile"),
    (".var/app/com.google.Chrome", "your Chrome profile"),
    (".var/app/org.chromium.Chromium", "your Chromium profile"),
    (".var/app/com.microsoft.Edge", "your Edge profile"),
    (".var/app/com.brave.Browser", "your Brave profile"),
    (".local/share/keyrings", "your keyrings"),
    (".zsh_sessions", "your shell history"),
    (".bash_history", "your shell history"),
    (".zsh_history", "your shell history"),
    (".zhistory", "your shell history"),
    (".sh_history", "your shell history"),
    (".history", "your shell history"),
    (".local/share/fish/fish_history", "your shell history"),
];

/// Folders a sandboxed server may never be given to read: the root, the person's home folder,
/// and the app's own data folder (or anything above or inside it: it holds the database).
#[derive(Clone, Debug, Default)]
pub struct Limits {
    home: Option<PathBuf>,
    data_dir: Option<PathBuf>,
}

/// A path as it is compared: without the `\\?\` prefix `canonicalize` adds on Windows, and
/// lower-cased there (its file systems ignore case). Elsewhere it is the path itself.
fn key(p: &Path) -> PathBuf {
    if !cfg!(windows) {
        return p.to_path_buf();
    }
    let t = p.to_string_lossy();
    let t = t
        .strip_prefix(r"\\?\UNC\")
        .map(|r| format!(r"\\{r}"))
        .unwrap_or_else(|| t.strip_prefix(r"\\?\").unwrap_or(&t).to_owned());
    PathBuf::from(t.to_lowercase())
}

/// Whether `p` is `base` or inside it.
fn under(p: &Path, base: &Path) -> bool {
    key(p).starts_with(key(base))
}

fn same(a: &Path, b: &Path) -> bool {
    key(a) == key(b)
}

/// An absolute path without `..`, resolved when it exists (symlinks, `/var` vs `/private/var`).
/// One that doesn't exist yet is kept as written: a folder may be missing for now.
fn normal(raw: &str) -> Result<PathBuf, String> {
    let path = Path::new(raw.trim());
    if !path.is_absolute() {
        return Err(format!("{raw} isn't a full path, like /Users/you/notes."));
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(format!("{raw} can't contain \"..\"."));
    }
    Ok(path.canonicalize().unwrap_or_else(|_| path.to_path_buf()))
}

/// The program's folder as the sandbox will grant it, without the limits (the prompt shows it).
pub fn program_folder(command: &str, cwd: Option<&Path>) -> Result<PathBuf, String> {
    let raw = match cwd {
        Some(c) => c.to_path_buf(),
        None => Path::new(command.trim())
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| "The command must be a full path.".to_owned())?,
    };
    normal(&raw.to_string_lossy())
}

impl Limits {
    pub fn new(data_dir: Option<&Path>) -> Self {
        let resolve = |p: PathBuf| p.canonicalize().unwrap_or(p);
        Self {
            home: std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(PathBuf::from)
                .map(resolve),
            data_dir: data_dir.map(|d| resolve(d.to_path_buf())),
        }
    }

    #[cfg(test)]
    pub fn with(home: &str, data_dir: &str) -> Self {
        Self {
            home: Some(home.into()),
            data_dir: Some(data_dir.into()),
        }
    }

    fn refuse(&self, p: &Path, what: &str) -> Result<(), String> {
        if p.parent().is_none() {
            return Err(format!("{what} can't be the whole disk ({}).", p.display()));
        }
        // Home itself and anything above it (`/home`, `/Users`) would expose the whole home.
        // With no home folder known there is nothing to check against, so nothing starts.
        let Some(home) = &self.home else {
            return Err(format!(
                "{what} can't be checked: your home folder isn't known on this computer."
            ));
        };
        if under(home, p) {
            return Err(format!(
                "{what} can't be your home folder or a folder holding it ({}). Choose a folder inside it.",
                p.display()
            ));
        }
        if let Some(d) = &self.data_dir
            && (under(p, d) || under(d, p))
        {
            return Err(format!(
                "{what} ({}) is, or holds, Almend's own data folder.",
                p.display()
            ));
        }
        for (rel, what_is) in SENSITIVE {
            let entry = home.join(rel);
            let real = entry.canonicalize().unwrap_or_else(|_| entry.clone());
            if under(p, &entry) || under(p, &real) {
                return Err(format!(
                    "{what} ({}) is, or is inside, a place that holds {what_is} ({}).",
                    p.display(),
                    entry.display()
                ));
            }
        }
        Ok(())
    }

    /// What a folder holds from the list: the things it is above (it isn't refused, but the
    /// start prompt says so).
    pub fn sensitive_inside(&self, p: &Path) -> Vec<String> {
        let Some(home) = &self.home else {
            return vec![];
        };
        SENSITIVE
            .iter()
            .filter(|(rel, _)| {
                let entry = home.join(rel);
                let real = entry.canonicalize().unwrap_or_else(|_| entry.clone());
                (under(&entry, p) && !same(&entry, p)) || (under(&real, p) && !same(&real, p))
            })
            .map(|(rel, what_is)| format!("{what_is} (~/{rel})"))
            .collect()
    }

    /// A folder a server may read, as a full path.
    pub fn read_folder(&self, raw: &str) -> Result<PathBuf, String> {
        let p = normal(raw)?;
        self.refuse(&p, &format!("A folder it may read ({raw})"))?;
        Ok(p)
    }

    /// The folder the sandbox makes readable for the program itself: its working folder, else
    /// the one the command is in. The prompt names it and the approval covers it.
    pub fn package_dir(&self, command: &str, cwd: Option<&Path>) -> Result<PathBuf, String> {
        let p = program_folder(command, cwd)?;
        self.refuse(&p, "The program's folder")?;
        Ok(p)
    }

    /// Another program a server may start: a full path to a regular file that can run, outside
    /// the app's data folder. The sandbox grants read and run rights to the file itself, so a
    /// folder, or a file that isn't a program (a key, the database), would open it to reading.
    pub fn program(&self, raw: &str) -> Result<PathBuf, String> {
        let p = normal(raw)?;
        let meta = std::fs::metadata(&p)
            .map_err(|_| format!("{raw} isn't a program on this computer."))?;
        if !meta.is_file() {
            return Err(format!(
                "{raw} isn't a program: it is a folder or not a regular file."
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                return Err(format!("{raw} isn't a program: it can't be run."));
            }
        }
        if let Some(d) = &self.data_dir
            && under(&p, d)
        {
            return Err(format!("{raw} is inside Almend's own data folder."));
        }
        if let Some(home) = &self.home {
            for (rel, what_is) in SENSITIVE {
                let entry = home.join(rel);
                let real = entry.canonicalize().unwrap_or_else(|_| entry.clone());
                if under(&p, &entry) || under(&p, &real) {
                    return Err(format!(
                        "{raw} is inside a place that holds {what_is} (~/{rel})."
                    ));
                }
            }
        }
        Ok(p)
    }

    /// Checks a sandboxed server's settings and returns them with every folder resolved.
    pub fn check(
        &self,
        command: &str,
        cwd: Option<&Path>,
        s: &dn_tools::SandboxSettings,
    ) -> Result<dn_tools::SandboxSettings, String> {
        self.package_dir(command, cwd)?;
        let mut out = s.clone();
        out.read = s
            .read
            .iter()
            .map(|r| self.read_folder(&r.to_string_lossy()))
            .collect::<Result<_, _>>()?;
        out.executables = s
            .executables
            .iter()
            .map(|e| self.program(&e.to_string_lossy()))
            .collect::<Result<_, _>>()?;
        Ok(out)
    }
}

/// What to tell the person when the sandbox can't be set up. `Unavailable` carries wording
/// for the person already (the kernel is too old, this macOS has no `sandbox-exec`...).
fn reason(e: &dn_sandbox::Error) -> String {
    let text = e.to_string();
    let text = text.trim().trim_end_matches('.');
    if text.is_empty() {
        "The sandbox couldn't be set up on this computer.".to_owned()
    } else {
        format!("The sandbox isn't available: {text}.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_launcher_says_so() {
        let dir = std::env::temp_dir();
        let s = open(Some(&dir.join("no-such-launcher")), Some(&dir));
        assert!(s.sandbox.is_none());
        if !cfg!(windows) {
            assert!(
                s.problem
                    .as_deref()
                    .is_some_and(|p| p.contains("dn-sandbox-launch")),
                "{s:?}"
            );
        }
    }

    #[test]
    fn no_launcher_path_and_no_data_folder_are_each_a_clear_problem() {
        let dir = std::env::temp_dir();
        assert!(open(None, Some(&dir)).problem.is_some());
        assert!(open(Some(&dir), None).problem.is_some());
    }

    #[test]
    fn the_reason_is_a_sentence_for_the_person() {
        let e = dn_sandbox::Error::Unavailable("this macOS has no sandbox-exec.".into());
        assert_eq!(
            reason(&e),
            "The sandbox isn't available: this macOS has no sandbox-exec."
        );
        let empty = dn_sandbox::Error::Unavailable(String::new());
        assert_eq!(
            reason(&empty),
            "The sandbox couldn't be set up on this computer."
        );
    }

    #[cfg(unix)]
    #[test]
    fn folders_that_expose_too_much_are_refused() {
        let l = Limits::with("/Users/me", "/Users/me/Library/App");
        for bad in [
            "/",
            "/Users/me",
            "/Users/me/Library/App",
            "/Users/me/Library/App/mcp",
            "/Users/me/Library",
            "/Users",
            ".",
            "notes",
            "/Users/me/../you",
        ] {
            assert!(l.read_folder(bad).is_err(), "{bad}");
        }
        assert_eq!(
            l.read_folder("/Users/me/Notes").unwrap(),
            PathBuf::from("/Users/me/Notes")
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_programs_folder_is_never_home_or_the_whole_disk() {
        let l = Limits::with("/Users/me", "/Users/me/Library/App");
        // A command directly in $HOME would make all of $HOME readable.
        assert!(l.package_dir("/Users/me/notes-mcp", None).is_err());
        assert!(l.package_dir("/notes-mcp", None).is_err());
        assert!(
            l.package_dir("/Users/server", None).is_err(),
            "a folder above home"
        );
        assert!(l.package_dir("notes-mcp", None).is_err());
        assert_eq!(
            l.package_dir("/Users/me/tools/notes-mcp", None).unwrap(),
            PathBuf::from("/Users/me/tools")
        );
        // A working folder takes its place, and is checked the same way.
        assert!(
            l.package_dir("/usr/bin/x", Some(Path::new("/Users/me")))
                .is_err()
        );
        assert_eq!(
            l.package_dir("/usr/bin/x", Some(Path::new("/Users/me/work")))
                .unwrap(),
            PathBuf::from("/Users/me/work")
        );
    }

    #[test]
    fn with_no_home_folder_known_nothing_is_accepted() {
        let l = Limits {
            home: None,
            data_dir: None,
        };
        assert!(l.read_folder("/opt/notes").is_err());
        assert!(l.package_dir("/opt/notes/bin/x", None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn other_programs_must_be_runnable_files_outside_the_data_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("dn-limits-{}", std::process::id()));
        let data = dir.join("data");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let make = |p: &Path, mode: u32| {
            std::fs::write(p, b"x").unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let prog = bin.join("tool");
        make(&prog, 0o755);
        let key = bin.join("id_rsa");
        make(&key, 0o600);
        let db = data.join("app.db");
        make(&db, 0o755);
        let l = Limits {
            home: Some("/nonexistent-home".into()),
            data_dir: Some(data.canonicalize().unwrap()),
        };
        let s = |paths: &[&Path]| dn_tools::SandboxSettings {
            executables: paths.iter().map(|p| p.to_path_buf()).collect(),
            ..Default::default()
        };
        let cmd = prog.to_string_lossy().into_owned();
        let ok = l.check(&cmd, None, &s(&[&prog])).unwrap();
        assert_eq!(ok.executables, vec![prog.canonicalize().unwrap()]);
        // A folder, a file that can't run, a file in the data folder, `..` and a relative path.
        assert!(l.check(&cmd, None, &s(&[&dir])).is_err(), "folder");
        assert!(l.check(&cmd, None, &s(&[&key])).is_err(), "not runnable");
        assert!(l.check(&cmd, None, &s(&[&db])).is_err(), "data folder");
        assert!(
            l.check(&cmd, None, &s(&[&bin.join("../bin/tool")]))
                .is_err(),
            ".."
        );
        assert!(
            l.check(&cmd, None, &s(&[Path::new("tool")])).is_err(),
            "relative"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn every_sensitive_place_is_refused_and_a_folder_above_it_is_named() {
        let l = Limits::with("/Users/me", "/Users/me/Library/App");
        for (rel, _) in SENSITIVE {
            let p = format!("/Users/me/{rel}");
            assert!(l.read_folder(&p).is_err(), "{p}");
            assert!(l.read_folder(&format!("{p}/inside")).is_err(), "{p}/inside");
            assert!(
                l.package_dir("/opt/x/bin/tool", Some(Path::new(&p)))
                    .is_err(),
                "program folder {p}"
            );
            let inside = l.sensitive_inside(Path::new("/Users/me"));
            assert!(
                inside.iter().any(|t| t.contains(&format!("~/{rel}"))),
                "{rel} is listed under home"
            );
        }
        // A sibling that only shares a prefix is fine, and a folder above one is allowed.
        assert!(l.read_folder("/Users/me/.ssh-notes").is_ok());
        assert!(l.read_folder("/Users/me/.config").is_ok());
        assert!(
            l.sensitive_inside(Path::new("/Users/me/.config"))
                .iter()
                .any(|t| t.contains("~/.config/gcloud"))
        );
        assert!(l.sensitive_inside(Path::new("/Users/me/notes")).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_program_inside_a_sensitive_place_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir()
            .join(format!("dn-sens-{}", std::process::id()))
            .canonicalize()
            .unwrap_or_else(|_| {
                std::env::temp_dir().join(format!("dn-sens-{}", std::process::id()))
            });
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        let f = home.join(".ssh/tool");
        std::fs::write(&f, b"x").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        let l = Limits {
            home: Some(home.canonicalize().unwrap()),
            data_dir: None,
        };
        assert!(l.program(&f.to_string_lossy()).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_behind_a_symlinked_sensitive_place_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("dn-sym-{}", std::process::id()));
        let home = base.join("home");
        let dotfiles = base.join("dotfiles-ssh");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&dotfiles).unwrap();
        std::os::unix::fs::symlink(&dotfiles, home.join(".ssh")).unwrap();
        let f = dotfiles.join("tool");
        std::fs::write(&f, b"x").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        let l = Limits {
            home: Some(home.canonicalize().unwrap()),
            data_dir: None,
        };
        // The program's real path is outside home, but it is what ~/.ssh points to.
        assert!(l.program(&f.to_string_lossy()).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The same rules with Windows paths: a drive is needed, home is `USERPROFILE`.
    #[cfg(windows)]
    #[test]
    fn windows_folders_need_a_drive_and_home_and_its_parents_are_refused() {
        let l = Limits::with(r"C:\Users\me", r"C:\Users\me\AppData\Local\App");
        for bad in [
            r"C:\",
            r"C:\Users",
            r"C:\Users\me",
            r"C:\Users\me\.ssh",
            r"C:\Users\me\AppData\Local\App\mcp",
            r"\Users\me\notes",
            "notes",
            r"C:\Users\me\..\you",
        ] {
            assert!(l.read_folder(bad).is_err(), "{bad}");
        }
        assert!(l.read_folder(r"C:\Users\me\Notes").is_ok());
        // What `canonicalize` returns (a `\\?\` prefix) and another case are the same place.
        assert!(same(
            Path::new(r"\\?\C:\Users\Me"),
            Path::new(r"c:\users\me")
        ));
        assert!(l.read_folder(r"\\?\C:\Users").is_err());
        assert!(l.read_folder(r"c:\USERS\me\.SSH").is_err());
        assert!(l.package_dir(r"C:\Users\me\tool.exe", None).is_err());
        assert!(l.package_dir(r"C:\tools\mcp\tool.exe", None).is_ok());
    }
}
