//! The setup report as the text the helper is given, and a card with the report's facts filled
//! in. Both are English, and both write numbers the way `dn_setup_helper::check` reads them
//! with certainty: no thousands separator, whole gigabytes.

use crate::card::Card;
use dn_models::fit::GIB;
use dn_models::setup::{Disk, SetupReport};

fn whole(n: u64) -> String {
    if n == 0 {
        "less than 1 GB".into()
    } else {
        format!("{n} GB")
    }
}

/// Memory in whole gigabytes, rounded the way `Catalog::recommended_for` rounds it: a computer
/// that reports a little under 16 GB because the firmware keeps some is a 16 GB computer, and
/// the recommendations are for that tier.
fn ram_gb(bytes: u64) -> String {
    whole((bytes + GIB / 2) / GIB)
}

/// Free disk in whole gigabytes, rounded down: it never says more space than there is.
fn disk_gb(bytes: u64) -> String {
    whole(bytes / GIB)
}

fn disk_sentence(r: &SetupReport) -> String {
    match r.disk {
        Disk::Free { bytes } => format!(
            "You have {} of free disk space where models are stored.",
            disk_gb(bytes)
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
        ram_gb(r.total_ram),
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

/// The card's answer for this computer. The placeholders are filled in one pass, so a value
/// that holds braces (a graphics chip's name) is text, never another placeholder.
pub fn render(card: &Card, r: &SetupReport) -> String {
    let mut out = String::with_capacity(card.body.len() + 128);
    let mut rest = card.body.as_str();
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        // `Card::parse` checked that every `{` closes a known placeholder.
        let close = after.find('}').unwrap_or(after.len());
        match &after[..close] {
            "ram" => out.push_str(&ram_gb(r.total_ram)),
            "where_models_run" => out.push_str(&r.compute.describe()),
            "disk_sentence" => out.push_str(&disk_sentence(r)),
            "small_note" => out.push_str(small_note(r)),
            other => unreachable!("placeholder {other:?} passed Card::parse"),
        }
        rest = &after[(close + 1).min(after.len())..];
    }
    out.push_str(rest);
    out.trim_end().to_string()
}
