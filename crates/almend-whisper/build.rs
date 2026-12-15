//! Records whether whisper.cpp's ggml was built with `GGML_NATIVE=OFF` (the fixed CPU
//! baseline, #900), so the baseline test knows what to expect.

fn main() {
    println!("cargo:rerun-if-env-changed=GGML_NATIVE");
    let native = std::env::var("GGML_NATIVE").unwrap_or_default();
    println!("cargo:rustc-env=ALMEND_GGML_NATIVE={native}");
}
