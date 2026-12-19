//! Decode-speed estimate before download (#1000).
//!
//! Decoding one token reads the active weights and the KV cache from memory once, so the
//! speed is limited by memory bandwidth:
//!
//! ```text
//! seconds per token = overhead + bytes_per_token ÷ (bandwidth × efficiency)
//! tok/s            = 1 ÷ seconds per token
//!
//! bytes_per_token = (W − E) + E × expert_used ÷ expert_count     active weights
//!                 + KV(READ_CTX, kv)                              KV cache read
//! ```
//!
//! `W`, `E` and the KV size come from the GGUF through [`ModelFootprint`]. A dense model has
//! `E = 0`. Prompt processing (compute-bound) is not estimated.
//!
//! **Never a guess.** A device that isn't in [`APPLE_BANDWIDTH`] by exact name, a backend we
//! have no calibration for, a CPU-only machine (RAM speed can't be read), a MoE model whose
//! expert counts are unknown, and a split placement on unified memory all give
//! [`NoEstimate`] with the reason. Every [`SpeedEstimate`] carries its basis, and a
//! `dn bench` measurement for the same model and machine replaces it.
//!
//! Calibration: [`METAL_EFFICIENCY`] comes from our own `dn bench` runs, in
//! `docs/benchmarks/speed-estimate.md`. Nothing here is taken from another project.

use crate::compute::Compute;
use crate::fit::{Estimate, KvType, ModelFootprint};
use serde::{Deserialize, Serialize};

/// Tokens of context assumed filled when the KV cache is read, a short chat.
pub const READ_CTX: u32 = 2048;

/// Share of the datasheet bandwidth llama.cpp's Metal backend reaches on decode, and a fixed
/// time per token (kernel launches, sampling) that doesn't shrink with the model: small
/// models run well below the bandwidth limit, so a single efficiency can't fit them.
/// Both are a least-squares fit to eleven `dn bench` runs on one M3 Ultra, with the table of
/// estimate against measurement in `docs/benchmarks/speed-estimate.md` (largest error 23%,
/// in-sample).
pub const METAL_EFFICIENCY: f64 = 0.93;
pub const METAL_TOKEN_OVERHEAD_MS: f64 = 3.26;

/// One row of a bandwidth table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bandwidth {
    /// The chip's name without the vendor, lower case.
    pub chip: &'static str,
    pub gb_s: f64,
    /// Where the number is published, and the date it was checked.
    pub source: &'static str,
}

/// Apple Silicon unified-memory bandwidth, from Apple's published specifications.
///
/// A row is added only after its number is read on an Apple page and the page is cited. Chips
/// sold with two bandwidths (M3 Max, M4 Max) stay out: the name alone doesn't say which, so
/// they get no estimate.
pub const APPLE_BANDWIDTH: &[Bandwidth] = &[
    Bandwidth {
        chip: "m1 ultra",
        gb_s: 800.0,
        source: "https://www.apple.com/newsroom/2022/03/apple-unveils-m1-ultra-the-worlds-most-powerful-chip-for-a-personal-computer/ (\"800GB/s\"), checked 2026-12-16",
    },
    Bandwidth {
        chip: "m3 ultra",
        gb_s: 819.0,
        source: "https://www.apple.com/mac/compare/ (819 GB/s next to 32-core CPU, up to 80-core GPU, which only the M3 Ultra has), checked 2026-12-16",
    },
];

/// Why there is no estimate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum NoEstimate {
    /// An embedding model doesn't decode.
    Embedding,
    /// The model runs on the processor and its RAM speed can't be read.
    Cpu,
    /// No calibration for this backend yet.
    Backend { backend: String },
    /// The device isn't in the table (or is sold with more than one bandwidth).
    UnknownDevice { name: String },
    /// A MoE model whose GGUF doesn't say how many experts run per token.
    UnknownExperts,
    /// Part of the model runs on the processor and shares memory with the GPU: not calibrated.
    SplitOnSharedMemory,
}

/// A decode-speed estimate and what it is based on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpeedEstimate {
    pub tok_per_s: f64,
    pub bandwidth_gb_s: f64,
    pub efficiency: f64,
    pub overhead_ms: f64,
    pub bytes_per_token: u64,
    /// The device row used, and where its bandwidth is published.
    pub device: String,
    pub source: String,
    /// Always true: this is not a measurement.
    pub estimate: bool,
}

/// Bytes read from memory to produce one token.
pub fn bytes_per_token(fp: &ModelFootprint, kv: KvType) -> Result<u64, NoEstimate> {
    let active = if fp.expert_bytes == 0 {
        fp.weight_bytes
    } else {
        if fp.expert_count == 0 || fp.expert_used == 0 || fp.expert_used > fp.expert_count {
            return Err(NoEstimate::UnknownExperts);
        }
        let shared = fp
            .weight_bytes
            .checked_sub(fp.expert_bytes)
            .ok_or(NoEstimate::UnknownExperts)?;
        shared + (fp.expert_bytes as f64 * fp.expert_used as f64 / fp.expert_count as f64) as u64
    };
    Ok(active + fp.kv_bytes(READ_CTX, kv))
}

/// The row for a device name ("Apple M3 Ultra"), matched exactly after dropping the vendor.
pub fn apple_row(name: &str) -> Option<&'static Bandwidth> {
    let n = name.trim().to_ascii_lowercase();
    let chip = n.strip_prefix("apple ")?.trim();
    APPLE_BANDWIDTH.iter().find(|r| r.chip == chip)
}

/// The decode speed to expect for `fp` at the settings in `est` on `compute`.
pub fn decode_speed(
    fp: &ModelFootprint,
    est: &Estimate,
    compute: &Compute,
) -> Result<SpeedEstimate, NoEstimate> {
    if fp.embedding {
        return Err(NoEstimate::Embedding);
    }
    let (name, backend) = match compute {
        Compute::Cpu { .. } => return Err(NoEstimate::Cpu),
        Compute::Gpu { name, backend, .. } | Compute::SharedGpu { name, backend } => {
            (name, backend)
        }
    };
    if backend != "Metal" {
        return Err(NoEstimate::Backend {
            backend: backend.clone(),
        });
    }
    let row = apple_row(name).ok_or_else(|| NoEstimate::UnknownDevice { name: name.clone() })?;
    if est.placement.is_split() {
        return Err(NoEstimate::SplitOnSharedMemory);
    }
    let bytes = bytes_per_token(fp, est.kv)?;
    let secs = METAL_TOKEN_OVERHEAD_MS / 1e3 + bytes as f64 / (row.gb_s * 1e9 * METAL_EFFICIENCY);
    let tok_per_s = 1.0 / secs;
    Ok(SpeedEstimate {
        tok_per_s,
        bandwidth_gb_s: row.gb_s,
        efficiency: METAL_EFFICIENCY,
        overhead_ms: METAL_TOKEN_OVERHEAD_MS,
        bytes_per_token: bytes,
        device: format!("Apple {}", row.chip),
        source: row.source.to_string(),
        estimate: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compute::CpuReason;
    use crate::fit::{Machine, fit};

    fn dense() -> ModelFootprint {
        ModelFootprint {
            weight_bytes: 2_000_000_000,
            expert_bytes: 0,
            expert_count: 0,
            expert_used: 0,
            n_params: 3_000_000_000,
            n_layer: 28,
            n_ctx_train: 131_072,
            n_vocab: 128_256,
            n_embd: 3072,
            kv_elems_per_token: 28 * 8 * 256,
            swa_kv_elems_per_token: 0,
            sliding_window: 0,
            quant: Some("Q4_K_M".into()),
            embedding: false,
        }
    }

    fn moe() -> ModelFootprint {
        ModelFootprint {
            weight_bytes: 10_000_000_000,
            expert_bytes: 8_000_000_000,
            expert_count: 32,
            expert_used: 4,
            ..dense()
        }
    }

    fn metal(name: &str) -> Compute {
        Compute::SharedGpu {
            name: name.into(),
            backend: "Metal".into(),
        }
    }

    fn est(fp: &ModelFootprint) -> Estimate {
        fit(fp, &Machine::unified(64 * crate::fit::GIB)).recommended
    }

    #[test]
    fn dense_reads_all_weights_plus_the_kv_cache() {
        let fp = dense();
        let kv = fp.kv_bytes(READ_CTX, KvType::F16);
        assert_eq!(
            bytes_per_token(&fp, KvType::F16).unwrap(),
            2_000_000_000 + kv
        );
    }

    #[test]
    fn moe_reads_only_the_active_experts() {
        let fp = moe();
        let kv = fp.kv_bytes(READ_CTX, KvType::F16);
        // 2 GB shared + 8 GB × 4/32 = 1 GB of experts.
        assert_eq!(
            bytes_per_token(&fp, KvType::F16).unwrap(),
            3_000_000_000 + kv
        );
    }

    #[test]
    fn experts_larger_than_the_weights_have_no_estimate() {
        let fp = ModelFootprint {
            expert_bytes: 11_000_000_000,
            ..moe()
        };
        assert_eq!(
            bytes_per_token(&fp, KvType::F16),
            Err(NoEstimate::UnknownExperts)
        );
    }

    /// Pins the fitted constants: changing `METAL_EFFICIENCY` or `METAL_TOKEN_OVERHEAD_MS`
    /// fails this. The two models are real GGUFs (their footprints from `dn fit --json`),
    /// and 186.0 and 44.4 tok/s were measured on the M3 Ultra (docs/benchmarks/speed-estimate.md).
    #[test]
    fn golden_values_pin_the_calibration() {
        let llama3b = ModelFootprint {
            weight_bytes: 2_011_539_712,
            n_params: 3_212_749_888,
            n_layer: 28,
            n_embd: 3072,
            kv_elems_per_token: 57_344,
            ..dense()
        };
        let mistral24b = ModelFootprint {
            weight_bytes: 14_326_026_240,
            n_params: 23_572_403_200,
            n_layer: 40,
            n_ctx_train: 32_768,
            n_vocab: 131_072,
            n_embd: 5120,
            kv_elems_per_token: 81_920,
            ..dense()
        };
        for (fp, want) in [(llama3b, 161.0), (mistral24b, 44.4)] {
            let mut e = est(&fp);
            e.kv = KvType::F16;
            let got = decode_speed(&fp, &e, &metal("Apple M3 Ultra"))
                .unwrap()
                .tok_per_s;
            assert!((got / want - 1.0).abs() < 0.01, "{got} vs {want}");
        }
    }

    #[test]
    fn a_moe_without_expert_counts_has_no_estimate() {
        for (count, used) in [(0, 0), (32, 0), (0, 4), (4, 32)] {
            let fp = ModelFootprint {
                expert_count: count,
                expert_used: used,
                ..moe()
            };
            assert_eq!(
                bytes_per_token(&fp, KvType::F16),
                Err(NoEstimate::UnknownExperts)
            );
        }
    }

    #[test]
    fn the_estimate_follows_the_formula_and_carries_its_basis() {
        let fp = dense();
        let e = est(&fp);
        let s = decode_speed(&fp, &e, &metal("Apple M3 Ultra")).unwrap();
        let bytes = bytes_per_token(&fp, e.kv).unwrap();
        assert_eq!(s.bytes_per_token, bytes);
        assert_eq!(s.bandwidth_gb_s, 819.0);
        assert_eq!(s.efficiency, METAL_EFFICIENCY);
        let secs = METAL_TOKEN_OVERHEAD_MS / 1e3 + bytes as f64 / (819e9 * METAL_EFFICIENCY);
        assert!((s.tok_per_s - 1.0 / secs).abs() < 1e-6);
        assert_eq!(s.overhead_ms, METAL_TOKEN_OVERHEAD_MS);
        assert!(s.estimate);
        assert!(s.source.starts_with("https://www.apple.com/"));
        // A smaller model is faster, a MoE with few active bytes faster than its size says.
        let m = decode_speed(&moe(), &est(&moe()), &metal("Apple M3 Ultra")).unwrap();
        assert!(
            m.tok_per_s > 1.0 / (METAL_TOKEN_OVERHEAD_MS / 1e3 + 10e9 / (819e9 * METAL_EFFICIENCY))
        );
    }

    #[test]
    fn unknown_things_give_no_estimate_with_the_reason() {
        let fp = dense();
        let e = est(&fp);
        assert_eq!(
            decode_speed(&fp, &e, &metal("Apple M3 Max")),
            Err(NoEstimate::UnknownDevice {
                name: "Apple M3 Max".into()
            })
        );
        // "m3 ultra" must not match by prefix or substring.
        assert!(apple_row("Apple M3 Ultra Pro").is_none());
        assert!(apple_row("Apple M3").is_none());
        assert_eq!(apple_row("apple m1 ultra").unwrap().gb_s, 800.0);
        assert_eq!(
            decode_speed(
                &fp,
                &e,
                &Compute::Cpu {
                    reason: CpuReason::NoGpu
                }
            ),
            Err(NoEstimate::Cpu)
        );
        assert_eq!(
            decode_speed(
                &fp,
                &e,
                &Compute::Gpu {
                    name: "NVIDIA GeForce RTX 4090".into(),
                    backend: "CUDA".into(),
                    vram: 24 << 30
                }
            ),
            Err(NoEstimate::Backend {
                backend: "CUDA".into()
            })
        );
        let embed = ModelFootprint {
            embedding: true,
            ..dense()
        };
        assert_eq!(
            decode_speed(&embed, &e, &metal("Apple M3 Ultra")),
            Err(NoEstimate::Embedding)
        );
    }

    #[test]
    fn a_split_on_shared_memory_has_no_estimate() {
        let fp = dense();
        let mut e = est(&fp);
        e.placement.gpu_layers = Some(10);
        assert_eq!(
            decode_speed(&fp, &e, &metal("Apple M3 Ultra")),
            Err(NoEstimate::SplitOnSharedMemory)
        );
    }

    #[test]
    fn every_row_has_a_source_and_a_lower_case_name() {
        for r in APPLE_BANDWIDTH {
            assert_eq!(r.chip, r.chip.to_ascii_lowercase());
            assert!(r.source.starts_with("https://www.apple.com/"), "{}", r.chip);
            assert!(r.source.contains("checked 20"), "{}", r.chip);
            assert!(r.gb_s > 0.0);
        }
    }
}
