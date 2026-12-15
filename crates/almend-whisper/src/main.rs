//! `almend-whisper --model <file> --vad <file>`: turns speech into text for dictation
//! (ADR-0026 §2.1). The app starts it only after hashing both files in full against the
//! catalogue's SHA-256 (again whenever a file changes), and talks to it over stdin and
//! stdout in `dn_whisper`'s frames. It has no network code and writes no
//! files; on macOS the app runs it under a deny-by-default sandbox profile. It ends when its
//! input closes, which happens when the app goes away.
//!
//! Nothing it hears is written anywhere: not to stderr, not to a file. whisper.cpp's own log
//! lines (timings, model details) go to stderr, which the app discards.

use dn_whisper::{Reply, read_request, write_reply};
use std::io::{BufReader, BufWriter};
use std::process::ExitCode;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let (Some(model), Some(vad)) = (arg(&args, "--model"), arg(&args, "--vad")) else {
        eprintln!("usage: almend-whisper --model <file> --vad <file>");
        return ExitCode::from(2);
    };
    let mut out = BufWriter::new(std::io::stdout().lock());
    let mut input = BufReader::new(std::io::stdin().lock());
    if let Some(missing) = missing_cpu_feature() {
        // Answer the first request with the reason instead of stopping on an illegal
        // instruction inside ggml.
        let _ = read_request(&mut input);
        let _ = write_reply(
            &mut out,
            &Reply::Error {
                message: format!(
                    "dictation needs a processor with {missing}, which this computer doesn't have"
                ),
            },
        );
        return ExitCode::from(1);
    }
    let mut params = WhisperContextParameters::default();
    // The GPU only where the app asked for it (it isn't under the macOS sandbox profile, which
    // has no access to the GPU's services).
    params.use_gpu(args.iter().any(|a| a == "--gpu"));
    let ctx = match WhisperContext::new_with_params(&model, params) {
        Ok(c) => c,
        Err(e) => {
            // Answer the first request with the reason, so the app can say why.
            let _ = read_request(&mut input);
            let _ = write_reply(
                &mut out,
                &Reply::Error {
                    message: format!("the speech model couldn't be loaded ({e})"),
                },
            );
            return ExitCode::from(1);
        }
    };
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().min(8) as i32)
        .unwrap_or(4);
    loop {
        let (req, mut pcm) = match read_request(&mut input) {
            Ok(Some(r)) => r,
            Ok(None) => return ExitCode::SUCCESS,
            Err(e) => {
                let _ = write_reply(
                    &mut out,
                    &Reply::Error {
                        message: e.to_string(),
                    },
                );
                return ExitCode::from(1);
            }
        };
        let reply = transcribe(&ctx, &vad, threads, req.language.as_deref(), &pcm);
        // The audio isn't kept: cleared as soon as it has been heard.
        pcm.fill(0.0);
        drop(pcm);
        if write_reply(&mut out, &reply).is_err() {
            return ExitCode::from(1);
        }
    }
}

/// ggml is built for x86-64 with AVX2, FMA and F16C (`GGML_NATIVE=OFF` in the CI and release workflows, #900). The first
/// of them this CPU lacks, if any.
fn missing_cpu_feature() -> Option<&'static str> {
    #[cfg(target_arch = "x86_64")]
    {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return Some("AVX2");
        }
        if !std::arch::is_x86_feature_detected!("fma") {
            return Some("FMA");
        }
        if !std::arch::is_x86_feature_detected!("f16c") {
            return Some("F16C");
        }
    }
    None
}

fn transcribe(
    ctx: &WhisperContext,
    vad: &str,
    threads: i32,
    language: Option<&str>,
    pcm: &[f32],
) -> Reply {
    let mut state = match ctx.create_state() {
        Ok(s) => s,
        Err(e) => {
            return Reply::Error {
                message: format!("the speech model couldn't start ({e})"),
            };
        }
    };
    let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    p.set_n_threads(threads);
    p.set_language(Some(language.unwrap_or("auto")));
    p.set_translate(false);
    p.set_print_special(false);
    p.set_print_progress(false);
    p.set_print_realtime(false);
    p.set_print_timestamps(false);
    p.set_no_context(true);
    p.set_vad_model_path(Some(vad));
    p.enable_vad(true);
    if let Err(e) = state.full(p, pcm) {
        return Reply::Error {
            message: format!("speech couldn't be turned into text ({e})"),
        };
    }
    let mut text = String::new();
    for segment in state.as_iter() {
        match segment.to_str_lossy() {
            Ok(t) => text.push_str(&t),
            Err(e) => {
                return Reply::Error {
                    message: format!("the text couldn't be read ({e})"),
                };
            }
        }
    }
    Reply::Text {
        text: text.trim().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    /// ggml is built for the fixed baseline, so the helper runs on any x86-64 machine with
    /// AVX2, not only on ones like the build machine (#900). Only a build with
    /// `GGML_NATIVE=OFF` is checked; CI must make one.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn ggml_uses_no_cpu_extras_beyond_the_baseline() {
        // Read when this crate compiles, which is when whisper-rs-sys builds ggml. No build
        // script: one here clashes with Tauri's sidecar copy under Cargo's build-dir layout.
        if option_env!("GGML_NATIVE") != Some("OFF") {
            assert!(
                std::env::var_os("CI").is_none(),
                "CI must build with GGML_NATIVE=OFF (#900)"
            );
            eprintln!("skipped: built without GGML_NATIVE=OFF, so ggml uses this machine's CPU");
            return;
        }
        let info = whisper_rs::print_system_info();
        for extra in ["AVX512", "AVX_VNNI", "AMX_INT8"] {
            assert!(
                !info.contains(&format!("{extra} = 1")),
                "built with {extra}: {info}"
            );
        }
    }
}
