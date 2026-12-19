//! `almend-docs`: reads one document for the app (#1190). The file's bytes arrive on stdin
//! (a request header, then the bytes) and one reply goes to stdout; see `dn_docs::helper`.
//!
//! It opens no files and has no network code. On macOS the app starts it under a
//! deny-by-default sandbox profile; on Linux it caps its own address space first. It ends
//! after the one answer. Nothing it reads is written anywhere, not even to stderr.

use std::io::{BufReader, BufWriter};
use std::process::ExitCode;

/// What the helper's address space may grow to on Linux: the app's resident limit, plus room
/// for the program, its stack and the allocator's reservations. Allocation past it fails and
/// the helper ends, which the app reports as a file that holds too much.
#[cfg(target_os = "linux")]
const ADDRESS_SPACE: u64 = 1024 * 1024 * 1024 + 768 * 1024 * 1024;

fn main() -> ExitCode {
    #[cfg(target_os = "linux")]
    {
        use rustix::process::{Resource, Rlimit, setrlimit};
        let cap = Some(ADDRESS_SPACE);
        if let Err(e) = setrlimit(
            Resource::As,
            Rlimit {
                current: cap,
                maximum: cap,
            },
        ) {
            eprintln!("almend-docs: couldn't limit its memory ({e})");
            return ExitCode::from(2);
        }
    }
    let mut input = BufReader::new(std::io::stdin().lock());
    let mut output = BufWriter::new(std::io::stdout().lock());
    match dn_docs::helper::serve(&mut input, &mut output) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::from(1),
    }
}
