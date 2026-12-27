//! Settings › Performance: what this computer is and how much of it Almend is using.
//!
//! Measured only while the tab is open (the window asks every two seconds) and never sent
//! anywhere. The numbers are Almend's own process (its models run inside it), not the whole
//! computer's load, so another program's work doesn't show as Almend's.

use serde::Serialize;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// What this computer is: asked once when the tab opens.
#[derive(Debug, Serialize)]
pub struct Machine {
    /// The processor's name ("Apple M3 Max"); empty when the system doesn't say.
    pub chip: String,
    pub cores_logical: usize,
    pub cores_physical: Option<usize>,
    pub memory_bytes: u64,
    /// The processor and the graphics share one memory (Apple silicon).
    pub unified_memory: bool,
    /// "macOS 15.2"; empty when the system doesn't say.
    pub system: String,
    /// Free bytes on the volume holding Almend's folder.
    pub disk_free_bytes: Option<u64>,
}

/// One reading of Almend's use of the computer.
#[derive(Debug, Serialize)]
pub struct Sample {
    /// Almend's processor use as a share of the whole processor, 0 to 100. `None` for the
    /// first reading, which has nothing to compare with.
    pub cpu_percent: Option<f32>,
    /// Memory Almend holds now.
    pub memory_bytes: u64,
    pub total_memory_bytes: u64,
    /// `None` on a computer with no battery, or when the system can't tell.
    pub battery: Option<Battery>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerState {
    OnBattery,
    Charging,
    Full,
    /// Plugged in and not charging (a battery held at a limit).
    PluggedIn,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Battery {
    pub percent: u8,
    pub state: PowerState,
}

/// Where Almend's disk use goes, for the folder it keeps its data in.
#[derive(Debug, Serialize)]
pub struct DiskUse {
    /// Downloaded models and their partial downloads.
    pub models_bytes: u64,
    /// Everything else Almend keeps in its folder: chats, projects, files, artifacts, memory,
    /// search index.
    pub data_bytes: u64,
}

fn system() -> &'static Mutex<sysinfo::System> {
    static SYSTEM: OnceLock<Mutex<sysinfo::System>> = OnceLock::new();
    SYSTEM.get_or_init(|| Mutex::new(sysinfo::System::new()))
}

pub fn machine(data_dir: Option<&Path>) -> Machine {
    let mut s = sysinfo::System::new();
    s.refresh_memory();
    s.refresh_cpu_all();
    Machine {
        chip: s
            .cpus()
            .first()
            .map(|c| c.brand().trim().to_owned())
            .unwrap_or_default(),
        cores_logical: s.cpus().len(),
        cores_physical: sysinfo::System::physical_core_count(),
        memory_bytes: s.total_memory(),
        unified_memory: cfg!(all(target_os = "macos", target_arch = "aarch64")),
        system: sysinfo::System::long_os_version().unwrap_or_default(),
        disk_free_bytes: data_dir.and_then(dn_models::download::free_space),
    }
}

/// Almend's processor share of the whole processor: sysinfo counts one core as 100, so a
/// busy process on 16 cores can read 1600.
fn share_of_processor(process_cpu: f32, cores: usize) -> f32 {
    (process_cpu / cores.max(1) as f32).clamp(0.0, 100.0)
}

pub fn sample() -> Option<Sample> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
    let pid = sysinfo::Pid::from_u32(std::process::id());
    // Held across the reading: the second reading is what gives the processor use.
    let mut s = system().lock().unwrap_or_else(|e| e.into_inner());
    let first = s.process(pid).is_none();
    s.refresh_memory();
    s.refresh_cpu_all();
    s.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_cpu().with_memory(),
    );
    let me = s.process(pid)?;
    let out = Sample {
        cpu_percent: (!first).then(|| share_of_processor(me.cpu_usage(), s.cpus().len())),
        memory_bytes: me.memory(),
        total_memory_bytes: s.total_memory(),
        battery: None,
    };
    drop(s);
    // Outside the lock: reading the battery can be slow on some systems.
    Some(Sample {
        battery: battery(),
        ..out
    })
}

/// The first battery, or `None` for a computer without one. Any failure to read it is the
/// same as having none: the row then isn't shown.
fn battery() -> Option<Battery> {
    use starship_battery::State;
    let manager = starship_battery::Manager::new().ok()?;
    let b = manager.batteries().ok()?.flatten().next()?;
    let percent = (b.state_of_charge().value * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let state = match b.state() {
        State::Discharging => PowerState::OnBattery,
        State::Charging => PowerState::Charging,
        State::Full => PowerState::Full,
        State::Empty => PowerState::OnBattery,
        _ => PowerState::Unknown,
    };
    Some(Battery { percent, state })
}

/// The size of everything under `dir`, not following links. A file or folder that can't be
/// read counts as nothing.
fn dir_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_bytes(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

pub fn disk_use(data_dir: &Path, models_dir: Option<&Path>, models_bytes: u64) -> DiskUse {
    let all = dir_bytes(data_dir);
    // Models kept inside the data folder are part of what the folder holds.
    let inside = models_dir.is_some_and(|m| {
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        canon(m).starts_with(canon(data_dir))
    });
    DiskUse {
        models_bytes,
        data_bytes: if inside {
            all.saturating_sub(models_bytes)
        } else {
            all
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_process_reads_as_its_share_of_the_whole_processor() {
        assert_eq!(share_of_processor(400.0, 16), 25.0);
        assert_eq!(share_of_processor(1600.0, 16), 100.0);
        // Never above 100 or below 0, and never a division by zero.
        assert_eq!(share_of_processor(2000.0, 16), 100.0);
        assert_eq!(share_of_processor(-1.0, 16), 0.0);
        assert_eq!(share_of_processor(50.0, 0), 50.0);
    }

    #[test]
    fn the_first_reading_has_no_processor_use_and_the_next_has() {
        let a = sample().unwrap();
        assert!(a.memory_bytes > 0, "this test's own process");
        assert!(a.total_memory_bytes >= a.memory_bytes);
        std::thread::sleep(std::time::Duration::from_millis(250));
        let b = sample().unwrap();
        // A reading needs a first one to compare with. Another test may have made it.
        assert!(a.cpu_percent.is_none() || b.cpu_percent.is_some());
        assert!(b.cpu_percent.is_some());
        assert!((0.0..=100.0).contains(&b.cpu_percent.unwrap()));
    }

    #[test]
    fn the_machine_says_what_it_has() {
        let dir = std::env::temp_dir();
        let m = machine(Some(&dir));
        assert!(m.cores_logical >= 1);
        assert!(m.memory_bytes > 0);
        assert!(m.disk_free_bytes.is_some_and(|b| b > 0));
        assert_eq!(machine(None).disk_free_bytes, None);
    }

    #[test]
    fn disk_use_counts_the_folder_and_splits_out_models_kept_inside_it() {
        let root = std::env::temp_dir().join(format!("almend-perf-{}", std::process::id()));
        let models = root.join("models");
        std::fs::create_dir_all(models.join("sub")).unwrap();
        std::fs::write(root.join("db"), vec![0u8; 1000]).unwrap();
        std::fs::write(models.join("sub").join("m.gguf"), vec![0u8; 4000]).unwrap();
        let inside = disk_use(&root, Some(&models), dir_bytes(&models));
        assert_eq!((inside.models_bytes, inside.data_bytes), (4000, 1000));
        // Models kept elsewhere aren't taken out of the folder's own size.
        let other = disk_use(&root, Some(Path::new("/elsewhere")), 7);
        assert_eq!((other.models_bytes, other.data_bytes), (7, 5000));
        // A folder that isn't there counts as nothing.
        assert_eq!(dir_bytes(&root.join("missing")), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
