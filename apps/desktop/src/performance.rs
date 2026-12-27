//! Settings › Performance: what this computer is and how much of it Almend is using.
//!
//! Measured only while the tab is open (the window asks every two seconds) and never sent
//! anywhere. The processor and memory numbers are this app's own process (its models run
//! inside it). Programs it starts (the dictation helper, MCP servers, add-ons, external model
//! servers) are not counted, and neither is another program's work. Memory is the resident
//! size; on Apple silicon the graphics buffers a model uses are not part of it.

use serde::Serialize;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long a reading of the battery is reused.
const BATTERY_EVERY: Duration = Duration::from_secs(30);
/// How long a measurement of the disk is reused.
const DISK_FOR: Duration = Duration::from_secs(60);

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
    /// `None` on a computer with no battery.
    pub battery: Option<Battery>,
    /// There is a battery (or the system says so) but it couldn't be read.
    pub battery_unreadable: bool,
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
    /// Some folders couldn't be read, so the sizes are at least this much.
    pub partial: bool,
}

/// A measurement of the disk that was stopped (the tab closed) before it finished.
#[derive(Debug, PartialEq, Eq)]
pub struct Stopped;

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
        battery_unreadable: false,
    };
    drop(s);
    // Outside the lock: reading the battery can be slow on some systems.
    let (battery, battery_unreadable) = match battery_cached() {
        BatteryRead::None => (None, false),
        BatteryRead::Ok(b) => (Some(b), false),
        BatteryRead::Unreadable => (None, true),
    };
    Some(Sample {
        battery,
        battery_unreadable,
        ..out
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum BatteryRead {
    /// This computer has none.
    None,
    Ok(Battery),
    Unreadable,
}

/// The battery as last read, read again after [`BATTERY_EVERY`]: it changes slowly and asking
/// the system costs more on some of them.
fn battery_cached() -> BatteryRead {
    static LAST: Mutex<Option<(Instant, BatteryRead)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    match *last {
        Some((at, r)) if at.elapsed() < BATTERY_EVERY => r,
        _ => {
            let r = battery();
            *last = Some((Instant::now(), r));
            r
        }
    }
}

/// The first battery. A computer without one is `None`; a failure to ask is `Unreadable`.
fn battery() -> BatteryRead {
    use starship_battery::State;
    let Ok(manager) = starship_battery::Manager::new() else {
        return BatteryRead::Unreadable;
    };
    let Ok(mut all) = manager.batteries() else {
        return BatteryRead::Unreadable;
    };
    let b = match all.next() {
        None => return BatteryRead::None,
        Some(Err(_)) => return BatteryRead::Unreadable,
        Some(Ok(b)) => b,
    };
    let percent = (b.state_of_charge().value * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let state = match b.state() {
        State::Discharging | State::Empty => PowerState::OnBattery,
        State::Charging => PowerState::Charging,
        State::Full => PowerState::Full,
        _ => PowerState::Unknown,
    };
    BatteryRead::Ok(Battery { percent, state })
}

/// Bumped when the tab closes: a measurement of the disk that began earlier stops.
static EPOCH: AtomicU64 = AtomicU64::new(0);

/// The tab closed: stop any measurement of the disk in progress.
pub fn stop() {
    EPOCH.fetch_add(1, Ordering::SeqCst);
}

#[derive(Default)]
struct Totals {
    models: u64,
    data: u64,
    partial: bool,
}

/// Adds the size of everything under `dir` to `t`, not following links. A folder that can't be
/// read marks the result partial. Returns false when `stop` says to give up.
fn walk(
    dir: &Path,
    models: Option<&Path>,
    in_models: bool,
    t: &mut Totals,
    stop: &dyn Fn() -> bool,
) -> bool {
    if stop() {
        return false;
    }
    let in_models = in_models || models.is_some_and(|m| dir == m);
    let Ok(entries) = std::fs::read_dir(dir) else {
        t.partial = true;
        return true;
    };
    for e in entries {
        let Ok(e) = e else {
            t.partial = true;
            continue;
        };
        match e.file_type() {
            Ok(ft) if ft.is_dir() => {
                if !walk(&e.path(), models, in_models, t, stop) {
                    return false;
                }
            }
            Ok(ft) if ft.is_file() => match e.metadata() {
                Ok(m) if in_models => t.models += m.len(),
                Ok(m) => t.data += m.len(),
                Err(_) => t.partial = true,
            },
            Ok(_) => {}
            Err(_) => t.partial = true,
        }
    }
    true
}

/// Where the disk use goes, in one pass over the data folder (and the models folder, when it
/// is kept elsewhere). `Err(Stopped)` when `stop` ended it.
fn measure(
    data_dir: &Path,
    models_dir: Option<&Path>,
    stop: &dyn Fn() -> bool,
) -> Result<DiskUse, Stopped> {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let data = canon(data_dir);
    let models = models_dir.map(canon);
    let inside = models.as_deref().is_some_and(|m| m.starts_with(&data));
    let mut t = Totals::default();
    let ok = walk(
        &data,
        models.as_deref().filter(|_| inside),
        false,
        &mut t,
        stop,
    ) && match models.as_deref().filter(|_| !inside) {
        Some(m) => walk(m, None, true, &mut t, stop),
        None => true,
    };
    if !ok {
        return Err(Stopped);
    }
    Ok(DiskUse {
        models_bytes: t.models,
        data_bytes: t.data,
        partial: t.partial,
    })
}

/// [`measure`], reused for [`DISK_FOR`], one at a time. Closing the tab stops a walk in
/// progress.
pub fn disk_use(data_dir: &Path, models_dir: Option<&Path>) -> Result<DiskUse, Stopped> {
    static LAST: Mutex<Option<(Instant, u64, u64, bool)>> = Mutex::new(None);
    // Held for the whole walk: a second request waits and then reuses its result.
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, m, d, p)) = *last
        && at.elapsed() < DISK_FOR
    {
        return Ok(DiskUse {
            models_bytes: m,
            data_bytes: d,
            partial: p,
        });
    }
    let began = EPOCH.load(Ordering::SeqCst);
    let out = measure(data_dir, models_dir, &|| {
        EPOCH.load(Ordering::SeqCst) != began
    })?;
    *last = Some((
        Instant::now(),
        out.models_bytes,
        out.data_bytes,
        out.partial,
    ));
    Ok(out)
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
    fn disk_use_is_one_pass_that_splits_out_models_kept_inside_the_folder() {
        let root = std::env::temp_dir().join(format!("almend-perf-{}", std::process::id()));
        let models = root.join("models");
        std::fs::create_dir_all(models.join("sub")).unwrap();
        std::fs::write(root.join("db"), vec![0u8; 1000]).unwrap();
        std::fs::write(models.join("sub").join("m.gguf"), vec![0u8; 4000]).unwrap();
        let never = || false;
        let inside = measure(&root, Some(&models), &never).unwrap();
        assert_eq!(
            (inside.models_bytes, inside.data_bytes, inside.partial),
            (4000, 1000, false)
        );
        // Models kept elsewhere are counted on their own and not taken out of the folder.
        let other = std::env::temp_dir().join(format!("almend-perf-m-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("x"), vec![0u8; 7]).unwrap();
        let apart = measure(&root, Some(&other), &never).unwrap();
        assert_eq!((apart.models_bytes, apart.data_bytes), (7, 5000));
        // A folder that can't be read makes the result partial, not a fake number.
        let missing = measure(&root.join("missing"), None, &never).unwrap();
        assert!(missing.partial);
        // A stop ends the walk.
        assert_eq!(measure(&root, None, &|| true).unwrap_err(), Stopped);
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&other).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_folder_inside_is_reported_as_partial() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("almend-perf-u-{}", std::process::id()));
        let locked = root.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(root.join("a"), vec![0u8; 10]).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::read_dir(&locked).is_ok();
        let out = measure(&root, None, &|| false).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        // (Running as root reads it anyway.)
        assert_eq!(out.partial, !readable);
        assert_eq!(out.data_bytes, 10);
    }
}
