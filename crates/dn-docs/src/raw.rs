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
//! - **A dictionary the scan can't read refuses the file**; it is never skipped, and the object
//!   is never cut at the next `endobj` (that text can sit inside a string).
//! - **An indirect `/Length` is refused**: the loader resolves it through the cross-reference
//!   table, which can name another object than the text suggests.
//! - **The file's cross-reference table is checked against the scan**: each entry must point
//!   at the whole `N G obj` header of its object, so the loader reads what the scan read.

use crate::pdf::{MAX_OBJECTS, MAX_STREAMS, chain_size};
use crate::{DocError, late};
use std::collections::HashSet;
use std::time::Instant;

/// Most one stream may unpack to, and all of them together.
const MAX_STREAM_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
/// Most one picture may unpack to. Pictures aren't counted in all (the text extractor never
/// unpacks them), but the loader unpacks any stream a cross-reference entry names as a
/// container, so one picture at a time is bounded.
const MAX_PICTURE_BYTES: u64 = 32 * 1024 * 1024;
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
    /// The same entries as the library's dictionary (values the checks don't read become null).
    fn to_lopdf(&self) -> pdf_extract::Dictionary {
        fn object(v: &Val) -> pdf_extract::Object {
            match v {
                Val::Name(n) => pdf_extract::Object::Name(n.clone()),
                Val::Int(n) => pdf_extract::Object::Integer(*n),
                Val::Ref(n) => pdf_extract::Object::Reference((u32::try_from(*n).unwrap_or(0), 0)),
                Val::Array(a) => pdf_extract::Object::Array(a.iter().map(object).collect()),
                Val::Dict(d) => pdf_extract::Object::Dictionary(d.to_lopdf()),
                Val::Other => pdf_extract::Object::Null,
            }
        }
        let mut d = pdf_extract::Dictionary::new();
        for (k, v) in &self.0 {
            d.set(k.clone(), object(v));
        }
        d
    }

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

    /// Past `t`, if it is next.
    fn tag(&mut self, t: &[u8]) -> bool {
        let found = self.b[self.at..].starts_with(t);
        if found {
            self.at += t.len();
        }
        found
    }

    /// Past one end of line (`\r\n`, `\n` or `\r`).
    fn eol(&mut self) -> bool {
        self.tag(b"\r\n") || self.tag(b"\n") || self.tag(b"\r")
    }

    /// Past any number of spaces (only the space character).
    fn spaces(&mut self) {
        while self.tag(b" ") {}
    }

    /// A run of digits as a number; `None` (and nothing read) if there is none or it doesn't fit.
    fn digits<T: std::str::FromStr>(&mut self) -> Option<T> {
        let len = self.b[self.at..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        let n = std::str::from_utf8(&self.b[self.at..self.at + len])
            .ok()?
            .parse()
            .ok()?;
        self.at += len;
        Some(n)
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

/// The `N G obj` header at `offset` (white space before it is allowed): its object number,
/// generation, and where the object after it starts. `None` unless it is a whole header, so an
/// offset that points at the `7` inside `17 0 obj` isn't one.
fn header_at(bytes: &[u8], offset: usize) -> Option<(i64, i64, usize)> {
    let mut i = offset;
    while bytes.get(i).is_some_and(|c| is_space(*c)) {
        i += 1;
    }
    if i > 0 && bytes.get(i - 1).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let number = |i: &mut usize| -> Option<i64> {
        let start = *i;
        while bytes.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        if *i == start || *i - start > 10 {
            return None;
        }
        let n = std::str::from_utf8(&bytes[start..*i]).ok()?.parse().ok()?;
        (bytes.get(*i).is_some_and(|c| is_space(*c))).then(|| {
            while bytes.get(*i).is_some_and(|c| is_space(*c)) {
                *i += 1;
            }
            n
        })
    };
    let num = number(&mut i)?;
    let generation = number(&mut i)?;
    bytes[i..]
        .starts_with(b"obj")
        .then_some((num, generation, i + 3))
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn unframed() -> DocError {
    DocError::Unreadable("a stream's length is missing or doesn't match its data".into())
}

/// Where the data of the stream starting at `start` ends: after its direct `/Length`, with
/// `endstream` following. An indirect length is refused (the loader resolves it through the
/// cross-reference table, which can name a different object than the text suggests), as is any
/// length that doesn't fit.
fn frame(bytes: &[u8], dict: &Dict, start: usize) -> Result<usize, DocError> {
    let Some(Val::Int(length)) = dict.get(b"Length") else {
        return Err(unframed());
    };
    let length = usize::try_from(*length).map_err(|_| unframed())?;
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
    Ok(end)
}

fn xref_mismatch() -> DocError {
    DocError::Unreadable("its cross-reference table doesn't match its objects".into())
}

fn xref_broken() -> DocError {
    DocError::Unreadable("it's damaged or isn't a PDF".into())
}

/// The offset `startxref` gives, found the way the loader finds it: the last `%%EOF` in the
/// last 512 bytes, then the last `startxref` in the 25 bytes before it.
fn start_of_xref(buf: &[u8]) -> Option<usize> {
    let last = |hay: &[u8], needle: &[u8], from: usize| -> Option<usize> {
        hay.get(from..)?
            .windows(needle.len())
            .rposition(|w| w == needle)
            .map(|p| from + p)
    };
    let eof = last(buf, b"%%EOF", buf.len() - buf.len().min(512)).filter(|p| *p > 25)?;
    let at = last(&buf[..eof], b"startxref", eof - 25)?;
    let mut lex = Lex { b: buf, at };
    lex.tag(b"startxref").then_some(())?;
    lex.tag(b" ");
    lex.eol().then_some(())?;
    lex.spaces();
    let negative = lex.tag(b"-");
    if !negative {
        lex.tag(b"+");
    }
    let n: i64 = lex.digits()?;
    lex.spaces();
    lex.eol().then_some(())?;
    lex.tag(b"%%EOF").then_some(())?;
    usize::try_from(n).ok().filter(|_| !negative)
}

/// An in-use entry of a cross-reference table: object number, offset, generation.
type TableEntry = (usize, u32, u16);

/// A cross-reference table at the start of `input`, read the way the loader's own parser reads
/// it (the entry count is not used, entries run until one doesn't fit the fixed form): the
/// in-use entries as (object number, offset, generation), and the trailer dictionary.
fn table(input: &[u8]) -> Option<(Vec<TableEntry>, Dict)> {
    let mut lex = Lex { b: input, at: 0 };
    lex.tag(b"xref").then_some(())?;
    lex.tag(b" ");
    lex.eol().then_some(())?;
    let mut entries = Vec::new();
    let mut sections = 0;
    loop {
        let saved = lex.at;
        let Some(start) = (|| -> Option<usize> {
            let start = lex.digits::<usize>()?;
            lex.tag(b" ").then_some(())?;
            lex.digits::<u32>()?;
            lex.tag(b" ");
            lex.eol().then_some(())?;
            Some(start)
        })() else {
            lex.at = saved;
            break;
        };
        sections += 1;
        let mut index = 0usize;
        loop {
            let saved = lex.at;
            let Some((offset, generation, in_use)) = (|| -> Option<(u32, u32, bool)> {
                let offset = lex.digits::<u32>()?;
                lex.tag(b" ").then_some(())?;
                let generation = lex.digits::<u32>()?;
                lex.tag(b" ").then_some(())?;
                let in_use = match lex.peek()? {
                    b'n' => true,
                    b'f' => false,
                    _ => return None,
                };
                lex.at += 1;
                (lex.tag(b" \r") || lex.tag(b" \n") || lex.tag(b"\r\n")).then_some(())?;
                Some((offset, generation, in_use))
            })() else {
                lex.at = saved;
                break;
            };
            if in_use && let Ok(generation) = u16::try_from(generation) {
                entries.push((start.checked_add(index)?, offset, generation));
            }
            index += 1;
            if entries.len() > MAX_OBJECTS * 2 {
                return None;
            }
        }
    }
    (sections > 0).then_some(())?;
    lex.skip();
    lex.tag(b"trailer").then_some(())?;
    lex.skip();
    if !input[lex.at..].starts_with(b"<<") {
        return None;
    }
    Some((entries, lex.dict(0)?))
}

/// Checks the file's own cross-reference sections, from the one `startxref` names and along
/// their `/Prev` and `/XRefStm` links: every in-use entry must point at the whole `N G obj`
/// header of that object. The loader finds objects only through these offsets, so what it
/// unpacks is what the scan looked at, not something an offset into the middle of another
/// token makes it read. Offsets count from the file's first `%PDF-`, as the loader counts them.
/// Says whether any trailer names an `/Encrypt` dictionary.
fn check_xref(bytes: &[u8], deadline: Instant) -> Result<bool, DocError> {
    let buf = &bytes[find(bytes, b"%PDF-").unwrap_or(0)..];
    let first = start_of_xref(buf).ok_or_else(xref_broken)?;
    let (mut todo, mut seen, mut entries) = (vec![first], HashSet::new(), 0usize);
    let mut encrypted = false;
    while let Some(offset) = todo.pop() {
        if offset > buf.len() {
            return Err(xref_broken());
        }
        if !seen.insert(offset) {
            continue;
        }
        if seen.len() > 256 {
            return Err(DocError::TooMuchData);
        }
        late(deadline)?;
        let mut check_entry = |number: i64, offset: u64, generation: i64| {
            entries += 1;
            if entries > MAX_OBJECTS * 2 {
                return Err(DocError::TooMuchData);
            }
            let ok = usize::try_from(offset)
                .ok()
                .and_then(|o| header_at(buf, o))
                .is_some_and(|(n, g, _)| n == number && g == generation);
            if ok { Ok(()) } else { Err(xref_mismatch()) }
        };
        let dict = if let Some((found, trailer)) = table(&buf[offset..]) {
            for (number, at, generation) in found {
                check_entry(number as i64, u64::from(at), i64::from(generation))?;
            }
            trailer
        } else {
            // A cross-reference stream: an object whose dictionary says `/Type /XRef`.
            let (_, _, after) = header_at(buf, offset).ok_or_else(xref_broken)?;
            let mut work = 0usize;
            let Object::Stream(dict, start) = object_after(buf, after, &mut work) else {
                return Err(xref_broken());
            };
            if dict.name(b"Type") != Some(b"XRef") {
                return Err(xref_broken());
            }
            let end = frame(buf, &dict, start)?;
            // Already sized with every other stream, so the loader's own decoder can be used.
            let stream = pdf_extract::Stream::new(dict.to_lopdf(), buf[start..end].to_vec());
            let (xref, _) =
                std::panic::catch_unwind(|| pdf_extract::xref::decode_xref_stream(stream))
                    .map_err(|_| xref_broken())?
                    .map_err(|_| xref_broken())?;
            for (number, entry) in &xref.entries {
                if let pdf_extract::xref::XrefEntry::Normal { offset, generation } = entry {
                    check_entry(
                        i64::from(*number),
                        u64::from(*offset),
                        i64::from(*generation),
                    )?;
                }
            }
            dict
        };
        encrypted |= dict.get(b"Encrypt").is_some();
        for key in [&b"Prev"[..], b"XRefStm"] {
            if let Some(Val::Int(n)) = dict.get(key) {
                todo.push(usize::try_from(*n).map_err(|_| xref_broken())?);
            }
        }
    }
    Ok(encrypted)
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
    let (mut total, mut streams) = (0u64, 0usize);
    // What the pictures would unpack to, counted in `total` only for an encrypted file.
    let mut pictures = 0u64;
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
            // Never guess where such an object ends: the loader may read it differently.
            Object::Unreadable => {
                return Err(DocError::Unreadable("a dictionary can't be read".into()));
            }
            Object::Stream(dict, start) => (dict, start),
        };
        streams += 1;
        if streams > MAX_STREAMS {
            return Err(DocError::TooMuchData);
        }
        let end = frame(bytes, &dict, start)?;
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
                pictures +=
                    chain_size(&filters[..unpacked], &bytes[start..end], MAX_PICTURE_BYTES)?;
            }
            continue;
        }
        let limit = MAX_STREAM_BYTES.min(MAX_TOTAL_BYTES - total);
        total += chain_size(&filters, &bytes[start..end], limit)?;
    }
    // The loader of an encrypted file unpacks every container the cross-reference names,
    // whatever its type, so there a picture named as one counts like any other stream.
    let encrypted = check_xref(bytes, deadline)?;
    if encrypted && total.saturating_add(pictures) > MAX_TOTAL_BYTES {
        return Err(DocError::TooMuchData);
    }
    Ok(())
}
