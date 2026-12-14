//! Images in typed documents (ADR-0024 Amendment A, A.2): every image is checked, decoded,
//! downscaled and **re-encoded** at store time, whoever supplied it (a model, an import, a paste).
//! The original bytes are never stored. Re-encoding from pixels drops metadata (GPS positions,
//! camera data) and anything hidden after the image data. Stored once per artifact, named by the
//! SHA-256 of the stored bytes, which is the `asset` a Docs image block names.
//!
//! The decoders are pure Rust (`png`, `zune-jpeg`, `image-webp`, `gif`) and run with explicit
//! limits; [`process_with_timeout`] runs one on its own thread with a deadline. A GIF or animated
//! WebP gives its first frame only.

use image::{DynamicImage, ImageDecoder, ImageFormat, Limits};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::sync::mpsc;
use std::time::Duration;

/// Largest input accepted, checked before anything is read.
pub const MAX_INPUT_BYTES: usize = 20 * 1024 * 1024;
/// Largest picture, by pixels and by one side.
pub const MAX_PIXELS: u64 = 40_000_000;
pub const MAX_SIDE: u32 = 16_000;
/// What a stored image is downscaled to, on its long side.
pub const MAX_STORED_SIDE: u32 = 2_560;
/// The decoder's own allocation limit (bytes).
const MAX_ALLOC: u64 = 512 * 1024 * 1024;
/// JPEG quality of a re-encoded photo.
const JPEG_QUALITY: u8 = 85;
/// How long one decode may take.
pub const DECODE_TIMEOUT: Duration = Duration::from_secs(10);
/// Images one artifact may hold, and their bytes in all.
pub const MAX_ASSETS_PER_ARTIFACT: usize = 100;
pub const MAX_ASSET_BYTES_PER_ARTIFACT: usize = 40 * 1024 * 1024;

/// Why an image was refused. The words never include anything from the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AssetError {
    #[error("that file is over 20 MB")]
    TooLarge,
    #[error("that isn't a PNG, JPEG, WebP or GIF image")]
    UnsupportedFormat,
    #[error("that image is over 40 megapixels or 16,000 pixels on a side")]
    TooBig,
    #[error("that image couldn't be read")]
    Unreadable,
    #[error("reading that image took too long")]
    TimedOut,
    #[error("an artifact holds at most 100 images and 40 MB of images")]
    TooMany,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredFormat {
    Png,
    Jpeg,
}

impl StoredFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            StoredFormat::Png => "png",
            StoredFormat::Jpeg => "jpeg",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "png" => Some(StoredFormat::Png),
            "jpeg" => Some(StoredFormat::Jpeg),
            _ => None,
        }
    }
}

/// A checked, re-encoded image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Processed {
    /// SHA-256 of `bytes`, 64 lower-case hex characters.
    pub hash: String,
    pub format: StoredFormat,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

/// Check, decode, downscale and re-encode an image. Blocking: run it with [`process_with_timeout`]
/// (or inside `spawn_blocking`).
pub fn process(input: &[u8]) -> Result<Processed, AssetError> {
    if input.len() > MAX_INPUT_BYTES {
        return Err(AssetError::TooLarge);
    }
    let format = match image::guess_format(input) {
        Ok(f @ (ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif)) => f,
        _ => return Err(AssetError::UnsupportedFormat),
    };
    let reader = image::ImageReader::with_format(Cursor::new(input), format);
    let mut decoder = reader.into_decoder().map_err(|_| AssetError::Unreadable)?;
    // The header's own size comes first, before anything is allocated for pixels.
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS
    {
        return Err(AssetError::TooBig);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    decoder.set_limits(limits).map_err(|_| AssetError::TooBig)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|_| AssetError::Unreadable)?;
    img.apply_orientation(orientation);
    if img.width().max(img.height()) > MAX_STORED_SIDE {
        img = img.resize(
            MAX_STORED_SIDE,
            MAX_STORED_SIDE,
            image::imageops::FilterType::Lanczos3,
        );
    }
    // A photo stays a JPEG; everything else, and anything with transparency, becomes a PNG.
    let (format, bytes) = if format == ImageFormat::Jpeg && !img.color().has_alpha() {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
            .encode_image(&DynamicImage::ImageRgb8(img.to_rgb8()))
            .map_err(|_| AssetError::Unreadable)?;
        (StoredFormat::Jpeg, out)
    } else {
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png)
            .map_err(|_| AssetError::Unreadable)?;
        (StoredFormat::Png, out.into_inner())
    };
    Ok(Processed {
        hash: hex(&Sha256::digest(&bytes)),
        format,
        width: img.width(),
        height: img.height(),
        bytes,
    })
}

/// [`process`] on its own thread, with a deadline. A decode that overruns is abandoned (its limits
/// bound what it can still use) and the caller gets [`AssetError::TimedOut`].
pub fn process_with_timeout(input: Vec<u8>, timeout: Duration) -> Result<Processed, AssetError> {
    if input.len() > MAX_INPUT_BYTES {
        return Err(AssetError::TooLarge);
    }
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("artifact-image".into())
        .spawn(move || {
            let _ = tx.send(process(&input));
        })
        .map_err(|_| AssetError::Unreadable)?;
    rx.recv_timeout(timeout)
        .unwrap_or(Err(AssetError::TimedOut))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// This crate's image table. `dn-store` runs it with the others (see [`crate::migrations`]).
pub(crate) const MIGRATION: &str = r#"
CREATE TABLE artifact_assets (
    artifact_id TEXT NOT NULL REFERENCES artifact_artifacts(id) ON DELETE CASCADE,
    hash        TEXT NOT NULL CHECK (length(hash) = 64),
    format      TEXT NOT NULL CHECK (format IN ('png', 'jpeg')),
    width       INTEGER NOT NULL,
    height      INTEGER NOT NULL,
    bytes       BLOB NOT NULL,
    PRIMARY KEY (artifact_id, hash)
) WITHOUT ROWID;
"#;

/// An artifact's stored images.
pub struct Assets<'a>(&'a Connection);

impl<'a> Assets<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Assets(conn)
    }

    /// Stores a processed image for the artifact (the same image twice is one). Refuses past the
    /// per-artifact caps.
    pub fn put(&self, artifact_id: dn_core::Id, p: &Processed) -> Result<(), AssetError> {
        let id = artifact_id.to_string();
        let tx_err = |_| AssetError::Unreadable;
        let (count, total): (i64, i64) = self
            .0
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(LENGTH(bytes)), 0) FROM artifact_assets
                 WHERE artifact_id = ?1 AND hash != ?2",
                params![id, p.hash],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(tx_err)?;
        if count as usize >= MAX_ASSETS_PER_ARTIFACT
            || total as usize + p.bytes.len() > MAX_ASSET_BYTES_PER_ARTIFACT
        {
            return Err(AssetError::TooMany);
        }
        self.0
            .execute(
                "INSERT OR IGNORE INTO artifact_assets (artifact_id, hash, format, width, height, bytes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, p.hash, p.format.as_str(), p.width, p.height, p.bytes],
            )
            .map_err(tx_err)?;
        Ok(())
    }

    /// The stored image with this hash for this artifact.
    pub fn get(&self, artifact_id: dn_core::Id, hash: &str) -> Option<Processed> {
        self.0
            .query_row(
                "SELECT format, width, height, bytes FROM artifact_assets
                 WHERE artifact_id = ?1 AND hash = ?2",
                params![artifact_id.to_string(), hash],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, u32>(1)?,
                        r.get::<_, u32>(2)?,
                        r.get::<_, Vec<u8>>(3)?,
                    ))
                },
            )
            .optional()
            .ok()
            .flatten()
            .and_then(|(f, width, height, bytes)| {
                Some(Processed {
                    hash: hash.to_owned(),
                    format: StoredFormat::parse(&f)?,
                    width,
                    height,
                    bytes,
                })
            })
    }

    /// The hashes stored for the artifact.
    pub fn hashes(&self, artifact_id: dn_core::Id) -> Vec<String> {
        let Ok(mut st) = self
            .0
            .prepare("SELECT hash FROM artifact_assets WHERE artifact_id = ?1 ORDER BY hash")
        else {
            return Vec::new();
        };
        st.query_map([artifact_id.to_string()], |r| r.get(0))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb, Rgba};

    fn encode(img: DynamicImage, f: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, f).unwrap();
        out.into_inner()
    }

    fn rgb(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(ImageBuffer::from_fn(w, h, |x, y| {
            Rgb([(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8])
        }))
    }

    fn decoded(p: &Processed) -> DynamicImage {
        image::load_from_memory(&p.bytes).unwrap()
    }

    #[test]
    fn each_format_comes_out_as_png_or_jpeg_named_by_its_hash() {
        let photo = encode(rgb(64, 48), ImageFormat::Jpeg);
        let p = process(&photo).unwrap();
        assert_eq!((p.format, p.width, p.height), (StoredFormat::Jpeg, 64, 48));
        assert_eq!(p.hash.len(), 64);
        assert_eq!(p.hash, hex(&Sha256::digest(&p.bytes)));
        assert_eq!(image::guess_format(&p.bytes).unwrap(), ImageFormat::Jpeg);

        let png = encode(rgb(32, 32), ImageFormat::Png);
        let p = process(&png).unwrap();
        assert_eq!(p.format, StoredFormat::Png);
        assert_eq!(image::guess_format(&p.bytes).unwrap(), ImageFormat::Png);

        let webp = encode(rgb(16, 16), ImageFormat::WebP);
        assert_eq!(process(&webp).unwrap().format, StoredFormat::Png);
        let gif = encode(rgb(16, 16), ImageFormat::Gif);
        assert_eq!(process(&gif).unwrap().format, StoredFormat::Png);
        // The same picture gives the same hash.
        assert_eq!(process(&png).unwrap().hash, process(&png).unwrap().hash);
    }

    #[test]
    fn transparency_keeps_a_png() {
        let img = DynamicImage::ImageRgba8(ImageBuffer::from_fn(8, 8, |_, _| Rgba([1, 2, 3, 100])));
        let p = process(&encode(img, ImageFormat::Png)).unwrap();
        assert_eq!(p.format, StoredFormat::Png);
        assert!(decoded(&p).color().has_alpha());
    }

    #[test]
    fn a_large_picture_is_downscaled_keeping_its_shape() {
        let p = process(&encode(rgb(5_000, 2_000), ImageFormat::Png)).unwrap();
        assert_eq!((p.width, p.height), (2_560, 1_024));
        let p = process(&encode(rgb(2_560, 100), ImageFormat::Png)).unwrap();
        assert_eq!(
            (p.width, p.height),
            (2_560, 100),
            "at the limit stays as it is"
        );
    }

    #[test]
    fn metadata_and_trailing_data_do_not_survive() {
        // A JPEG with an EXIF segment holding a recognisable string, and bytes after the image.
        let mut jpeg = encode(rgb(32, 32), ImageFormat::Jpeg);
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend_from_slice(b"GPS-CANARY-48.8584N-2.2945E");
        let seg_len = (exif.len() + 2) as u16;
        let mut app1 = vec![0xFF, 0xE1];
        app1.extend_from_slice(&seg_len.to_be_bytes());
        app1.extend_from_slice(&exif);
        jpeg.splice(2..2, app1);
        jpeg.extend_from_slice(b"HIDDEN-TRAILER-CANARY");
        assert!(jpeg.windows(10).any(|w| w == b"GPS-CANARY"));
        let p = process(&jpeg).unwrap();
        for canary in [&b"GPS-CANARY"[..], b"HIDDEN-TRAILER", b"Exif"] {
            assert!(!p.bytes.windows(canary.len()).any(|w| w == canary));
        }
        // A PNG text chunk too: inserted right after the 8-byte signature and the 25-byte IHDR.
        let mut png = encode(rgb(8, 8), ImageFormat::Png);
        let body = [&b"tEXt"[..], b"Comment\0TEXT-CANARY"].concat();
        let mut chunk = ((body.len() - 4) as u32).to_be_bytes().to_vec();
        chunk.extend_from_slice(&body);
        chunk.extend_from_slice(&crc32(&body).to_be_bytes());
        png.splice(33..33, chunk);
        assert!(png.windows(11).any(|w| w == b"TEXT-CANARY"));
        let p = process(&png).unwrap();
        assert!(!p.bytes.windows(11).any(|w| w == b"TEXT-CANARY"));
    }

    #[test]
    fn what_is_not_a_supported_image_is_refused() {
        for bad in [
            &b""[..],
            b"not an image",
            b"<svg xmlns='http://www.w3.org/2000/svg'/>",
            b"GIF",
            b"\x89PNG",
        ] {
            assert!(process(bad).is_err(), "{bad:?}");
        }
        // BMP and TIFF are real images but not allowed.
        let bmp = [&b"BM"[..], &[0u8; 60]].concat();
        assert_eq!(process(&bmp), Err(AssetError::UnsupportedFormat));
        assert_eq!(process(b"<svg/>"), Err(AssetError::UnsupportedFormat));
    }

    #[test]
    fn an_input_over_20_mb_is_refused_before_it_is_read() {
        let huge = vec![0u8; MAX_INPUT_BYTES + 1];
        assert_eq!(process(&huge), Err(AssetError::TooLarge));
        assert_eq!(
            process_with_timeout(huge, DECODE_TIMEOUT),
            Err(AssetError::TooLarge)
        );
    }

    /// A PNG header that claims a size, with almost no data behind it.
    fn png_claiming(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
        let chunk = |v: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
            v.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let mut body = kind.to_vec();
            body.extend_from_slice(data);
            v.extend_from_slice(&body);
            v.extend_from_slice(&crc32(&body).to_be_bytes());
        };
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        chunk(&mut v, b"IHDR", &ihdr);
        chunk(
            &mut v,
            b"IDAT",
            &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
        );
        chunk(&mut v, b"IEND", &[]);
        v
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    #[test]
    fn huge_dimensions_in_the_header_are_refused_without_allocating_them() {
        // 100,000 x 100,000 would be 30 GB of pixels; 8,000 x 8,000 is over 40 megapixels.
        for (w, h) in [(100_000, 100_000), (16_001, 1), (1, 16_001), (8_000, 8_000)] {
            assert_eq!(
                process(&png_claiming(w, h)),
                Err(AssetError::TooBig),
                "{w}x{h}"
            );
        }
        // Sides no decoder accepts, and a zero side, are refused too.
        assert!(process(&png_claiming(u32::MAX >> 1, 1)).is_err());
        assert!(process(&png_claiming(0, 5)).is_err());
        // Within the caps but with no pixel data behind it: unreadable, not a crash.
        assert_eq!(
            process(&png_claiming(4_000, 4_000)),
            Err(AssetError::Unreadable)
        );
    }

    #[test]
    fn a_decompression_bomb_is_refused() {
        // A real PNG of a big flat picture is a few KB. 5,000 x 5,000 is 25 megapixels, inside
        // the cap: it decodes within its limits and is downscaled.
        let img =
            DynamicImage::ImageLuma8(ImageBuffer::from_pixel(5_000, 5_000, image::Luma([9u8])));
        let ok = encode(img, ImageFormat::Png);
        assert!(ok.len() < 2_000_000, "{} bytes", ok.len());
        let p = process(&ok).unwrap();
        assert_eq!((p.width, p.height), (2_560, 2_560));
        // One that claims 49 megapixels (7,000 x 7,000) is refused from its header, undecoded.
        assert_eq!(
            process(&png_claiming(7_000, 7_000)),
            Err(AssetError::TooBig)
        );
    }

    #[test]
    fn truncated_and_corrupt_files_are_errors_never_panics() {
        let samples = [
            encode(rgb(40, 30), ImageFormat::Png),
            encode(rgb(40, 30), ImageFormat::Jpeg),
            encode(rgb(40, 30), ImageFormat::WebP),
            encode(rgb(40, 30), ImageFormat::Gif),
        ];
        // Every prefix of every sample (cheap: they are small).
        for s in &samples {
            for n in (0..s.len()).filter(|n| *n < 64 || n % 5 == 0) {
                let _ = process(&s[..n]);
            }
        }
        // Deterministic byte flips.
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for s in &samples {
            for _ in 0..1_500 {
                let mut b = s.clone();
                for _ in 0..=(next() % 4) {
                    let at = (next() as usize) % b.len();
                    b[at] = next() as u8;
                }
                if let Ok(p) = process(&b) {
                    // Whatever got through is a clean, bounded image of ours.
                    assert!(p.width <= MAX_STORED_SIDE && p.height <= MAX_STORED_SIDE);
                    assert_eq!(p.hash, hex(&Sha256::digest(&p.bytes)));
                }
            }
        }
    }

    #[test]
    fn an_animated_gif_gives_its_first_frame() {
        use image::codecs::gif::{GifEncoder, Repeat};
        use image::{Delay, Frame};
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            enc.set_repeat(Repeat::Infinite).unwrap();
            let red = ImageBuffer::from_pixel(8, 8, Rgba([255, 0, 0, 255]));
            let blue = ImageBuffer::from_pixel(8, 8, Rgba([0, 0, 255, 255]));
            enc.encode_frame(Frame::from_parts(
                red,
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            ))
            .unwrap();
            enc.encode_frame(Frame::from_parts(
                blue,
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            ))
            .unwrap();
        }
        let p = process(&out).unwrap();
        let px = decoded(&p).to_rgba8().get_pixel(0, 0).0;
        assert!(px[0] > 200 && px[2] < 50, "first frame is red: {px:?}");
    }

    #[test]
    fn a_timeout_returns_timed_out() {
        // A zero deadline can't be met by any decode.
        let big = encode(rgb(2_000, 2_000), ImageFormat::Png);
        assert_eq!(
            process_with_timeout(big, Duration::ZERO),
            Err(AssetError::TimedOut)
        );
        assert!(
            process_with_timeout(encode(rgb(8, 8), ImageFormat::Png), Duration::from_secs(30))
                .is_ok()
        );
    }

    fn open() -> (Connection, dn_core::Id) {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        for m in crate::migrations() {
            c.execute_batch(m).unwrap();
        }
        let s = crate::ArtifactStore::new(&c);
        let a = s
            .create(
                dn_core::Id::new(),
                &dn_core::artifact::ArtifactType::Markdown,
                "A",
                "x",
                &[],
                &[],
                &crate::OpContext::user(),
            )
            .unwrap();
        (c, a.artifact_id)
    }

    fn sample(seed: u8) -> Processed {
        let bytes = vec![seed; 1000];
        Processed {
            hash: hex(&Sha256::digest(&bytes)),
            format: StoredFormat::Png,
            width: 1,
            height: 1,
            bytes,
        }
    }

    #[test]
    fn assets_are_stored_once_per_artifact_and_capped() {
        let (c, id) = open();
        let a = Assets::new(&c);
        let p = process(&encode(rgb(8, 8), ImageFormat::Png)).unwrap();
        a.put(id, &p).unwrap();
        a.put(id, &p).unwrap();
        assert_eq!(a.hashes(id), vec![p.hash.clone()]);
        assert_eq!(a.get(id, &p.hash), Some(p));
        assert_eq!(a.get(id, &"0".repeat(64)), None);
        // Another artifact doesn't see it.
        assert_eq!(a.get(dn_core::Id::new(), &a.hashes(id)[0]), None);

        // 100 images, then no more.
        for i in 0..MAX_ASSETS_PER_ARTIFACT as u8 - 1 {
            let mut p = sample(i);
            p.bytes.push(i);
            p.hash = hex(&Sha256::digest(&p.bytes));
            a.put(id, &p).unwrap();
        }
        assert_eq!(a.hashes(id).len(), MAX_ASSETS_PER_ARTIFACT);
        assert_eq!(a.put(id, &sample(200)), Err(AssetError::TooMany));
    }

    #[test]
    fn the_byte_total_is_capped() {
        let (c, id) = open();
        let a = Assets::new(&c);
        let big = |seed: u8| {
            let bytes = vec![seed; 15 * 1024 * 1024];
            Processed {
                hash: hex(&Sha256::digest(&bytes)),
                format: StoredFormat::Png,
                width: 1,
                height: 1,
                bytes,
            }
        };
        a.put(id, &big(1)).unwrap();
        a.put(id, &big(2)).unwrap();
        assert_eq!(a.put(id, &big(3)), Err(AssetError::TooMany));
    }

    #[test]
    fn deleting_the_artifact_deletes_its_images() {
        let (c, id) = open();
        let a = Assets::new(&c);
        a.put(id, &sample(1)).unwrap();
        c.execute(
            "DELETE FROM artifact_artifacts WHERE id = ?1",
            [id.to_string()],
        )
        .unwrap();
        assert!(a.hashes(id).is_empty());
    }
}
