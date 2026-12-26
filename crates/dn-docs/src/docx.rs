//! DOCX text: `word/document.xml` out of the zip, paragraphs and table cells in order.
//!
//! The XML is read as events and no entity beyond the five predefined ones and character
//! references is expanded, so a document type declaration can't pull in anything. Tracked
//! deletions (`w:delText`) are left out and insertions kept, as Word shows the document with
//! changes accepted.

use crate::{DocError, Extracted, MAX_TEXT_BYTES, Note, late};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::io::Read;
use std::time::Instant;

/// Most `word/document.xml` may unpack to (a document's body is far smaller).
const MAX_XML_BYTES: u64 = 32 * 1024 * 1024;
/// Most files a DOCX may hold (a real one has dozens).
const MAX_ENTRIES: usize = 10_000;

fn damaged() -> DocError {
    DocError::Unreadable("it's damaged or isn't a Word file".into())
}

pub(crate) fn extract(bytes: &[u8], deadline: Instant) -> Result<Extracted, DocError> {
    // An old password-protected file is an OLE container, not a zip.
    if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Err(DocError::Encrypted);
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| damaged())?;
    if zip.len() > MAX_ENTRIES {
        return Err(DocError::TooMuchData);
    }
    let has_images = (0..zip.len()).any(|i| {
        zip.name_for_index(i)
            .is_some_and(|n| n.is_ok_and(|n| n.starts_with("word/media/")))
    });
    let xml = {
        let entry = zip.by_name("word/document.xml").map_err(|_| damaged())?;
        if entry.size() > MAX_XML_BYTES {
            return Err(DocError::TooMuchData);
        }
        let mut xml = Vec::new();
        // The declared size can lie: read with a cap too.
        entry
            .take(MAX_XML_BYTES + 1)
            .read_to_end(&mut xml)
            .map_err(|_| damaged())?;
        if xml.len() as u64 > MAX_XML_BYTES {
            return Err(DocError::TooMuchData);
        }
        xml
    };
    let text = body_text(&xml, deadline)?;
    Ok(Extracted {
        text,
        pages: None,
        notes: if has_images {
            vec![Note::ImagesNotRead]
        } else {
            Vec::new()
        },
    })
}

fn body_text(xml: &[u8], deadline: Instant) -> Result<String, DocError> {
    let mut reader = Reader::from_reader(xml);
    let mut text = String::new();
    // Inside a `w:t` (and not a `w:delText`): its characters are text.
    let mut in_text = false;
    let mut events = 0u32;
    loop {
        events += 1;
        if events.is_multiple_of(4096) {
            late(deadline)?;
        }
        match reader.read_event().map_err(|_| damaged())? {
            Event::Start(e) => match e.local_name().as_ref() {
                "t" => in_text = true,
                "tab" => text.push('\t'),
                "br" | "cr" => text.push('\n'),
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                "tab" => text.push('\t'),
                "br" | "cr" => text.push('\n'),
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "t" => in_text = false,
                // A paragraph ends a line; a cell ends with a tab, a row with a line.
                "p" => text.push('\n'),
                "tc" => text.push('\t'),
                "tr" => text.push('\n'),
                _ => {}
            },
            Event::Text(t) if in_text => text.push_str(&t.xml10_content()),
            Event::GeneralRef(r) if in_text => push_reference(&r, &mut text)?,
            Event::Eof => break,
            _ => {}
        }
        if text.len() > MAX_TEXT_BYTES * 2 {
            return Err(DocError::TooLong);
        }
    }
    Ok(text)
}

/// `&amp;` and its four predefined kin, and `&#38;` / `&#x26;`; anything else is an error.
fn push_reference(r: &quick_xml::events::BytesRef<'_>, out: &mut String) -> Result<(), DocError> {
    match r.as_ref() {
        "amp" => out.push('&'),
        "lt" => out.push('<'),
        "gt" => out.push('>'),
        "quot" => out.push('"'),
        "apos" => out.push('\''),
        _ => match r.resolve_char_ref().map_err(|_| damaged())? {
            Some(c) => out.push(c),
            None => return Err(damaged()),
        },
    }
    Ok(())
}
