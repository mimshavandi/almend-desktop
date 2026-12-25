//! The helper process that reads documents, and the client that runs it (#1190).
//!
//! Parsing a PDF is the part of the app most exposed to hostile input: a small file can make
//! the parser use gigabytes or run for minutes, and a text scan of the file can never be sure
//! it sees what the parser sees. So the parser runs in its own process, `almend-docs`, one
//! process per file:
//!
//! - **Framing**: the app writes a JSON header frame ([`Request`]: the file's name and length)
//!   and then the file's bytes on the helper's input; the helper answers with one JSON frame
//!   ([`Reply`]) and ends. Every frame is a 4-byte little-endian length and that many bytes,
//!   with the length capped before anything is allocated, on both sides. The reply frame
//!   comes right after a random token that the request carried: the app ignores whatever the
//!   helper's output holds before it, so text a dependency prints while it reads a hostile
//!   file can never pass for the reply (on Unix the helper also points fd 1 at `/dev/null`).
//! - **Limits**: the app polls the helper and kills it at a wall-clock limit and at a
//!   resident-memory limit ([`Limits`]); on Linux the helper also caps its own address space,
//!   and on Windows it runs in a job object that the OS holds to the memory limit.
//! - **No files, no network**: the helper opens nothing (the bytes arrive on its input) and has
//!   no network code; on macOS the app starts it under a deny-by-default sandbox profile.
//!   On Linux and Windows nothing yet stops a bug in a parser from using the person's files
//!   or network from inside the helper (#1200); the limits above are all that confine it there.
//! - **No fallback**: a missing or broken helper is an error ([`DocError::NoReader`]), never
//!   a read in the app's own process.

use crate::{DocError, Extracted, MAX_FILE_BYTES, read};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::time::Instant;

// The app's side: runs the helper. Not built into the helper itself, which then links no
// random source or process code it doesn't use.
#[cfg(feature = "client")]
mod client;
#[cfg(all(test, feature = "client"))]
pub(crate) use client::plain;
#[cfg(feature = "client")]
pub use client::{Client, Limits, helper_path};

/// The helper's program name.
pub const HELPER: &str = "almend-docs";

/// The biggest request header.
const MAX_HEADER: usize = 4 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    name: String,
    len: u32,
    /// [`TOKEN_HEX`] lowercase hex digits, written just before the reply.
    token: String,
}

/// The token's length in hex digits (128 bits).
const TOKEN_HEX: usize = 32;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Reply {
    Read { text: Extracted },
    Failed { error: DocError },
}

fn write_frame(w: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    let len = u32::try_from(bytes.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame too long"))?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(bytes)
}

fn read_frame(r: &mut impl Read, cap: usize) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > cap {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a frame of {len} bytes is over the {cap}-byte limit"),
        ));
    }
    read_exactly(r, len)
}

/// `len` bytes, allocated as they arrive: a sender that promises more than it sends costs
/// what it sent, not what it promised.
fn read_exactly(r: &mut impl Read, len: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    r.take(len as u64).read_to_end(&mut out)?;
    if out.len() == len {
        Ok(out)
    } else {
        Err(io::ErrorKind::UnexpectedEof.into())
    }
}

/// What the helper does: reads one request from `input`, reads the document, writes one reply
/// to `output`. A panic in the reading is a damaged file, not a crash.
pub fn serve(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    let header = read_frame(input, MAX_HEADER)?;
    let request: Request = serde_json::from_slice(&header)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if request.token.len() != TOKEN_HEX
        || !request
            .token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "bad token"));
    }
    let reply = if request.len as usize > MAX_FILE_BYTES {
        Reply::Failed {
            error: DocError::TooLarge,
        }
    } else {
        let bytes = read_exactly(input, request.len as usize)?;
        let name = request.name;
        // A thread with room for deep PDF structures; the app kills the process if it runs on.
        let worker = std::thread::Builder::new()
            .name("dn-docs".into())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || read(&name, &bytes, Instant::now() + crate::DEADLINE))?;
        match worker.join() {
            Ok(Ok(text)) => Reply::Read { text },
            Ok(Err(error)) => Reply::Failed { error },
            Err(_) => Reply::Failed {
                error: DocError::Unreadable("it's damaged or isn't a document".into()),
            },
        }
    };
    let json = serde_json::to_vec(&reply).map_err(io::Error::other)?;
    output.write_all(request.token.as_bytes())?;
    write_frame(output, &json)?;
    output.flush()
}
