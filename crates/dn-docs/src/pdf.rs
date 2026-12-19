//! PDF text through `pdf-extract`, behind the checks that make that safe to run on a file
//! from anywhere:
//!
//! - the extractor panics on some damaged files (about one in six of a set of corrupted
//!   copies in a trial), so every call into it is caught, and a page it panics on is counted
//!   in [`Note::PagesSkipped`] instead of failing the file or vanishing;
//! - a small file can hold a stream that unpacks to gigabytes, and the extractor needs about
//!   100 bytes of memory per unpacked byte of page content (a 255 KB file measured 9.8 GB), so
//!   [`check_streams`] inflates every stream with a cap before anything is extracted. The
//!   same goes for the file as it was read: [`check_raw`] counts what each deflated stream
//!   unpacks to before the document is even loaded, because loading unpacks object streams
//!   (one byte of memory for each).

use crate::{DEADLINE, DocError, Extracted, MAX_PAGES, MAX_TEXT_BYTES, Note};
use flate2::read::{DeflateDecoder, ZlibDecoder};
use pdf_extract::{Document, Object, ObjectId, PlainTextOutput, Stream, output_doc_page};
use std::collections::HashSet;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

/// Most the page content (and forms, which draw like pages) may unpack to, in all.
const MAX_CONTENT_BYTES: u64 = 8 * 1024 * 1024;
/// Most any other stream data that isn't a picture (fonts, character maps) may unpack to.
const MAX_OTHER_BYTES: u64 = 8 * 1024 * 1024;
/// ... and the two together: 16 MiB of page content, forms, fonts and the like, in all.
const MAX_TOTAL_BYTES: u64 = MAX_CONTENT_BYTES + MAX_OTHER_BYTES;
/// Most objects a file may hold, and most `stream` keywords the raw scan counts: far above a
/// real document's (a 500-page report has a few thousand), far below what costs seconds.
const MAX_OBJECTS: usize = 200_000;
const MAX_STREAMS: usize = 50_000;
/// Most one deflated stream may unpack to when the file is first looked at, and all of them
/// together (counted without keeping them, about 100 MB a second).
const MAX_RAW_STREAM_BYTES: u64 = 64 * 1024 * 1024;
const MAX_RAW_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
/// zlib can't pack better than about 1000 to 1; used for a stream that is compressed twice.
const FLATE_BEST_RATIO: u64 = 1032;

fn damaged() -> DocError {
    DocError::Unreadable("it's damaged or isn't a PDF".into())
}

/// Runs `f`, turning a panic into the "damaged" error.
fn guard<T>(f: impl FnOnce() -> T) -> Result<T, DocError> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|_| damaged())
}

pub(crate) fn extract(bytes: &[u8]) -> Result<Extracted, DocError> {
    let start = Instant::now();
    if !bytes[..bytes.len().min(1024)]
        .windows(5)
        .any(|w| w == b"%PDF-")
    {
        return Err(damaged());
    }
    guard(|| check_raw(bytes))??;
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
    let has_images = guard(|| check_streams(&doc))??;

    let mut text = String::new();
    let mut skipped = 0u32;
    for &number in pages.keys() {
        if start.elapsed() > DEADLINE {
            return Err(DocError::TooSlow);
        }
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

/// Counts what every deflated stream of the file unpacks to, from the bytes alone, before
/// the document is loaded. A stream is what lies between `stream` and `endstream`; data that
/// doesn't unpack as deflate counts nothing (encrypted, other filters: left to [`check_streams`]).
fn check_raw(bytes: &[u8]) -> Result<(), DocError> {
    let mut total = 0u64;
    let (mut at, mut streams) = (0, 0usize);
    while let Some(found) = find(&bytes[at..], b"stream") {
        let mut start = at + found + b"stream".len();
        at = start;
        // `endstream` also contains the word; a stream's data follows the keyword and a
        // line break.
        if bytes[..start - b"stream".len()].ends_with(b"end") {
            continue;
        }
        if bytes.get(start) == Some(&b'\r') {
            start += 1;
        }
        if bytes.get(start) != Some(&b'\n') {
            continue;
        }
        streams += 1;
        if streams > MAX_STREAMS {
            return Err(DocError::TooMuchData);
        }
        start += 1;
        let end = find(&bytes[start..], b"endstream").map_or(bytes.len(), |e| start + e);
        let data = &bytes[start..end];
        let cap = MAX_RAW_STREAM_BYTES + 1;
        // Whatever the first byte says: the loader also unpacks data whose zlib header is
        // wrong, as raw deflate after the two header bytes, so both readings are counted.
        let mut n = count(ZlibDecoder::new(data), cap);
        if n < cap && data.len() > 2 {
            n = n.max(count(DeflateDecoder::new(&data[2..]), cap));
        }
        total = total.saturating_add(n);
        if n >= cap || total > MAX_RAW_TOTAL_BYTES {
            return Err(DocError::TooMuchData);
        }
        at = end;
    }
    Ok(())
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

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Inflates every stream of the file with a cap, before the extractor touches it. Pictures
/// aren't counted (the text extractor doesn't unpack them). Returns whether there are any.
fn check_streams(doc: &Document) -> Result<bool, DocError> {
    let page_content: HashSet<ObjectId> = doc
        .get_pages()
        .values()
        .flat_map(|id| doc.get_page_contents(*id))
        .collect();
    if doc.objects.len() > MAX_OBJECTS {
        return Err(DocError::TooMuchData);
    }
    let (mut content, mut other, mut images) = (0u64, 0u64, false);
    for (id, object) in &doc.objects {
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
        let size = unpacked_size(stream)?;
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

/// What a stream unpacks to, as far as it matters: exact for a first Flate filter (counted
/// through a capped reader), a worst case for the others.
fn unpacked_size(stream: &Stream) -> Result<u64, DocError> {
    let filters: Vec<&[u8]> = match stream.dict.get(b"Filter") {
        Ok(Object::Name(n)) => vec![n.as_slice()],
        Ok(Object::Array(a)) => a.iter().filter_map(|o| o.as_name().ok()).collect(),
        _ => Vec::new(),
    };
    // Text encodings in front of the Flate (`[/ASCII85Decode /FlateDecode]`, which many
    // writers use) are undone first, cheaply, so the Flate is counted exactly like a first one.
    let mut data = std::borrow::Cow::Borrowed(stream.content.as_slice());
    let mut rest = filters.as_slice();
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
            b"FlateDecode" | b"Fl" if i == 0 => inflated_size(&data)?,
            b"FlateDecode" | b"Fl" => size.saturating_mul(FLATE_BEST_RATIO),
            b"RunLengthDecode" | b"RL" => size.saturating_mul(64),
            b"LZWDecode" | b"LZW" => size.saturating_mul(256),
            // Not a filter that can be sized: a stream that isn't a picture and uses one
            // is refused instead of read on trust.
            other if other != b"Crypt" => return Err(DocError::TooMuchData),
            _ => size,
        };
    }
    Ok(size)
}

/// ASCII85 data decoded; whatever isn't valid is skipped (the extractor will find the stream
/// damaged, and this only has to size it).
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
            b'~' => break,
            b'z' if n == 0 => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => {
                group[n] = b - b'!';
                n += 1;
                if n == 5 {
                    flush(&group, 5, &mut out);
                    n = 0;
                }
            }
            _ => {}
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

/// The size `data` inflates to, counted without keeping it; stops past the cap.
fn inflated_size(data: &[u8]) -> Result<u64, DocError> {
    let cap = MAX_OTHER_BYTES + 1;
    // A damaged stream counts what it gave before it broke; the extractor skips it.
    let n = std::io::copy(&mut ZlibDecoder::new(data).take(cap), &mut std::io::sink()).unwrap_or(0);
    if n >= cap {
        return Err(DocError::TooMuchData);
    }
    Ok(n)
}
