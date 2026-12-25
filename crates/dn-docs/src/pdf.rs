//! PDF text through `pdf-extract`, behind the checks that make that safe to run on a file
//! from anywhere:
//!
//! - the extractor panics on some damaged files (about one in six of a set of corrupted
//!   copies in a trial), so every call into it is caught, and a page it panics on is counted
//!   in [`Note::PagesSkipped`] instead of failing the file or vanishing;
//! - a small file can hold a stream that unpacks to gigabytes, and the extractor needs about
//!   100 bytes of memory per unpacked byte of page content (a 255 KB file measured 9.8 GB), so
//!   [`check_streams`] inflates every stream with a cap before anything is extracted. The
//!   same goes for the file as it was read: [`crate::raw`] sizes every stream's whole filter
//!   chain before the document is even loaded, because loading unpacks object streams (one
//!   byte of memory for each).

use crate::{DocError, Extracted, MAX_PAGES, MAX_TEXT_BYTES, Note, late};
use flate2::read::{DeflateDecoder, ZlibDecoder};
use pdf_extract::{Document, Object, ObjectId, PlainTextOutput, Stream, output_doc_page};
use std::collections::HashSet;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

/// Most the page content (and forms, which draw like pages) may unpack to, in all: real text
/// pages are a few kilobytes. The extractor's memory for it was measured: about 4 bytes for
/// each byte of prose, and up to about 100 for a page of one-letter text operators. On Linux
/// the helper's address space is capped, so 8 MiB (about 760 MB at worst) stays below the
/// 1 GiB memory limit. Elsewhere only the app's 50 ms poll enforces that limit (#1199), so
/// the cap is 4 MiB (about 380 MB at worst), leaving room for growth between two polls.
#[cfg(target_os = "linux")]
const MAX_CONTENT_BYTES: u64 = 8 * 1024 * 1024;
#[cfg(not(target_os = "linux"))]
const MAX_CONTENT_BYTES: u64 = 4 * 1024 * 1024;
/// Most any other stream data that isn't a picture (fonts, character maps) may unpack to.
const MAX_OTHER_BYTES: u64 = 8 * 1024 * 1024;
/// ... and any one stream, or all of them together: 16 MiB.
const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
/// Most objects a file may hold, and most `stream` keywords the raw scan counts: far above a
/// real document's (a 500-page report has a few thousand), far below what costs seconds.
pub(crate) const MAX_OBJECTS: usize = 200_000;
pub(crate) const MAX_STREAMS: usize = 50_000;
/// The best ratios the filters reach, for data that can't be counted exactly: zlib about
/// 1000 to 1, run-length 64 to 1, LZW (12-bit codes repeating the longest entry) 2731 to 1,
/// ASCII85's `z` 4 to 1.
const FLATE_BEST_RATIO: u64 = 1032;
const LZW_BEST_RATIO: u64 = 2732;

fn damaged() -> DocError {
    DocError::Unreadable("it's damaged or isn't a PDF".into())
}

/// Runs `f`, turning a panic into the "damaged" error.
fn guard<T>(f: impl FnOnce() -> T) -> Result<T, DocError> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|_| damaged())
}

pub(crate) fn extract(bytes: &[u8], deadline: Instant) -> Result<Extracted, DocError> {
    if !bytes[..bytes.len().min(1024)]
        .windows(5)
        .any(|w| w == b"%PDF-")
    {
        return Err(damaged());
    }
    guard(|| crate::raw::check(bytes, deadline))??;
    let mut doc = guard(|| Document::load_mem(bytes))?.map_err(|_| damaged())?;
    if doc.is_encrypted() {
        // Many files are "encrypted" with an empty password, only to stop editing.
        match guard(|| doc.decrypt("")) {
            Ok(Ok(())) => {}
            _ => return Err(DocError::Encrypted),
        }
    }
    let pages = doc.get_pages();
    let count = u32::try_from(pages.len()).unwrap_or(u32::MAX);
    if count == 0 {
        return Err(DocError::Unreadable("it has no pages".into()));
    }
    if count > MAX_PAGES {
        return Err(DocError::TooManyPages(count));
    }
    let has_images = guard(|| check_streams(&doc, deadline))??;

    let mut text = String::new();
    let mut skipped = 0u32;
    for &number in pages.keys() {
        late(deadline)?;
        if text.len() > MAX_TEXT_BYTES {
            return Err(DocError::TooLong);
        }
        let page = guard(|| {
            let mut s = String::new();
            let mut out = PlainTextOutput::new(&mut s);
            output_doc_page(&doc, &mut out, number).map(|_| s)
        });
        match page {
            Ok(Ok(s)) => {
                text.push_str(&format!("[page {number}]\n{}\n\n", s.trim()));
            }
            _ => skipped += 1,
        }
    }
    if skipped == count {
        return Err(damaged());
    }
    let mut notes = Vec::new();
    if has_images {
        notes.push(Note::ImagesNotRead);
    }
    if skipped > 0 {
        notes.push(Note::PagesSkipped(skipped));
    }
    Ok(Extracted {
        text,
        pages: Some(count),
        notes,
    })
}

/// How much `reader` gives before it ends, breaks or reaches `cap`, without keeping it.
fn count(mut reader: impl Read, cap: u64) -> u64 {
    let mut buf = [0u8; 64 * 1024];
    let mut n = 0u64;
    while n < cap {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k as u64,
        }
    }
    n
}

/// Inflates every stream of the file with a cap, before the extractor touches it. Pictures
/// aren't counted (the text extractor doesn't unpack them). Returns whether there are any.
fn check_streams(doc: &Document, deadline: Instant) -> Result<bool, DocError> {
    let page_content: HashSet<ObjectId> = doc
        .get_pages()
        .values()
        .flat_map(|id| doc.get_page_contents(*id))
        .collect();
    if doc.objects.len() > MAX_OBJECTS {
        return Err(DocError::TooMuchData);
    }
    let (mut content, mut other, mut images) = (0u64, 0u64, false);
    for (n, (id, object)) in doc.objects.iter().enumerate() {
        if n.is_multiple_of(1024) {
            late(deadline)?;
        }
        let Object::Stream(stream) = object else {
            continue;
        };
        let subtype = stream
            .dict
            .get(b"Subtype")
            .ok()
            .and_then(|o| o.as_name().ok());
        // A stream that draws the page is content whatever it calls itself.
        let draws = page_content.contains(id) || subtype == Some(b"Form".as_slice());
        if subtype == Some(b"Image".as_slice()) {
            images = true;
            if !draws {
                continue;
            }
        }
        let size = unpacked_size(stream, MAX_TOTAL_BYTES.saturating_sub(content + other))?;
        if draws {
            content = content.saturating_add(size);
        } else {
            other = other.saturating_add(size);
        }
        if content > MAX_CONTENT_BYTES
            || other > MAX_OTHER_BYTES
            || content.saturating_add(other) > MAX_TOTAL_BYTES
        {
            return Err(DocError::TooMuchData);
        }
    }
    Ok(images)
}

/// What a stream unpacks to, as far as it matters (see [`chain_size`]); more than `limit` is
/// refused.
fn unpacked_size(stream: &Stream, limit: u64) -> Result<u64, DocError> {
    let filters: Vec<&[u8]> = match stream.dict.get(b"Filter") {
        Ok(Object::Name(n)) => vec![n.as_slice()],
        Ok(Object::Array(a)) => a.iter().filter_map(|o| o.as_name().ok()).collect(),
        _ => Vec::new(),
    };
    chain_size(&filters, &stream.content, limit)
}

/// What `data` unpacks to through `filters`, in order, refused when it is more than `limit` or
/// when a filter can't be sized. Exact for the first Flate (counted through a capped reader,
/// without keeping anything), a worst case for the others. Text encodings in front of the Flate
/// (`[/ASCII85Decode /FlateDecode]`, which many writers use) are undone first, cheaply, so the
/// Flate is counted exactly like a first one.
pub(crate) fn chain_size(filters: &[&[u8]], data: &[u8], limit: u64) -> Result<u64, DocError> {
    let mut data = std::borrow::Cow::Borrowed(data);
    let mut rest = filters;
    while let [first, tail @ ..] = rest {
        let decoded = match *first {
            b"ASCII85Decode" | b"A85" => ascii85(&data),
            b"ASCIIHexDecode" | b"AHx" => ascii_hex(&data),
            _ => break,
        };
        data = std::borrow::Cow::Owned(decoded);
        rest = tail;
    }
    let mut size = data.len() as u64;
    for (i, filter) in rest.iter().enumerate() {
        size = match *filter {
            b"FlateDecode" | b"Fl" if i == 0 => flate_size(&data, limit)?,
            b"FlateDecode" | b"Fl" => size.saturating_mul(FLATE_BEST_RATIO),
            b"RunLengthDecode" | b"RL" => size.saturating_mul(64),
            b"LZWDecode" | b"LZW" => size.saturating_mul(LZW_BEST_RATIO),
            b"ASCII85Decode" | b"A85" => size.saturating_mul(4),
            b"ASCIIHexDecode" | b"AHx" | b"Crypt" => size,
            // Not a filter that can be sized: a stream that isn't a picture and uses one
            // is refused instead of read on trust.
            _ => return Err(DocError::TooMuchData),
        };
        if size > limit {
            return Err(DocError::TooMuchData);
        }
    }
    if size > limit {
        return Err(DocError::TooMuchData);
    }
    Ok(size)
}

/// ASCII85 data decoded as far as it is valid, stopping where the loader's decoder stops (this
/// only has to size the stream).
pub(crate) fn ascii85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 5 * 4);
    let (mut group, mut n) = ([0u8; 5], 0usize);
    let flush = |group: &[u8; 5], n: usize, out: &mut Vec<u8>| {
        let mut full = *group;
        for g in full.iter_mut().skip(n) {
            *g = 84;
        }
        let v = full
            .iter()
            .fold(0u32, |a, g| a.wrapping_mul(85).wrapping_add(u32::from(*g)));
        out.extend_from_slice(&v.to_be_bytes()[..n - 1]);
    };
    for &b in data {
        match b {
            b'z' if n == 0 => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => {
                group[n] = b - b'!';
                n += 1;
                if n == 5 {
                    flush(&group, 5, &mut out);
                    n = 0;
                }
            }
            c if c.is_ascii_whitespace() => {}
            // Anything else ends the data, as the loader's decoder has it.
            _ => break,
        }
    }
    if n > 1 {
        flush(&group, n, &mut out);
    }
    out
}

/// ASCII hex data decoded, skipping anything that isn't a digit.
pub(crate) fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut high = None;
    for &b in data {
        if b == b'>' {
            break;
        }
        let Some(v) = (b as char).to_digit(16) else {
            continue;
        };
        match high.take() {
            None => high = Some(v as u8),
            Some(h) => out.push(h << 4 | v as u8),
        }
    }
    if let Some(h) = high {
        out.push(h << 4);
    }
    out
}

/// The size `data` inflates to, counted without keeping it; refused past `limit`. A stream
/// that breaks part-way counts what it gave before (the loader keeps that too), and one that
/// gives nothing is read again as raw deflate after two bytes, as the loader does.
fn flate_size(data: &[u8], limit: u64) -> Result<u64, DocError> {
    let cap = limit.saturating_add(1);
    let mut n = count(ZlibDecoder::new(data), cap);
    // The loader's retry, only when nothing came out.
    if n == 0 && data.len() > 2 {
        n = count(DeflateDecoder::new(&data[2..]), cap);
    }
    if n >= cap {
        return Err(DocError::TooMuchData);
    }
    Ok(n)
}
