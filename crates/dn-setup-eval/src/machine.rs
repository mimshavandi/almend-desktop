//! The computers the cases run on: fixed machines, each a [`SetupReport`] built the way the app
//! builds it. The last four are too small for any local model.

use dn_models::catalog::Catalog;
use dn_models::compute::{Compute, CpuReason};
use dn_models::fit::{GIB, Machine};
use dn_models::setup::{Disk, SetupReport};

/// Every machine name a case may use.
pub const MACHINES: &[&str] = &[
    "mac-16",
    "mac-8",
    "pc-gpu-64",
    "cpu-8",
    "cpu-16-nodisk",
    "cpu-32",
    "tiny-half",
    "tiny-1",
    "tiny-2",
    "tiny-1-nodisk",
];

fn cpu() -> Compute {
    Compute::Cpu {
        reason: CpuReason::NoGpu,
    }
}

fn shared(name: &str) -> Compute {
    Compute::SharedGpu {
        name: name.into(),
        backend: "metal".into(),
    }
}

/// The report of a named machine; `None` for a name that is not in [`MACHINES`].
pub fn machine(name: &str) -> Option<SetupReport> {
    let free = |gib: u64| Disk::Free { bytes: gib * GIB };
    let (m, c, d, os, arch) = match name {
        "mac-16" => (
            Machine::unified(16 * GIB),
            shared("Apple M2"),
            free(120),
            "macos",
            "aarch64",
        ),
        "mac-8" => (
            Machine::unified(8 * GIB),
            shared("Apple M1"),
            free(60),
            "macos",
            "aarch64",
        ),
        "pc-gpu-64" => (
            Machine::discrete(64 * GIB, 24 * GIB),
            Compute::Gpu {
                name: "NVIDIA GeForce RTX 4090".into(),
                backend: "cuda".into(),
                vram: 24 * GIB,
            },
            free(1024),
            "windows",
            "x86_64",
        ),
        "cpu-8" => (
            Machine::cpu_only(8 * GIB),
            cpu(),
            free(40),
            "windows",
            "x86_64",
        ),
        "cpu-16-nodisk" => (
            Machine::cpu_only(16 * GIB),
            cpu(),
            Disk::Unreadable,
            "linux",
            "x86_64",
        ),
        "cpu-32" => (
            Machine::cpu_only(32 * GIB),
            cpu(),
            free(500),
            "linux",
            "x86_64",
        ),
        "tiny-half" => (
            Machine::cpu_only(GIB / 2),
            cpu(),
            free(1),
            "windows",
            "x86_64",
        ),
        "tiny-1" => (Machine::cpu_only(GIB), cpu(), free(20), "linux", "x86_64"),
        "tiny-2" => (
            Machine::cpu_only(2 * GIB),
            cpu(),
            free(5),
            "windows",
            "x86_64",
        ),
        "tiny-1-nodisk" => (
            Machine::cpu_only(GIB),
            cpu(),
            Disk::Unreadable,
            "linux",
            "x86_64",
        ),
        _ => return None,
    };
    Some(SetupReport::build(&m, c, d, os, arch, &Catalog::builtin()))
}
