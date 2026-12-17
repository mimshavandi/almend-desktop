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

/// The free disk couldn't be read. Its text is the fixed line the screen shows (ADR-0029 §9);
/// the cause is in [`DiskError::log_detail`], which is for logs only: it can hold a home folder
/// with the person's name and the operating system's own words, so it is never shown, never
/// put in a [`SetupReport`] and never given to the helper.
#[derive(Debug, thiserror::Error)]
#[error("We couldn't check your free disk space.")]
pub struct DiskError {
    detail: String,
}

impl DiskError {
    /// What went wrong, for the log. Not for the screen or the helper.
    pub fn log_detail(&self) -> &str {
        &self.detail
    }
}

/// Free bytes on the volume that holds `dir`. The models folder usually doesn't exist before
/// the first download, so the nearest folder above it that does is the one read.
pub fn free_disk(dir: &Path) -> Result<u64, DiskError> {
    let existing = dir
        .ancestors()
        .find(|a| a.exists())
        .ok_or_else(|| DiskError {
            detail: format!("no folder above {} exists", dir.display()),
        })?;
    let real = std::fs::canonicalize(existing).map_err(|e| DiskError {
        detail: format!("{}: {e}", existing.display()),
    })?;
    let real = crate::download::strip_verbatim(real);
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mounts: Vec<(PathBuf, u64)> = disks
        .list()
        .iter()
        .map(|d| (d.mount_point().to_path_buf(), d.available_space()))
        .collect();
    free_on(&real, &mounts).ok_or_else(|| DiskError {
        detail: format!("no disk holds {}", real.display()),
    })
}

/// The free bytes of the disk `dir` is on: of the mounts that hold it, the one with the
/// longest mount point (a disk mounted inside another wins for what is on it).
fn free_on(dir: &Path, mounts: &[(PathBuf, u64)]) -> Option<u64> {
    mounts
        .iter()
        .filter(|(m, _)| dir.starts_with(m))
        .max_by_key(|(m, _)| m.as_os_str().len())
        .map(|(_, free)| *free)
}

/// The free-disk reading in a report: a number, or that it couldn't be read. The cause is
/// not kept here (see [`DiskError`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reading", rename_all = "snake_case")]
pub enum Disk {
    Free { bytes: u64 },
    Unreadable,
}

impl From<Result<u64, DiskError>> for Disk {
    fn from(r: Result<u64, DiskError>) -> Self {
        match r {
            Ok(bytes) => Disk::Free { bytes },
            Err(_) => Disk::Unreadable,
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
    smallest_chat_fit(machine, catalog).is_some_and(|r| r.status == FitStatus::MemoryBlocked)
}

/// [`fit`] for the smallest chat model in the catalogue; `None` without one.
fn smallest_chat_fit(machine: &Machine, catalog: &Catalog) -> Option<fit::FitReport> {
    let smallest = catalog
        .models
        .iter()
        .filter(|m| m.capabilities.contains(&Capability::Chat))
        .min_by_key(|m| m.size)?;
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
    Some(fit::fit(&fp, machine))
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
    fn the_smallest_chat_model_is_blocked_exactly_where_fit_blocks_it() {
        // Find the smallest memory (in bytes) that is not too small, then check the byte
        // below it is, and that at the edge fit's need/budget is the "blocked" limit.
        let c = Catalog::builtin();
        let (mut lo, mut hi) = (GIB / 2, 8 * GIB);
        assert!(too_small(&Machine::cpu_only(lo), &c) && !too_small(&Machine::cpu_only(hi), &c));
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if too_small(&Machine::cpu_only(mid), &c) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        assert!(too_small(&Machine::cpu_only(lo), &c));
        assert!(!too_small(&Machine::cpu_only(hi), &c));
        // The edge is fit's own limit: at `hi` need is at most PRESSURE x budget (not
        // blocked), one byte less memory puts it over.
        let ratio = |ram| {
            smallest_chat_fit(&Machine::cpu_only(ram), &c)
                .unwrap()
                .recommended
                .ratio
        };
        assert!(ratio(hi) <= fit::PRESSURE, "{}", ratio(hi));
        assert!(ratio(lo) > fit::PRESSURE, "{}", ratio(lo));
    }

    #[test]
    fn the_disk_with_the_longest_mount_point_holds_the_folder() {
        let mounts = vec![
            (PathBuf::from("/"), 10),
            (PathBuf::from("/data"), 20),
            (PathBuf::from("/data/models"), 30),
            (PathBuf::from("/database"), 40),
        ];
        assert_eq!(free_on(Path::new("/data/models/x"), &mounts), Some(30));
        assert_eq!(free_on(Path::new("/data/other"), &mounts), Some(20));
        assert_eq!(free_on(Path::new("/home/me"), &mounts), Some(10));
        // "/database" is not inside "/data".
        assert_eq!(free_on(Path::new("/database/x"), &mounts), Some(40));
        assert_eq!(
            free_on(Path::new("/x"), &[(PathBuf::from("/data"), 1)]),
            None
        );
    }

    #[test]
    fn a_folder_that_does_not_exist_yet_reads_the_disk_above_it() {
        let dir = std::env::temp_dir()
            .join("almend-not-created-yet")
            .join("models");
        assert!(!dir.exists());
        assert_eq!(
            free_disk(&dir).is_ok(),
            free_disk(&std::env::temp_dir()).is_ok()
        );
        assert!(free_disk(&dir).unwrap() > 0);
    }

    #[test]
    fn an_unreadable_disk_says_so_without_the_cause() {
        let e = DiskError {
            detail: "/Users/someone/models: Permission denied".into(),
        };
        // The screen's line has neither the folder nor the system's words.
        assert_eq!(e.to_string(), "We couldn't check your free disk space.");
        assert!(e.log_detail().contains("/Users/someone"));
        let r = report(Machine::cpu_only(16 * GIB), Err(e).into());
        assert_eq!(r.disk, Disk::Unreadable);
        assert!(!serde_json::to_string(&r).unwrap().contains("someone"));
    }

    #[test]
    fn the_free_disk_of_an_existing_folder_is_read() {
        let free = free_disk(&std::env::temp_dir()).unwrap();
        assert!(free > 0);
        assert_eq!(Disk::from(Ok(free)), Disk::Free { bytes: free });
    }
}
