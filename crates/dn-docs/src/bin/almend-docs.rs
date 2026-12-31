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
    // Whatever the parser is stuck in, this process ends: the app kills it too, but not when
    // the app itself is gone (an exit skips destructors).
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(dn_docs::MAX_SECONDS + 5));
        std::process::exit(3);
    });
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
    let Ok(out) = private_stdout() else {
        return ExitCode::from(2);
    };
    let mut output = BufWriter::new(out);
    match dn_docs::helper::serve(&mut input, &mut output) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::from(1),
    }
}

/// The reply's channel: a private copy of stdout, with fd 1 itself pointed at a file nothing
/// can be written to, so a dependency that prints can't put bytes into the reply.
#[cfg(unix)]
fn private_stdout() -> std::io::Result<Box<dyn std::io::Write>> {
    use std::os::fd::AsFd;
    let private = rustix::io::dup(std::io::stdout().as_fd())?;
    rustix::stdio::dup2_stdout(std::fs::File::open("/dev/null")?)?;
    Ok(Box::new(std::fs::File::from(private)))
}

/// On Windows, fd 1 stays as it is: the reply still follows the request's token, so nothing
/// printed before it is taken for the reply.
#[cfg(not(unix))]
fn private_stdout() -> std::io::Result<Box<dyn std::io::Write>> {
    Ok(Box::new(std::io::stdout()))
}
