//! What kind of file a path is: whether it can run (upstream's `is_executable_content`)
//! and whether a gap in its coverage blocks install (ADR-0023 §6).

/// Upstream's `_EXECUTABLE_SUFFIXES` (nested_artifacts.py).
const EXECUTABLE_SUFFIXES: &[&str] = &[
    "app", "bash", "bat", "bin", "cmd", "com", "cjs", "class", "cts", "dll", "dex", "dylib", "exe",
    "go", "js", "jsx", "luac", "mjs", "msi", "mts", "php", "php3", "php4", "php5", "pl", "phtml",
    "ps1", "py", "pyw", "pyc", "pyo", "rb", "rake", "rs", "sh", "so", "svg", "ts", "tsx", "wasm",
    "zsh",
];

/// Upstream's `_BINARY_EXECUTABLE_MAGICS`: PE, ELF, wasm, Lua bytecode, Mach-O and fat
/// binaries.
const BINARY_MAGICS: &[&[u8]] = &[
    b"MZ",
    b"\x7fELF",
    b"\x00asm",
    b"\x1bLua",
    b"\xfe\xed\xfa",
    b"\xce\xfa\xed\xfe",
    b"\xcf\xfa\xed\xfe",
    b"\xca\xfe\xba\xbe",
    b"\xbe\xba\xfe\xca",
    b"\xca\xfe\xba\xbf",
    b"\xbf\xba\xfe\xca",
];

fn suffix(path: &str) -> Option<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()).then(|| ext.to_ascii_lowercase())
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether the file can run: by suffix, a `#!` line, executable magic or an exec bit.
/// Upstream's exemptions for TypeScript declarations and passive SVGs aren't ported yet, so
/// those count as executable (stricter).
pub fn is_executable(path: &str, head: &[u8], exec_bit: bool) -> bool {
    exec_bit
        || head.starts_with(b"#!")
        || BINARY_MAGICS.iter().any(|m| head.starts_with(m))
        || suffix(path).is_some_and(|s| EXECUTABLE_SUFFIXES.contains(&s.as_str()))
}

/// Whether incomplete coverage of this file blocks install (ADR-0023 §6): the skill's
/// instructions, anything that can run, and hooks and settings.
pub fn is_coverage_critical(path: &str, executable: bool) -> bool {
    if executable {
        return true;
    }
    let name = file_name(path).to_ascii_lowercase();
    name == "skill.md"
        || name == "settings.json"
        || name == "settings.local.json"
        || name == "hooks.json"
        || path
            .split('/')
            .rev()
            .skip(1)
            .any(|dir| dir.eq_ignore_ascii_case("hooks"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_by_suffix_shebang_magic_or_bit() {
        assert!(is_executable("scripts/run.PY", b"", false));
        assert!(is_executable("tool", b"#!/bin/sh\n", false));
        assert!(is_executable("blob", b"\x7fELF\x02", false));
        assert!(is_executable("notes.txt", b"hello", true));
        assert!(!is_executable("README.md", b"# hi", false));
        assert!(
            !is_executable(".bashrc", b"", false),
            "a dot file has no suffix"
        );
    }

    #[test]
    fn coverage_critical_files() {
        assert!(is_coverage_critical("SKILL.md", false));
        assert!(is_coverage_critical("nested/skill.md", false));
        assert!(is_coverage_critical("hooks/pre.json", false));
        assert!(is_coverage_critical(".claude/settings.json", false));
        assert!(is_coverage_critical("data.bin", true));
        assert!(!is_coverage_critical("docs/guide.md", false));
        assert!(
            !is_coverage_critical("hooks", false),
            "a file named hooks isn't in hooks/"
        );
    }
}
