#!/usr/bin/env python3
"""ADR-0009, ADR-0019 §2, ADR-0021 and #471: who may contain `unsafe` code.

- Every crate uses the workspace lints (`unsafe_code = "forbid"`), except three that set
  `unsafe_code = "deny"`, each for exactly what's approved:
  - `dn-mobile`: only UniFFI's generated scaffolding (which allows it inside the macro
    expansion). Its own sources contain no `unsafe` and no lowered lint.
  - `dn-sandbox`: two calls in its launcher binary, `src/bin/dn-sandbox-launch.rs`. Each has
    a plain `#[allow(unsafe_code)]` directly on its function and exactly one `unsafe {` block
    inside it:
    - `fn close_inherited_fds` (ADR-0021 §2, approved by the owner, 2026-11-28);
    - `fn unshare_user_and_net` (ADR-0021 Amendment A3, approved 2026-11-29). Its whole body
      must be the one call `::rustix::thread::unshare_unsafe(::rustix::thread::UnshareFlags::
      NEWUSER | ::rustix::thread::UnshareFlags::NEWNET)`. The leading `::` can only name the
      external crate; the launcher may not define, alias or import `UnshareFlags` or a
      `rustix` of its own, glob-import from `dn_sandbox`, or use `extern crate` or
      `macro_rules!`, and no dn-sandbox file may declare `mod rustix`.
  - `dn-models`: one Windows function (#471, the owner's decision, 2026-11-30),
    `windows_file_identity` in `src/winfile.rs`. That whole file, without comments and
    whitespace, must be exactly the approved text (`WINFILE_PINNED`).
- rustix's deprecated *safe* `unshare` isn't used anywhere, except in the sandbox's probe,
  which calls it with `NEWUSER` only, to check that it's refused.
- No other source file anywhere lowers the lint (`allow`, `expect` or `warn` naming
  `unsafe_code`, also inside `cfg_attr`).

**How sources are read:** each whole file, with its comments removed, its string and
character literals emptied and its whitespace collapsed, so nothing split across lines or
hidden in a comment or a string escapes a pattern.
- In the three crates, no attribute may name `path` (a `#[path]` or a `cfg_attr` setting
  it), and no `include!` is allowed. `include_str!` and `include_bytes!` read data, not
  code, and are allowed in dn-models only.
- A module can then only be a `.rs` file Cargo finds by name, and every `.rs` file under
  `crates/` and `apps/` is read. Build scripts and targets are covered the same way:
  - a guarded crate's targets must be `.rs` files under its `src/`;
  - it may set no `build =`;
  - a `build.rs` found by Cargo is read like any other source.

**Manifests are parsed** (`tomllib`, Python 3.11 or later):
- the guarded crates take `edition.workspace = true`;
- in every dependency table (also `target.*`, dev and build), `windows-sys` and `rustix`
  are registry crates, with no `path`, `git`, `registry`, `branch`, `tag`, `rev` or
  `package`, and no other name may stand for them (`package = "…"`);
- the workspace has no `[patch]` or `[replace]`;
- no `.cargo/config*` in the repository sets `patch`, `source`, `rustflags`,
  `rustc-wrapper` or `rustc`.

`--self-test` checks the rules against known bypasses.

Exits 1 and names every problem. Run from the repository root.
"""

import pathlib
import re
import sys

try:
    import tomllib
except ImportError:  # No silent fallback: the manifests must be parsed.
    sys.exit("check-unsafe.py needs Python 3.11 or later (tomllib)")

ROOT = pathlib.Path(__file__).resolve().parent.parent
MOBILE = "crates/dn-mobile"
SANDBOX = "crates/dn-sandbox"
MODELS = "crates/dn-models"
GUARDED = (MOBILE, SANDBOX, MODELS)
LAUNCHER = SANDBOX + "/src/bin/dn-sandbox-launch.rs"
PROBE = SANDBOX + "/src/bin/dn-sandbox-probe.rs"
WINFILE = MODELS + "/src/winfile.rs"
PROTECTED_CRATES = ("windows-sys", "rustix")

# src/winfile.rs, normalised and with all whitespace removed (#471, approved 2026-11-30).

# ------------------------------------------------------------------------------------
# Reading sources
# ------------------------------------------------------------------------------------


def normalise(text):
    """`text` without comments (line, block, nested, doc), with every string, byte string,
    raw string and char literal emptied (`""`, `''`), and whitespace collapsed to one space."""
    out = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if c == "/" and nxt == "/":
            j = text.find("\n", i)
            i = n if j < 0 else j
            out.append(" ")
            continue
        if c == "/" and nxt == "*":
            depth, i = 1, i + 2
            while i < n and depth:
                if text.startswith("/*", i):
                    depth, i = depth + 1, i + 2
                elif text.startswith("*/", i):
                    depth, i = depth - 1, i + 2
                else:
                    i += 1
            out.append(" ")
            continue
        # Raw strings: r"..", r#".."#, br#".."#, cr".." (the prefix must start a token).
        m = re.match(r'(?:b|c)?r(#*)"', text[i:])
        if m and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            close = '"' + m.group(1)
            j = text.find(close, i + m.end())
            i = n if j < 0 else j + len(close)
            out.append('""')
            continue
        if c == '"' or (c in "bc" and nxt == '"' and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_"))):
            i = i + 1 if c == '"' else i + 2
            while i < n and text[i] != '"':
                i += 2 if text[i] == "\\" else 1
            i += 1
            out.append('""')
            continue
        if c == "'":
            # A char literal ('x', '\n', '\'', '\x41', '\u{..}') or a lifetime ('a).
            if nxt == "\\":
                # Skip the backslash and the escaped character, a `\u{..}` to its `}`, then
                # read to the closing quote.
                j = i + 3
                if text[i + 2:i + 4] == "u{":
                    k = text.find("}", i + 4)
                    j = n if k < 0 else k + 1
                k = text.find("'", j)
                i = n if k < 0 else k + 1
                out.append("''")
                continue
            if i + 2 < n and text[i + 2] == "'":
                i += 3
                out.append("''")
                continue
        out.append(c)
        i += 1
    return re.sub(r"\s+", " ", "".join(out)).strip()


def attributes(norm):
    """Every attribute in normalised text: (start, end, content without spaces)."""
    found = []
    for m in re.finditer(r"#\s?!?\s?\[", norm):
        depth, j = 1, m.end()
        while j < len(norm) and depth:
            depth += {"[": 1, "]": -1}.get(norm[j], 0)
            j += 1
        found.append((m.start(), j, re.sub(r"\s", "", norm[m.end():j - 1])))
    return found


def lowers(content):
    """Whether an attribute's content lowers `unsafe_code` (allow, expect or warn; also
    inside cfg_attr)."""
    return re.search(r"\bunsafe_code\b", content) and re.search(r"\b(allow|expect|warn)\(", content)


UNSAFE = re.compile(r"\bunsafe\b")
# `include` as a token at all (also `use core::include as inc;`), and aliases of the
# data macros.
INCLUDE_CODE = re.compile(r"\binclude\b")
INCLUDE_ALIAS = re.compile(r"\binclude_(str|bytes)\b\s?as\b")
INCLUDE_DATA = re.compile(r"\binclude_(str|bytes)\s?!")
OWN_RUSTIX = re.compile(r"\bmod\s(?:r#)?rustix\b")
# rustix's deprecated safe `unshare`: the word on its own (not `unshare_unsafe`), as a call,
# an import or a path.
SAFE_UNSHARE = re.compile(r"\bunshare\b(?!_)")


SHEBANG = re.compile(r"#!(?!\s*\[)")


def source_text(rel, text):
    """The text rustc compiles: a leading byte-order mark dropped, and a first line starting
    with `#!` that isn't an inner attribute (a shebang) dropped too. A shebang in a guarded
    crate is refused instead (fail closed): rustc's rule for what follows `#!` is subtler
    than this check."""
    text = text.lstrip("\ufeff")
    if SHEBANG.match(text):
        if any(rel.startswith(g + "/") for g in GUARDED):
            return None
        nl = text.find("\n")
        text = "" if nl < 0 else text[nl:]
    return text


def problems_in(rel, text):
    """The problems in one source file."""
    text = source_text(rel, text)
    if text is None:
        return [f"{rel}: a first line starting with `#!` (a shebang) isn't allowed in this crate"]
    if rel == LAUNCHER:
        return launcher_problems(rel, text)
    if rel == WINFILE:
        return winfile_problems(rel, text)
    norm = normalise(text)
    found = []
    crate = next((g for g in GUARDED if rel.startswith(g + "/")), None)
    attrs = attributes(norm)
    if any(lowers(a) for _, _, a in attrs):
        found.append(f"{rel}: lowering the unsafe_code lint isn't allowed")
    if rel != PROBE and SAFE_UNSHARE.search(norm):
        found.append(f"{rel}: rustix's deprecated safe `unshare` isn't allowed (only the probe may call it)")
    if crate is None:
        return found
    if UNSAFE.search(norm):
        where = {MOBILE: "dn-mobile (only UniFFI's generated code may use it)",
                 SANDBOX: "dn-sandbox outside the launcher's two approved functions",
                 MODELS: "dn-models outside src/winfile.rs"}[crate]
        found.append(f"{rel}: `unsafe` in {where}")
    if any(re.search(r"\bpath\b", a) for _, _, a in attrs):
        found.append(f"{rel}: an attribute naming `path` could pull in a file this check doesn't read")
    if INCLUDE_CODE.search(norm):
        found.append(f"{rel}: `include` (the macro, or a name for it) could pull in code this check doesn't read")
    if INCLUDE_ALIAS.search(norm):
        found.append(f"{rel}: include_str!/include_bytes! may not be renamed")
    if crate != MODELS and INCLUDE_DATA.search(norm):
        found.append(f"{rel}: include_str!/include_bytes! aren't allowed in {crate}")
    if crate == SANDBOX and OWN_RUSTIX.search(norm):
        found.append(f"{rel}: dn-sandbox may not declare a module named rustix")
    return found


# ------------------------------------------------------------------------------------
# The launcher
# ------------------------------------------------------------------------------------

LAUNCHER_FNS = {
    "close_inherited_fds": None,
    # The whole function, all whitespace removed (the trailing comma is rustfmt's).
    "unshare_user_and_net": re.compile(
        r"^fnunshare_user_and_net\(\)->::rustix::io::Result<\(\)>\{unsafe\{"
        r"::rustix::thread::unshare_unsafe\(::rustix::thread::UnshareFlags::NEWUSER\|"
        r"::rustix::thread::UnshareFlags::NEWNET,?\)\}\}$"
    ),
}
# Anything that could stand in for the names the approved call uses.
SHADOWING = re.compile(
    r"\b(struct|enum|union|type|trait|const|static|mod|fn)\s(?:r#)?UnshareFlags\b"
    r"|\bas\s(?:r#)?UnshareFlags\b|\buse\b[^;]*\bUnshareFlags\b"
    r"|\bmod\s(?:r#)?rustix\b|\bas\s(?:r#)?rustix\b|\bextern\scrate\b|\bmacro_rules\s?!"
    r"|\buse\b[^;]*(::|\{|,)\s?(?:r#)?rustix\b"
    r"|\buse\s(::)?\s?dn_sandbox\b[^;]*\*"
)


def function_span(norm, start):
    """The span of the function whose `fn` keyword is at `start`: to its closing brace."""
    j = norm.index("{", start)
    depth, k = 1, j + 1
    while k < len(norm) and depth:
        depth += {"{": 1, "}": -1}.get(norm[k], 0)
        k += 1
    return start, k


def launcher_problems(rel, text):
    norm = normalise(text)
    found = []
    attrs = attributes(norm)
    if any(re.search(r"\bpath\b", a) for _, _, a in attrs):
        found.append(f"{rel}: an attribute naming `path` could pull in a file this check doesn't read")
    if INCLUDE_CODE.search(norm) or INCLUDE_DATA.search(norm) or INCLUDE_ALIAS.search(norm):
        found.append(f"{rel}: include!, include_str! or include_bytes! could pull in what this check doesn't read")
    if SHADOWING.search(norm):
        found.append(f"{rel}: nothing in the launcher may define or alias UnshareFlags or rustix")
    if SAFE_UNSHARE.search(norm):
        found.append(f"{rel}: rustix's deprecated safe `unshare` isn't allowed (only the probe may call it)")
    lowering = [(s, e, a) for s, e, a in attrs if lowers(a)]
    if len(lowering) != len(LAUNCHER_FNS) or any(a != "allow(unsafe_code)" or norm[s:s + 2] == "#!" for s, _, a in lowering):
        found.append(f"{rel}: exactly {len(LAUNCHER_FNS)} plain `#[allow(unsafe_code)]` are allowed")
        return found
    spans = {}
    for _, end, _ in lowering:
        m = re.match(r"\s?fn\s(\w+)\s?\(", norm[end:])
        name = m.group(1) if m else None
        if name not in LAUNCHER_FNS:
            found.append(f"{rel}: `#[allow(unsafe_code)]` must sit directly on one of: {', '.join(LAUNCHER_FNS)}")
            continue
        if name in spans:
            found.append(f"{rel}: `#[allow(unsafe_code)]` on {name} twice")
            continue
        spans[name] = function_span(norm, end + m.start(0) + (1 if norm[end] == " " else 0))
    if found:
        return found
    unsafes = [m.start() for m in UNSAFE.finditer(norm)]
    if len(unsafes) != len(LAUNCHER_FNS):
        found.append(f"{rel}: exactly {len(LAUNCHER_FNS)} `unsafe` blocks are allowed, found {len(unsafes)}")
    for pos in unsafes:
        owner = next((f for f, (a, b) in spans.items() if a < pos < b), None)
        if owner is None or not re.match(r"unsafe\s?\{", norm[pos:]):
            found.append(f"{rel}: `unsafe` only as one `unsafe {{` block inside {' or '.join(LAUNCHER_FNS)}")
    for name, (a, b) in spans.items():
        body = norm[a:b]
        if len(UNSAFE.findall(body)) != 1:
            found.append(f"{rel}: {name} must hold exactly one `unsafe` block")
        pattern = LAUNCHER_FNS[name]
        if pattern is not None and not pattern.match(re.sub(r"\s", "", body)):
            found.append(f"{rel}: {name} must be exactly the approved call (::rustix::thread::unshare_unsafe "
                         "with ::rustix::thread::UnshareFlags::NEWUSER | NEWNET), nothing else")
    return found


# ------------------------------------------------------------------------------------
# winfile.rs
# ------------------------------------------------------------------------------------


def winfile_compact(text):
    return re.sub(r"\s", "", normalise(text))


def winfile_problems(rel, text):
    if winfile_compact(text) != WINFILE_PINNED:
        return [f"{rel}: differs from the approved windows_file_identity (#471); update WINFILE_PINNED only with an approved change"]
    return []


# ------------------------------------------------------------------------------------
# Manifests and Cargo configuration
# ------------------------------------------------------------------------------------

REDIRECTS = ("path", "git", "registry", "branch", "tag", "rev", "package")


def dependency_tables(doc):
    """Every dependency table of a parsed manifest: (where, table)."""
    tables = []
    for kind in ("dependencies", "dev-dependencies", "build-dependencies"):
        if isinstance(doc.get(kind), dict):
            tables.append((kind, doc[kind]))
        for target, spec in (doc.get("target") or {}).items():
            if isinstance(spec, dict) and isinstance(spec.get(kind), dict):
                tables.append((f"target.{target}.{kind}", spec[kind]))
    ws = doc.get("workspace") or {}
    if isinstance(ws.get("dependencies"), dict):
        tables.append(("workspace.dependencies", ws["dependencies"]))
    return tables


def dependency_problems(rel, doc):
    found = []
    for where, table in dependency_tables(doc):
        for name, spec in table.items():
            if isinstance(spec, dict):
                if spec.get("package") in PROTECTED_CRATES and name != spec.get("package"):
                    found.append(f"{rel}: [{where}] {name}: another name for {spec['package']} isn't allowed")
                if name in PROTECTED_CRATES and any(k in spec for k in REDIRECTS):
                    found.append(f"{rel}: [{where}] {name} must be the registry crate (no {', '.join(REDIRECTS)})")
    return found


def manifest_problems(rel, text):
    """One crate's manifest."""
    try:
        doc = tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        return [f"{rel}/Cargo.toml: doesn't parse: {e}"]
    found = [p.replace(rel + ":", f"{rel}/Cargo.toml:", 1) for p in dependency_problems(rel, doc)]
    lints = doc.get("lints") or {}
    if rel in GUARDED:
        if (lints.get("rust") or {}).get("unsafe_code") != "deny" or "workspace" in lints:
            found.append(f'{rel}/Cargo.toml: [lints.rust] must set unsafe_code = "deny" (and not use the workspace lints)')
        if (doc.get("package") or {}).get("edition") != {"workspace": True}:
            found.append(f"{rel}/Cargo.toml: must take edition.workspace = true")
        if "build" in (doc.get("package") or {}):
            found.append(f"{rel}/Cargo.toml: no `build =`; a build.rs Cargo finds is read like any source")
        targets = [doc.get("lib") or {}] + [t for k in ("bin", "test", "bench", "example") for t in (doc.get(k) or [])]
        for t in targets:
            p = t.get("path")
            if p is not None and not (p.startswith("src/") and p.endswith(".rs") and ".." not in p):
                found.append(f"{rel}/Cargo.toml: target path {p!r} must be a .rs file under src/")
    elif lints != {"workspace": True}:
        found.append(f"{rel}/Cargo.toml: must use the workspace lints ([lints] workspace = true) and nothing else")
    return found


def workspace_problems(text):
    try:
        doc = tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        return [f"Cargo.toml: doesn't parse: {e}"]
    found = [f"Cargo.toml: [{k}] isn't allowed (it could replace a crate this check relies on)" for k in ("patch", "replace") if k in doc]
    found += [p.replace("Cargo.toml:", "Cargo.toml:", 1) for p in dependency_problems("Cargo.toml", doc)]
    if ((doc.get("workspace") or {}).get("lints") or {}).get("rust", {}).get("unsafe_code") != "forbid":
        found.append('Cargo.toml: [workspace.lints.rust] must set unsafe_code = "forbid"')
    return found


# What a `.cargo/config*` may set: an allow-list, so anything else (patch, paths, source,
# rustflags, any rustc or rustdoc wrapper, env, registries, target settings) is refused.
CONFIG_ALLOWED = {"alias": None, "term": None, "net": None, "http": None, "cargo-new": None,
                  "future-incompat-report": None, "build": {"jobs", "target-dir", "incremental"}}


def config_problems(rel, text):
    """A `.cargo/config*`: only keys known not to replace crates or change how rustc runs."""
    try:
        doc = tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        return [f"{rel}: doesn't parse: {e}"]
    found = []
    for key, value in doc.items():
        if key not in CONFIG_ALLOWED:
            found.append(f"{rel}: `{key}` isn't allowed in a Cargo config")
            continue
        sub = CONFIG_ALLOWED[key]
        if sub is not None:
            for k in (value if isinstance(value, dict) else {}):
                if k not in sub:
                    found.append(f"{rel}: `{key}.{k}` isn't allowed in a Cargo config")
            if not isinstance(value, dict):
                found.append(f"{rel}: `{key}` must be a table")
    return found


# ------------------------------------------------------------------------------------
# Self-test
# ------------------------------------------------------------------------------------


def self_test():
    lib = MOBILE + "/src/lib.rs"
    # Lowering the lint, in every spelling.
    for bad in [
        "#[allow(dead_code, unsafe_code)]",
        "#[expect(unsafe_code)]",
        "#![cfg_attr(test, allow(unsafe_code))]",
        "#[allow(\n    unsafe_code\n)]",
        "#[allow(dead_code /*)*/, unsafe_code)]",
        "#[cfg_attr(\n  all(),\n  allow(unsafe_code)\n)]",
        "# [ allow ( unsafe_code ) ]",
    ]:
        assert problems_in("crates/dn-sync/src/lib.rs", bad), f"lowering outside: {bad!r}"
        assert problems_in(lib, bad), f"lowering in dn-mobile: {bad!r}"
    # `unsafe`, also hidden by tricks; not in comments or strings.
    for bad in ['fn f() { let _ = "//"; unsafe { } }', "/* x */ unsafe fn g() {}", "fn f() { let s = r#\"x\"#; unsafe {} }",
                "fn f() { let c = '\"'; unsafe {} }", "fn f<'a>() { unsafe {} }"]:
        assert problems_in(lib, bad), f"missed unsafe: {bad!r}"
    # A shebang line: rustc drops it, so it mustn't open a fake string (third review).
    shebang = '#!/x"\n#[allow(unsafe_code)] fn g() { unsafe { } }\n'
    for crate in GUARDED:
        assert problems_in(crate + "/src/main.rs", shebang), f"shebang in {crate}"
    assert problems_in(LAUNCHER, shebang), "shebang in the launcher"
    assert problems_in(WINFILE, shebang), "shebang in winfile"
    assert problems_in(lib, "\ufeff" + shebang), "BOM then shebang"
    assert problems_in("crates/dn-sync/src/main.rs", '#!/x"\n#[allow(unsafe_code)] fn g() {}\n'), "lowering after a shebang elsewhere"
    assert not problems_in(lib, "#![doc = \"x\"]\nfn f() {}"), "an inner attribute isn't a shebang"
    assert not problems_in(lib, "#! [doc = \"x\"]\nfn f() {}"), "an inner attribute with a space"
    assert not problems_in("crates/dn-sync/src/main.rs", "#!/usr/bin/env run-cargo-script\nfn main() {}\n"), "a shebang elsewhere is dropped"
    # A char literal holding an escaped quote mustn't open a fake string.
    for bad in ["const Q: [char; 2] = ['\\'', '\"']; #[allow(unsafe_code)] fn f() { unsafe { } }",
                "const C: char = '\\\\'; fn f() { unsafe {} }",
                "const U: char = '\\u{1F600}'; fn f() { unsafe {} }",
                "const X: char = '\\x41'; const S: &str = \"\"; fn f() { unsafe {} }",
                "const B: u8 = b'\\''; fn f() { unsafe {} }"]:
        assert problems_in(lib, bad), f"char escape hides unsafe: {bad!r}"
    for ok in ["//! No `unsafe` is written here.", '/* unsafe */ fn f() {}', 'const S: &str = "unsafe";',
               "/* /* nested unsafe */ */ fn f() {}", "const C: char = 'u';", "const R: &str = r#\"unsafe \"x\"\"#;"]:
        assert not problems_in(lib, ok), f"false alarm: {ok!r}: {problems_in(lib, ok)}"
    assert not problems_in("crates/dn-sync/src/lib.rs", "// the word unsafe in a comment")
    # Pulling in files: #[path], also inside cfg_attr and split across lines; include!.
    for crate in GUARDED:
        f = crate + "/src/lib.rs"
        for bad in ['#[path = "x.rs"] mod x;', '#[cfg_attr(all(), path = "x.txt")] mod m;', '#[cfg_attr(\n windows,\n path = "x.txt")] mod m;',
                    '#[\npath = "x.txt"] mod m;', '#![path = "x"]', 'include!("x.rs");', 'include\n!("x.rs");', "include /* */ ! (\"y\");"]:
            assert problems_in(f, bad), f"pulled-in file in {crate}: {bad!r}"
    for crate in GUARDED:
        f = crate + "/src/lib.rs"
        for bad in ["use core::include as inc; inc!(\"evil.txt\");", "use std::{include as i};", "use std::{\n  include\n};",
                    "use core::include_str as s;", "use std::{include_bytes as b};"]:
            assert problems_in(f, bad), f"include alias in {crate}: {bad!r}"
    assert not problems_in(MODELS + "/src/catalog.rs", 'serde_json::from_str(include_str!("../catalog.json"))'), "include_str! data in dn-models"
    assert problems_in(SANDBOX + "/src/lib.rs", 'const S: &str = include_str!("x.rs");'), "include_str! in dn-sandbox"
    assert problems_in(MODELS + "/src/check.rs", "    let x = unsafe { f() };"), "unsafe elsewhere in dn-models"
    assert problems_in(SANDBOX + "/src/lib.rs", "pub mod rustix { pub mod thread {} }"), "a rustix module in dn-sandbox"

    # The launcher.
    close = (
        "#[cfg(unix)]\n#[allow(unsafe_code)]\nfn close_inherited_fds() -> Result<(), String> {\n"
        "    for n in open_fds()? {\n        // SAFETY: ...\n        unsafe { rustix::io::close(n) };\n    }\n    Ok(())\n}\n"
    )
    approved = (
        "    unsafe {\n        ::rustix::thread::unshare_unsafe(\n"
        "            ::rustix::thread::UnshareFlags::NEWUSER | ::rustix::thread::UnshareFlags::NEWNET,\n"
        "        )\n    }\n"
    )
    unshare = (
        '#[cfg(target_os = "linux")]\n#[allow(unsafe_code)]\nfn unshare_user_and_net() -> ::rustix::io::Result<()> {\n'
        "    // SAFETY: ...\n" + approved + "}\n"
    )
    good = "fn main() {}\n" + close + unshare
    assert not launcher_problems(LAUNCHER, good), launcher_problems(LAUNCHER, good)
    assert not launcher_problems(LAUNCHER, good.replace("// SAFETY: ...", "/* SAFETY: a block comment */")), "a block comment"
    for name, bad in [
        ("missing unshare", "fn main() {}\n" + close),
        ("a third block", good + "fn x() { unsafe { } }\n"),
        ("second block in close", good.replace("Ok(())\n}", "unsafe { }\n    Ok(())\n}")),
        ("allow on another fn", good.replace("fn close_inherited_fds", "fn other")),
        ("allow on another fn (unshare)", good.replace("fn unshare_user_and_net", "fn other")),
        ("a third allow", good + "#[allow(unsafe_code)]\nfn y() {}\n"),
        ("a multi-line third allow", good + "#[allow(\n unsafe_code\n)]\nfn y() {}\n"),
        ("the same fn twice", good.replace("fn unshare_user_and_net", "fn close_inherited_fds")),
        ("an inner allow", good.replace("#[allow(unsafe_code)]", "#![allow(unsafe_code)]", 1)),
        ("unsafe fn", good.replace("unsafe { rustix::io", "unsafe fn z() {} unsafe { rustix::io")),
        ("unprefixed call", good.replace("::rustix::thread::unshare_unsafe(", "rustix::thread::unshare_unsafe(")),
        ("unprefixed return type", good.replace("-> ::rustix::io::Result", "-> rustix::io::Result")),
        ("another call", good.replace("rustix::thread::unshare_unsafe(", "rustix::io::close(")),
        ("more in the body", good.replace("    // SAFETY: ...\n    unsafe {", "    // SAFETY: ...\n    let _ = 1;\n    unsafe {")),
        ("a path attr", good + '#[cfg_attr(\n all(),\n path = "x.txt")]\nmod m;\n'),
        ("include", good + 'include\n!("x.rs");\n'),
    ]:
        assert launcher_problems(LAUNCHER, bad), f"launcher: {name}"
    flags = "::rustix::thread::UnshareFlags::NEWUSER | ::rustix::thread::UnshareFlags::NEWNET"
    for other in [flags + " | ::rustix::thread::UnshareFlags::FILES", "::rustix::thread::UnshareFlags::FILES",
                  "::rustix::thread::UnshareFlags::NEWUSER | ::rustix::thread::UnshareFlags::NEWNS",
                  "UnshareFlags::NEWUSER | UnshareFlags::NEWNET",
                  "rustix::thread::UnshareFlags::NEWUSER | rustix::thread::UnshareFlags::NEWNET",
                  "flags", "::rustix::thread::UnshareFlags::all()"]:
        assert launcher_problems(LAUNCHER, good.replace(flags, other)), f"other flags: {other}"
    safe = "fn f() { let _ = rustix::thread::unshare(rustix::thread::UnshareFlags::FILES); }"
    assert launcher_problems(LAUNCHER, good + safe + "\n"), "safe unshare in the launcher"
    assert problems_in(SANDBOX + "/src/linux.rs", safe), "safe unshare in dn-sandbox"
    assert problems_in("apps/desktop/src/x.rs", "use rustix::thread::{\n  unshare,\n  UnshareFlags };"), "safe unshare imported"
    assert not problems_in(PROBE, "    let ns = rustix::thread::unshare(rustix::thread::UnshareFlags::NEWUSER);"), "the probe may"
    for shadow in ["use dn_sandbox::rustix;", "use dn_sandbox::{rustix, spec};", "use dn_sandbox::*;", "use ::dn_sandbox::linux::*;",
                   "use dn_sandbox::stuff as rustix;", "mod r#rustix {}", "use other_crate as rustix;", "extern crate rustix as rustix;",
                   "type UnshareFlags = Fake;", "struct UnshareFlags;", "use rustix::thread::UnshareFlags;",
                   "use rustix::thread::UnshareFlags as U;", "macro_rules! m { () => {} }", "use dn_sandbox::{\n  rustix,\n};",
                   "use rustix::thread::{\n UnshareFlags };"]:
        assert launcher_problems(LAUNCHER, good + shadow + "\n"), f"shadowing: {shadow!r}"
    assert problems_in(SANDBOX + "/src/linux.rs", approved), "the approved call outside the launcher"

    # winfile.rs.
    win = (ROOT / WINFILE).read_text()
    assert not winfile_problems(WINFILE, win), winfile_problems(WINFILE, win)
    assert not winfile_problems(WINFILE, win.replace("    let handle", "    // a comment\n    /* another */ let handle")), "comments"
    for change in [
        ("size_of::<FILE_ID_INFO>() as u32", "64"),
        ("FileBasicInfo,", "FileNameInfo,"),
        ("(&raw mut basic).cast()", "core::ptr::null_mut()"),
        ("    if !ok {", "    unsafe { core::ptr::null_mut::<u8>().write(0) };\n    if !ok {"),
        ("#[allow(unsafe_code)]\n", "#[allow(unsafe_code)]\n#[inline]\n"),
        ("use std::os::windows::io::AsRawHandle;", "use std::os::windows::io::AsRawHandle;\nmod m {}"),
        ("GetFileInformationByHandleEx,\n};", "GetFileInformationByHandleEx, SetFileInformationByHandle,\n};"),
    ]:
        assert change[0] in win, f"self-test change not found: {change[0]!r}"
        assert winfile_problems(WINFILE, win.replace(*change)), f"changed winfile accepted: {change}"
    assert problems_in(WINFILE, win + "\nfn extra() {}\n"), "an extra function"

    # Manifests.
    deny = '\n[lints.rust]\nunsafe_code = "deny"\n'
    pkg = '[package]\nname = "x"\nedition.workspace = true\n'
    assert not manifest_problems(MODELS, pkg + "[target.'cfg(windows)'.dependencies]\nwindows-sys = { version = \"0.61\", features = [\"Win32_Storage_FileSystem\"] }\n" + deny)
    for bad in [
        'windows-sys = { package = "evil", version = "0.61" }',
        'windows-sys = { path = "../evil", version = "0.61" }',
        'windows-sys = { git = "https://x", version = "0.61" }',
        '"windows-sys" = { path = "x" }',
        'evil = { package = "windows-sys", version = "0.61" }',
        'rustix = { path = "x" }',
        'rx = { package = "rustix", version = "1.1" }',
    ]:
        assert manifest_problems(MODELS, pkg + "[dependencies]\n" + bad + "\n" + deny), f"manifest: {bad}"
    for bad in [
        "[target.'cfg(windows)'.dependencies.windows-sys]\nversion = \"0.61\"\npath = \"x\"\n",
        '[target."cfg(windows)".dependencies]\n"windows-sys".path = "x"\n',
        "[dependencies]\nwindows-sys.git = \"https://x\"\n",
        "[build-dependencies]\nrustix = { git = \"x\" }\n",
        "[dev-dependencies]\nx = { package = \"rustix\" }\n",
    ]:
        assert manifest_problems(MODELS, pkg + bad + deny), f"manifest (table forms): {bad!r}"
    assert manifest_problems(MODELS, '[package]\nname = "x"\nedition = "2015"\n' + deny), "an edition override"
    assert manifest_problems(MODELS, pkg + 'build = "build.txt"\n' + deny), "build ="
    assert manifest_problems(MODELS, pkg + '[lib]\npath = "lib.txt"\n' + deny), "lib path"
    assert manifest_problems(MOBILE, pkg + '[[bin]]\nname = "b"\npath = "../x.rs"\n' + deny), "bin path outside src"
    assert not manifest_problems(MOBILE, pkg + '[[bin]]\nname = "b"\npath = "src/bin/b.rs"\n' + deny), "bin path in src"
    assert manifest_problems(MODELS, pkg + "[lints]\nworkspace = true\n"), "a guarded crate on the workspace lints"
    assert manifest_problems("crates/dn-sync", pkg + deny), "an unguarded crate lowering forbid"
    assert not manifest_problems("crates/dn-sync", pkg + "[lints]\nworkspace = true\n")
    ws = '[workspace]\nmembers = []\n[workspace.lints.rust]\nunsafe_code = "forbid"\n'
    assert not workspace_problems(ws)
    for bad in ["[patch.crates-io]\nwindows-sys = { path = 'x' }\n", '[ "patch" . crates-io ]\nrustix = { path = "x" }\n',
                'patch.crates-io.windows-sys.path = "x"\n', "[replace]\n\"rustix:1.1.0\" = { path = 'x' }\n",
                "[workspace.dependencies]\nrustix = { git = 'x' }\n"]:
        assert workspace_problems(bad + ws if not bad.startswith("patch.") else bad + ws), f"workspace: {bad!r}"
    assert workspace_problems('[workspace.lints.rust]\nunsafe_code = "deny"\n'), "the workspace lowering forbid"
    for bad in ["[patch.crates-io]\nrustix = { path = 'x' }\n", "[source.crates-io]\nreplace-with = 'v'\n[source.v]\ndirectory = 'x'\n",
                "[build]\nrustflags = ['--cap-lints', 'warn']\n", "[target.x86_64-pc-windows-msvc]\nrustflags = ['-A', 'unsafe-code']\n",
                "[build]\nrustc-wrapper = 'x'\n", "paths = ['../evil-rustix']\n", "[build]\nrustc-workspace-wrapper = 'x'\n",
                "[env]\nRUSTFLAGS = '-A unsafe_code'\n", "[registries.evil]\nindex = 'x'\n", "[profile.dev]\nopt-level = 1\n",
                "build = 'x'\n"]:
        assert config_problems(".cargo/config.toml", bad), f"config: {bad!r}"
    assert not config_problems(".cargo/config.toml", "[alias]\nt = 'test'\n[build]\njobs = 4\n[net]\nretry = 3\n")
    print("check-unsafe self-test: ok")


# ------------------------------------------------------------------------------------
# Main
# ------------------------------------------------------------------------------------

WINFILE_PINNED = 'usestd::os::windows::io::AsRawHandle;usewindows_sys::Win32::Storage::FileSystem::{FILE_BASIC_INFO,FILE_ID_INFO,FileBasicInfo,FileIdInfo,GetFileInformationByHandleEx,};pub(crate)structWindowsFileId{pubvolume:u64,pubfile_id:u128,pubchanged:i64,}#[allow(unsafe_code)]pub(crate)fnwindows_file_identity(file:&std::fs::File)->std::io::Result<WindowsFileId>{lethandle=file.as_raw_handle();letmutid=FILE_ID_INFO::default();letmutbasic=FILE_BASIC_INFO::default();letok=unsafe{GetFileInformationByHandleEx(handle,FileIdInfo,(&rawmutid).cast(),size_of::<FILE_ID_INFO>()asu32,)!=0&&GetFileInformationByHandleEx(handle,FileBasicInfo,(&rawmutbasic).cast(),size_of::<FILE_BASIC_INFO>()asu32,)!=0};if!ok{returnErr(std::io::Error::last_os_error());}Ok(WindowsFileId{volume:id.VolumeSerialNumber,file_id:u128::from_le_bytes(id.FileId.Identifier),changed:basic.ChangeTime,})}'

if len(sys.argv) > 1 and sys.argv[1] == "--self-test":
    self_test()
    sys.exit(0)

problems = []
problems += workspace_problems((ROOT / "Cargo.toml").read_text())
manifests = sorted(ROOT.glob("crates/*/Cargo.toml")) + sorted(ROOT.glob("apps/*/Cargo.toml"))
for manifest in manifests:
    rel = manifest.parent.relative_to(ROOT).as_posix()
    problems += manifest_problems(rel, manifest.read_text())
for config in sorted(ROOT.glob("**/.cargo/config*")):
    rel = config.relative_to(ROOT).as_posix()
    if "/target/" not in "/" + rel and "/node_modules/" not in "/" + rel:
        problems += config_problems(rel, config.read_text())
for source in sorted(ROOT.glob("crates/**/*.rs")) + sorted(ROOT.glob("apps/**/*.rs")):
    rel = source.relative_to(ROOT).as_posix()
    if "/target/" in rel or "/node_modules/" in rel:
        continue
    problems += problems_in(rel, source.read_text())

if problems:
    print("Unsafe-code check failed:")
    for p in problems:
        print("  " + p)
    sys.exit(1)
print(f"unsafe-code check: ok ({len(manifests)} crates)")
