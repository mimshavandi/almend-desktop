//! Reads one block per line (JSON strings or raw JSON text) from stdin; prints `ok` or the
//! first problem per line. Used by `evals/inline-blocks/run.py` so Rust is the one judge.
use std::io::BufRead;

fn main() {
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("stdin");
        // Each line is a JSON string holding the model's text.
        let raw: String = serde_json::from_str(&line).unwrap_or(line);
        match dn_blocks::check(&raw) {
            Ok(b) => println!("ok\t{}", b.component["component"].as_str().unwrap_or("?")),
            Err(p) => println!("bad\t{}", p[0].replace('\t', " ")),
        }
    }
}
