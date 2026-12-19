//! A PDF's streams, looked at from the file's bytes before anything loads it.
//!
//! Loading a PDF unpacks its object streams and cross-reference streams, and a small file can
//! hold one that unpacks to gigabytes. So every stream is found and its whole filter chain
//! sized here, first. The rules that keep this from being fooled:
//!
//! - **A stream ends where its `/Length` says**, never where the text `endstream` appears
//!   (that text can sit inside the data). A missing, unresolvable or inconsistent length
//!   refuses the file: the loader frames streams by `/Length` too.
//! - **Every `obj` in the file is looked at, including ones inside another stream's data**,
//!   because a cross-reference table can point anywhere.
//! - **A dictionary that can't be read but is followed by `stream` refuses the file**; it is
//!   never skipped.
//! - **An indirect `/Length` is trusted only when its object is defined once.**

use crate::pdf::{MAX_OBJECTS, MAX_STREAMS, chain_size};
use crate::{DocError, late};
use std::collections::HashMap;
use std::time::Instant;

/// Most one stream may unpack to, and all of them together.
const MAX_STREAM_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
/// Most one picture may unpack to. Pictures aren't counted in all (the text extractor never
/// unpacks them), but the loader unpacks any stream a cross-reference entry names as a
/// container, so one picture at a time is bounded.
const MAX_PICTURE_BYTES: u64 = 64 * 1024 * 1024;
/// Most bytes in one row of a predictor's image (the loader allocates two).
const MAX_ROW_BYTES: i64 = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 32;

/// A value in a dictionary, as far as the checks need it.
#[derive(Debug)]
enum Val {
    Name(Vec<u8>),
    Int(i64),
    /// `N G R`: the object number.
    Ref(i64),
    Array(Vec<Val>),
    Dict(Dict),
    Other,
}

#[derive(Debug)]
struct Dict(Vec<(Vec<u8>, Val)>);

impl Dict {
    /// The last value under `key`, as the loader takes it.
    fn get(&self, key: &[u8]) -> Option<&Val> {
        self.0.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    fn name(&self, key: &[u8]) -> Option<&[u8]> {
        match self.get(key) {
            Some(Val::Name(n)) => Some(n),
            _ => None,
        }
    }
}

fn is_space(c: u8) -> bool {
    matches!(c, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delimiter(c: u8) -> bool {
    matches!(
        c,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

/// Reads dictionary syntax from a window of the file.
struct Lex<'a> {
    b: &'a [u8],
    at: usize,
}

impl Lex<'_> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }

    /// Past white space and comments.
    fn skip(&mut self) {
        while let Some(c) = self.peek() {
            if is_space(c) {
                self.at += 1;
            } else if c == b'%' {
                while self.peek().is_some_and(|c| c != b'\n' && c != b'\r') {
                    self.at += 1;
                }
            } else {
                break;
            }
        }
    }

    fn word(&mut self) -> &[u8] {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|c| !is_space(c) && !is_delimiter(c))
        {
            self.at += 1;
        }
        &self.b[start..self.at]
    }

    /// A name after its slash, `#xx` escapes undone.
    fn name(&mut self) -> Vec<u8> {
        let raw = self.word().to_vec();
        let mut out = Vec::with_capacity(raw.len());
        let mut i = 0;
        while i < raw.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            match (
                raw[i],
                raw.get(i + 1).and_then(|c| hex(*c)),
                raw.get(i + 2).and_then(|c| hex(*c)),
            ) {
                (b'#', Some(h), Some(l)) => {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                }
                (c, _, _) => {
                    out.push(c);
                    i += 1;
                }
            }
        }
        out
    }

    fn value(&mut self, depth: usize) -> Option<Val> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.skip();
        match self.peek()? {
            b'/' => {
                self.at += 1;
                Some(Val::Name(self.name()))
            }
            b'(' => {
                let mut open = 0usize;
                while let Some(c) = self.peek() {
                    self.at += 1;
                    match c {
                        b'\\' => self.at += 1,
                        b'(' => open += 1,
                        b')' => {
                            open -= 1;
                            if open == 0 {
                                return Some(Val::Other);
                            }
                        }
                        _ => {}
                    }
                }
                None
            }
            b'<' if self.b[self.at..].starts_with(b"<<") => Some(Val::Dict(self.dict(depth + 1)?)),
            b'<' => {
                let end = self.b[self.at..].iter().position(|c| *c == b'>')?;
                self.at += end + 1;
                Some(Val::Other)
            }
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    self.skip();
                    if self.peek()? == b']' {
                        self.at += 1;
                        return Some(Val::Array(items));
                    }
                    items.push(self.value(depth + 1)?);
                }
            }
            b'-' | b'+' | b'.' | b'0'..=b'9' => {
                let word = self.word().to_vec();
                if word
                    .iter()
                    .any(|c| !c.is_ascii_digit() && *c != b'-' && *c != b'+')
                {
                    return Some(Val::Other);
                }
                let n: i64 = std::str::from_utf8(&word).ok()?.parse().ok()?;
                // `N G R`?
                let saved = self.at;
                self.skip();
                let generation = self.word().to_vec();
                self.skip();
                let is_ref = !generation.is_empty()
                    && generation.iter().all(u8::is_ascii_digit)
                    && self.peek() == Some(b'R')
                    && self
                        .b
                        .get(self.at + 1)
                        .is_none_or(|c| is_space(*c) || is_delimiter(*c));
                if is_ref {
                    self.at += 1;
                    Some(Val::Ref(n))
                } else {
                    self.at = saved;
                    Some(Val::Int(n))
                }
            }
            b')' | b']' | b'>' | b'{' | b'}' => None,
            _ => {
                let word = self.word();
                // `true`, `false`, `null`; keywords that end an object aren't values.
                if word.is_empty() || matches!(word, b"stream" | b"endstream" | b"endobj" | b"obj")
                {
                    None
                } else {
                    Some(Val::Other)
                }
            }
        }
    }

    /// `<< /Key value ... >>`, from the `<<`.
    fn dict(&mut self, depth: usize) -> Option<Dict> {
        if depth > MAX_DEPTH || !self.b[self.at..].starts_with(b"<<") {
            return None;
        }
        self.at += 2;
        let mut entries = Vec::new();
        loop {
            self.skip();
            if self.b[self.at..].starts_with(b">>") {
                self.at += 2;
                return Some(Dict(entries));
            }
            if self.peek()? != b'/' {
                return None;
            }
            self.at += 1;
            let key = self.name();
            let value = self.value(depth)?;
            entries.push((key, value));
        }
    }
}

/// What follows an `obj` keyword.
enum Object {
    /// Anything but a stream.
    Plain,
    /// A dictionary then `stream`: where the data starts.
    Stream(Dict, usize),
    /// A dictionary that couldn't be read.
    Unreadable,
}

/// The object after the `obj` keyword that ended at `after`. The loader allows any amount of
/// white space and comments before and between the parts, so no distance is a limit here; what
/// is read is counted in `work`.
fn object_after(bytes: &[u8], after: usize, work: &mut usize) -> Object {
    let window = &bytes[after..];
    let mut lex = Lex { b: window, at: 0 };
    lex.skip();
    let parsed = if window[lex.at..].starts_with(b"<<") {
        lex.dict(0)
    } else {
        *work += lex.at + 1;
        return Object::Plain;
    };
    *work += lex.at + 1;
    let Some(dict) = parsed else {
        return Object::Unreadable;
    };
    lex.skip();
    if !window[lex.at..].starts_with(b"stream") {
        return Object::Plain;
    }
    lex.at += b"stream".len();
    while matches!(lex.peek(), Some(b' ' | b'\t')) {
        lex.at += 1;
    }
    let eol = if window[lex.at..].starts_with(b"\r\n") {
        2
    } else if matches!(lex.peek(), Some(b'\n' | b'\r')) {
        1
    } else {
        return Object::Plain;
    };
    Object::Stream(dict, after + lex.at + eol)
}

/// The number of the object whose `obj` keyword starts at `at`: the second number before it.
fn object_number(bytes: &[u8], at: usize) -> Option<i64> {
    let mut i = at;
    let mut number = || -> Option<i64> {
        while i > 0 && is_space(bytes[i - 1]) {
            i -= 1;
        }
        let end = i;
        while i > 0 && bytes[i - 1].is_ascii_digit() {
            i -= 1;
        }
        if i == end || end - i > 10 {
            return None;
        }
        std::str::from_utf8(&bytes[i..end]).ok()?.parse().ok()
    };
    number()?;
    number()
}

/// What each object number is defined as: `Some(n)` when it is defined once, as the integer
/// `n` (what an indirect `/Length` points at), `None` when it is defined more than once (an
/// incremental update, or an object hidden in stream data) or as anything else. The loader
/// takes the last definition the cross-reference table names, so only a single definition is
/// trusted.
fn definitions(bytes: &[u8], objs: &[usize]) -> HashMap<i64, Option<i64>> {
    let mut found: HashMap<i64, Option<i64>> = HashMap::new();
    for &after in objs {
        let Some(number) = object_number(bytes, after - 3) else {
            continue;
        };
        let rest = &bytes[after..bytes.len().min(after + 64)];
        let mut lex = Lex { b: rest, at: 0 };
        lex.skip();
        let word = lex.word().to_vec();
        lex.skip();
        let integer = std::str::from_utf8(&word)
            .ok()
            .filter(|w| !w.is_empty() && w.len() < 16)
            .and_then(|w| w.parse::<i64>().ok())
            .filter(|_| rest[lex.at..].starts_with(b"endobj"));
        found
            .entry(number)
            .and_modify(|v| *v = None)
            .or_insert(integer);
    }
    found
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn unframed() -> DocError {
    DocError::Unreadable("a stream's length is missing or doesn't match its data".into())
}

/// Sizes every stream of the file (see the module's rules). Pictures are left out unless the
/// loader unpacks them (object and cross-reference streams): the text extractor doesn't, and
/// those drawn as page content are counted again once the file is loaded.
pub(crate) fn check(bytes: &[u8], deadline: Instant) -> Result<(), DocError> {
    let mut objs = Vec::new();
    let mut at = 0;
    while let Some(found) = find(&bytes[at..], b"obj") {
        let keyword = at + found;
        at = keyword + 3;
        if keyword >= 3 && &bytes[keyword - 3..keyword] == b"end" {
            continue;
        }
        objs.push(at);
        if objs.len() > MAX_OBJECTS * 2 {
            return Err(DocError::TooMuchData);
        }
    }
    late(deadline)?;
    let lengths = definitions(bytes, &objs);
    let (mut total, mut streams) = (0u64, 0usize);
    // What reading dictionaries may cost in all, so a file made of nothing else can't make
    // this slow.
    let mut work = 0usize;
    let budget = bytes.len().saturating_mul(4) + 4 * 1024 * 1024;
    for (i, &after) in objs.iter().enumerate() {
        if i.is_multiple_of(256) {
            late(deadline)?;
        }
        if work > budget {
            return Err(DocError::TooMuchData);
        }
        let (dict, start) = match object_after(bytes, after, &mut work) {
            Object::Plain => continue,
            Object::Unreadable => {
                let rest = &bytes[after..];
                let object = &rest[..find(rest, b"endobj").unwrap_or(rest.len())];
                work += object.len();
                if find(object, b"stream").is_some() {
                    return Err(DocError::Unreadable(
                        "a stream's dictionary can't be read".into(),
                    ));
                }
                continue;
            }
            Object::Stream(dict, start) => (dict, start),
        };
        streams += 1;
        if streams > MAX_STREAMS {
            return Err(DocError::TooMuchData);
        }
        let length = match dict.get(b"Length") {
            Some(Val::Int(n)) => Some(*n),
            Some(Val::Ref(id)) => lengths.get(id).copied().flatten(),
            _ => None,
        };
        let length = length
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(unframed)?;
        let end = start.checked_add(length).ok_or_else(unframed)?;
        let mut after_data = end;
        if bytes
            .get(after_data..)
            .is_some_and(|r| r.starts_with(b"\r\n"))
        {
            after_data += 2;
        } else if matches!(bytes.get(after_data), Some(b'\n' | b'\r')) {
            after_data += 1;
        }
        if end > bytes.len() || !bytes[after_data..].starts_with(b"endstream") {
            return Err(unframed());
        }
        late(deadline)?;
        // A predictor makes the loader allocate two rows as wide as it says.
        if let Some(Val::Dict(parms)) = dict.get(b"DecodeParms") {
            let number = |key: &[u8]| match parms.get(key) {
                Some(Val::Int(n)) => (*n).max(1),
                _ => 1,
            };
            let row = number(b"Columns")
                .saturating_mul(number(b"Colors"))
                .saturating_mul(number(b"BitsPerComponent").max(8))
                / 8;
            if row > MAX_ROW_BYTES {
                return Err(DocError::TooMuchData);
            }
        }
        let loaded = matches!(dict.name(b"Type"), Some(b"ObjStm" | b"XRef"));
        let picture = dict.name(b"Subtype") == Some(b"Image") && !loaded;
        let filters: Vec<&[u8]> = match dict.get(b"Filter") {
            Some(Val::Name(n)) => vec![n.as_slice()],
            // The loader takes an array with anything but names in it as no filter at all.
            Some(Val::Array(a)) if a.iter().all(|v| matches!(v, Val::Name(_))) => a
                .iter()
                .filter_map(|v| match v {
                    Val::Name(n) => Some(n.as_slice()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        if picture {
            // Only as far as the loader can unpack (Flate, LZW, ASCII85): a picture codec
            // ends the chain, and a stream the loader can't open costs nothing.
            let unpacked = filters
                .iter()
                .take_while(|f| {
                    matches!(
                        **f,
                        b"FlateDecode" | b"Fl" | b"LZWDecode" | b"LZW" | b"ASCII85Decode" | b"A85"
                    )
                })
                .count();
            if unpacked > 0 {
                chain_size(&filters[..unpacked], &bytes[start..end], MAX_PICTURE_BYTES)?;
            }
            continue;
        }
        let limit = MAX_STREAM_BYTES.min(MAX_TOTAL_BYTES - total);
        total += chain_size(&filters, &bytes[start..end], limit)?;
    }
    Ok(())
}
