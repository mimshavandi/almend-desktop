//! Pure-Rust GGUF header reader (metadata + tensor table, no weights). Enough for the fit
//! estimator to size a model without loading llama.cpp. Spec: ggml `docs/gguf.md` (v2/v3).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum GgufError {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("not a GGUF file")]
    BadMagic,
    #[error("unsupported GGUF version {0}")]
    Version(u32),
    #[error("malformed GGUF: {0}")]
    Malformed(String),
}

impl GgufError {
    /// The header continues past the bytes we have (read more and retry).
    pub fn is_truncated(&self) -> bool {
        matches!(self, Self::Io(e) if e.kind() == io::ErrorKind::UnexpectedEof)
    }
}

/// A scalar metadata value (arrays are kept as their length only, except small numeric ones).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MetaValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    /// Integer or bool array (e.g. per-layer `head_count_kv`, `sliding_window_pattern`),
    /// at most 4096 items; bools are 0/1.
    IntArray(Vec<i64>),
    /// Any other array: only its length is kept (e.g. the tokenizer vocabulary).
    ArrayLen(u64),
}

impl MetaValue {
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Int(i) if *i >= 0 => Some(*i as u64),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TensorInfo {
    pub name: String,
    pub dims: Vec<u64>,
    pub ggml_type: u32,
    pub offset: u64,
    /// Bytes in the file (from consecutive offsets).
    pub size: u64,
}

impl TensorInfo {
    pub fn n_elements(&self) -> u64 {
        self.dims.iter().product()
    }

    /// Mixture-of-experts FFN tensors (`blk.N.ffn_{up,down,gate}_exps`, also `_chexps`).
    pub fn is_expert(&self) -> bool {
        let n = &self.name;
        n.contains(".ffn_") && (n.ends_with("_exps.weight") || n.ends_with("_chexps.weight"))
    }

    /// Block index for `blk.N.*` tensors.
    pub fn layer(&self) -> Option<u32> {
        self.name
            .strip_prefix("blk.")?
            .split('.')
            .next()?
            .parse()
            .ok()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gguf {
    pub version: u32,
    pub metadata: BTreeMap<String, MetaValue>,
    pub tensors: Vec<TensorInfo>,
    pub file_size: u64,
    /// How the header was laid out, for the model check ([`crate::check`]).
    #[serde(default, skip)]
    pub layout: Layout,
}

/// Facts about the header that [`MetaValue`] doesn't keep: where it ends, each key's value
/// type as written, and which strings weren't valid UTF-8 (they're read lossily).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// Bytes from the start of the file to the end of the tensor table.
    pub header_len: u64,
    /// Key → (value type, array item type), as the GGUF spec numbers them.
    pub key_types: BTreeMap<String, (u32, Option<u32>)>,
    /// Keys whose name or string value, and tensors whose name, weren't valid UTF-8.
    pub bad_utf8: Vec<String>,
    /// Key → bytes its value takes in the header.
    pub value_bytes: BTreeMap<String, u64>,
    /// Keys written more than once (llama.cpp refuses such a file; the map keeps the last).
    pub duplicate_keys: Vec<String>,
    /// The BOS and EOS tokens as llama.cpp works them out ([`Special`]), for rendering the
    /// chat template as the runtime does.
    pub bos: Option<Special>,
    pub eos: Option<Special>,
    /// SHA-256 over the tokenizer as written ([`TOKENIZER_KEYS`], each key's name, type and
    /// raw value bytes, in key order). Two files with the same fingerprint split text into
    /// the same token ids. `None` for a file without a vocabulary.
    pub tokenizer_sha256: Option<String>,
}

/// A special token as llama.cpp resolves it: the id from the file's key when it's in the
/// vocabulary, else the tokenizer type's default, and its text as the chat template gets it
/// (`token_to_piece` with special tokens shown).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Special {
    pub id: u64,
    /// The text the chat template gets at runtime.
    pub text: String,
    /// The token's text as written in the vocabulary.
    pub raw: String,
    /// The id came from the file's key (`false`: the tokenizer type's default).
    pub from_key: bool,
    /// The key named an id outside the vocabulary, so the default was used.
    pub key_out_of_range: bool,
    /// The token's type is CONTROL (3); llama.cpp's BOS and EOS normally are.
    pub control: bool,
}

/// llama.cpp's default BOS and EOS ids by tokenizer type (`llama-vocab.cpp`, `load`).
fn default_special(model: &str) -> (Option<u64>, Option<u64>) {
    match model {
        "llama" | "plamo2" => (Some(1), Some(2)),
        "bert" => (Some(101), None),
        "gpt2" | "hybriddna" | "whitespace" => (Some(11), Some(11)),
        "t5" => (None, Some(1)),
        _ => (None, None),
    }
}

/// The text `token_to_piece` gives for a token with special tokens shown: CONTROL,
/// USER_DEFINED and UNKNOWN tokens as written; a NORMAL token decoded (SPM's `▁` is a space;
/// GPT-2-style BPE maps its byte characters back to bytes); a BYTE token `<0xNN>` as that byte.
fn piece_text(raw: &str, token_type: Option<i64>, model: &str) -> String {
    match token_type {
        Some(2..=4) => raw.to_string(),
        Some(6) => raw
            .strip_prefix("<0x")
            .and_then(|h| h.strip_suffix('>'))
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .map(|b| String::from_utf8_lossy(&[b]).into_owned())
            .unwrap_or_else(|| raw.to_string()),
        _ => match model {
            "llama" | "t5" | "plamo2" => raw.replace('\u{2581}', " "),
            "gpt2" | "hybriddna" => {
                let map = gpt2_unicode_to_byte();
                let bytes: Option<Vec<u8>> = raw.chars().map(|c| map.get(&c).copied()).collect();
                bytes
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .unwrap_or_else(|| raw.to_string())
            }
            _ => raw.to_string(),
        },
    }
}

/// GPT-2's byte-to-character table, reversed (the characters BPE vocabularies write bytes as).
fn gpt2_unicode_to_byte() -> std::collections::HashMap<char, u8> {
    let mut out = std::collections::HashMap::new();
    let mut n = 0u32;
    for b in 0u32..=255 {
        let printable =
            (33..=126).contains(&b) || (161..=172).contains(&b) || (174..=255).contains(&b);
        let c = if printable {
            b
        } else {
            n += 1;
            255 + n
        };
        if let Some(c) = char::from_u32(c) {
            out.insert(c, b as u8);
        }
    }
    out
}

/// The keys that decide how text becomes token ids, for [`Layout::tokenizer_sha256`]:
/// the vocabulary and its merges, token types and scores (which segment text for SPM
/// tokenizers), the special token ids, and the flags that change how text is split.
pub const TOKENIZER_KEYS: &[&str] = &[
    "tokenizer.ggml.model",
    "tokenizer.ggml.pre",
    "tokenizer.ggml.tokens",
    "tokenizer.ggml.merges",
    "tokenizer.ggml.token_type",
    "tokenizer.ggml.scores",
    "tokenizer.ggml.precompiled_charsmap",
    "tokenizer.ggml.bos_token_id",
    "tokenizer.ggml.eos_token_id",
    "tokenizer.ggml.eot_token_id",
    "tokenizer.ggml.eom_token_id",
    "tokenizer.ggml.padding_token_id",
    "tokenizer.ggml.unknown_token_id",
    "tokenizer.ggml.add_bos_token",
    "tokenizer.ggml.add_eos_token",
    "tokenizer.ggml.add_space_prefix",
    "tokenizer.ggml.remove_extra_whitespaces",
];

const MAX_STR: u64 = 16 << 20;
const MAX_ITEMS: u64 = 1 << 26;
/// Real models have a few dozen metadata keys and at most tens of thousands of tensors.
pub const MAX_KV: u64 = 65_536;
pub const MAX_TENSORS: u64 = 1 << 20;
/// Whole header (metadata + tensor infos). The largest real ones (big vocabularies) are
/// ~10 MiB; anything past this is refused rather than read.
pub const MAX_HEADER_BYTES: u64 = 64 << 20;

struct R<T> {
    inner: T,
    pos: u64,
    /// The item type of the last array read.
    last_item: Option<u32>,
    /// A string since the last reset wasn't valid UTF-8.
    bad_utf8: bool,
}

impl<T: Read> R<T> {
    fn bytes<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut b = [0u8; N];
        self.inner.read_exact(&mut b)?;
        self.pos += N as u64;
        Ok(b)
    }
    fn u32(&mut self) -> io::Result<u32> {
        self.bytes::<4>().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> io::Result<u64> {
        self.bytes::<8>().map(u64::from_le_bytes)
    }
    fn skip(&mut self, n: u64) -> io::Result<()> {
        let copied = io::copy(&mut (&mut self.inner).take(n), &mut io::sink())?;
        self.pos += copied;
        if copied != n {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }
    fn string(&mut self) -> Result<String, GgufError> {
        let n = self.u64()?;
        if n > MAX_STR {
            return Err(GgufError::Malformed(format!("string of {n} bytes")));
        }
        let mut b = vec![0u8; n as usize];
        self.inner.read_exact(&mut b)?;
        self.pos += n;
        match String::from_utf8(b) {
            Ok(s) => Ok(s),
            Err(e) => {
                self.bad_utf8 = true;
                Ok(String::from_utf8_lossy(e.as_bytes()).into_owned())
            }
        }
    }

    fn scalar(&mut self, ty: u32) -> Result<MetaValue, GgufError> {
        Ok(match ty {
            0 => MetaValue::Int(self.bytes::<1>()?[0] as i64),
            1 => MetaValue::Int(self.bytes::<1>()?[0] as i8 as i64),
            2 => MetaValue::Int(u16::from_le_bytes(self.bytes()?) as i64),
            3 => MetaValue::Int(i16::from_le_bytes(self.bytes()?) as i64),
            4 => MetaValue::Int(self.u32()? as i64),
            5 => MetaValue::Int(i32::from_le_bytes(self.bytes()?) as i64),
            6 => MetaValue::Float(f32::from_le_bytes(self.bytes()?) as f64),
            7 => MetaValue::Bool(self.bytes::<1>()?[0] != 0),
            8 => MetaValue::Str(self.string()?),
            10 => MetaValue::Int(self.u64()? as i64),
            11 => MetaValue::Int(i64::from_le_bytes(self.bytes()?)),
            12 => MetaValue::Float(f64::from_le_bytes(self.bytes()?)),
            t => return Err(GgufError::Malformed(format!("value type {t}"))),
        })
    }

    fn value(&mut self, ty: u32) -> Result<MetaValue, GgufError> {
        if ty != 9 {
            return self.scalar(ty);
        }
        let ity = self.u32()?;
        self.last_item = Some(ity);
        let n = self.u64()?;
        if n > MAX_ITEMS {
            return Err(GgufError::Malformed(format!("array of {n} items")));
        }
        let width = match ity {
            0 | 1 | 7 => Some(1),
            2 | 3 => Some(2),
            4..=6 => Some(4),
            10..=12 => Some(8),
            _ => None,
        };
        match (ity, width) {
            (6 | 12, Some(w)) => {
                self.skip(n * w)?;
                Ok(MetaValue::ArrayLen(n))
            }
            (_, Some(_)) if n <= 4096 => {
                let mut v = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    match self.scalar(ity)? {
                        MetaValue::Int(i) => v.push(i),
                        MetaValue::Bool(b) => v.push(b as i64),
                        _ => unreachable!("integer and bool types only"),
                    }
                }
                Ok(MetaValue::IntArray(v))
            }
            (_, Some(w)) => {
                self.skip(n * w)?;
                Ok(MetaValue::ArrayLen(n))
            }
            (8, None) => {
                for _ in 0..n {
                    let len = self.u64()?;
                    if len > MAX_STR {
                        return Err(GgufError::Malformed("array string too long".into()));
                    }
                    self.skip(len)?;
                }
                Ok(MetaValue::ArrayLen(n))
            }
            _ => Err(GgufError::Malformed(format!("array item type {ity}"))),
        }
    }
}

impl Gguf {
    /// The model's Jinja chat template (`tokenizer.chat_template`), if the file has one.
    pub fn chat_template(&self) -> Option<&str> {
        match self.get("tokenizer.chat_template") {
            Some(MetaValue::Str(s)) if !s.trim().is_empty() => Some(s),
            _ => None,
        }
    }

    pub fn open(path: &Path) -> Result<Self, GgufError> {
        let f = std::fs::File::open(path)?;
        let size = f.metadata()?.len();
        Self::read(BufReader::with_capacity(1 << 16, f), size)
    }

    pub fn read<T: Read + Seek>(mut inner: T, file_size: u64) -> Result<Self, GgufError> {
        inner.seek(SeekFrom::Start(0))?;
        let mut r = R {
            inner,
            pos: 0,
            last_item: None,
            bad_utf8: false,
        };
        let mut layout = Layout::default();
        // Where each tokenizer value is, to fingerprint it once the header is read.
        let mut spans: Vec<(String, u32, u64, u64)> = Vec::new();
        if &r.bytes::<4>()? != b"GGUF" {
            return Err(GgufError::BadMagic);
        }
        let version = r.u32()?;
        if !(2..=3).contains(&version) {
            return Err(GgufError::Version(version));
        }
        let n_tensors = r.u64()?;
        let n_kv = r.u64()?;
        if n_tensors > MAX_TENSORS || n_kv > MAX_KV {
            return Err(GgufError::Malformed(format!(
                "{n_kv} metadata keys / {n_tensors} tensors"
            )));
        }
        let budget = |pos: u64| {
            if pos > MAX_HEADER_BYTES {
                Err(GgufError::Malformed(format!(
                    "header larger than {} MiB",
                    MAX_HEADER_BYTES >> 20
                )))
            } else {
                Ok(())
            }
        };
        let mut metadata = BTreeMap::new();
        for _ in 0..n_kv {
            r.bad_utf8 = false;
            r.last_item = None;
            let key = r.string()?;
            let ty = r.u32()?;
            let at = r.pos;
            let v = r.value(ty)?;
            layout.value_bytes.insert(key.clone(), r.pos - at);
            if TOKENIZER_KEYS.contains(&key.as_str()) {
                spans.push((key.clone(), ty, at, r.pos));
            }
            if r.bad_utf8 {
                layout.bad_utf8.push(key.clone());
            }
            layout.key_types.insert(key.clone(), (ty, r.last_item));
            if metadata.insert(key.clone(), v).is_some() {
                layout.duplicate_keys.push(key);
            }
            budget(r.pos)?;
        }
        // The count comes from the file: cap the pre-allocation, let real entries grow it.
        let mut tensors = Vec::with_capacity((n_tensors as usize).min(4096));
        for _ in 0..n_tensors {
            r.bad_utf8 = false;
            let name = r.string()?;
            if r.bad_utf8 {
                layout.bad_utf8.push(name.clone());
            }
            let nd = r.u32()?;
            if nd > 8 {
                return Err(GgufError::Malformed(format!("{name}: {nd} dims")));
            }
            let dims = (0..nd).map(|_| r.u64()).collect::<io::Result<Vec<_>>>()?;
            let ggml_type = r.u32()?;
            let offset = r.u64()?;
            tensors.push(TensorInfo {
                name,
                dims,
                ggml_type,
                offset,
                size: 0,
            });
            budget(r.pos)?;
        }
        layout.header_len = r.pos;
        // BOS and EOS as llama.cpp resolves them: the default for the tokenizer type (off
        // when outside the vocabulary), the key's id when it's inside, and the text the
        // template gets.
        if let Some((_, _, from, _)) = spans.iter().find(|s| s.0 == "tokenizer.ggml.tokens") {
            let from = *from;
            r.inner.seek(SeekFrom::Start(from + 4))?;
            let mut n = [0u8; 8];
            r.inner.read_exact(&mut n)?;
            let n_vocab = u64::from_le_bytes(n);
            let model = match metadata.get("tokenizer.ggml.model") {
                Some(MetaValue::Str(s)) => s.clone(),
                _ => String::new(),
            };
            let (dbos, deos) = default_special(&model);
            let resolve = |key: &str, default: Option<u64>| {
                let default = default.filter(|&d| d < n_vocab);
                match metadata.get(key).and_then(MetaValue::as_u64) {
                    Some(k) if k < n_vocab => Some((k, true, false)),
                    Some(_) => default.map(|d| (d, false, true)),
                    None => default.map(|d| (d, false, false)),
                }
            };
            let wanted = [
                resolve("tokenizer.ggml.bos_token_id", dbos),
                resolve("tokenizer.ggml.eos_token_id", deos),
            ];
            let type_from = spans
                .iter()
                .find(|s| s.0 == "tokenizer.ggml.token_type")
                .map(|s| s.2);
            let mut found: [Option<Special>; 2] = [None, None];
            if let Some(last) = wanted.iter().flatten().map(|w| w.0).max() {
                r.inner.seek(SeekFrom::Start(from + 12))?;
                for i in 0..=last {
                    let mut n = [0u8; 8];
                    r.inner.read_exact(&mut n)?;
                    let n = u64::from_le_bytes(n);
                    if n > MAX_STR {
                        break;
                    }
                    if wanted.iter().flatten().any(|w| w.0 == i) {
                        let mut b = vec![0u8; n as usize];
                        r.inner.read_exact(&mut b)?;
                        // Invalid UTF-8 reaches the template as "" at runtime.
                        let valid = String::from_utf8(b.clone()).is_ok();
                        let raw = String::from_utf8_lossy(&b).into_owned();
                        for (slot, w) in found.iter_mut().zip(&wanted) {
                            if let Some((id, from_key, out)) = *w
                                && id == i
                            {
                                *slot = Some(Special {
                                    id,
                                    text: if valid { raw.clone() } else { String::new() },
                                    raw: raw.clone(),
                                    from_key,
                                    key_out_of_range: out,
                                    control: false,
                                });
                            }
                        }
                    } else {
                        r.inner.seek(SeekFrom::Current(n as i64))?;
                    }
                }
            }
            for s in found.iter_mut().flatten() {
                // token_type is an i32 array: its value at the id.
                let ty = match type_from {
                    Some(at) => {
                        r.inner.seek(SeekFrom::Start(at + 12 + s.id * 4))?;
                        let mut b = [0u8; 4];
                        r.inner
                            .read_exact(&mut b)
                            .ok()
                            .map(|()| i64::from(i32::from_le_bytes(b)))
                    }
                    None => None,
                };
                s.control = ty == Some(3);
                if !s.text.is_empty() {
                    s.text = piece_text(&s.raw, ty, &model);
                }
            }
            let [bos, eos] = found;
            layout.bos = bos;
            layout.eos = eos;
        }
        if spans.iter().any(|s| s.0 == "tokenizer.ggml.tokens") {
            use sha2::{Digest, Sha256};
            spans.sort();
            let mut h = Sha256::new();
            let mut buf = vec![0u8; 1 << 16];
            for (key, ty, from, to) in &spans {
                h.update((key.len() as u64).to_le_bytes());
                h.update(key.as_bytes());
                h.update(ty.to_le_bytes());
                r.inner.seek(SeekFrom::Start(*from))?;
                let mut left = to - from;
                while left > 0 {
                    let n = left.min(buf.len() as u64) as usize;
                    r.inner.read_exact(&mut buf[..n])?;
                    h.update(&buf[..n]);
                    left -= n as u64;
                }
            }
            layout.tokenizer_sha256 =
                Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect());
        }
        let align = metadata
            .get("general.alignment")
            .and_then(MetaValue::as_u64)
            .filter(|a| *a > 0)
            .unwrap_or(32);
        let data_start = r.pos.div_ceil(align) * align;
        let data_len = file_size.saturating_sub(data_start);
        let mut order: Vec<usize> = (0..tensors.len()).collect();
        order.sort_by_key(|&i| tensors[i].offset);
        for (k, &i) in order.iter().enumerate() {
            let end = order
                .get(k + 1)
                .map(|&j| tensors[j].offset)
                .unwrap_or(data_len);
            tensors[i].size = end.saturating_sub(tensors[i].offset);
        }
        Ok(Self {
            version,
            metadata,
            tensors,
            file_size,
            layout,
        })
    }

    /// Parse a header from the first bytes of a file of `file_size` bytes (e.g. an HTTP range
    /// read). [`GgufError::is_truncated`] means `prefix` is too short.
    pub fn from_prefix(prefix: &[u8], file_size: u64) -> Result<Self, GgufError> {
        Self::read(std::io::Cursor::new(prefix), file_size)
    }

    /// One logical model from the headers of a split GGUF (`-00001-of-0000N`), in part order:
    /// metadata from the first part, tensors from all of them.
    pub fn merge_split(mut parts: Vec<Gguf>) -> Option<Gguf> {
        if parts.is_empty() {
            return None;
        }
        let rest: Vec<Gguf> = parts.drain(1..).collect();
        let mut g = parts.pop()?;
        for p in rest {
            g.file_size += p.file_size;
            g.tensors.extend(p.tensors);
        }
        Some(g)
    }

    pub fn get(&self, key: &str) -> Option<&MetaValue> {
        self.metadata.get(key)
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            MetaValue::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn u64(&self, key: &str) -> Option<u64> {
        self.get(key)?.as_u64()
    }

    pub fn arch(&self) -> &str {
        self.str("general.architecture").unwrap_or("unknown")
    }

    /// `{arch}.{suffix}` as an integer.
    pub fn arch_u64(&self, suffix: &str) -> Option<u64> {
        self.u64(&format!("{}.{suffix}", self.arch()))
    }

    /// Quantisation name from `general.file_type` (llama.cpp `llama_ftype`).
    pub fn quant_name(&self) -> Option<&'static str> {
        ftype_name(self.u64("general.file_type")?)
    }
}

/// llama.cpp `llama_ftype` → conventional name.
pub fn ftype_name(t: u64) -> Option<&'static str> {
    Some(match t {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        36 => "TQ1_0",
        37 => "TQ2_0",
        38 => "MXFP4_MOE",
        _ => return None,
    })
}

/// Test helper and fixture writer: builds a GGUF v3 header in memory.
#[doc(hidden)]
pub mod write {
    pub enum V<'a> {
        U32(u32),
        Str(&'a str),
        I32Arr(&'a [i32]),
        BoolArr(&'a [bool]),
        StrArr(&'a [&'a str]),
    }

    fn s(out: &mut Vec<u8>, x: &str) {
        out.extend((x.len() as u64).to_le_bytes());
        out.extend(x.as_bytes());
    }

    /// `tensors`: (name, dims, ggml_type, byte size). Data is zero-filled.
    pub fn gguf(kv: &[(&str, V<'_>)], tensors: &[(&str, &[u64], u32, u64)]) -> Vec<u8> {
        let mut out = b"GGUF".to_vec();
        out.extend(3u32.to_le_bytes());
        out.extend((tensors.len() as u64).to_le_bytes());
        out.extend((kv.len() as u64).to_le_bytes());
        for (k, v) in kv {
            s(&mut out, k);
            match v {
                V::U32(x) => {
                    out.extend(4u32.to_le_bytes());
                    out.extend(x.to_le_bytes());
                }
                V::Str(x) => {
                    out.extend(8u32.to_le_bytes());
                    s(&mut out, x);
                }
                V::I32Arr(a) => {
                    out.extend(9u32.to_le_bytes());
                    out.extend(5u32.to_le_bytes());
                    out.extend((a.len() as u64).to_le_bytes());
                    a.iter().for_each(|x| out.extend(x.to_le_bytes()));
                }
                V::BoolArr(a) => {
                    out.extend(9u32.to_le_bytes());
                    out.extend(7u32.to_le_bytes());
                    out.extend((a.len() as u64).to_le_bytes());
                    a.iter().for_each(|&x| out.push(x as u8));
                }
                V::StrArr(a) => {
                    out.extend(9u32.to_le_bytes());
                    out.extend(8u32.to_le_bytes());
                    out.extend((a.len() as u64).to_le_bytes());
                    a.iter().for_each(|x| s(&mut out, x));
                }
            }
        }
        let mut off = 0u64;
        for (name, dims, ty, size) in tensors {
            s(&mut out, name);
            out.extend((dims.len() as u32).to_le_bytes());
            dims.iter().for_each(|d| out.extend(d.to_le_bytes()));
            out.extend(ty.to_le_bytes());
            out.extend(off.to_le_bytes());
            off += size.div_ceil(32) * 32;
        }
        let pad = out.len().div_ceil(32) * 32 - out.len();
        out.extend(std::iter::repeat_n(0u8, pad + off as usize));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::write::{V, gguf};
    use super::*;
    use std::io::Cursor;

    #[test]
    fn reads_the_text_of_the_bos_and_eos_tokens() {
        let bytes = gguf(
            &[
                (
                    "tokenizer.ggml.tokens",
                    V::StrArr(&["<unk>", "<|begin|>", "a", "<|end|>"]),
                ),
                ("tokenizer.ggml.bos_token_id", V::U32(1)),
                ("tokenizer.ggml.eos_token_id", V::U32(3)),
            ],
            &[],
        );
        let g = Gguf::read(Cursor::new(&bytes), bytes.len() as u64).unwrap();
        let (bos, eos) = (g.layout.bos.unwrap(), g.layout.eos.unwrap());
        assert_eq!((bos.text.as_str(), bos.from_key), ("<|begin|>", true));
        assert_eq!(eos.text, "<|end|>");

        // No id keys: llama.cpp's defaults for the tokenizer type (SPM: 1 and 2), and a
        // NORMAL token is decoded (`▁` is a space).
        let bytes = gguf(
            &[
                ("tokenizer.ggml.model", V::Str("llama")),
                (
                    "tokenizer.ggml.tokens",
                    V::StrArr(&["<unk>", "\u{2581}hi", "</s>"]),
                ),
                ("tokenizer.ggml.token_type", V::I32Arr(&[2, 1, 3])),
            ],
            &[],
        );
        let g = Gguf::read(Cursor::new(&bytes), bytes.len() as u64).unwrap();
        let (bos, eos) = (g.layout.bos.unwrap(), g.layout.eos.unwrap());
        assert_eq!((bos.id, bos.from_key, bos.control), (1, false, false));
        assert_eq!((bos.text.as_str(), bos.raw.as_str()), (" hi", "\u{2581}hi"));
        assert_eq!((eos.id, eos.text.as_str(), eos.control), (2, "</s>", true));

        // A key outside the vocabulary keeps the default, and says so.
        let bytes = gguf(
            &[
                ("tokenizer.ggml.model", V::Str("gpt2")),
                ("tokenizer.ggml.tokens", V::StrArr(&["a"; 12])),
                ("tokenizer.ggml.bos_token_id", V::U32(99)),
            ],
            &[],
        );
        let g = Gguf::read(Cursor::new(&bytes), bytes.len() as u64).unwrap();
        let bos = g.layout.bos.unwrap();
        assert_eq!((bos.id, bos.key_out_of_range), (11, true));
    }

    #[test]
    fn gpt2_byte_characters_decode() {
        // `Ġ` is GPT-2's character for a space byte.
        assert_eq!(piece_text("\u{120}hi", Some(1), "gpt2"), " hi");
        assert_eq!(piece_text("<0x41>", Some(6), "llama"), "A");
    }

    #[test]
    fn reads_metadata_and_tensor_sizes() {
        let bytes = gguf(
            &[
                ("general.architecture", V::Str("qwen3moe")),
                ("general.file_type", V::U32(15)),
                ("qwen3moe.block_count", V::U32(2)),
                ("qwen3moe.attention.head_count_kv", V::I32Arr(&[4, 4])),
                ("tokenizer.ggml.tokens", V::StrArr(&["a", "bb", "ccc"])),
            ],
            &[
                ("token_embd.weight", &[8, 4], 0, 128),
                ("blk.0.attn_q.weight", &[8, 8], 0, 256),
                ("blk.0.ffn_up_exps.weight", &[8, 8, 4], 12, 640),
                ("blk.1.ffn_down_exps.weight", &[8, 8, 4], 12, 640),
            ],
        );
        let len = bytes.len() as u64;
        let g = Gguf::read(Cursor::new(bytes), len).unwrap();
        assert_eq!(g.arch(), "qwen3moe");
        assert_eq!(g.quant_name(), Some("Q4_K_M"));
        assert_eq!(g.arch_u64("block_count"), Some(2));
        assert_eq!(
            g.get("qwen3moe.attention.head_count_kv"),
            Some(&MetaValue::IntArray(vec![4, 4]))
        );
        assert_eq!(
            g.get("tokenizer.ggml.tokens"),
            Some(&MetaValue::ArrayLen(3))
        );
        let sizes: Vec<u64> = g.tensors.iter().map(|t| t.size).collect();
        assert_eq!(sizes, [128, 256, 640, 640]);
        let experts: Vec<bool> = g.tensors.iter().map(|t| t.is_expert()).collect();
        assert_eq!(experts, [false, false, true, true]);
        assert_eq!(g.tensors[3].layer(), Some(1));
        assert_eq!(g.tensors[2].n_elements(), 256);
    }

    #[test]
    fn rejects_non_gguf() {
        let e = Gguf::read(Cursor::new(b"GGML0000".to_vec()), 8).unwrap_err();
        assert!(matches!(e, GgufError::BadMagic));
    }

    #[test]
    fn rejects_absurd_counts_and_huge_headers() {
        let mut h = b"GGUF".to_vec();
        h.extend(3u32.to_le_bytes());
        h.extend(0u64.to_le_bytes());
        h.extend((MAX_KV + 1).to_le_bytes());
        let e = Gguf::from_prefix(&h, h.len() as u64).unwrap_err();
        assert!(matches!(e, GgufError::Malformed(_)), "{e}");
        let mut h = b"GGUF".to_vec();
        h.extend(3u32.to_le_bytes());
        h.extend((MAX_TENSORS + 1).to_le_bytes());
        h.extend(0u64.to_le_bytes());
        assert!(matches!(
            Gguf::from_prefix(&h, h.len() as u64),
            Err(GgufError::Malformed(_))
        ));
        // Metadata past the byte budget: 5 strings of 15 MiB.
        use write::{V, gguf};
        let big = "x".repeat(15 << 20);
        let keys: Vec<String> = (0..5).map(|i| format!("k{i}")).collect();
        let kv: Vec<(&str, V<'_>)> = keys.iter().map(|k| (k.as_str(), V::Str(&big))).collect();
        let f = gguf(&kv, &[]);
        let e = Gguf::from_prefix(&f, f.len() as u64).unwrap_err();
        assert!(e.to_string().contains("header larger"), "{e}");
    }

    #[test]
    fn rejects_truncated() {
        let mut bytes = gguf(&[("general.architecture", V::Str("llama"))], &[]);
        bytes.truncate(20);
        assert!(Gguf::read(Cursor::new(bytes), 20).is_err());
    }
}
