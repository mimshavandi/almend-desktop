//! The built helper with a stand-in model: it starts (under the app's sandbox profile on
//! macOS), answers through the framing, and says why the model can't load. Cargo builds
//! the helper for this test, so it always runs.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const HELPER: &str = env!("CARGO_BIN_EXE_almend-whisper");

/// The same command the app builds (apps/desktop/src/voice.rs `Voice::command`).
fn command(helper: &Path, model: &Path, vad: &Path) -> Command {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let real = |p: &Path| p.canonicalize().unwrap();
        let (h, m, v) = (real(helper), real(model), real(vad));
        let profile =
            dn_sandbox::macos_profile(std::slice::from_ref(&h), &[m.clone(), v.clone()], &[], None);
        let mut c = Command::new(dn_sandbox::SANDBOX_EXEC);
        c.arg("-p")
            .arg(profile)
            .arg(&h)
            .arg("--model")
            .arg(&m)
            .arg("--vad")
            .arg(&v);
        c
    };
    #[cfg(not(target_os = "macos"))]
    let mut cmd = {
        let mut c = Command::new(helper);
        c.arg("--model").arg(model).arg("--vad").arg(vad);
        c
    };
    cmd.env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd
}

/// Starts the helper once and returns its reply and how it ended.
fn run_once(
    model: &Path,
    vad: &Path,
) -> (
    Result<dn_whisper::Reply, dn_whisper::FrameError>,
    std::io::Result<std::process::ExitStatus>,
) {
    let mut child = command(Path::new(HELPER), model, vad).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    dn_whisper::write_request(&mut stdin, None, &[0.0; 160]).unwrap();
    let reply = dn_whisper::read_reply(&mut stdout);
    drop(stdin);
    let status = child.wait();
    (reply, status)
}

fn bad_model_dir(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("almend-whisper-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (model, vad) = (dir.join("model.bin"), dir.join("vad.bin"));
    std::fs::write(&model, b"not a model").unwrap();
    std::fs::write(&vad, b"not a model").unwrap();
    (dir, model, vad)
}

fn expect_model_error(
    reply: Result<dn_whisper::Reply, dn_whisper::FrameError>,
    status: &std::io::Result<std::process::ExitStatus>,
) -> Result<(), String> {
    match reply {
        Ok(dn_whisper::Reply::Error { message }) if message.contains("couldn't be loaded") => {
            Ok(())
        }
        other => Err(format!(
            "expected the model error, got {other:?} (helper exit: {status:?})"
        )),
    }
}

#[test]
fn the_helper_runs_and_reports_a_bad_model() {
    let (dir, model, vad) = bad_model_dir("test");
    let (reply, status) = run_once(&model, &vad);
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = expect_model_error(reply, &status) {
        panic!("{e}");
    }
}

/// The helper answers on every start, not just most (#900).
#[test]
fn the_helper_answers_on_every_start() {
    let (dir, model, vad) = bad_model_dir("repeat");
    let failures: Vec<String> = (0..40)
        .filter_map(|i| {
            let (reply, status) = run_once(&model, &vad);
            expect_model_error(reply, &status)
                .err()
                .map(|e| format!("start {i}: {e}"))
        })
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        failures.is_empty(),
        "{} of 40 starts failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
