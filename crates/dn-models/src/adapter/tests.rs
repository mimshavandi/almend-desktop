use super::*;
use crate::gguf::write::{V, gguf};

pub(crate) fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("dn-adapter-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A safetensors file of `(name, dtype, shape, data)`, back to back.
pub(crate) fn safetensors(tensors: &[(&str, &str, &[u64], Vec<u8>)]) -> Vec<u8> {
    let mut header = serde_json::Map::new();
    header.insert("__metadata__".into(), serde_json::json!({"format": "pt"}));
    let mut at = 0;
    for (name, dtype, shape, data) in tensors {
        header.insert(
            (*name).into(),
            serde_json::json!({"dtype": dtype, "shape": shape, "data_offsets": [at, at + data.len()]}),
        );
        at += data.len();
    }
    let h = serde_json::to_vec(&header).unwrap();
    let mut out = (h.len() as u64).to_le_bytes().to_vec();
    out.extend(h);
    for t in tensors {
        out.extend(&t.3);
    }
    out
}

pub(crate) fn f32s(v: impl IntoIterator<Item = f32>) -> Vec<u8> {
    v.into_iter().flat_map(f32::to_le_bytes).collect()
}

fn read(bytes: &[u8]) -> Result<SafeTensors> {
    safetensors_of(&mut &bytes[..], bytes.len() as u64)
}

pub(crate) const CONFIG: &str = r#"{"peft_type":"LORA","base_model_name_or_path":"org/Base-8","r":2,"lora_alpha":4,
    "use_dora":false,"rank_pattern":{},"alpha_pattern":{},"modules_to_save":null,"fan_in_fan_out":false}"#;

/// A `llama` base: 2 layers, hidden size 8, 2 query heads of 4, 1 key/value head.
pub(crate) fn base(arch: &str) -> Gguf {
    let key = |k: &str| format!("{arch}.{k}");
    let (bc, el, hc, hk) = (
        key("block_count"),
        key("embedding_length"),
        key("attention.head_count"),
        key("attention.head_count_kv"),
    );
    let mut tensors: Vec<(String, Vec<u64>)> = vec![];
    for l in 0..2 {
        tensors.push((format!("blk.{l}.attn_q.weight"), vec![8, 8]));
        tensors.push((format!("blk.{l}.attn_k.weight"), vec![8, 4]));
        tensors.push((format!("blk.{l}.ffn_down.weight"), vec![16, 8]));
    }
    let t: Vec<(&str, &[u64], u32, u64)> = tensors
        .iter()
        .map(|(n, d)| (n.as_str(), d.as_slice(), 0, d.iter().product::<u64>() * 4))
        .collect();
    let bytes = gguf(
        &[
            ("general.architecture", V::Str(arch)),
            (&bc, V::U32(2)),
            (&el, V::U32(8)),
            (&hc, V::U32(2)),
            (&hk, V::U32(1)),
        ],
        &t,
    );
    Gguf::read(std::io::Cursor::new(&bytes), bytes.len() as u64).unwrap()
}

/// A PEFT adapter for layer 0's q_proj, k_proj and down_proj at rank 2, with values that
/// say where they came from.
pub(crate) fn peft(q_inputs: u64) -> Vec<u8> {
    let n = |r: u64, c: u64, base: f32| f32s((0..r * c).map(move |i| base + i as f32));
    let p = "base_model.model.model.layers.0";
    safetensors(&[
        (
            &format!("{p}.self_attn.q_proj.lora_A.weight"),
            "F32",
            &[2, q_inputs],
            n(2, q_inputs, 0.0),
        ),
        (
            &format!("{p}.self_attn.q_proj.lora_B.weight"),
            "F32",
            &[8, 2],
            n(8, 2, 100.0),
        ),
        (
            &format!("{p}.self_attn.k_proj.lora_A.weight"),
            "F32",
            &[2, 8],
            n(2, 8, 200.0),
        ),
        (
            &format!("{p}.self_attn.k_proj.lora_B.weight"),
            "F32",
            &[4, 2],
            n(4, 2, 300.0),
        ),
        (
            &format!("{p}.mlp.down_proj.lora_A.weight"),
            "BF16",
            &[2, 16],
            [0x80, 0x3f].repeat(32),
        ),
        (
            &format!("{p}.mlp.down_proj.lora_B.weight"),
            "F16",
            &[8, 2],
            [0x00, 0x3c].repeat(16),
        ),
    ])
}

fn tensor_data(path: &Path, g: &Gguf, name: &str) -> Vec<u8> {
    let t = g.tensors.iter().find(|t| t.name == name).unwrap();
    let bytes = std::fs::read(path).unwrap();
    let start = pad(g.layout.header_len) + t.offset;
    bytes[start as usize..(start + t.n_elements() * 2) as usize].to_vec()
}

fn halves(v: &[u8]) -> Vec<f32> {
    // Exact for the small integers used here.
    v.as_chunks::<2>()
        .0
        .iter()
        .map(|c| {
            let h = u16::from_le_bytes(*c);
            let e = i32::from((h >> 10) & 0x1f);
            let m = f32::from(h & 0x3ff);
            if e == 0 {
                m * 2f32.powi(-24)
            } else {
                (1.0 + m / 1024.0) * 2f32.powi(e - 15)
            }
        })
        .collect()
}

#[test]
fn f16_rounds_to_nearest_even_and_refuses_what_it_cant_hold() {
    assert_eq!(f16_bits(1.0), Some(0x3c00));
    assert_eq!(f16_bits(-2.0), Some(0xc000));
    assert_eq!(f16_bits(0.1), Some(0x2e66));
    assert_eq!(f16_bits(65504.0), Some(0x7bff));
    assert_eq!(
        f16_bits(2f32.powi(-24)),
        Some(0x0001),
        "the smallest subnormal"
    );
    assert_eq!(
        f16_bits(2f32.powi(-14)),
        Some(0x0400),
        "the smallest normal"
    );
    assert_eq!(f16_bits(1e-10), Some(0));
    // Halfway between 1.0 and the next f16: to even (1.0).
    assert_eq!(f16_bits(1.0 + 2f32.powi(-11)), Some(0x3c00));
    assert_eq!(f16_bits(1.0 + 3.0 * 2f32.powi(-11)), Some(0x3c02));
    assert_eq!(f16_bits(65520.0), None, "rounds past the largest f16");
    assert_eq!(f16_bits(f32::NAN), None);
    assert_eq!(f16_bits(f32::INFINITY), None);
}

#[test]
fn only_plain_lora_configs_are_read() {
    let c = peft_config(CONFIG).unwrap();
    assert_eq!(
        c,
        LoraConfig {
            base: "org/Base-8".into(),
            rank: 2,
            alpha: 4.0
        }
    );
    for (k, v, why) in [
        ("use_dora", "true", "DoRA"),
        ("use_rslora", "true", "rsLoRA"),
        ("rank_pattern", r#"{"q_proj":8}"#, "per-layer ranks"),
        ("modules_to_save", r#"["lm_head"]"#, "embeddings"),
        ("layers_to_transform", "[0]", "subset of layers"),
    ] {
        // A later key wins in serde_json, so put the override last.
        let json = CONFIG.trim_end_matches('}').to_string() + &format!(",\"{k}\":{v}}}");
        let e = peft_config(&json).unwrap_err().to_string();
        assert!(e.contains(why), "{k}: {e}");
    }
    // Anything but missing, null or false counts as on.
    for flag in ["use_dora", "use_rslora", "fan_in_fan_out"] {
        for on in ["1", "\"true\"", "\"false\"", "0", "{}", "[]"] {
            let json = CONFIG.trim_end_matches('}').to_string() + &format!(",\"{flag}\":{on}}}");
            assert!(peft_config(&json).is_err(), "{flag}: {on}");
        }
        for off in ["null", "false"] {
            let json = CONFIG.trim_end_matches('}').to_string() + &format!(",\"{flag}\":{off}}}");
            assert!(peft_config(&json).is_ok(), "{flag}: {off}");
        }
    }
    let no_base = CONFIG.replace("\"org/Base-8\"", "\"\"");
    assert!(
        peft_config(&no_base)
            .unwrap_err()
            .to_string()
            .contains("which model")
    );
    let ia3 = CONFIG.replace("\"LORA\"", "\"IA3\"");
    assert!(peft_config(&ia3).is_err());
    let big_rank = CONFIG.replace("\"r\":2", "\"r\":0");
    assert!(peft_config(&big_rank).is_err());
}

#[test]
fn a_safetensors_file_is_read_only_when_its_layout_is_sound() {
    let ok = safetensors(&[
        ("a", "F32", &[2, 2], f32s([1.0; 4])),
        ("b", "BF16", &[3], vec![0; 6]),
    ]);
    let st = read(&ok).unwrap();
    assert_eq!(st.tensors.len(), 2);
    assert_eq!(st.data_start + 22, ok.len() as u64);

    let unsound = |bytes: Vec<u8>, why: &str| {
        let e = read(&bytes).unwrap_err().to_string();
        assert!(e.contains("isn't sound") && e.contains(why), "{why}: {e}");
    };
    // The header length is bounded by the file and by MAX_HEADER.
    let mut long = ok.clone();
    long[..8].copy_from_slice(&(ok.len() as u64).to_le_bytes());
    unsound(long, "header claims");
    let mut huge = ok.clone();
    huge[..8].copy_from_slice(&(MAX_HEADER + 1).to_le_bytes());
    unsound(huge, "header claims");
    unsound(vec![1, 2, 3], "too short");
    // Bytes after the last tensor.
    let mut trailing = ok.clone();
    trailing.push(0);
    unsound(trailing, "after the last tensor");
    // A shape that doesn't match its bytes, an unknown dtype, overlapping or out of range.
    // Edits the header, keeping its length prefix right.
    let edit = |from: &str, to: &str| {
        let n = u64::from_le_bytes(ok[..8].try_into().unwrap()) as usize;
        let header = String::from_utf8(ok[8..8 + n].to_vec()).unwrap();
        assert!(header.contains(from), "{from}");
        let header = header.replace(from, to);
        let mut out = (header.len() as u64).to_le_bytes().to_vec();
        out.extend(header.as_bytes());
        out.extend(&ok[8 + n..]);
        out
    };
    unsound(edit("[2,2]", "[2,3]"), "doesn't match");
    unsound(edit("\"BF16\"", "\"I64\""), "type");
    unsound(edit("[16,22]", "[10,16]"), "starts at");
    unsound(edit("[0,16]", "[0,99]"), "doesn't match");
}

#[test]
fn a_peft_adapter_converts_to_a_gguf_adapter_that_fits_its_base() {
    let d = dir("convert");
    let src = d.join("adapter_model.safetensors");
    std::fs::write(&src, peft(8)).unwrap();
    let out = d.join("adapter.gguf");
    let llama = base("llama");
    convert_peft(
        &peft_config(CONFIG).unwrap(),
        &src,
        &llama,
        "org/Base-8",
        &out,
    )
    .unwrap();

    // The model check's structure checks pass, and it matches its base.
    let findings = crate::check::structure(&out).unwrap();
    assert!(
        findings
            .iter()
            .all(|f| f.severity != crate::check::Severity::Blocked),
        "{findings:?}"
    );
    let g = Gguf::open(&out).unwrap();
    match_base(&g, &llama, "org/Base-8").unwrap();
    assert_eq!(g.str("general.type"), Some("adapter"));
    assert_eq!(g.str("adapter.type"), Some("lora"));
    assert_eq!(g.arch(), "llama");
    assert_eq!(
        g.str("general.base_model.0.repo_url"),
        Some("https://huggingface.co/org/Base-8")
    );
    let dims: BTreeMap<&str, &[u64]> = g
        .tensors
        .iter()
        .map(|t| (t.name.as_str(), t.dims.as_slice()))
        .collect();
    assert_eq!(dims["blk.0.attn_q.weight.lora_a"], &[8, 2]);
    assert_eq!(dims["blk.0.attn_q.weight.lora_b"], &[2, 8]);
    assert_eq!(dims["blk.0.attn_k.weight.lora_b"], &[2, 4]);
    assert_eq!(dims["blk.0.ffn_down.weight.lora_a"], &[16, 2]);
    assert!(g.tensors.iter().all(|t| t.ggml_type == GGML_F16));

    // A is copied as is; B's q rows are reordered per head (2 heads of 4 rows: 0,2,1,3).
    let a = halves(&tensor_data(&out, &g, "blk.0.attn_q.weight.lora_a"));
    assert_eq!(a, (0..16).map(|i| i as f32).collect::<Vec<_>>());
    let b = halves(&tensor_data(&out, &g, "blk.0.attn_q.weight.lora_b"));
    let row = |r: usize| [100.0 + 2.0 * r as f32, 101.0 + 2.0 * r as f32];
    let want: Vec<f32> = [0, 2, 1, 3, 4, 6, 5, 7]
        .iter()
        .flat_map(|&r| row(r))
        .collect();
    assert_eq!(b, want);
    // k has one head of 4 rows: 0,2,1,3.
    let k = halves(&tensor_data(&out, &g, "blk.0.attn_k.weight.lora_b"));
    let krow = |r: usize| [300.0 + 2.0 * r as f32, 301.0 + 2.0 * r as f32];
    let kwant: Vec<f32> = [0, 2, 1, 3].iter().flat_map(|&r| krow(r)).collect();
    assert_eq!(k, kwant);
    // bf16 1.0 and f16 1.0 come through as f16 1.0; ffn rows aren't reordered.
    assert!(
        halves(&tensor_data(&out, &g, "blk.0.ffn_down.weight.lora_a"))
            .iter()
            .all(|&x| x == 1.0)
    );

    // qwen3 keeps the rows as they are.
    let out3 = d.join("adapter-qwen3.gguf");
    convert_peft(
        &peft_config(CONFIG).unwrap(),
        &src,
        &base("qwen3"),
        "org/Base-8",
        &out3,
    )
    .unwrap();
    let g3 = Gguf::open(&out3).unwrap();
    let b3 = halves(&tensor_data(&out3, &g3, "blk.0.attn_q.weight.lora_b"));
    assert_eq!(b3, (0..16).map(|i| 100.0 + i as f32).collect::<Vec<_>>());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn an_adapter_that_does_not_fit_is_refused_with_the_reason_and_nothing_is_written() {
    let d = dir("refuse");
    let cfg = peft_config(CONFIG).unwrap();
    let refused = |bytes: Vec<u8>, base: &Gguf, why: &str| {
        let src = d.join("a.safetensors");
        std::fs::write(&src, bytes).unwrap();
        let out = d.join("a.gguf");
        let e = convert_peft(&cfg, &src, base, "org/Base-8", &out)
            .unwrap_err()
            .to_string();
        assert!(e.contains(why), "{why}: {e}");
        assert!(!out.exists() && !out.with_extension("partial").exists());
    };
    // Trained on a model with a hidden size of 16: same architecture, another size.
    refused(
        peft(16),
        &base("llama"),
        "layer 0's q_proj takes 8 inputs here, the adapter expects 16",
    );
    refused(
        peft(8),
        &base("gemma3"),
        "adapters for gemma3 models aren't supported yet",
    );
    // A layer the base doesn't have, a module that isn't mapped, half a pair.
    let p = "base_model.model.model.layers";
    let two = |a: &str, b: &str| {
        safetensors(&[
            (a, "F32", &[2, 8], f32s([0.0; 16])),
            (b, "F32", &[8, 2], f32s([0.0; 16])),
        ])
    };
    refused(
        two(
            &format!("{p}.5.self_attn.q_proj.lora_A.weight"),
            &format!("{p}.5.self_attn.q_proj.lora_B.weight"),
        ),
        &base("llama"),
        "changes layer 5, this model has 2",
    );
    refused(
        two(
            "base_model.model.lm_head.lora_A.weight",
            "base_model.model.lm_head.lora_B.weight",
        ),
        &base("llama"),
        "lm_head.lora_A.weight, which isn't supported yet",
    );
    refused(
        two(
            &format!("{p}.0.self_attn.q_proj.lora_A.weight"),
            &format!("{p}.0.self_attn.k_proj.lora_B.weight"),
        ),
        &base("llama"),
        "without its other half",
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_layer_number_llama_cpp_would_not_find_is_refused() {
    let llama = base("llama");
    for layer in ["+0", "00"] {
        let bytes = gguf(
            &[
                ("general.architecture", V::Str("llama")),
                ("general.type", V::Str("adapter")),
                ("adapter.type", V::Str("lora")),
                (
                    "general.base_model.0.repo_url",
                    V::Str("https://huggingface.co/org/Base-8"),
                ),
            ],
            &[
                (&format!("blk.{layer}.attn_q.weight.lora_a"), &[8, 2], 1, 32),
                (&format!("blk.{layer}.attn_q.weight.lora_b"), &[2, 8], 1, 32),
            ],
        );
        let g = Gguf::read(std::io::Cursor::new(&bytes), bytes.len() as u64).unwrap();
        let e = match_base(&g, &llama, "org/Base-8")
            .unwrap_err()
            .to_string();
        assert!(e.contains("isn't supported yet"), "{layer}: {e}");
    }
}

#[test]
fn a_conversion_never_overwrites_a_file_it_did_not_make() {
    let d = dir("partial");
    let src = d.join("a.safetensors");
    std::fs::write(&src, peft(8)).unwrap();
    let out = d.join("a.gguf");
    // Another conversion's file in the way: this one fails, and leaves it alone.
    std::fs::write(d.join("a.gguf.partial"), b"theirs").unwrap();
    assert!(
        convert_peft(
            &peft_config(CONFIG).unwrap(),
            &src,
            &base("llama"),
            "org/Base-8",
            &out
        )
        .is_err()
    );
    assert_eq!(std::fs::read(d.join("a.gguf.partial")).unwrap(), b"theirs");
    // A sibling with another extension doesn't share the temp name.
    std::fs::remove_file(d.join("a.gguf.partial")).unwrap();
    std::fs::write(d.join("a.partial"), b"sibling").unwrap();
    convert_peft(
        &peft_config(CONFIG).unwrap(),
        &src,
        &base("llama"),
        "org/Base-8",
        &out,
    )
    .unwrap();
    assert_eq!(std::fs::read(d.join("a.partial")).unwrap(), b"sibling");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_gguf_adapter_is_matched_to_its_base() {
    let d = dir("match");
    let src = d.join("a.safetensors");
    std::fs::write(&src, peft(8)).unwrap();
    let out = d.join("a.gguf");
    convert_peft(
        &peft_config(CONFIG).unwrap(),
        &src,
        &base("llama"),
        "org/Base-8",
        &out,
    )
    .unwrap();
    let g = Gguf::open(&out).unwrap();
    let e = match_base(&g, &base("qwen3"), "org/Base-8")
        .unwrap_err()
        .to_string();
    assert_eq!(e, "the adapter is for llama models, this model is qwen3");
    // A model whose q_proj is wider than the adapter's.
    let bytes = gguf(
        &[
            ("general.architecture", V::Str("llama")),
            ("llama.block_count", V::U32(2)),
            ("llama.embedding_length", V::U32(8)),
        ],
        &[
            ("blk.0.attn_q.weight", &[8, 16], 0, 512),
            ("blk.0.attn_k.weight", &[8, 4], 0, 128),
            ("blk.0.ffn_down.weight", &[16, 8], 0, 512),
        ],
    );
    let wide = Gguf::read(std::io::Cursor::new(&bytes), bytes.len() as u64).unwrap();
    let e = match_base(&g, &wide, "org/Base-8").unwrap_err().to_string();
    assert_eq!(e, "layer 0's q_proj is 16 wide here, the adapter expects 8");
    // Same shapes, but trained on another repo: refused, in both directions.
    let e = match_base(&g, &base("llama"), "org/Other-8")
        .unwrap_err()
        .to_string();
    assert_eq!(
        e,
        "the adapter was trained on org/Base-8, this model is org/Other-8"
    );
    match_base(&g, &base("llama"), "ORG/base-8").unwrap();
    let e = convert_peft(
        &peft_config(CONFIG).unwrap(),
        &src,
        &base("llama"),
        "org/Other-8",
        &d.join("b.gguf"),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("trained on org/Base-8"), "{e}");
    assert!(!d.join("b.gguf").exists());
    // A model file isn't an adapter.
    let e = match_base(&base("llama"), &base("llama"), "org/Base-8")
        .unwrap_err()
        .to_string();
    assert_eq!(e, "the file isn't a LoRA adapter");
    let _ = std::fs::remove_dir_all(&d);
}

/// The conversion gives the same tensors as llama.cpp's own `convert_lora_to_gguf.py`.
/// Needs the PEFT adapter's directory, the GGUF llama.cpp made from it, and the base:
///
/// ```sh
/// DN_TEST_PEFT_DIR=/path/to/peft-adapter DN_TEST_LORA_GGUF=/path/to/its-f16.gguf \
/// DN_TEST_LORA_BASE_GGUF=/path/to/base.gguf \
///   cargo test -p dn-models --release -- --ignored same_tensors_as_llama_cpp
/// ```
#[test]
#[ignore = "needs DN_TEST_PEFT_DIR, DN_TEST_LORA_GGUF and DN_TEST_LORA_BASE_GGUF"]
fn same_tensors_as_llama_cpp() {
    let env =
        |k: &str| std::path::PathBuf::from(std::env::var(k).unwrap_or_else(|_| panic!("set {k}")));
    let peft_dir = env("DN_TEST_PEFT_DIR");
    let reference = env("DN_TEST_LORA_GGUF");
    let base = Gguf::open(&env("DN_TEST_LORA_BASE_GGUF")).unwrap();
    let cfg = peft_config(&std::fs::read_to_string(peft_dir.join("adapter_config.json")).unwrap())
        .unwrap();
    let d = dir("reference");
    let out = d.join("ours.gguf");
    convert_peft(
        &cfg,
        &peft_dir.join("adapter_model.safetensors"),
        &base,
        &cfg.base,
        &out,
    )
    .unwrap();
    let (ours, theirs) = (Gguf::open(&out).unwrap(), Gguf::open(&reference).unwrap());
    match_base(&theirs, &base, &cfg.base).unwrap();
    match_base(&ours, &base, &cfg.base).unwrap();
    assert_eq!(ours.tensors.len(), theirs.tensors.len());
    assert_eq!(
        ours.get("adapter.lora.alpha"),
        theirs.get("adapter.lora.alpha")
    );
    assert_eq!(ours.arch(), theirs.arch());
    for t in &theirs.tensors {
        let o = ours
            .tensors
            .iter()
            .find(|x| x.name == t.name)
            .unwrap_or_else(|| panic!("{}", t.name));
        assert_eq!(o.dims, t.dims, "{}", t.name);
        assert_eq!(o.ggml_type, t.ggml_type, "{}", t.name);
        assert!(
            tensor_data(&out, &ours, &t.name) == tensor_data(&reference, &theirs, &t.name),
            "{}'s data differs",
            t.name
        );
    }
    let _ = std::fs::remove_dir_all(&d);
}
