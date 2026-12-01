//! Multi-file artifacts (ADR-0024 §2): the rules a version's file table must meet. Checked on
//! every write; the frame checks the same limits again before it renders.

use crate::error::{ArtifactError, Result};
use dn_core::artifact::{ArtifactFile, ArtifactType, FileBody};

/// Files one version may hold.
pub const MAX_FILES: usize = 64;
/// A version's files together, in decoded bytes (Base64 counts as the bytes it decodes to).
pub const MAX_FILES_BYTES: usize = 5 * 1024 * 1024;
/// Longest path (bytes; paths are ASCII).
pub const MAX_PATH_BYTES: usize = 200;
/// Most folders a path may go down (`a/b/c.tsx` is depth 3).
pub const MAX_PATH_DEPTH: usize = 8;
/// The entry: it `export default`s the component.
pub const ENTRY: &str = "index.tsx";

/// Extensions of text files: code, styles and data. No `.svg`: an SVG file could become a
/// document with script if the frame navigated to its `blob:` URL; inline JSX `<svg>` works.
pub const TEXT_EXTENSIONS: [&str; 9] =
    ["tsx", "ts", "jsx", "js", "css", "json", "csv", "txt", "md"];
/// Extensions of binary assets, stored as Base64: images become `blob:` URLs in the frame,
/// fonts `data:` URLs (the frame CSP allows those for each).
pub const BINARY_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "woff2"];

fn invalid(reason: String) -> ArtifactError {
    ArtifactError::InvalidFiles(reason)
}

/// The extension (lowercase) of a checked path.
fn extension(path: &str) -> &str {
    path.rsplit_once('.').map_or("", |(_, e)| e)
}

/// A path's rules: plain ASCII (letters, digits, `.`, `-`, `_`, and `/` between parts, so NFC
/// normalisation changes nothing), relative, no empty, `.` or `..` part, no part starting with
/// `.`, at most [`MAX_PATH_BYTES`] and [`MAX_PATH_DEPTH`], and a known lowercase extension.
pub fn check_path(path: &str) -> Result<()> {
    let bad = |why: &str| {
        Err(invalid(format!(
            "file path `{}`: {why}",
            path.escape_default()
        )))
    };
    if path.is_empty() || path.len() > MAX_PATH_BYTES {
        return bad(&format!("must be 1 to {MAX_PATH_BYTES} characters"));
    }
    if !path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'/'))
    {
        return bad("may use only letters a-z and A-Z, digits, `.`, `-`, `_` and `/`");
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() > MAX_PATH_DEPTH {
        return bad(&format!("is more than {MAX_PATH_DEPTH} folders deep"));
    }
    if parts.iter().any(|p| p.is_empty() || p.starts_with('.')) {
        return bad("must be relative, with no empty part and no part starting with `.` (no `..`)");
    }
    let ext = extension(path);
    if !TEXT_EXTENSIONS.contains(&ext) && !BINARY_EXTENSIONS.contains(&ext) {
        return bad(&format!(
            "needs one of the extensions {} or {}",
            TEXT_EXTENSIONS.join(", "),
            BINARY_EXTENSIONS.join(", ")
        ));
    }
    Ok(())
}

/// Decoded size of standard, padded Base64, or `None` if it isn't that.
pub fn base64_decoded_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let pad = b.iter().rev().take_while(|&&c| c == b'=').count();
    if pad > 2 {
        return None;
    }
    let body = &b[..b.len() - pad];
    if !body
        .iter()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/'))
    {
        return None;
    }
    Some(b.len() / 4 * 3 - pad)
}

/// A file's decoded size, after checking its encoding fits its extension.
fn decoded_len(f: &ArtifactFile) -> Result<usize> {
    let ext = extension(&f.path);
    match &f.body {
        FileBody::Text(t) if TEXT_EXTENSIONS.contains(&ext) => Ok(t.len()),
        FileBody::Base64(b) if BINARY_EXTENSIONS.contains(&ext) => base64_decoded_len(b)
            .ok_or_else(|| invalid(format!("file `{}` isn't valid Base64", f.path))),
        FileBody::Text(_) => Err(invalid(format!(
            "file `{}` is binary: send it as Base64",
            f.path
        ))),
        FileBody::Base64(_) => Err(invalid(format!(
            "file `{}` is text: send it as text, not Base64",
            f.path
        ))),
    }
}

/// A whole file table: React only, with [`ENTRY`], each path valid and unique ignoring case,
/// at most [`MAX_FILES`] and [`MAX_FILES_BYTES`] decoded. Refused, never cut down.
pub fn check_files(artifact_type: &ArtifactType, files: &[ArtifactFile]) -> Result<()> {
    if *artifact_type != ArtifactType::React {
        return Err(invalid(
            "only `react` artifacts can have several files".into(),
        ));
    }
    if files.len() > MAX_FILES {
        return Err(invalid(format!(
            "{} files; a version may have at most {MAX_FILES}",
            files.len()
        )));
    }
    let mut seen = std::collections::HashSet::new();
    let mut total = 0usize;
    for f in files {
        check_path(&f.path)?;
        if !seen.insert(f.path.to_ascii_lowercase()) {
            return Err(invalid(format!(
                "file `{}` is listed twice (paths ignore case)",
                f.path
            )));
        }
        total += decoded_len(f)?;
    }
    if !files.iter().any(|f| f.path == ENTRY) {
        return Err(invalid(format!(
            "a multi-file React artifact needs `{ENTRY}`, which `export default`s the component"
        )));
    }
    if total > MAX_FILES_BYTES {
        return Err(ArtifactError::TooLarge {
            what: "the files",
            max: MAX_FILES_BYTES,
            actual: total,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(path: &str, t: &str) -> ArtifactFile {
        ArtifactFile {
            path: path.into(),
            body: FileBody::Text(t.into()),
        }
    }

    #[test]
    fn paths() {
        for ok in [
            "index.tsx",
            "components/Chart.tsx",
            "data/sales-2026_q1.csv",
            "a/b/c/d/e/f/g/h.ts",
            "img/logo.png",
        ] {
            assert!(check_path(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "/index.tsx",
            "../x.ts",
            "a/../b.ts",
            "./a.ts",
            "a//b.ts",
            "a/.hidden.ts",
            ".env.ts",
            "a\\b.ts",
            "a%2e.ts",
            "café.ts",
            "caf\u{0065}\u{0301}.ts",
            "a b.ts",
            "a\u{0}.ts",
            "a\n.ts",
            "noext",
            "x.exe",
            "x.html",
            "x.TSX",
            "a/b/c/d/e/f/g/h/i.ts",
        ] {
            assert!(check_path(bad).is_err(), "{bad:?}");
        }
        assert!(check_path(&format!("{}.ts", "a".repeat(197))).is_ok());
        assert!(check_path(&format!("{}.ts", "a".repeat(198))).is_err());
    }

    #[test]
    fn base64_sizes() {
        assert_eq!(base64_decoded_len(""), Some(0));
        assert_eq!(base64_decoded_len("YQ=="), Some(1));
        assert_eq!(base64_decoded_len("YWI="), Some(2));
        assert_eq!(base64_decoded_len("YWJj"), Some(3));
        for bad in ["YQ", "YQ=", "Y===", "YW I", "YW-_", "=YWJ"] {
            assert_eq!(base64_decoded_len(bad), None, "{bad}");
        }
    }

    #[test]
    fn tables() {
        let ok = vec![
            text("index.tsx", "export default () => null;"),
            text("chart.tsx", ""),
        ];
        assert!(check_files(&ArtifactType::React, &ok).is_ok());
        assert!(check_files(&ArtifactType::Html, &ok).is_err());
        // No entry; a duplicate that differs only in case; the wrong encoding.
        assert!(check_files(&ArtifactType::React, &[text("app.tsx", "")]).is_err());
        assert!(
            check_files(
                &ArtifactType::React,
                &[
                    text("index.tsx", ""),
                    text("Chart.tsx", ""),
                    text("chart.TSX".to_lowercase().as_str(), "")
                ]
            )
            .is_err()
        );
        assert!(
            check_files(
                &ArtifactType::React,
                &[text("index.tsx", ""), text("a.png", "x")]
            )
            .is_err()
        );
        let b64 = |p: &str, s: &str| ArtifactFile {
            path: p.into(),
            body: FileBody::Base64(s.into()),
        };
        assert!(
            check_files(
                &ArtifactType::React,
                &[text("index.tsx", ""), b64("a.ts", "YQ==")]
            )
            .is_err()
        );
        assert!(
            check_files(
                &ArtifactType::React,
                &[text("index.tsx", ""), b64("a.png", "YQ==")]
            )
            .is_ok()
        );
        assert!(
            check_files(
                &ArtifactType::React,
                &[text("index.tsx", ""), b64("a.png", "no!e")]
            )
            .is_err()
        );
        // Count and decoded size limits.
        let many: Vec<_> = std::iter::once(text("index.tsx", ""))
            .chain((0..MAX_FILES).map(|i| text(&format!("f{i}.ts"), "")))
            .collect();
        assert!(check_files(&ArtifactType::React, &many).is_err());
        // 5 MB decoded is the limit, whatever the encoded size.
        let exact = "A".repeat(MAX_FILES_BYTES / 3 * 4);
        let big = [text("index.tsx", ""), b64("a.png", &exact)];
        assert_eq!(base64_decoded_len(&exact), Some(MAX_FILES_BYTES / 3 * 3));
        assert!(check_files(&ArtifactType::React, &big).is_ok());
        let over = [
            text("index.tsx", "x"),
            text("big.txt", &"x".repeat(MAX_FILES_BYTES)),
        ];
        assert!(matches!(
            check_files(&ArtifactType::React, &over),
            Err(ArtifactError::TooLarge { .. })
        ));
    }
}
