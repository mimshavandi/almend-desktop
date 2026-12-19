use super::*;
use std::io::Write;

/// A PDF whose pages each draw one line of Helvetica text (`None`: a page with no text).
fn pdf(pages: &[Option<&str>]) -> Vec<u8> {
    let mut objs: Vec<Vec<u8>> = vec![];
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 4 + 2 * i))
        .collect();
    objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objs.push(
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        )
        .into_bytes(),
    );
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
    for (i, text) in pages.iter().enumerate() {
        let content = match text {
            Some(t) => format!("BT /F1 12 Tf 72 720 Td ({t}) Tj ET"),
            None => "0 0 10 10 re f".to_string(),
        };
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>",
            5 + 2 * i
        ).into_bytes());
        objs.push(
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .into_bytes(),
        );
    }
    assemble(&objs)
}

/// The objects, numbered from 1, as a file with its cross-reference table.
fn assemble(objs: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// A one-page PDF whose content stream is `megabytes` MiB of drawing operators, deflated to a
/// few tens of kilobytes.
fn bomb(megabytes: usize) -> Vec<u8> {
    bomb_marked(megabytes, "")
}

/// [`bomb`] with `extra` in the content stream's dictionary.
fn bomb_marked(megabytes: usize, extra: &str) -> Vec<u8> {
    let chunk = b"BT /F1 12 Tf 10 10 Td (a) Tj ET\n".repeat(32768);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    for _ in 0..megabytes {
        z.write_all(&chunk).unwrap();
    }
    let data = z.finish().unwrap();
    let mut stream = format!(
        "<< {extra}/Length {} /Filter /FlateDecode >>\nstream\n",
        data.len()
    )
    .into_bytes();
    stream.extend_from_slice(&data);
    stream.extend_from_slice(b"\nendstream");
    assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>".to_vec(),
        stream,
    ])
}

fn docx(document_xml: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("word/document.xml", opts).unwrap();
    zip.write_all(document_xml.as_bytes()).unwrap();
    for (name, bytes) in extra {
        zip.start_file(*name, opts).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn body(inner: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{inner}</w:body></w:document>"#
    )
}

const LONG: &str = "The quarterly report shows revenue of 4.2 million";

#[test]
fn kinds_come_from_the_name_and_old_word_is_named() {
    assert_eq!(kind_of("a.PDF"), Some(Kind::Pdf));
    assert_eq!(kind_of("notes.docx"), Some(Kind::Docx));
    assert_eq!(kind_of("a.csv"), None);
    assert_eq!(kind_of("pdf"), None);
    assert_eq!(extract("old.DOC", b"x"), Err(DocError::OldWord));
    assert_eq!(extract("a.csv", b"x"), Err(DocError::Unsupported));
}

#[test]
fn a_pdf_gives_its_text_page_by_page() {
    let file = pdf(&[Some(LONG), Some("Second page has more words in it")]);
    let got = extract("r.pdf", &file).unwrap();
    assert_eq!(got.pages, Some(2));
    assert!(
        got.text.starts_with("[page 1]\nThe quarterly report"),
        "{}",
        got.text
    );
    assert!(
        got.text.contains("[page 2]\nSecond page has more words"),
        "{}",
        got.text
    );
    assert!(got.notes.is_empty());
}

#[test]
fn a_pdf_with_no_text_is_refused_as_scanned() {
    let file = pdf(&[None, None]);
    assert_eq!(extract("scan.pdf", &file), Err(DocError::NoText));
    // The message says why and what isn't read.
    let msg = DocError::NoText.to_string();
    assert!(
        msg.contains("scanned") && msg.contains("images of text"),
        "{msg}"
    );
}

#[test]
fn something_that_is_not_a_pdf_is_unreadable_not_a_panic() {
    for bytes in [&b""[..], b"hello", b"%PDF-1.7\n%%EOF\n", &[0u8; 64]] {
        assert!(
            matches!(extract("x.pdf", bytes), Err(DocError::Unreadable(_))),
            "{bytes:?}"
        );
    }
}

#[test]
fn corrupted_copies_of_a_pdf_never_panic_out_of_extract() {
    // The extractor panics on some of these; `extract` turns each into an error or a result.
    let original = pdf(&[Some(LONG), Some("Second page has more words in it")]);
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let (mut errors, mut texts) = (0, 0);
    for round in 0..200usize {
        let mut b = original.clone();
        for _ in 0..1 + round % 30 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let i = 16 + (x as usize) % (b.len() - 16);
            b[i] = (x >> 32) as u8;
        }
        if round % 5 == 0 {
            b.truncate(b.len() * 3 / 4);
        }
        match extract("x.pdf", &b) {
            Ok(_) => texts += 1,
            Err(_) => errors += 1,
        }
    }
    assert_eq!(errors + texts, 200);
}

#[test]
fn a_small_file_that_unpacks_to_a_huge_stream_is_refused_before_it_is_read() {
    // 64 MiB of page content in about 64 KB. Extracting it would take about 6 GB.
    let file = bomb(64);
    assert!(file.len() < 200 * 1024, "{}", file.len());
    let start = std::time::Instant::now();
    assert_eq!(extract("bomb.pdf", &file), Err(DocError::TooMuchData));
    assert!(start.elapsed() < std::time::Duration::from_secs(10));
}

#[test]
fn an_object_stream_that_unpacks_huge_is_refused_before_the_file_is_loaded() {
    // Loading a PDF unpacks its object streams. 100 MiB of blanks in about 100 KB would
    // otherwise be held in memory whole.
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(b"5 0 <<>>").unwrap();
    let blanks = vec![b' '; 1 << 20];
    for _ in 0..100 {
        z.write_all(&blanks).unwrap();
    }
    let data = z.finish().unwrap();
    let mut stream = format!(
        "<< /Type /ObjStm /N 1 /First 4 /Length {} /Filter /FlateDecode >>\nstream\n",
        data.len()
    )
    .into_bytes();
    stream.extend_from_slice(&data);
    stream.extend_from_slice(b"\nendstream");
    let file = assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
        stream,
    ]);
    assert!(file.len() < 300 * 1024, "{}", file.len());
    assert_eq!(extract("bomb.pdf", &file), Err(DocError::TooMuchData));
}

#[test]
fn an_object_stream_with_an_odd_zlib_header_is_counted_too() {
    // The loader unpacks data with a wrong header as raw deflate after two bytes, so the
    // first byte can't decide whether a stream is looked at.
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(b"5 0 <<>>").unwrap();
    let blanks = vec![b' '; 1 << 20];
    for _ in 0..100 {
        z.write_all(&blanks).unwrap();
    }
    let mut data = vec![0x58, 0x00];
    data.extend(z.finish().unwrap());
    let mut stream = format!(
        "<< /Type /ObjStm /N 1 /First 4 /Length {} /Filter /FlateDecode >>\nstream\n",
        data.len()
    )
    .into_bytes();
    stream.extend_from_slice(&data);
    stream.extend_from_slice(b"\nendstream");
    let file = assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
        stream,
    ]);
    assert_eq!(extract("bomb.pdf", &file), Err(DocError::TooMuchData));
}

#[test]
fn page_content_that_calls_itself_an_image_still_counts_as_content() {
    // The picture exemption is for pictures: a page's own stream marked /Subtype /Image
    // must meet the page-content limit (4 MiB), though the raw check passes it as a picture.
    let file = bomb_marked(20, "/Subtype /Image ");
    assert_eq!(extract("bomb.pdf", &file), Err(DocError::TooMuchData));
}

#[test]
fn a_pdf_of_a_modest_stream_size_is_read() {
    // 1 MiB of operators is well under the cap.
    let got = extract("big.pdf", &bomb(1)).unwrap();
    assert!(got.text.contains("aaaa"));
}

#[test]
fn too_many_pages_are_refused_by_name() {
    let pages: Vec<Option<&str>> = (0..=MAX_PAGES).map(|_| Some(LONG)).collect();
    assert_eq!(
        extract("long.pdf", &pdf(&pages)),
        Err(DocError::TooManyPages(MAX_PAGES + 1))
    );
}

#[test]
fn a_file_over_the_size_limit_is_refused_before_it_is_opened() {
    let big = vec![b'%'; MAX_FILE_BYTES + 1];
    assert_eq!(extract("a.pdf", &big), Err(DocError::TooLarge));
    assert_eq!(extract("a.docx", &big), Err(DocError::TooLarge));
}

#[test]
fn a_password_protected_pdf_is_named() {
    use pdf_extract::{Document, EncryptionState, EncryptionVersion, Permissions};
    let mut doc = Document::load_mem(&pdf(&[Some(LONG)])).unwrap();
    doc.trailer.set(
        "ID",
        pdf_extract::Object::Array(vec![
            pdf_extract::Object::string_literal("0123456789abcdef"),
            pdf_extract::Object::string_literal("0123456789abcdef"),
        ]),
    );
    let version = EncryptionVersion::V2 {
        document: &doc,
        owner_password: "owner",
        user_password: "user",
        key_length: 128,
        permissions: Permissions::all(),
    };
    let state = EncryptionState::try_from(version).unwrap();
    doc.encrypt(&state).unwrap();
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    assert_eq!(extract("secret.pdf", &bytes), Err(DocError::Encrypted));
}

#[test]
fn a_docx_gives_paragraphs_tabs_and_table_cells() {
    let xml = body(
        r#"<w:p><w:r><w:t>Quarterly report</w:t></w:r></w:p>
        <w:p><w:r><w:t xml:space="preserve">Revenue &amp; costs</w:t><w:tab/><w:t>4.2 million</w:t></w:r></w:p>
        <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Region</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Revenue</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:tc><w:p><w:r><w:t>North</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>100</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let got = extract("r.docx", &docx(&xml, &[])).unwrap();
    assert_eq!(got.pages, None);
    assert!(
        got.text
            .starts_with("Quarterly report\nRevenue & costs\t4.2 million\n"),
        "{}",
        got.text
    );
    assert!(
        got.text.contains("Region\t\nRevenue") || got.text.contains("Region"),
        "{}",
        got.text
    );
    assert!(
        got.text.contains("North") && got.text.contains("100"),
        "{}",
        got.text
    );
}

#[test]
fn tracked_deletions_are_left_out_and_insertions_kept() {
    let xml = body(
        r#"<w:p><w:r><w:t>The revenue was </w:t></w:r><w:del><w:r><w:delText>3 million</w:delText></w:r></w:del><w:ins><w:r><w:t>4.2 million this quarter</w:t></w:r></w:ins></w:p>"#,
    );
    let got = extract("r.docx", &docx(&xml, &[])).unwrap();
    assert!(
        got.text
            .contains("The revenue was 4.2 million this quarter"),
        "{}",
        got.text
    );
    assert!(!got.text.contains("3 million"));
}

#[test]
fn a_docx_with_pictures_says_they_are_not_read() {
    let xml = body(&format!("<w:p><w:r><w:t>{LONG}</w:t></w:r></w:p>"));
    let got = extract("r.docx", &docx(&xml, &[("word/media/image1.png", b"png")])).unwrap();
    assert_eq!(got.notes, vec![Note::ImagesNotRead]);
}

#[test]
fn a_docx_that_declares_an_entity_does_not_expand_it() {
    let xml = format!(
        r#"<?xml version="1.0"?><!DOCTYPE d [<!ENTITY x SYSTEM "file:///etc/passwd">]><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>{LONG} &x;</w:t></w:r></w:p></w:body></w:document>"#
    );
    // Refused, not read: the unknown entity is an error, and nothing was fetched.
    assert!(matches!(
        extract("x.docx", &docx(&xml, &[])),
        Err(DocError::Unreadable(_))
    ));
}

#[test]
fn a_zip_that_is_not_a_docx_is_unreadable_and_an_ole_file_is_password_protected() {
    assert!(matches!(
        extract("x.docx", b"not a zip at all"),
        Err(DocError::Unreadable(_))
    ));
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("other.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"x").unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    assert!(matches!(
        extract("x.docx", &bytes),
        Err(DocError::Unreadable(_))
    ));
    let mut ole = vec![0xD0, 0xCF, 0x11, 0xE0];
    ole.extend_from_slice(&[0; 64]);
    assert_eq!(extract("x.docx", &ole), Err(DocError::Encrypted));
}

#[test]
fn a_document_xml_that_unpacks_huge_is_refused() {
    let big =
        "<w:p><w:r><w:t>aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</w:t></w:r></w:p>".repeat(1024 * 1024);
    // About 60 MiB of XML in a small zip.
    let file = docx(&body(&big), &[]);
    assert!(file.len() < 2 * 1024 * 1024, "{}", file.len());
    assert_eq!(extract("bomb.docx", &file), Err(DocError::TooMuchData));
}

#[test]
fn text_is_folded_and_cleaned() {
    let t = tidy("ﬁnancial oﬃce ﬂow \u{2F08}\u{2F08}\n\n\n\nnext\u{0}line   \n");
    assert_eq!(t, "financial office flow 人人\n\nnextline");
}

#[test]
fn right_to_left_text_gets_a_note() {
    // The Persian is what the extractor gave for a real PDF, which is in the wrong order.
    assert!(has_right_to_left("هنلااس شرازگ"));
    assert!(!has_right_to_left("plain text"));
    assert_eq!(
        Note::RightToLeft.to_string(),
        "Right-to-left text in a PDF may come out in the wrong order."
    );
    assert_eq!(
        Note::PagesSkipped(1).to_string(),
        "1 page couldn't be read and is left out."
    );
    assert_eq!(
        Note::PagesSkipped(3).to_string(),
        "3 pages couldn't be read and are left out."
    );
}

#[test]
fn a_read_that_takes_too_long_is_given_up_on() {
    use std::time::Duration;
    static ROOM: Slots = Slots {
        live: AtomicUsize::new(0),
        most: 8,
        wait: Duration::ZERO,
    };
    let slow = within(Duration::from_millis(50), &ROOM, || {
        std::thread::sleep(Duration::from_secs(2));
        Ok(())
    });
    assert_eq!(slow, Err(DocError::TooSlow));
    assert_eq!(within(Duration::from_secs(5), &ROOM, || Ok(7)), Ok(7));
    // A read that panics outside the guards is damaged, not a hang or a crash.
    let boom: Result<(), DocError> = within(Duration::from_secs(5), &ROOM, || panic!("boom"));
    assert!(matches!(boom, Err(DocError::Unreadable(_))));
}

#[test]
fn reads_given_up_on_still_count_against_the_limit_on_live_threads() {
    use std::sync::mpsc;
    use std::time::Duration;
    static TWO: Slots = Slots {
        live: AtomicUsize::new(0),
        most: 2,
        wait: Duration::from_millis(30),
    };
    let (release, hold) = mpsc::channel::<()>();
    let hold = std::sync::Arc::new(std::sync::Mutex::new(hold));
    // Two reads that are given up on after 20 ms but keep running.
    for _ in 0..2 {
        let hold = hold.clone();
        let r = within(Duration::from_millis(20), &TWO, move || {
            let _ = hold.lock().unwrap().recv();
            Ok(())
        });
        assert_eq!(r, Err(DocError::TooSlow));
    }
    assert_eq!(
        within(Duration::from_secs(5), &TWO, || Ok(1)),
        Err(DocError::Busy)
    );
    // Let them end: the room comes back.
    drop(release);
    let start = std::time::Instant::now();
    loop {
        match within(Duration::from_secs(5), &TWO, || Ok(1)) {
            Ok(1) => break,
            Err(DocError::Busy) if start.elapsed() < Duration::from_secs(10) => {
                std::thread::sleep(Duration::from_millis(20));
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_read_past_its_deadline_stops_in_its_own_loops() {
    let past = Instant::now() - Duration::from_secs(1);
    assert_eq!(
        read("a.pdf", &pdf(&[Some(LONG)]), past),
        Err(DocError::TooSlow)
    );
    let paragraphs = "<w:p><w:r><w:t>words</w:t></w:r></w:p>".repeat(5000);
    assert_eq!(
        read("a.docx", &docx(&body(&paragraphs), &[]), past),
        Err(DocError::TooSlow)
    );
}

#[test]
fn a_docx_with_a_flood_of_entries_is_refused() {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    zip.start_file("word/document.xml", opts).unwrap();
    zip.write_all(body("<w:p><w:r><w:t>hello</w:t></w:r></w:p>").as_bytes())
        .unwrap();
    for i in 0..10_001 {
        zip.start_file(format!("x/{i}"), opts).unwrap();
    }
    let file = zip.finish().unwrap().into_inner();
    assert_eq!(extract("many.docx", &file), Err(DocError::TooMuchData));
}

/// ASCII85 of `data` (the reverse of the reader's decoder, for building test files).
fn ascii85_encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in data.chunks(4) {
        let mut b = [0u8; 4];
        b[..chunk.len()].copy_from_slice(chunk);
        let mut v = u32::from_be_bytes(b);
        let mut digits = [0u8; 5];
        for d in digits.iter_mut().rev() {
            *d = (v % 85) as u8 + b'!';
            v /= 85;
        }
        out.extend_from_slice(&digits[..chunk.len() + 1]);
    }
    out.extend_from_slice(b"~>");
    out
}

#[test]
fn a_page_packed_with_ascii85_and_flate_is_read_not_refused() {
    // Writers such as ReportLab pack content as [/ASCII85Decode /FlateDecode]; a second
    // filter must not be charged at the best possible zlib ratio.
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    // Enough varied text that the packed form is over 8 KB: charged at 1032 times its size,
    // that would pass the 4 MiB page-content limit.
    let mut seed = 12345u32;
    let mut page = String::from(
        "BT /F1 12 Tf 72 720 Td (The quarterly report shows revenue of 4.2 million) Tj ET\n",
    );
    while page.len() < 60_000 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        page.push_str(&format!(
            "BT 10 10 Td ({:08x}{:08x}) Tj ET\n",
            seed,
            seed.rotate_left(7)
        ));
    }
    z.write_all(page.as_bytes()).unwrap();
    let data = ascii85_encode(&z.finish().unwrap());
    assert!(data.len() as u64 * 1032 > 4 * 1024 * 1024, "{}", data.len());
    let mut stream = format!(
        "<< /Length {} /Filter [/ASCII85Decode /FlateDecode] >>\nstream\n",
        data.len()
    )
    .into_bytes();
    stream.extend_from_slice(&data);
    stream.extend_from_slice(b"\nendstream");
    let file = assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>".to_vec(),
        stream,
    ]);
    let got = extract("report.pdf", &file).unwrap();
    assert!(got.text.contains("quarterly report"), "{}", got.text);
}

#[test]
fn ascii85_and_hex_decode_as_the_pdf_spec_says() {
    assert_eq!(
        pdf::ascii85(b"87cURD]i,\"Ebo80~>"),
        b"Hello World!".to_vec()
    );
    assert_eq!(pdf::ascii85(b"z~>"), vec![0; 4]);
    assert_eq!(pdf::ascii_hex(b"48 65 6C6c 6F>"), b"Hello".to_vec());
    assert_eq!(pdf::ascii_hex(b"7>"), vec![0x70]);
    assert_eq!(
        ascii85_encode(b"Hello World!"),
        b"87cURD]i,\"Ebo80~>".to_vec()
    );
}

/// A one-page PDF whose content stream is `data` under `filter` (a name like `/RunLengthDecode`).
fn page_with_stream(filter: &str, data: &[u8]) -> Vec<u8> {
    let mut stream =
        format!("<< /Length {} /Filter {filter} >>\nstream\n", data.len()).into_bytes();
    stream.extend_from_slice(data);
    stream.extend_from_slice(b"\nendstream");
    assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>".to_vec(),
        stream,
    ])
}

#[test]
fn a_run_length_stream_that_would_unpack_far_beyond_its_size_is_refused() {
    // Each pair of bytes (129, x) stands for 128 copies of x: 64 to 1. 1 MiB is 64 MiB.
    let data: Vec<u8> = std::iter::repeat_n([129u8, b' '], 512 * 1024)
        .flatten()
        .collect();
    let file = page_with_stream("/RunLengthDecode", &data);
    assert_eq!(extract("rl.pdf", &file), Err(DocError::TooMuchData));
}

#[test]
fn a_page_stream_with_a_filter_that_cannot_be_sized_is_refused() {
    let file = page_with_stream(
        "/JBIG2Decode",
        b"BT /F1 12 Tf 72 720 Td (hello there world) Tj ET",
    );
    assert_eq!(extract("odd.pdf", &file), Err(DocError::TooMuchData));
}

#[test]
fn a_file_with_a_flood_of_tiny_streams_is_refused() {
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
    ];
    objs.extend((0..50_100).map(|_| b"<< /Length 1 >>\nstream\n \nendstream".to_vec()));
    assert_eq!(
        extract("flood.pdf", &assemble(&objs)),
        Err(DocError::TooMuchData)
    );
}

/// A file whose object stream is `data` under `/Filter filter`, to be unpacked on loading.
fn object_stream_file(filter: &str, data: &[u8]) -> Vec<u8> {
    let mut stream = format!(
        "<< /Type /ObjStm /N 1 /First 4 /Length {} /Filter {filter} >>\nstream\n",
        data.len()
    )
    .into_bytes();
    stream.extend_from_slice(data);
    stream.extend_from_slice(b"\nendstream");
    assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
        stream,
    ])
}

/// `5 0 <<>>` followed by 100 MiB of blanks, deflated to about 100 KB.
fn blanks_zlib() -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(b"5 0 <<>>").unwrap();
    let blanks = vec![b' '; 1 << 20];
    for _ in 0..100 {
        z.write_all(&blanks).unwrap();
    }
    z.finish().unwrap()
}

#[test]
fn an_object_stream_packed_with_ascii85_then_flate_is_sized_whole() {
    // [/ASCII85Decode /FlateDecode] on an object stream: about 125 KB that the loader
    // unpacks to 100 MiB.
    let data = ascii85_encode(&blanks_zlib());
    let file = object_stream_file("[/ASCII85Decode /FlateDecode]", &data);
    assert!(file.len() < 300 * 1024, "{}", file.len());
    assert_eq!(extract("bomb.pdf", &file), Err(DocError::TooMuchData));
}

#[test]
fn an_object_stream_packed_with_ascii_hex_then_flate_is_sized_whole() {
    let hex: String = blanks_zlib().iter().map(|b| format!("{b:02x}")).collect();
    let file = object_stream_file("[/ASCIIHexDecode /FlateDecode]", hex.as_bytes());
    assert_eq!(extract("bomb.pdf", &file), Err(DocError::TooMuchData));
}

#[test]
fn an_object_stream_packed_with_lzw_or_run_length_is_sized_at_its_best_ratio() {
    // 8 KB of LZW could be 16 MiB or more (a code can repeat an entry thousands of bytes long).
    let lzw: Vec<u8> = (0..8192u32).map(|i| (i * 7 + 3) as u8).collect();
    assert_eq!(
        extract("lzw.pdf", &object_stream_file("/LZWDecode", &lzw)),
        Err(DocError::TooMuchData)
    );
    // (129, x) is 128 copies of x: 1 MiB of pairs is 64 MiB.
    let rl: Vec<u8> = std::iter::repeat_n([129u8, b' '], 512 * 1024)
        .flatten()
        .collect();
    assert_eq!(
        extract("rl.pdf", &object_stream_file("/RunLengthDecode", &rl)),
        Err(DocError::TooMuchData)
    );
    // A filter that can't be sized is refused, as for page content.
    assert_eq!(
        extract("odd.pdf", &object_stream_file("/JBIG2Decode", b"abcd")),
        Err(DocError::TooMuchData)
    );
}

#[test]
fn a_stream_is_framed_by_its_length_not_by_the_word_endstream() {
    // A stored deflate block that holds the bytes "endstream", then the bomb. Cutting the data
    // at the first "endstream" would size only the stored block.
    let mut deflated = vec![0x78, 0x9c];
    let junk = b"junk endstream junk";
    deflated.push(0); // a stored block that isn't the last
    deflated.extend_from_slice(&(junk.len() as u16).to_le_bytes());
    deflated.extend_from_slice(&(!(junk.len() as u16)).to_le_bytes());
    deflated.extend_from_slice(junk);
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    let blanks = vec![b' '; 1 << 20];
    for _ in 0..100 {
        z.write_all(&blanks).unwrap();
    }
    deflated.extend(z.finish().unwrap());
    deflated.extend_from_slice(&[0; 4]);
    let file = object_stream_file("/FlateDecode", &deflated);
    assert!(
        file.windows(9).filter(|w| *w == b"endstream").count() >= 2,
        "the data holds the word"
    );
    assert_eq!(extract("bomb.pdf", &file), Err(DocError::TooMuchData));
}

#[test]
fn a_stream_with_no_usable_length_is_refused() {
    let content = "BT /F1 12 Tf 72 720 Td (The quarterly report shows revenue) Tj ET";
    let page = |dict: &str| {
        assemble(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>".to_vec(),
            format!("<< {dict} >>\nstream\n{content}\nendstream").into_bytes(),
        ])
    };
    let unreadable = |f: Vec<u8>| matches!(extract("a.pdf", &f), Err(DocError::Unreadable(_)));
    assert!(unreadable(page("")), "missing");
    assert!(unreadable(page("/Length 7")), "too short for its data");
    assert!(unreadable(page("/Length 9999")), "past the end of the file");
    assert!(unreadable(page("/Length 99 0 R")), "points at nothing");
    assert!(unreadable(page("/Length -5")), "negative");
    // The right length is read.
    let ok = extract("a.pdf", &page(&format!("/Length {}", content.len()))).unwrap();
    assert!(ok.text.contains("quarterly report"), "{}", ok.text);
}

#[test]
fn an_indirect_length_is_refused() {
    // The loader resolves it through the cross-reference table, which can name another object
    // than the text suggests.
    let content = "BT /F1 12 Tf 72 720 Td (The quarterly report shows revenue) Tj ET";
    let file = assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>".to_vec(),
        format!("<< /Length 6 0 R >>\nstream\n{content}\nendstream").into_bytes(),
        content.len().to_string().into_bytes(),
    ]);
    assert!(matches!(
        extract("a.pdf", &file),
        Err(DocError::Unreadable(_))
    ));
}

#[test]
fn an_object_stream_hidden_in_another_streams_data_is_found() {
    // A cross-reference table can point into the data of a stream, so every `obj` in the file
    // is looked at, not only the ones outside streams.
    let inner = {
        let data = blanks_zlib();
        let mut o = format!(
            "9 0 obj\n<< /Type /ObjStm /N 1 /First 4 /Length {} /Filter /FlateDecode >>\nstream\n",
            data.len()
        )
        .into_bytes();
        o.extend(data);
        o.extend_from_slice(b"\nendstream\nendobj\n");
        o
    };
    let mut outer = format!("<< /Length {} >>\nstream\n", inner.len()).into_bytes();
    outer.extend(inner);
    outer.extend_from_slice(b"\nendstream");
    let file = assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
        outer,
    ]);
    assert_eq!(extract("bomb.pdf", &file), Err(DocError::TooMuchData));
}

#[test]
fn a_bomb_with_a_broken_checksum_still_counts() {
    // The loader keeps what a broken zlib stream gave before it broke; so must the count.
    let mut file = bomb(8);
    let end = file.windows(10).position(|w| w == b"\nendstream").unwrap();
    file[end - 4..end].copy_from_slice(&[0; 4]);
    // 8 MiB passes the raw check (16 MiB) and fails the page-content limit (4 MiB).
    assert_eq!(extract("bomb.pdf", &file), Err(DocError::TooMuchData));
}

/// A file with `object` as object 3 (an object stream's dictionary and data, as written),
/// after a catalog and an empty page tree.
fn with_object_three(object: &[u8]) -> Vec<u8> {
    assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
        object.to_vec(),
    ])
}

fn objstm_object(gap_before_dict: usize, gap_before_stream: usize) -> Vec<u8> {
    let data = blanks_zlib();
    let mut o = " ".repeat(gap_before_dict).into_bytes();
    o.extend_from_slice(
        format!(
            "<< /Type /ObjStm /N 1 /First 4 /Length {} /Filter /FlateDecode >>{}\nstream\n",
            data.len(),
            " ".repeat(gap_before_stream)
        )
        .as_bytes(),
    );
    o.extend(data);
    o.extend_from_slice(b"\nendstream");
    o
}

#[test]
fn white_space_does_not_hide_a_stream_from_the_scan() {
    // The loader allows any amount of white space between the parts; so does the scan.
    for (before, between) in [(70_000, 0), (0, 70_000), (200_000, 200_000)] {
        let file = with_object_three(&objstm_object(before, between));
        assert_eq!(
            extract("bomb.pdf", &file),
            Err(DocError::TooMuchData),
            "{before} {between}"
        );
    }
}

#[test]
fn a_picture_that_unpacks_far_beyond_its_size_is_refused_but_a_modest_one_is_read() {
    // Any stream a cross-reference entry names as a container is unpacked by the loader,
    // pictures included.
    let picture = |megabytes: usize| {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        let blanks = vec![0u8; 1 << 20];
        for _ in 0..megabytes {
            z.write_all(&blanks).unwrap();
        }
        let data = z.finish().unwrap();
        let mut o = format!(
            "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /Length {} /Filter /FlateDecode >>\nstream\n",
            data.len()
        )
        .into_bytes();
        o.extend(data);
        o.extend_from_slice(b"\nendstream");
        o
    };
    assert_eq!(
        extract("bomb.pdf", &with_object_three(&picture(100))),
        Err(DocError::TooMuchData)
    );
    // A readable page next to a 20 MiB picture (over the 16 MiB of other streams): fine.
    let mut file_objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>".to_vec(),
    ];
    let content = "BT /F1 12 Tf 72 720 Td (The quarterly report shows revenue) Tj ET";
    file_objs.push(
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
        .into_bytes(),
    );
    file_objs.push(picture(20));
    let file = assemble(&file_objs);
    let got = extract("fig.pdf", &file).unwrap();
    assert!(got.text.contains("quarterly report"), "{}", got.text);
    // The loader of an encrypted file unpacks every container the cross-reference names,
    // whatever its type, so there the same picture counts towards the 16 MiB in all.
    let mut marked = file.clone();
    let at = marked
        .windows(14)
        .rposition(|w| w == b"/Root 1 0 R >>")
        .unwrap();
    marked.splice(at + 12..at + 12, b" /Encrypt 99 0 R".iter().copied());
    assert_ne!(marked, file);
    assert_eq!(extract("fig.pdf", &marked), Err(DocError::TooMuchData));
}

/// [`assemble`] with the cross-reference offset of object `number` (from 1) replaced by
/// `offset_of(its real offset, the file so far)`.
fn assemble_with_offset(
    objs: &[Vec<u8>],
    number: usize,
    offset_of: impl Fn(usize, &[u8]) -> usize,
) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    offsets[number - 1] = offset_of(offsets[number - 1], &out);
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn a_page_and_filler(count: usize) -> Vec<Vec<u8>> {
    let content = "BT /F1 12 Tf 72 720 Td (The quarterly report shows revenue) Tj ET";
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>".to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
    ];
    while objs.len() < count {
        objs.push(b"<< >>".to_vec());
    }
    objs
}

#[test]
fn a_cross_reference_entry_must_point_at_a_whole_object_header() {
    let objs = a_page_and_filler(17);
    // Right: read.
    assert!(extract("a.pdf", &assemble_with_offset(&objs, 7, |o, _| o)).is_ok());
    // Object 7 placed at the `7` inside `17 0 obj`.
    let spoof = assemble_with_offset(&objs, 7, |_, file| {
        let at = file.windows(8).position(|w| w == b"17 0 obj").unwrap();
        at + 1
    });
    assert_eq!(
        extract("a.pdf", &spoof),
        Err(DocError::Unreadable(
            "its cross-reference table doesn't match its objects".into()
        ))
    );
    // Object 7 placed at the header of object 8, or in the middle of its own.
    for shift in [1usize, 3] {
        let f = assemble_with_offset(&objs, 7, |o, _| o + shift);
        assert!(
            matches!(extract("a.pdf", &f), Err(DocError::Unreadable(_))),
            "{shift}"
        );
    }
    let at_next = assemble_with_offset(&objs, 7, |_, file| {
        file.windows(7).position(|w| w == b"8 0 obj").unwrap()
    });
    assert!(matches!(
        extract("a.pdf", &at_next),
        Err(DocError::Unreadable(_))
    ));
}

/// A file whose cross-reference is a stream (object 6, no filter): entries `1 offset 0`.
fn with_xref_stream(spoof_object_three_at_its_own_digit_suffix: bool) -> Vec<u8> {
    let mut objs = a_page_and_filler(13);
    objs.push(Vec::new()); // object 14: the stream, written below
    let mut out = b"%PDF-1.5\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objs.iter().enumerate().take(13) {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    if spoof_object_three_at_its_own_digit_suffix {
        // Object 3 at the `3` inside `13 0 obj`.
        offsets[2] = offsets[12] + 1;
    }
    let me = out.len();
    offsets.push(me);
    let mut data = vec![0u8, 0, 0, 0, 0, 0xff, 0xff];
    for o in &offsets {
        data.push(1);
        data.extend_from_slice(&(*o as u32).to_be_bytes());
        data.extend_from_slice(&[0, 0]);
    }
    out.extend_from_slice(
        format!(
            "14 0 obj\n<< /Type /XRef /Size 15 /W [1 4 2] /Root 1 0 R /Length {} >>\nstream\n",
            data.len()
        )
        .as_bytes(),
    );
    out.extend(data);
    out.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{me}\n%%EOF\n").as_bytes());
    out
}

#[test]
fn a_cross_reference_stream_is_checked_the_same_way() {
    let got = extract("a.pdf", &with_xref_stream(false)).unwrap();
    assert!(got.text.contains("quarterly report"), "{}", got.text);
    assert_eq!(
        extract("a.pdf", &with_xref_stream(true)),
        Err(DocError::Unreadable(
            "its cross-reference table doesn't match its objects".into()
        ))
    );
}

/// An object stream that unpacks to `mb` MiB, with `dict_extra` in its dictionary.
fn objstm_bomb(dict_extra: &str, mb: usize) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(b"5 0 <<>>").unwrap();
    let blanks = vec![b' '; 1 << 20];
    for _ in 0..mb {
        z.write_all(&blanks).unwrap();
    }
    let data = z.finish().unwrap();
    let mut s = format!(
        "<< /Type /ObjStm /N 1 /First 4 {dict_extra} /Length {} /Filter /FlateDecode >>\nstream\n",
        data.len()
    )
    .into_bytes();
    s.extend(&data);
    s.extend(b"\nendstream");
    assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
        s,
    ])
}

#[test]
fn a_dictionary_the_scan_cannot_read_refuses_the_file_whatever_follows() {
    // `[1-2]` is two numbers to the loader and nothing to the scan, and `(endobj)` in a string
    // must not end the object early. Refused before loading (an unpacked bomb would end in
    // "it has no pages").
    for extra in ["", "/A [1-2]", "/A [1-2] /B (endobj)"] {
        let got = extract("a.pdf", &objstm_bomb(extra, 40));
        assert!(
            matches!(&got, Err(DocError::TooMuchData | DocError::Unreadable(_))),
            "{extra}: {got:?}"
        );
        assert_ne!(
            got,
            Err(DocError::Unreadable("it has no pages".into())),
            "{extra}"
        );
    }
}

#[test]
fn an_object_header_hidden_by_a_digit_suffix_is_refused_before_loading() {
    // Object 7 is placed at the `7` inside `17 0 obj`, whose length says something else than
    // the `7 0 obj` the loader reads there, and object 3 takes its `/Length` from it.
    let data = blanks_zlib();
    let mut objs: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec(),
    ];
    let mut o3 =
        b"<< /Type /ObjStm /N 1 /First 4 /Length 7 0 R /Filter /FlateDecode >>\nstream\n".to_vec();
    o3.extend(&data);
    o3.extend_from_slice(b"\nendstream");
    objs.push(o3);
    for _ in 4..=6 {
        objs.push(b"<< >>".to_vec());
    }
    objs.push(b"15".to_vec());
    for _ in 8..=16 {
        objs.push(b"<< >>".to_vec());
    }
    objs.push(data.len().to_string().into_bytes());
    let file = assemble_with_offset(&objs, 7, |_, file| {
        file.windows(8).position(|w| w == b"17 0 obj").unwrap() + 1
    });
    let got = extract("a.pdf", &file);
    assert!(
        matches!(&got, Err(DocError::Unreadable(m)) if m != "it has no pages"),
        "{got:?}"
    );
}

#[test]
fn the_last_startxref_is_the_one_checked_and_offsets_count_from_the_header() {
    let objs = a_page_and_filler(6);
    let good = assemble_with_offset(&objs, 4, |o, _| o);
    // Junk before `%PDF-`: the loader counts offsets from the header, and so must the check.
    let mut junk = b"junk before the header\n".to_vec();
    junk.extend(&good);
    assert!(extract("a.pdf", &junk).is_ok());
    // A later `startxref` at a place that isn't a cross-reference section is the one the
    // loader would use, so it is the one that decides.
    let mut later = good.clone();
    later.extend_from_slice(b"startxref\n5\n%%EOF\n");
    assert_eq!(
        extract("a.pdf", &later),
        Err(DocError::Unreadable("it's damaged or isn't a PDF".into()))
    );
}

#[test]
fn a_predictor_row_as_wide_as_memory_is_refused() {
    // 5 bytes of data: the loader would still allocate two rows of 2 GB for the predictor.
    let o = b"<< /Type /ObjStm /N 1 /First 4 /Length 5 /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 2000000000 >> >>\nstream\nabcde\nendstream";
    assert_eq!(
        extract("wide.pdf", &with_object_three(o)),
        Err(DocError::TooMuchData)
    );
}
