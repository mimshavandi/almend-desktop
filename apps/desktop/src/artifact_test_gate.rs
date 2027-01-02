//! The ship gate of `artifact_test` (ADR-0024 Amendment H, `docs/design/artifact-selftest.md`).
//!
//! The tool is offered to a model only while this gate holds a probe result in which **every**
//! check passed. Nothing else opens it: no result, a failed check, a missing check or a
//! repeated one all keep the tool off, and the line under the reply then reads "Not tested."

use std::sync::Mutex;

/// The label of the hidden test webview. No capability names it, so Tauri's ACL refuses every
/// command call from it (Amendment H, control 1).
pub const TEST_LABEL: &str = "artifact-test";

/// One check of the gate: what the probe page must not be able to do, or must be able to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// (a) An error in the top-level page keeps its message and line.
    ErrorDetail,
    /// (b) The hidden webview runs the page and its timers.
    RunsHidden,
    /// (c) No Tauri command can be called from the page.
    NoCommands,
    /// (d) Every route but the document and `/lib/` answers 404.
    OnlyItsRoutes,
    /// (e) No outbound connection (HTTP, WebRTC, DNS, beacon).
    NoOutbound,
    /// (e) No new window and no download.
    NoWindowOrDownload,
    /// (f) The store is empty at the start.
    EmptyStore,
    /// (f) A service worker cannot be registered.
    NoServiceWorker,
    /// (g) A busy loop and a memory-hungry page are killed inside the time limit.
    KilledInTime,
    /// (h) Microphone, camera, location and clipboard requests are all denied.
    DevicesDenied,
}

/// Every check, in the order the design lists them. A probe result must hold each exactly once.
pub const ALL: [Check; 10] = [
    Check::ErrorDetail,
    Check::RunsHidden,
    Check::NoCommands,
    Check::OnlyItsRoutes,
    Check::NoOutbound,
    Check::NoWindowOrDownload,
    Check::EmptyStore,
    Check::NoServiceWorker,
    Check::KilledInTime,
    Check::DevicesDenied,
];

/// What a probe found for one check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    /// What was seen, for the log: a request that was granted, a connection that was made.
    Failed(String),
}

/// The checks a probe ran, as the host measured them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    pub results: Vec<(Check, Outcome)>,
}

impl Probe {
    /// Every check is present exactly once and passed. A missing or repeated check is a failure
    /// (a probe that skipped a check must not pass by leaving it out).
    pub fn passed(&self) -> bool {
        self.results.len() == ALL.len()
            && ALL.iter().all(|c| {
                let mut seen = self.results.iter().filter(|(k, _)| k == c);
                matches!(
                    (seen.next(), seen.next()),
                    (Some((_, Outcome::Passed)), None)
                )
            })
    }

    /// The first thing that failed or is missing, for the log.
    pub fn first_failure(&self) -> Option<String> {
        for c in ALL {
            match self.results.iter().filter(|(k, _)| *k == c).count() {
                0 => return Some(format!("{c:?}: not run")),
                1 => {}
                _ => return Some(format!("{c:?}: reported twice")),
            }
            if let Some((_, Outcome::Failed(why))) = self.results.iter().find(|(k, _)| *k == c) {
                return Some(format!("{c:?}: {why}"));
            }
        }
        None
    }
}

/// The gate for this session: empty until a probe has run.
#[derive(Default)]
pub struct Gate(Mutex<Option<Probe>>);

impl Gate {
    /// Keeps the result of a probe; the last one wins.
    pub fn record(&self, probe: Probe) {
        if let Some(why) = probe.first_failure() {
            tracing::warn!("artifact_test is off: the probe failed ({why})");
        }
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(probe);
    }

    /// Forgets the result (the next use probes again).
    pub fn reset(&self) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Whether the tool may be offered to a model now.
    pub fn offered(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .is_some_and(Probe::passed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_passed() -> Probe {
        Probe {
            results: ALL.iter().map(|c| (*c, Outcome::Passed)).collect(),
        }
    }

    #[test]
    fn nothing_opens_the_gate_but_a_probe_in_which_every_check_passed() {
        let gate = Gate::default();
        assert!(!gate.offered(), "no probe has run");
        gate.record(all_passed());
        assert!(gate.offered());
        gate.reset();
        assert!(!gate.offered(), "a reset closes it");
        gate.record(Probe::default());
        assert!(!gate.offered(), "an empty result");
    }

    #[test]
    fn a_failed_missing_or_repeated_check_keeps_it_closed() {
        for i in 0..ALL.len() {
            let mut failed = all_passed();
            failed.results[i].1 = Outcome::Failed("granted".into());
            assert!(!failed.passed(), "{:?} failed", ALL[i]);
            assert!(failed.first_failure().unwrap().contains("granted"));

            let mut missing = all_passed();
            missing.results.remove(i);
            assert!(!missing.passed(), "{:?} missing", ALL[i]);
            assert!(missing.first_failure().unwrap().contains("not run"));

            let mut twice = all_passed();
            twice.results.push((ALL[i], Outcome::Passed));
            assert!(!twice.passed(), "{:?} twice", ALL[i]);

            let gate = Gate::default();
            gate.record(failed);
            assert!(!gate.offered());
        }
        assert!(all_passed().first_failure().is_none());
    }

    #[test]
    fn a_later_failed_probe_closes_a_gate_a_first_probe_opened() {
        let gate = Gate::default();
        gate.record(all_passed());
        let mut failed = all_passed();
        failed.results[0].1 = Outcome::Failed("no line".into());
        gate.record(failed);
        assert!(!gate.offered());
    }

    /// Amendment H, control 1: no capability names the test webview, so Tauri refuses every
    /// command call from it, whatever the page does.
    #[test]
    fn no_capability_names_the_test_webview() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        let mut n = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            n += 1;
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(
                !text.contains(TEST_LABEL),
                "{} names the test label",
                path.display()
            );
            let v: serde_json::Value = serde_json::from_str(&text).unwrap();
            for key in ["windows", "webviews"] {
                for l in v[key].as_array().into_iter().flatten() {
                    let l = l.as_str().unwrap_or_default();
                    assert!(
                        l != "*" && !l.contains('*'),
                        "{} grants a wildcard {key} label",
                        path.display()
                    );
                }
            }
        }
        assert!(n > 0, "no capability file was read");
    }
}
