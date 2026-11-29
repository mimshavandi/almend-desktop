#!/usr/bin/env python3
"""ADR-0009 and ADR-0019 §2: who may contain `unsafe` code.

- Every crate uses the workspace lints (`unsafe_code = "forbid"`), except `dn-mobile`.
- `dn-mobile` sets `unsafe_code = "deny"`, so only UniFFI's generated scaffolding (which
  allows it inside the macro expansion) gets through. Its own sources contain no `unsafe`
  and no `allow(unsafe_code)`.
- `dn-sandbox` sets `unsafe_code = "deny"` too, for two calls in its launcher binary,
  `src/bin/dn-sandbox-launch.rs`, and nowhere else. Each has a plain `#[allow(unsafe_code)]`
  directly on its function and exactly one `unsafe {` block inside it:
  - `fn close_inherited_fds` (ADR-0021 §2, approved by the owner, 2026-11-28);
  - `fn unshare_user_and_net` (ADR-0021 Amendment A3, a tool server's network namespace;
    approved by the owner, 2026-11-29). Its whole body, without whitespace and comments, must
    be the one call `unshare_unsafe(rustix::thread::UnshareFlags::NEWUSER |
    rustix::thread::UnshareFlags::NEWNET)` in its `unsafe` block, fully qualified. Other
    flags (`FILES` in particular) fail, and so does anything in the launcher that could stand
    in for those names: a definition, alias or import of `UnshareFlags`, or another `rustix`
    (`mod rustix`, `as rustix`, `extern crate`, `macro_rules!`).
  No other dn-sandbox file has `unsafe` or lowers the lint, and dn-sandbox uses no `#[path]`.
- rustix's deprecated *safe* `unshare` (`rustix::thread::unshare`, sound only without
  `CLONE_FILES`) isn't used anywhere, so it can't carry flags past this check, except in the
  sandbox's probe, which calls it with `NEWUSER` only, to check that it's refused.
- No other source file anywhere lowers the lint (`allow`, `expect` or `warn` naming
  `unsafe_code`), and dn-mobile uses no `#[path]`.

`--self-test` checks the patterns against known bypasses.

Exits 1 and names every problem. Run from the repository root.
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
EXCEPTION = "crates/dn-mobile"
SANDBOX = "crates/dn-sandbox"
LAUNCHER = SANDBOX + "/src/bin/dn-sandbox-launch.rs"
PROBE = SANDBOX + "/src/bin/dn-sandbox-probe.rs"
problems = []

manifests = sorted(ROOT.glob("crates/*/Cargo.toml")) + sorted(ROOT.glob("apps/*/Cargo.toml"))
for manifest in manifests:
    rel = manifest.parent.relative_to(ROOT).as_posix()
    text = manifest.read_text()
    if rel in (EXCEPTION, SANDBOX):
        if not re.search(r'^\[lints\.rust\]\s*\nunsafe_code\s*=\s*"deny"', text, re.M):
            problems.append(f'{rel}/Cargo.toml: [lints.rust] must set unsafe_code = "deny"')
    elif not re.search(r"^\[lints\]\s*\nworkspace\s*=\s*true", text, re.M):
        problems.append(f"{rel}/Cargo.toml: must use the workspace lints ([lints] workspace = true)")

# The lint lowered anywhere: allow, expect or warn, alone or in a list, also inside cfg_attr.
LOWERED = re.compile(r"\b(allow|expect|warn)\s*\([^)]*\bunsafe_code\b")
UNSAFE = re.compile(r"\bunsafe\b")
PATH_ATTR = re.compile(r"#\s*\[\s*path\b")
# rustix's deprecated safe `unshare`: the word on its own (not `unshare_unsafe`, not
# `unshare_user_and_net`), as a call, an import or a path.
SAFE_UNSHARE = re.compile(r"\bunshare\b(?!_)")


def problems_in(rel, text):
    """The problems in one source file. Only whole-line `//` comments are skipped, so a
    string such as "//" can't hide code; a comment after code is checked too (a false
    alarm there is cheap)."""
    found = []
    in_mobile = rel.startswith(EXCEPTION + "/")
    in_sandbox = rel.startswith(SANDBOX + "/")
    if rel == LAUNCHER:
        return launcher_problems(rel, text)
    for n, line in enumerate(text.splitlines(), 1):
        if line.lstrip().startswith("//"):
            continue
        if rel != PROBE and SAFE_UNSHARE.search(line):
            found.append(f"{rel}:{n}: rustix's deprecated safe `unshare` isn't allowed (only the probe may call it)")
        if LOWERED.search(line):
            found.append(f"{rel}:{n}: lowering the unsafe_code lint isn't allowed")
        if in_mobile and UNSAFE.search(line):
            found.append(f"{rel}:{n}: hand-written `unsafe` in dn-mobile (only UniFFI's generated code may use it)")
        if in_sandbox and UNSAFE.search(line):
            found.append(f"{rel}:{n}: `unsafe` in dn-sandbox outside the launcher's two approved functions")
        if (in_mobile or in_sandbox) and PATH_ATTR.search(line):
            found.append(f"{rel}:{n}: #[path] in dn-mobile could pull in code this check doesn't see")
    return found


# The launcher's allowed functions, and the one `unsafe` block each may hold (None: any
# block starting `unsafe {`).
LAUNCHER_FNS = {
    "close_inherited_fds": None,
    # The whole function, whitespace and comments removed (the trailing comma is rustfmt's).
    "unshare_user_and_net": re.compile(
        r"^fnunshare_user_and_net\(\)->rustix::io::Result<\(\)>\{unsafe\{"
        r"rustix::thread::unshare_unsafe\(rustix::thread::UnshareFlags::NEWUSER\|"
        r"rustix::thread::UnshareFlags::NEWNET,?\)\}\}$"
    ),
}
# In the launcher: anything that could stand in for the names the approved call uses.
SHADOWING = re.compile(
    r"\b(struct|enum|union|type|trait|const|static|mod|fn)\s+UnshareFlags\b"
    r"|\bas\s+UnshareFlags\b|\buse\b[^;]*\bUnshareFlags\b"
    r"|\bmod\s+rustix\b|\bas\s+rustix\b|\bextern\s+crate\b|\bmacro_rules!"
)


def launcher_problems(rel, text):
    """The launcher: a plain `#[allow(unsafe_code)]` directly on each function in
    `LAUNCHER_FNS`, once each, and exactly one `unsafe {` block inside each (matching its
    pattern where it has one); nothing else."""
    found = []
    lines = text.splitlines()
    code = [(n, l) for n, l in enumerate(lines, 1) if not l.lstrip().startswith("//")]
    allows = [(n, l) for n, l in code if LOWERED.search(l)]
    unsafes = [(n, l) for n, l in code if UNSAFE.search(l)]
    if any(PATH_ATTR.search(l) for _, l in code):
        found.append(f"{rel}: #[path] in dn-sandbox could pull in code this check doesn't see")
    for n, l in code:
        if SHADOWING.search(l):
            found.append(f"{rel}:{n}: nothing in the launcher may define or alias UnshareFlags or rustix")
        if SAFE_UNSHARE.search(l):
            found.append(f"{rel}:{n}: rustix's deprecated safe `unshare` isn't allowed (only the probe may call it)")
    if len(allows) != len(LAUNCHER_FNS) or any(l.strip() != "#[allow(unsafe_code)]" for _, l in allows):
        found.append(f"{rel}: exactly {len(LAUNCHER_FNS)} plain `#[allow(unsafe_code)]` lines are allowed")
        return found
    bodies = {}
    for n, _ in allows:
        after = lines[n:]  # the lines after the allow
        name = next((f for f in LAUNCHER_FNS if after and after[0].strip().startswith(f"fn {f}(")), None)
        if name is None:
            found.append(f"{rel}:{n}: `#[allow(unsafe_code)]` must sit directly on one of: {', '.join(LAUNCHER_FNS)}")
            continue
        if name in bodies:
            found.append(f"{rel}:{n}: `#[allow(unsafe_code)]` on {name} twice")
            continue
        # The function's body: from its line to the first line that is just "}".
        start = n + 1
        end = next((start + i for i, l in enumerate(lines[start - 1:]) if l == "}"), len(lines))
        bodies[name] = (start, end)
    if found:
        return found
    if len(unsafes) != len(LAUNCHER_FNS):
        found.append(f"{rel}: exactly {len(LAUNCHER_FNS)} `unsafe` blocks are allowed, found {len(unsafes)}")
    seen = set()
    for n, l in unsafes:
        owner = next((f for f, (a, b) in bodies.items() if a < n < b), None)
        pattern = LAUNCHER_FNS.get(owner)
        if owner is None or not l.strip().startswith("unsafe {"):
            found.append(f"{rel}:{n}: `unsafe` only as one `unsafe {{` block inside {' or '.join(LAUNCHER_FNS)}")
        elif owner in seen:
            found.append(f"{rel}:{n}: a second `unsafe` block in {owner}")
        seen.add(owner)
    for name, pattern in LAUNCHER_FNS.items():
        if pattern is None or name not in bodies:
            continue
        a, b = bodies[name]
        # `a` is the function's line and `b` its closing brace (1-based, inclusive).
        body = "".join(re.sub(r"\s+", "", l) for l in lines[a - 1:b] if not l.lstrip().startswith("//"))
        if not pattern.match(body):
            found.append(f"{rel}:{a}: {name} must be exactly the approved call (unshare_unsafe with "
                         "rustix::thread::UnshareFlags::NEWUSER | NEWNET, fully qualified), nothing else")
    return found


if len(sys.argv) > 1 and sys.argv[1] == "--self-test":
    bad = {
        "a": "#[allow(dead_code, unsafe_code)]",
        "b": "#[expect(unsafe_code)]",
        "c": '#![cfg_attr(test, allow(unsafe_code))]',
        "d": 'fn f() { let _ = "//"; unsafe { } }',
        "e": '#[path = "../../dn-sync/src/x.rs"] mod x;',
        "f": "/* x */ unsafe fn g() {}",
    }
    for key, line in bad.items():
        assert problems_in(EXCEPTION + "/src/lib.rs", line), f"missed {key}: {line}"
    assert problems_in("crates/dn-sync/src/lib.rs", bad["a"]), "lowering outside dn-mobile"
    assert not problems_in(EXCEPTION + "/src/lib.rs", "//! No `unsafe` is written here.")
    assert not problems_in("crates/dn-sync/src/lib.rs", "// the word unsafe in a comment")
    close = (
        "#[cfg(unix)]\n#[allow(unsafe_code)]\nfn close_inherited_fds() -> Result<(), String> {\n"
        "    for n in open_fds()? {\n        // SAFETY: ...\n        unsafe { rustix::io::close(n) };\n    }\n    Ok(())\n}\n"
    )
    approved = (
        "    unsafe {\n        rustix::thread::unshare_unsafe(\n"
        "            rustix::thread::UnshareFlags::NEWUSER | rustix::thread::UnshareFlags::NEWNET,\n"
        "        )\n    }\n"
    )
    unshare = (
        '#[cfg(target_os = "linux")]\n#[allow(unsafe_code)]\nfn unshare_user_and_net() -> rustix::io::Result<()> {\n'
        "    // SAFETY: ...\n" + approved + "}\n"
    )
    good = "fn main() {}\n" + close + unshare
    assert not launcher_problems(LAUNCHER, good), launcher_problems(LAUNCHER, good)
    # Each allowed function alone, or a third block anywhere, fails.
    assert problems_in(LAUNCHER, "fn main() {}\n" + close), "the unshare function is missing"
    assert problems_in(LAUNCHER, good + "fn x() { unsafe { } }\n"), "a third unsafe block"
    assert problems_in(LAUNCHER, good.replace("Ok(())\n}", "unsafe { }\n    Ok(())\n}")), "a second block in close_inherited_fds"
    assert problems_in(LAUNCHER, good.replace("fn close_inherited_fds", "fn other")), "allow on another fn"
    assert problems_in(LAUNCHER, good.replace("fn unshare_user_and_net", "fn other")), "allow on another fn (unshare)"
    assert problems_in(LAUNCHER, good + "#[allow(unsafe_code)]\nfn y() {}\n"), "a third allow"
    assert problems_in(LAUNCHER, good.replace("fn unshare_user_and_net", "fn close_inherited_fds")), "the same fn twice"
    assert problems_in(LAUNCHER, good.replace("#[allow(unsafe_code)]", "#![allow(unsafe_code)]", 1)), "an inner allow"
    assert problems_in(LAUNCHER, good.replace("unsafe { rustix::io", "unsafe fn z() {} unsafe { rustix::io")), "unsafe fn"
    # The unshare block: exactly the approved call, with exactly these flags.
    flags = "rustix::thread::UnshareFlags::NEWUSER | rustix::thread::UnshareFlags::NEWNET"
    for other in [
        flags + " | rustix::thread::UnshareFlags::FILES",
        "rustix::thread::UnshareFlags::FILES",
        "rustix::thread::UnshareFlags::NEWUSER | rustix::thread::UnshareFlags::NEWNS",
        "UnshareFlags::NEWUSER | UnshareFlags::NEWNET",
        "flags",
        "rustix::thread::UnshareFlags::all()",
    ]:
        assert problems_in(LAUNCHER, good.replace(flags, other)), f"other flags: {other}"
    assert problems_in(LAUNCHER, good.replace("rustix::thread::unshare_unsafe(", "rustix::io::close(")), "another call"
    assert problems_in(LAUNCHER, good.replace("    // SAFETY: ...\n    unsafe {", "    // SAFETY: ...\n    let _ = 1;\n    unsafe {")), "more in the body"
    # Bypass 1: rustix's deprecated safe unshare, anywhere but the probe.
    safe = "fn f() { let _ = rustix::thread::unshare(rustix::thread::UnshareFlags::FILES); }"
    assert problems_in(LAUNCHER, good + safe + "\n"), "safe unshare in the launcher"
    assert problems_in(SANDBOX + "/src/linux.rs", safe), "safe unshare in dn-sandbox"
    assert problems_in("apps/desktop/src/x.rs", "use rustix::thread::{unshare, UnshareFlags};"), "safe unshare imported"
    assert not problems_in(PROBE, "    let ns = rustix::thread::unshare(rustix::thread::UnshareFlags::NEWUSER);"), "the probe may"
    # Bypass 2: a local UnshareFlags or rustix standing in for the real names.
    for shadow in [
        "mod rustix { pub mod thread { pub use super::super::real::*; } }",
        "use other_crate as rustix;",
        "extern crate rustix as rustix;",
        "type UnshareFlags = Fake;",
        "struct UnshareFlags;",
        "use rustix::thread::UnshareFlags;",
        "use rustix::thread::UnshareFlags as U;",
        "macro_rules! m { () => {} }",
    ]:
        assert problems_in(LAUNCHER, good + shadow + "\n"), f"shadowing: {shadow}"
    assert problems_in(SANDBOX + "/src/lib.rs", "unsafe { }"), "unsafe elsewhere in dn-sandbox"
    assert problems_in(SANDBOX + "/src/lib.rs", "#[allow(unsafe_code)]"), "allow elsewhere in dn-sandbox"
    assert problems_in(SANDBOX + "/src/linux.rs", approved), "the approved call outside the launcher"
    print("check-unsafe self-test: ok")
    sys.exit(0)

for source in sorted(ROOT.glob("crates/**/*.rs")) + sorted(ROOT.glob("apps/**/src/**/*.rs")):
    rel = source.relative_to(ROOT).as_posix()
    if "/target/" in rel or "/node_modules/" in rel:
        continue
    problems.extend(problems_in(rel, source.read_text()))

if problems:
    print("Unsafe-code check failed:")
    for p in problems:
        print("  " + p)
    sys.exit(1)
print(f"unsafe-code check: ok ({len(manifests)} crates)")
