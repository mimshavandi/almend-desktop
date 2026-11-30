//! LoRA adapters (#589): read a PEFT adapter, check it against the model it's meant for,
//! and write it as a GGUF LoRA adapter llama.cpp loads.
//!
//! - **The safetensors file is checked before any tensor is read** ([`read_safetensors`]):
//!   - the header length is bounded;
//!   - every tensor's bytes are inside the file;
//!   - no two overlap and nothing is left over;
//!   - dtypes and shapes agree with the data.
//! - **Only plain LoRA** ([`peft_config`]): DoRA, rsLoRA, rank or alpha patterns, extra saved
//!   modules, and embedding or `lm_head` adapters are refused, for now.
//! - **Matched to the base model, tensor by tensor** ([`match_base`]):
//!   - the architecture must be one mapped here;
//!   - the layers must exist in the base;
//!   - every adapter tensor must fit the base tensor it changes, refused with the reason
//!     ("layer 12's q_proj is 4096 wide here, the adapter expects 2560").
//!
//!   This catches an adapter for another size of the same architecture.
//! - **Pinned to its base repo:**
//!   - the caller passes the Hub repo the local model was made from;
//!   - the adapter must name that same repo (PEFT's `base_model_name_or_path`, or a GGUF
//!     adapter's `general.base_model.0.repo_url`);
//!   - otherwise it's refused, even if the shapes fit (a fine-tune of another model of the
//!     same size).
//!
//!   The revision is pinned by the catalogue.
//! - **Converted in Rust** ([`convert_peft`]):
//!   - PEFT tensor names become llama.cpp's;
//!   - bf16 and f32 become f16;
//!   - for the `llama` architecture, the q and k rows are reordered as llama.cpp's own
//!     converter does for the base weights.
//!
//!   The output is written next to its final path and renamed into place when it's whole.

use crate::gguf::Gguf;
use std::collections::BTreeMap;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    /// The adapter can't be used, and why, in the user's words.
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Hub(#[from] crate::hub::HubError),
    #[error("adapter catalogue: {0}")]
    Db(#[from] rusqlite::Error),
}

pub type Result<T> = std::result::Result<T, AdapterError>;

fn refuse<T>(why: impl Into<String>) -> Result<T> {
    Err(AdapterError::Refused(why.into()))
}

/// The largest safetensors header read: 16 MiB (the spike's 3B adapter's is 51 KiB).
pub const MAX_HEADER: u64 = 16 << 20;
/// The most tensors an adapter may have.
pub const MAX_TENSORS: usize = 100_000;

/// Architectures whose tensor names are mapped here. Others are refused until they are.
pub const ARCHITECTURES: [&str; 3] = ["llama", "qwen2", "qwen3"];

// ---------- PEFT config ----------

/// What a PEFT `adapter_config.json` says, once it's known to be plain LoRA.
#[derive(Clone, Debug, PartialEq)]
pub struct LoraConfig {
    /// `base_model_name_or_path`: the Hub repo the adapter was trained on.
    pub base: String,
    pub rank: u64,
    pub alpha: f32,
}

/// Reads a PEFT `adapter_config.json`, refusing what isn't plain LoRA.
pub fn peft_config(json: &str) -> Result<LoraConfig> {
    let v: serde_json::Value = serde_json::from_str(json)
        .map_err(|e| AdapterError::Refused(format!("adapter_config.json isn't valid: {e}")))?;
    let str_of = |k: &str| v.get(k).and_then(|x| x.as_str());
    // Off only when missing, null or `false`: PEFT treats `1` or `"true"` as on, so anything
    // else counts as on.
    let truthy = |k: &str| {
        !matches!(
            v.get(k),
            None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false))
        )
    };
    let non_empty = |k: &str| match v.get(k) {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::Object(m)) => !m.is_empty(),
        Some(serde_json::Value::Array(a)) => !a.is_empty(),
        Some(_) => true,
    };
    if str_of("peft_type") != Some("LORA") {
        return refuse("only LoRA adapters can be attached");
    }
    if truthy("use_dora") {
        return refuse("DoRA adapters aren't supported yet");
    }
    if truthy("use_rslora") {
        return refuse("rsLoRA adapters aren't supported yet");
    }
    for k in ["rank_pattern", "alpha_pattern"] {
        if non_empty(k) {
            return refuse("adapters with per-layer ranks aren't supported yet");
        }
    }
    if non_empty("modules_to_save") || non_empty("trainable_token_indices") {
        return refuse(
            "adapters that also change the embeddings or the output layer aren't supported yet",
        );
    }
    if non_empty("layers_to_transform") || non_empty("layer_replication") {
        return refuse("adapters for a subset of layers aren't supported yet");
    }
    if truthy("fan_in_fan_out") {
        return refuse("adapters with fan_in_fan_out aren't supported");
    }
    let Some(base) = str_of("base_model_name_or_path").filter(|b| !b.is_empty()) else {
        return refuse("the adapter doesn't say which model it was trained on");
    };
    let rank = v
        .get("r")
        .and_then(|x| x.as_u64())
        .filter(|&r| (1..=1024).contains(&r));
    let alpha = v
        .get("lora_alpha")
        .and_then(|x| x.as_f64())
        .filter(|a| a.is_finite() && *a > 0.0 && *a <= 65_504.0);
    let (Some(rank), Some(alpha)) = (rank, alpha) else {
        return refuse("the adapter's rank or alpha is missing or out of range");
    };
    Ok(LoraConfig {
        base: base.to_string(),
        rank,
        alpha: alpha as f32,
    })
}

// ---------- safetensors ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dtype {
    F16,
    Bf16,
    F32,
}

impl Dtype {
    fn size(self) -> u64 {
        match self {
            Dtype::F16 | Dtype::Bf16 => 2,
            Dtype::F32 => 4,
        }
    }
}

/// One tensor in a safetensors file: where its bytes are, from the start of the data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StTensor {
    pub name: String,
    pub dtype: Dtype,
    pub shape: Vec<u64>,
    pub begin: u64,
    pub end: u64,
}

/// A checked safetensors header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafeTensors {
    pub tensors: Vec<StTensor>,
    /// Where the data starts in the file.
    pub data_start: u64,
}

/// Reads and checks the header of the safetensors file at `path`.
pub fn read_safetensors(path: &Path) -> Result<SafeTensors> {
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    safetensors_of(&mut f, size)
}

/// [`read_safetensors`] over any reader of `file_size` bytes.
pub fn safetensors_of<R: Read>(f: &mut R, file_size: u64) -> Result<SafeTensors> {
    let bad = |why: String| AdapterError::Refused(format!("the adapter file isn't sound: {why}"));
    if file_size < 8 {
        return Err(bad("it's too short".into()));
    }
    let mut len = [0u8; 8];
    f.read_exact(&mut len)?;
    let n = u64::from_le_bytes(len);
    if n > MAX_HEADER || n > file_size - 8 {
        return Err(bad(format!("its header claims {n} bytes")));
    }
    let mut header = vec![0u8; n as usize];
    f.read_exact(&mut header)?;
    let data_start = 8 + n;
    let data_len = file_size - data_start;
    let v: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(&header).map_err(|e| bad(format!("its header isn't JSON: {e}")))?;
    if v.len() > MAX_TENSORS + 1 {
        return Err(bad(format!("it has {} entries", v.len())));
    }
    let mut tensors = Vec::with_capacity(v.len());
    for (name, t) in &v {
        if name == "__metadata__" {
            if !t
                .as_object()
                .is_some_and(|m| m.values().all(|x| x.is_string()))
            {
                return Err(bad("its metadata isn't text".into()));
            }
            continue;
        }
        let dtype = match t.get("dtype").and_then(|d| d.as_str()) {
            Some("F16") => Dtype::F16,
            Some("BF16") => Dtype::Bf16,
            Some("F32") => Dtype::F32,
            other => return Err(bad(format!("{name} has type {other:?}"))),
        };
        let shape: Option<Vec<u64>> = t
            .get("shape")
            .and_then(|s| s.as_array())
            .map(|a| a.iter().map(|x| x.as_u64()).collect::<Option<Vec<u64>>>())
            .and_then(|s| s);
        let offsets: Option<Vec<u64>> = t
            .get("data_offsets")
            .and_then(|s| s.as_array())
            .map(|a| a.iter().map(|x| x.as_u64()).collect::<Option<Vec<u64>>>())
            .and_then(|s| s);
        let offsets: Option<[u64; 2]> = offsets.and_then(|o| o.try_into().ok());
        let (Some(shape), Some([begin, end])) = (shape, offsets) else {
            return Err(bad(format!("{name} has no shape or offsets")));
        };
        let bytes = shape
            .iter()
            .try_fold(dtype.size(), |acc, &d| acc.checked_mul(d));
        if shape.len() > 4 || begin > end || end > data_len || bytes != Some(end - begin) {
            return Err(bad(format!(
                "{name}'s shape {shape:?} doesn't match its bytes {begin}..{end}"
            )));
        }
        tensors.push(StTensor {
            name: name.clone(),
            dtype,
            shape,
            begin,
            end,
        });
    }
    // The data is the tensors, back to back: no overlaps, no gaps, nothing after.
    let mut by_offset: Vec<&StTensor> = tensors.iter().collect();
    by_offset.sort_by_key(|t| (t.begin, t.end));
    let mut at = 0;
    for t in by_offset {
        if t.begin != at {
            return Err(bad(format!(
                "{} starts at {} instead of {at}",
                t.name, t.begin
            )));
        }
        at = t.end;
    }
    if at != data_len {
        return Err(bad(format!(
            "{} bytes after the last tensor",
            data_len - at
        )));
    }
    Ok(SafeTensors {
        tensors,
        data_start,
    })
}

// ---------- names and shapes ----------

/// The modules a LoRA may change: PEFT's name, llama.cpp's, and whether it's an attention
/// projection with rows llama.cpp reorders for `llama` (q, k).
const MODULES: [(&str, &str, &str); 7] = [
    ("self_attn", "q_proj", "attn_q"),
    ("self_attn", "k_proj", "attn_k"),
    ("self_attn", "v_proj", "attn_v"),
    ("self_attn", "o_proj", "attn_output"),
    ("mlp", "gate_proj", "ffn_gate"),
    ("mlp", "up_proj", "ffn_up"),
    ("mlp", "down_proj", "ffn_down"),
];

fn peft_module(gguf: &str) -> &str {
    MODULES.iter().find(|m| m.2 == gguf).map_or(gguf, |m| m.1)
}

/// `base_model.model.model.layers.{i}.{group}.{proj}.lora_{A|B}.weight` → (layer, llama.cpp
/// module, is A).
fn parse_peft_name(name: &str) -> Option<(u64, &'static str, bool)> {
    let rest = name.strip_prefix("base_model.model.model.layers.")?;
    let (layer, rest) = rest.split_once('.')?;
    let layer: u64 = layer.parse().ok().filter(|_| !layer.starts_with('+'))?;
    let (group, rest) = rest.split_once('.')?;
    let (proj, rest) = rest.split_once('.')?;
    let a = match rest {
        "lora_A.weight" => true,
        "lora_B.weight" => false,
        _ => return None,
    };
    let m = MODULES.iter().find(|m| m.0 == group && m.1 == proj)?;
    Some((layer, m.2, a))
}

/// One changed base tensor: `blk.{layer}.{module}.weight`, its input and output widths as
/// the adapter has them, and the rank.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Pair {
    layer: u64,
    module: &'static str,
    inputs: u64,
    outputs: u64,
    rank: u64,
}

impl Pair {
    fn target(&self) -> String {
        format!("blk.{}.{}.weight", self.layer, self.module)
    }
}

/// Whether every pair fits the base model, with the first reason it doesn't.
fn check_pairs(arch: Option<&str>, pairs: &[Pair], base: &Gguf) -> Result<()> {
    let base_arch = base.arch();
    if !ARCHITECTURES.contains(&base_arch) {
        return refuse(format!(
            "adapters for {base_arch} models aren't supported yet"
        ));
    }
    if let Some(a) = arch
        && a != base_arch
    {
        return refuse(format!(
            "the adapter is for {a} models, this model is {base_arch}"
        ));
    }
    if pairs.is_empty() {
        return refuse("the adapter changes nothing");
    }
    let layers = base.arch_u64("block_count").unwrap_or(0);
    let width = base.arch_u64("embedding_length");
    let tensors: BTreeMap<&str, &crate::gguf::TensorInfo> =
        base.tensors.iter().map(|t| (t.name.as_str(), t)).collect();
    for p in pairs {
        if p.layer >= layers {
            return refuse(format!(
                "the adapter changes layer {}, this model has {layers}",
                p.layer
            ));
        }
        let name = p.target();
        let Some(t) = tensors.get(name.as_str()) else {
            return refuse(format!(
                "layer {}'s {} isn't in this model",
                p.layer,
                peft_module(p.module)
            ));
        };
        // ggml dims: [inputs, outputs].
        let (inputs, outputs) = match t.dims.as_slice() {
            [i, o] => (*i, *o),
            _ => return refuse(format!("{name} isn't a matrix in this model")),
        };
        let what = format!("layer {}'s {}", p.layer, peft_module(p.module));
        if inputs != p.inputs {
            return refuse(format!(
                "{what} takes {inputs} inputs here, the adapter expects {}",
                p.inputs
            ));
        }
        if outputs != p.outputs {
            return refuse(format!(
                "{what} is {outputs} wide here, the adapter expects {}",
                p.outputs
            ));
        }
        if p.module == "attn_q"
            && let Some(w) = width
            && w != p.inputs
        {
            return refuse(format!(
                "this model's hidden size is {w}, the adapter expects {}",
                p.inputs
            ));
        }
    }
    Ok(())
}

/// The pairs of a PEFT safetensors file: each module's A `[rank, inputs]` and B
/// `[outputs, rank]`, both present, at the config's rank. The tensors, by name.
fn peft_pairs<'s>(
    st: &'s SafeTensors,
    cfg: &LoraConfig,
) -> Result<Vec<(Pair, &'s StTensor, &'s StTensor)>> {
    let mut a: BTreeMap<(u64, &str), &StTensor> = BTreeMap::new();
    let mut b: BTreeMap<(u64, &str), &StTensor> = BTreeMap::new();
    for t in &st.tensors {
        let Some((layer, module, is_a)) = parse_peft_name(&t.name) else {
            return refuse(format!(
                "the adapter changes {}, which isn't supported yet",
                t.name
            ));
        };
        let side = if is_a { &mut a } else { &mut b };
        if side.insert((layer, module), t).is_some() {
            return refuse(format!("the adapter has {} twice", t.name));
        }
    }
    if a.len() != b.len() || a.keys().any(|k| !b.contains_key(k)) {
        return refuse("the adapter has a LoRA half without its other half");
    }
    let mut out = vec![];
    for (k, ta) in a {
        let tb = b[&k];
        let (&[ra, inputs], &[outputs, rb]) = (ta.shape.as_slice(), tb.shape.as_slice()) else {
            return refuse(format!("{}'s LoRA tensors aren't matrices", ta.name));
        };
        if ra != cfg.rank || rb != cfg.rank {
            return refuse(format!(
                "{} has rank {ra}/{rb}, the adapter config says {}",
                ta.name, cfg.rank
            ));
        }
        out.push((
            Pair {
                layer: k.0,
                module: k.1,
                inputs,
                outputs,
                rank: cfg.rank,
            },
            ta,
            tb,
        ));
    }
    Ok(out)
}

/// The Hub repo a GGUF adapter says it was trained on (`general.base_model.0.repo_url`).
pub fn gguf_base(adapter: &Gguf) -> Option<&str> {
    adapter
        .str("general.base_model.0.repo_url")?
        .strip_prefix("https://huggingface.co/")
}

/// Refuses an adapter trained on another repo than `base_repo`, the one the local model was
/// made from (Hub repo ids compare without case).
pub(crate) fn pin(adapter_base: Option<&str>, base_repo: &str) -> Result<()> {
    match adapter_base {
        None => refuse("the adapter doesn't say which model it was trained on"),
        Some(a) if a.eq_ignore_ascii_case(base_repo) => Ok(()),
        Some(a) => refuse(format!(
            "the adapter was trained on {a}, this model is {base_repo}"
        )),
    }
}

/// Checks a GGUF LoRA adapter against the base model it would be loaded with, made from the
/// Hub repo `base_repo`. The adapter must be a LoRA adapter, trained on that repo and for the
/// same architecture, and every tensor must fit the one it changes.
pub fn match_base(adapter: &Gguf, base: &Gguf, base_repo: &str) -> Result<()> {
    if adapter.str("general.type") != Some("adapter") || adapter.str("adapter.type") != Some("lora")
    {
        return refuse("the file isn't a LoRA adapter");
    }
    pin(gguf_base(adapter), base_repo)?;
    type Halves<'a> = (Option<&'a [u64]>, Option<&'a [u64]>);
    let mut halves: BTreeMap<(u64, &str), Halves<'_>> = BTreeMap::new();
    for t in &adapter.tensors {
        let parsed = t.name.strip_prefix("blk.").and_then(|r| {
            let (layer, r) = r.split_once('.')?;
            let layer: u64 = layer.parse().ok()?;
            let (module, half) = r.split_once(".weight.")?;
            let module = MODULES.iter().find(|m| m.2 == module)?.2;
            Some((layer, module, half))
        });
        // Only the exact name llama.cpp looks up (no `+5` or `05` for layer 5).
        let parsed = parsed.filter(|(layer, module, half)| {
            t.name == format!("blk.{layer}.{module}.weight.{half}")
        });
        let Some((layer, module, half)) = parsed else {
            return refuse(format!(
                "the adapter changes {}, which isn't supported yet",
                t.name
            ));
        };
        let e = halves.entry((layer, module)).or_default();
        let slot = match half {
            "lora_a" => &mut e.0,
            "lora_b" => &mut e.1,
            _ => return refuse(format!("the adapter has an unknown tensor {}", t.name)),
        };
        if slot.replace(t.dims.as_slice()).is_some() {
            return refuse(format!("the adapter has {} twice", t.name));
        }
    }
    let mut pairs = vec![];
    for ((layer, module), h) in halves {
        // ggml dims: A [inputs, rank], B [rank, outputs].
        let (Some(&[inputs, ra]), Some(&[rb, outputs])) = h else {
            return refuse(format!(
                "layer {layer}'s {} has a LoRA half without its other half",
                peft_module(module)
            ));
        };
        if ra != rb {
            return refuse(format!(
                "layer {layer}'s {} has ranks {ra} and {rb}",
                peft_module(module)
            ));
        }
        pairs.push(Pair {
            layer,
            module,
            inputs,
            outputs,
            rank: ra,
        });
    }
    check_pairs(Some(adapter.arch()), &pairs, base)
}

// ---------- conversion ----------

/// f32 to f16, rounding to nearest even. `None` for a value f16 can't hold.
fn f16_bits(x: f32) -> Option<u16> {
    if !x.is_finite() {
        return None;
    }
    let b = x.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let exp = ((b >> 23) & 0xff) as i32;
    let man = b & 0x7f_ffff;
    let e = exp - 127 + 15;
    if e >= 0x1f {
        return None;
    }
    if e <= 0 {
        if e < -10 {
            return Some(sign);
        }
        let m = man | 0x80_0000;
        let shift = (14 - e) as u32;
        let (q, rem, half) = (m >> shift, m & ((1 << shift) - 1), 1 << (shift - 1));
        let h = q + u32::from(rem > half || (rem == half && q & 1 == 1));
        return Some(sign | h as u16);
    }
    let q = ((e as u32) << 10) | (man >> 13);
    let rem = man & 0x1fff;
    let h = q + u32::from(rem > 0x1000 || (rem == 0x1000 && q & 1 == 1));
    // Rounding up can carry into the exponent; past the largest finite value is infinity.
    (h < 0x7c00).then_some(sign | h as u16)
}

/// The tensor's values as f16 bytes (little-endian).
fn to_f16(dtype: Dtype, raw: &[u8], name: &str) -> Result<Vec<u8>> {
    let too_big = || AdapterError::Refused(format!("{name} has a value f16 can't hold"));
    match dtype {
        Dtype::F16 => {
            if raw
                .as_chunks::<2>()
                .0
                .iter()
                .any(|c| u16::from_le_bytes(*c) & 0x7c00 == 0x7c00)
            {
                return Err(too_big());
            }
            Ok(raw.to_vec())
        }
        Dtype::Bf16 => raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| f16_bits(f32::from_bits(u32::from(u16::from_le_bytes(*c)) << 16)))
            .collect::<Option<Vec<u16>>>()
            .map(|v| v.into_iter().flat_map(u16::to_le_bytes).collect())
            .ok_or_else(too_big),
        Dtype::F32 => raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f16_bits(f32::from_le_bytes(*c)))
            .collect::<Option<Vec<u16>>>()
            .map(|v| v.into_iter().flat_map(u16::to_le_bytes).collect())
            .ok_or_else(too_big),
    }
}

/// llama.cpp's `llama` converter reorders each head's q and k rows (from two halves to
/// interleaved pairs). The adapter's B rows are the base's output rows, so they move too.
fn permute_rows(data: &[u8], rows: u64, row_bytes: usize, heads: u64) -> Option<Vec<u8>> {
    if heads == 0 || !rows.is_multiple_of(heads * 2) {
        return None;
    }
    let d = (rows / heads) as usize;
    let mut out = vec![0u8; data.len()];
    for h in 0..heads as usize {
        for j in 0..d / 2 {
            for k in 0..2 {
                let new = h * d + j * 2 + k;
                let old = h * d + k * (d / 2) + j;
                out[new * row_bytes..(new + 1) * row_bytes]
                    .copy_from_slice(&data[old * row_bytes..(old + 1) * row_bytes]);
            }
        }
    }
    Some(out)
}

const ALIGN: u64 = 32;
const GGML_F16: u32 = 1;

fn pad(n: u64) -> u64 {
    n.div_ceil(ALIGN) * ALIGN
}

fn put_str(w: &mut impl Write, s: &str) -> std::io::Result<()> {
    w.write_all(&(s.len() as u64).to_le_bytes())?;
    w.write_all(s.as_bytes())
}

/// Converts the PEFT adapter in `safetensors` (read with [`read_safetensors`], config from
/// [`peft_config`]) into a GGUF LoRA adapter for `base`, made from the Hub repo `base_repo`,
/// at `out`. It's checked against both first, so nothing is written for an adapter that
/// doesn't fit.
pub fn convert_peft(
    cfg: &LoraConfig,
    safetensors: &Path,
    base: &Gguf,
    base_repo: &str,
    out: &Path,
) -> Result<()> {
    pin(Some(&cfg.base), base_repo)?;
    let mut src = std::fs::File::open(safetensors)?;
    let size = src.metadata()?.len();
    let st = safetensors_of(&mut src, size)?;
    let pairs = peft_pairs(&st, cfg)?;
    let plain: Vec<Pair> = pairs.iter().map(|p| p.0.clone()).collect();
    check_pairs(None, &plain, base)?;
    let arch = base.arch().to_string();
    let heads = |key: &str| base.arch_u64(key);
    let (n_head, n_head_kv) = (
        heads("attention.head_count"),
        heads("attention.head_count_kv").or(heads("attention.head_count")),
    );

    // GGUF names, dims (ggml order) and f16 sizes, in the order written.
    let mut tensors: Vec<(String, [u64; 2], &StTensor, Option<u64>)> = vec![];
    for (p, a, b) in &pairs {
        // Only `llama`'s q and k rows are reordered, by their number of heads.
        let reorder = match (arch.as_str(), p.module) {
            ("llama", "attn_q") => Some(n_head),
            ("llama", "attn_k") => Some(n_head_kv),
            _ => None,
        };
        let reorder = match reorder {
            Some(None) => return refuse("this model doesn't say how many attention heads it has"),
            Some(Some(h)) => Some(h),
            None => None,
        };
        tensors.push((
            format!("{}.lora_a", p.target()),
            [p.inputs, p.rank],
            a,
            None,
        ));
        tensors.push((
            format!("{}.lora_b", p.target()),
            [p.rank, p.outputs],
            b,
            reorder,
        ));
    }
    tensors.sort_by(|x, y| x.0.cmp(&y.0));

    // Next to `out`, never an existing file (another conversion's, or anything else).
    let tmp = {
        let mut name = out.as_os_str().to_owned();
        name.push(".partial");
        std::path::PathBuf::from(name)
    };
    // Created here, so the cleanup below only ever removes a file this call made.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let result = (|| -> Result<()> {
        let mut w = BufWriter::new(file);
        let kv: [(&str, &str); 3] = [
            ("general.architecture", &arch),
            ("general.type", "adapter"),
            ("adapter.type", "lora"),
        ];
        w.write_all(b"GGUF")?;
        w.write_all(&3u32.to_le_bytes())?;
        w.write_all(&(tensors.len() as u64).to_le_bytes())?;
        w.write_all(&(kv.len() as u64 + 3).to_le_bytes())?;
        for (k, v) in kv {
            put_str(&mut w, k)?;
            w.write_all(&8u32.to_le_bytes())?;
            put_str(&mut w, v)?;
        }
        put_str(&mut w, "adapter.lora.alpha")?;
        w.write_all(&6u32.to_le_bytes())?;
        w.write_all(&cfg.alpha.to_le_bytes())?;
        put_str(&mut w, "general.base_model.count")?;
        w.write_all(&4u32.to_le_bytes())?;
        w.write_all(&1u32.to_le_bytes())?;
        put_str(&mut w, "general.base_model.0.repo_url")?;
        w.write_all(&8u32.to_le_bytes())?;
        put_str(&mut w, &format!("https://huggingface.co/{}", cfg.base))?;
        let mut offset = 0u64;
        for (name, dims, _, _) in &tensors {
            put_str(&mut w, name)?;
            w.write_all(&2u32.to_le_bytes())?;
            for d in dims {
                w.write_all(&d.to_le_bytes())?;
            }
            w.write_all(&GGML_F16.to_le_bytes())?;
            w.write_all(&offset.to_le_bytes())?;
            offset += pad(dims[0] * dims[1] * 2);
        }
        let header = w.stream_position()?;
        let zeros = [0u8; ALIGN as usize];
        w.write_all(&zeros[..(pad(header) - header) as usize])?;
        for (name, dims, t, reorder) in &tensors {
            let mut raw = vec![0u8; (t.end - t.begin) as usize];
            src.seek(SeekFrom::Start(st.data_start + t.begin))?;
            src.read_exact(&mut raw)?;
            let mut data = to_f16(t.dtype, &raw, &t.name)?;
            if let Some(heads) = reorder {
                // B is [outputs, rank] row-major: one row per output.
                data = permute_rows(&data, dims[1], (dims[0] * 2) as usize, *heads).ok_or_else(
                    || {
                        AdapterError::Refused(format!(
                            "{name}'s rows don't split into {heads} attention heads"
                        ))
                    },
                )?;
            }
            w.write_all(&data)?;
            let n = data.len() as u64;
            w.write_all(&zeros[..(pad(n) - n) as usize])?;
        }
        w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        Ok(())
    })();
    match result {
        Ok(()) => Ok(std::fs::rename(&tmp, out)?),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
