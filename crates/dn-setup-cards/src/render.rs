//! The setup report as the text the helper is given, and a card with the report's facts filled
//! in. Both are English, and both write numbers the way `dn_setup_helper::check` reads them
//! with certainty: no thousands separator, whole gigabytes.

use crate::card::Card;
use dn_models::fit::GIB;
use dn_models::setup::{Disk, SetupReport};

/// Whole gigabytes, rounded the way `Catalog::recommended_for` rounds memory.
fn gb(bytes: u64) -> String {
    let n = (bytes + GIB / 2) / GIB;
    if n == 0 {
        "less than 1 GB".into()
    } else {
        format!("{n} GB")
    }
}

fn disk_sentence(r: &SetupReport) -> String {
    match r.disk {
        Disk::Free { bytes } => format!(
            "You have {} of free disk space where models are stored.",
            gb(bytes)
        ),
        // The fixed line of ADR-0029 §9; the cause is never given to the helper.
        Disk::Unreadable => "We couldn't check your free disk space.".into(),
    }
}

fn small_note(r: &SetupReport) -> &'static str {
    if r.too_small {
        "This computer is too small for any local model in the catalogue, so use your own key instead."
    } else {
        ""
    }
}

/// The facts about this computer, as text. It is one of the grounds `check` is given.
pub fn report_text(r: &SetupReport) -> String {
    let mut t = format!(
        "This computer has {} of memory. {} {} Operating system: {} on {}.",
        gb(r.total_ram),
        r.compute.describe(),
        disk_sentence(r),
        r.os,
        r.arch
    );
    if r.too_small {
        t.push(' ');
        t.push_str(small_note(r));
    }
    t
}

/// The card's answer for this computer.
pub fn render(card: &Card, r: &SetupReport) -> String {
    let out = card
        .body
        .replace("{ram}", &gb(r.total_ram))
        .replace("{where_models_run}", &r.compute.describe())
        .replace("{disk_sentence}", &disk_sentence(r))
        .replace("{small_note}", small_note(r));
    out.trim_end().to_string()
}
