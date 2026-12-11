//! The framing between the app and `almend-whisper`, the bundled speech-to-text helper
//! (ADR-0026 §2.1, amended: whisper.cpp and llama.cpp can't share one ggml in a single binary).
//!
//! The app starts the helper with the model and voice-detector paths and talks to it over
//! stdin and stdout. Every frame is a 4-byte little-endian length and that many bytes; every
//! length is capped before anything is allocated, on both sides.
//!
//! - A request is a JSON header frame ([`Request`]) then a frame of 16 kHz mono `f32`
//!   samples, little-endian.
//! - A reply is one JSON frame ([`Reply`]).
//!
//! End of input ends the helper: when the app goes away, its end of the pipe closes.

use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

/// The sample rate the helper expects.
pub const SAMPLE_RATE: u32 = 16_000;
/// The longest clip a request may carry: five minutes, the longest dictation setting.
pub const MAX_SECONDS: u32 = 300;
/// The most samples in a request.
pub const MAX_SAMPLES: usize = (SAMPLE_RATE * MAX_SECONDS) as usize;
/// The biggest JSON header.
pub const MAX_HEADER: usize = 4 * 1024;
/// The biggest reply.
pub const MAX_REPLY: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("the frame is {len} bytes, over the {cap}-byte limit")]
    TooLong { len: usize, cap: usize },
    #[error("the helper's frame isn't valid: {0}")]
    Invalid(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// What to transcribe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// A Whisper language code such as `en`, or `None` to detect it.
    pub language: Option<String>,
    /// How many samples follow.
    pub samples: u32,
}

/// The helper's answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    /// The text heard; empty when the voice detector found no speech.
    Text { text: String },
    /// Why it failed, for the app's own message. Never holds the audio or the text.
    Error { message: String },
}

fn write_frame(w: &mut impl Write, bytes: &[u8], cap: usize) -> Result<(), FrameError> {
    if bytes.len() > cap {
        return Err(FrameError::TooLong {
            len: bytes.len(),
            cap,
        });
    }
    let len = u32::try_from(bytes.len()).map_err(|_| FrameError::TooLong {
        len: bytes.len(),
        cap,
    })?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(bytes)?;
    Ok(())
}

/// Reads one frame of at most `cap` bytes. `Ok(None)` at a clean end of input.
fn read_frame(r: &mut impl Read, cap: usize) -> Result<Option<Vec<u8>>, FrameError> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > cap {
        return Err(FrameError::TooLong { len, cap });
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(Some(buf))
}

/// Sends a request: the header, then the samples.
pub fn write_request(
    w: &mut impl Write,
    language: Option<&str>,
    pcm: &[f32],
) -> Result<(), FrameError> {
    if pcm.len() > MAX_SAMPLES {
        return Err(FrameError::TooLong {
            len: pcm.len(),
            cap: MAX_SAMPLES,
        });
    }
    let header = Request {
        language: language.map(str::to_owned),
        samples: pcm.len() as u32,
    };
    let json = serde_json::to_vec(&header).map_err(|e| FrameError::Invalid(e.to_string()))?;
    write_frame(w, &json, MAX_HEADER)?;
    let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
    write_frame(w, &bytes, MAX_SAMPLES * 4)?;
    w.flush()?;
    Ok(())
}

/// Reads a request. `Ok(None)` when the app has closed the pipe.
pub fn read_request(r: &mut impl Read) -> Result<Option<(Request, Vec<f32>)>, FrameError> {
    let Some(header) = read_frame(r, MAX_HEADER)? else {
        return Ok(None);
    };
    let req: Request =
        serde_json::from_slice(&header).map_err(|e| FrameError::Invalid(e.to_string()))?;
    if req.samples as usize > MAX_SAMPLES {
        return Err(FrameError::TooLong {
            len: req.samples as usize,
            cap: MAX_SAMPLES,
        });
    }
    let code = |l: &str| (2..=8).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_lowercase());
    if req.language.as_deref().is_some_and(|l| !code(l)) {
        return Err(FrameError::Invalid(
            "the language isn't a language code".into(),
        ));
    }
    let bytes = read_frame(r, MAX_SAMPLES * 4)?
        .ok_or_else(|| FrameError::Invalid("the samples are missing".into()))?;
    if bytes.len() != req.samples as usize * 4 {
        return Err(FrameError::Invalid(
            "the sample count doesn't match the header".into(),
        ));
    }
    let pcm = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    Ok(Some((req, pcm)))
}

pub fn write_reply(w: &mut impl Write, reply: &Reply) -> Result<(), FrameError> {
    let json = serde_json::to_vec(reply).map_err(|e| FrameError::Invalid(e.to_string()))?;
    write_frame(w, &json, MAX_REPLY)?;
    w.flush()?;
    Ok(())
}

/// Reads the helper's reply. End of input here means the helper stopped.
pub fn read_reply(r: &mut impl Read) -> Result<Reply, FrameError> {
    let bytes = read_frame(r, MAX_REPLY)?.ok_or_else(|| {
        FrameError::Io(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the speech helper stopped",
        ))
    })?;
    serde_json::from_slice(&bytes).map_err(|e| FrameError::Invalid(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_and_a_reply_round_trip() {
        let mut buf = Vec::new();
        write_request(&mut buf, Some("de"), &[0.5, -0.25, 0.0]).unwrap();
        let (req, pcm) = read_request(&mut buf.as_slice()).unwrap().unwrap();
        assert_eq!(req.language.as_deref(), Some("de"));
        assert_eq!(pcm, [0.5, -0.25, 0.0]);

        let mut out = Vec::new();
        let r = Reply::Text {
            text: "hallo".into(),
        };
        write_reply(&mut out, &r).unwrap();
        assert_eq!(read_reply(&mut out.as_slice()).unwrap(), r);
    }

    #[test]
    fn end_of_input_is_a_clean_stop() {
        assert!(read_request(&mut [].as_slice()).unwrap().is_none());
        assert!(read_reply(&mut [].as_slice()).is_err());
    }

    #[test]
    fn lengths_are_checked_before_anything_is_allocated() {
        // A header claiming 4 GiB is refused from its length alone.
        let huge = u32::MAX.to_le_bytes();
        assert!(matches!(
            read_request(&mut huge.as_slice()),
            Err(FrameError::TooLong { .. })
        ));
        let mut reply = Vec::new();
        reply.extend_from_slice(&((MAX_REPLY + 1) as u32).to_le_bytes());
        assert!(matches!(
            read_reply(&mut reply.as_slice()),
            Err(FrameError::TooLong { .. })
        ));
        // Too many samples, even if the header says so.
        let mut buf = Vec::new();
        let h = serde_json::to_vec(&Request {
            language: None,
            samples: (MAX_SAMPLES + 1) as u32,
        })
        .unwrap();
        write_frame(&mut buf, &h, MAX_HEADER).unwrap();
        assert!(matches!(
            read_request(&mut buf.as_slice()),
            Err(FrameError::TooLong { .. })
        ));
        assert!(write_request(&mut Vec::new(), None, &vec![0.0; MAX_SAMPLES + 1]).is_err());
    }

    #[test]
    fn a_mismatched_count_or_a_bad_language_is_refused() {
        let mut buf = Vec::new();
        let h = serde_json::to_vec(&Request {
            language: None,
            samples: 2,
        })
        .unwrap();
        write_frame(&mut buf, &h, MAX_HEADER).unwrap();
        write_frame(&mut buf, &[0u8; 4], MAX_SAMPLES * 4).unwrap();
        assert!(matches!(
            read_request(&mut buf.as_slice()),
            Err(FrameError::Invalid(_))
        ));
        for bad in ["", "EN", "en-US", "a\"b", "xxxxxxxxx"] {
            let mut buf = Vec::new();
            write_request(&mut buf, Some(bad), &[0.0]).unwrap();
            assert!(read_request(&mut buf.as_slice()).is_err(), "{bad:?}");
        }
        // Unknown fields in a header are refused.
        let mut buf = Vec::new();
        write_frame(
            &mut buf,
            br#"{"language":null,"samples":0,"x":1}"#,
            MAX_HEADER,
        )
        .unwrap();
        assert!(read_request(&mut buf.as_slice()).is_err());
    }
}
