//! The setup report (ADR-0029 §1): what this computer is, as typed facts the setup screen
//! shows and the setup helper is given. Plain code only: nothing here is read from, or
//! decided by, a model. A reading that can't be taken is stated as such, never guessed.
//!
//! The pieces are the callers' to supply (the machine and [`Compute`] from [`crate::compute::plan`],
//! the models folder, [`free_disk`]), so the report is built the same way in the app, in `dn`
//! and in tests.

use crate::catalog::Catalog;
use crate::compute::Compute;
use crate::fit::{self, Machine, MemoryKind, ModelFootprint};
use dn_core::model::{Capability, FitStatus};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Why the free disk couldn't be read.
#[derive(Debug, thiserror::Error)]
pub enum DiskError {
    #[error("can't read the models folder {}: {source}", .path.display())]
    Folder {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("no disk found for {}", .0.display())]
    NoDisk(PathBuf),
}

/// Free bytes on the volume that holds `dir` (the models folder, which must exist).
pub fn free_disk(dir: &Path) -> Result<u64, DiskError> {
    let real = std::fs::canonicalize(dir).map_err(|source| DiskError::Folder {
        path: dir.to_path_buf(),
        source,
    })?;
    let real = crate::download::strip_verbatim(real);
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|d| real.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| d.available_space())
        .ok_or(DiskError::NoDisk(real))
}

/// The free-disk reading in a report: a number, or the reason there isn't one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reading", rename_all = "snake_case")]
pub enum Disk {
    Free { bytes: u64 },
    Unreadable { reason: String },
}

impl From<Result<u64, DiskError>> for Disk {
    fn from(r: Result<u64, DiskError>) -> Self {
        match r {
            Ok(bytes) => Disk::Free { bytes },
            Err(e) => Disk::Unreadable {
                reason: e.to_string(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SetupReport {
    /// Total memory, in bytes.
    pub total_ram: u64,
    /// How models use memory: shared with the graphics, a graphics card's own, or RAM only.
    pub memory: MemoryKind,
    /// Where models run, with the graphics chip's name.
    pub compute: Compute,
    pub disk: Disk,
    /// `std::env::consts::OS` and `ARCH`, e.g. "macos" and "aarch64".
    pub os: String,
    pub arch: String,
    /// True when even the smallest chat model in the catalogue is blocked on this computer
    /// ([`fit`] says `MemoryBlocked`): the "use your own key" path.
    pub too_small: bool,
}

impl SetupReport {
    pub fn build(
        machine: &Machine,
        compute: Compute,
        disk: Disk,
        os: &str,
        arch: &str,
        catalog: &Catalog,
    ) -> Self {
        SetupReport {
            total_ram: machine.total_ram,
            memory: machine.memory,
            compute,
            disk,
            os: os.to_string(),
            arch: arch.to_string(),
            too_small: too_small(machine, catalog),
        }
    }
}

/// Whether the smallest chat model in the catalogue is blocked on `machine`. The catalogue
/// has no GGUF header, so the check sizes it by its file and gives it no context cost, which
/// makes "too small" a floor: a computer reported too small really is.
fn too_small(machine: &Machine, catalog: &Catalog) -> bool {
    let Some(smallest) = catalog
        .models
        .iter()
        .filter(|m| m.capabilities.contains(&Capability::Chat))
        .min_by_key(|m| m.size)
    else {
        return false;
    };
    let fp = ModelFootprint {
        weight_bytes: smallest.size,
        expert_bytes: 0,
        expert_count: 0,
        expert_used: 0,
        n_params: (smallest.params_b * 1e9) as u64,
        n_layer: 1,
        n_ctx_train: 2048,
        n_vocab: 32_000,
        n_embd: 512,
        kv_elems_per_token: 0,
        swa_kv_elems_per_token: 0,
        sliding_window: 0,
        quant: Some(smallest.quant.clone()),
        embedding: false,
    };
    fit::fit(&fp, machine).status == FitStatus::MemoryBlocked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compute::CpuReason;
    use fit::GIB;

    fn report(m: Machine, disk: Disk) -> SetupReport {
        let c = Compute::Cpu {
            reason: CpuReason::NoGpu,
        };
        SetupReport::build(&m, c, disk, "linux", "x86_64", &Catalog::builtin())
    }

    #[test]
    fn a_normal_machine_is_described_and_not_too_small() {
        let r = report(Machine::unified(16 * GIB), Disk::Free { bytes: 120 * GIB });
        assert_eq!(r.total_ram, 16 * GIB);
        assert!(matches!(r.memory, MemoryKind::Unified { .. }));
        assert_eq!(r.disk, Disk::Free { bytes: 120 * GIB });
        assert_eq!((r.os.as_str(), r.arch.as_str()), ("linux", "x86_64"));
        assert!(!r.too_small);
        // The report is what the helper is given as data.
        let json = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<SetupReport>(&json).unwrap(), r);
    }

    #[test]
    fn a_computer_too_small_for_the_smallest_chat_model_says_so() {
        let tiny = report(Machine::cpu_only(GIB / 2), Disk::Free { bytes: GIB });
        assert!(tiny.too_small);
        // 4 GB on the processor (2 GiB left after the system's share) holds the 0.5B model.
        assert!(!report(Machine::cpu_only(4 * GIB), Disk::Free { bytes: GIB }).too_small);
    }

    #[test]
    fn an_unreadable_disk_is_a_typed_error_and_a_stated_reading() {
        let missing = Path::new("/definitely/not/here/almend-models");
        let e = free_disk(missing).unwrap_err();
        assert!(matches!(e, DiskError::Folder { .. }));
        let r = report(Machine::cpu_only(16 * GIB), Err(e).into());
        let Disk::Unreadable { reason } = &r.disk else {
            panic!("expected an unreadable disk, got {:?}", r.disk)
        };
        assert!(reason.contains("almend-models"));
    }

    #[test]
    fn the_free_disk_of_an_existing_folder_is_read() {
        let free = free_disk(&std::env::temp_dir()).unwrap();
        assert!(free > 0);
        assert_eq!(Disk::from(Ok(free)), Disk::Free { bytes: free });
    }
}
