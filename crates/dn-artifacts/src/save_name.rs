//! The name a saved file may have (ADR-0024 §4.3): an allow-list, shared by the host's save
//! paths and by `file_create`'s check in the eval, so both refuse the same names.

/// The longest file name the host accepts, in characters.
pub const MAX_NAME: usize = 100;

/// Why a suggested name was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    TooLong,
    /// A character outside letters, digits, space, `-`, `_`, `.`, `(` and `)`: path
    /// separators, control and invisible characters among them.
    Character(char),
    LeadingDot,
    TrailingDotOrSpace,
    /// A name Windows treats as a device (`CON`, `NUL`, `COM1` …), with or without an extension.
    Reserved,
}

/// The name a save will use, and whether the host had to change it.
#[derive(Debug, PartialEq, Eq)]
pub struct SaveName {
    pub name: String,
    /// `.txt` was added because the name ends like a program or script. The confirm shows the
    /// final name, so this is never a surprise.
    pub made_safe: bool,
}

/// Endings that make a file something a double-click may run (or open in a script host).
const PROGRAM_ENDINGS: &[&str] = &[
    "app",
    "command",
    "sh",
    "bash",
    "zsh",
    "fish",
    "csh",
    "ksh",
    "desktop",
    "exe",
    "com",
    "scr",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "lnk",
    "jar",
    "rdp",
    "img",
    "vhd",
    "vhdx",
    "msu",
    "diagcab",
    "theme",
    "themepack",
    "searchconnector-ms",
    "website",
    "iqy",
    "ade",
    "adp",
    "mde",
    "shs",
    "mobileconfig",
    "msi",
    "msp",
    "vbs",
    "vbe",
    "jse",
    "wsf",
    "wsh",
    "reg",
    "pif",
    "dll",
    "cpl",
    "hta",
    "msc",
    "gadget",
    "appref-ms",
    "pyw",
    "scpt",
    "scptd",
    "workflow",
    "action",
    "tool",
    "terminal",
    "run",
    "bin",
    "appimage",
    "url",
    "webloc",
    "inetloc",
    "pkg",
    "dmg",
    "chm",
    "iso",
    "ps1xml",
    "psc1",
    "cab",
    // Windows: opened or parsed by the shell just by showing the folder, or run by a host.
    "library-ms",
    "search-ms",
    "scf",
    "url",
    "settingcontent-ms",
    "appinstaller",
    "msix",
    "appx",
    "application",
    "jnlp",
    "inf",
    "sct",
    "wsc",
    "ws",
    "wsf",
    "vb",
    "vbs",
    "vbe",
    "js",
    "jse",
    "psd1",
    "xll",
    "msi",
    "msp",
    "hta",
    "lnk",
    "reg",
    "jar",
    // Packages and shortcuts. (Pages and scripts people save on purpose, such as .html, .svg
    // and .py, keep their names: the downloaded mark covers them. .js is above because Windows
    // Script Host runs it.)
    "mht",
    "mhtml",
    "deb",
    "rpm",
    "pkg",
    "mpkg",
    "dmg",
    "fileloc",
    "webloc",
    "terminal",
    "workflow",
];

/// Whether the host may save a file under `suggested`, and under what final name.
///
/// An allow-list, not a block-list: only letters, digits, space and `-_.()` pass, at most 100
/// characters, no leading dot, no trailing dot or space, no Windows device name.
pub fn save_name(suggested: &str) -> Result<SaveName, NameError> {
    if suggested.is_empty() {
        return Err(NameError::Empty);
    }
    if suggested.chars().count() > MAX_NAME {
        return Err(NameError::TooLong);
    }
    if let Some(c) = suggested
        .chars()
        .find(|c| !(c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')')))
    {
        return Err(NameError::Character(c));
    }
    if suggested.starts_with('.') {
        return Err(NameError::LeadingDot);
    }
    if suggested.ends_with('.') || suggested.ends_with(' ') {
        return Err(NameError::TrailingDotOrSpace);
    }
    // The device check looks at the part before the first dot, ignoring trailing spaces.
    let stem = suggested
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|n| {
            n.chars().count() == 1
                && n.chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
        })
    };
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT")
    {
        return Err(NameError::Reserved);
    }
    let ending = suggested
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if PROGRAM_ENDINGS.contains(&ending.as_str()) {
        return Ok(SaveName {
            name: format!("{suggested}.txt"),
            made_safe: true,
        });
    }
    Ok(SaveName {
        name: suggested.to_string(),
        made_safe: false,
    })
}
