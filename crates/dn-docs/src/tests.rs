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
    let chunk = b"BT /F1 12 Tf 10 10 Td (a) Tj ET\n".repeat(32768);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    for _ in 0..megabytes {
        z.write_all(&chunk).unwrap();
    }
    let data = z.finish().unwrap();
    let mut stream = format!(
        "<< /Length {} /Filter /FlateDecode >>\nstream\n",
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
