//! How the app starts the document reader (#1190): the `almend-docs` helper next to the app's
//! executable, one process per document. On macOS it runs under a deny-by-default sandbox
//! profile that lets it read only itself, with no network and nothing written. The reader's
//! limits (time, memory) are the client's.

/// The client for the reader that comes with the app.
pub fn client() -> dn_docs::Client {
    let client = dn_docs::Client::new(path());
    #[cfg(target_os = "macos")]
    let client = client.launched_with(Box::new(|helper| {
        use std::process::Command;
        // The real path: the profile matches the file the kernel opens.
        let real = helper
            .canonicalize()
            .unwrap_or_else(|_| helper.to_path_buf());
        let profile = dn_sandbox::macos_profile(std::slice::from_ref(&real), &[], &[], None);
        let mut cmd = Command::new(dn_sandbox::SANDBOX_EXEC);
        cmd.arg("-p").arg(profile).arg(&real);
        cmd
    }));
    client
}

#[cfg(not(test))]
fn path() -> Option<std::path::PathBuf> {
    dn_docs::helper_path()
}

/// In tests the program is a test binary somewhere under `target/`, and the helper (built by
/// `cargo test --workspace`, which builds every package's binaries) sits in a folder above it.
#[cfg(test)]
fn path() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .map(|dir| {
            dir.join(if cfg!(windows) {
                "almend-docs.exe"
            } else {
                "almend-docs"
            })
        })
        .find(|p| p.is_file())
}
