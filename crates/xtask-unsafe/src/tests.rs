//! The cases from `scripts/check-unsafe.py --self-test`, and every bypass from #590's and
//! #597's reviews.

use super::*;

const LIB: &str = "crates/dn-mobile/src/lib.rs";
const OTHER: &str = "crates/dn-sync/src/lib.rs";

fn bad(rel: &str, src: &str) {
    assert!(
        !source_problems(rel, src).is_empty(),
        "missed in {rel}: {src:?}"
    );
}
fn ok(rel: &str, src: &str) {
    let p = source_problems(rel, src);
    assert!(p.is_empty(), "false alarm in {rel}: {src:?}: {p:?}");
}

#[test]
fn lowering_the_lint_in_every_spelling() {
    for src in [
        "#[allow(dead_code, unsafe_code)] fn f() {}",
        "#[expect(unsafe_code)] fn f() {}",
        "#![cfg_attr(test, allow(unsafe_code))]",
        "#[allow(\n    unsafe_code\n)] fn f() {}",
        "#[allow(dead_code /*)*/, unsafe_code)] fn f() {}",
        "#[cfg_attr(\n  all(),\n  allow(unsafe_code)\n)] fn f() {}",
        "# [ allow ( unsafe_code ) ] fn f() {}",
        "#[warn(r#unsafe_code)] fn f() {}",
    ] {
        bad(OTHER, src);
        bad(LIB, src);
    }
    ok(OTHER, "#![forbid(unsafe_code)]");
}

#[test]
fn unsafe_in_a_guarded_crate_and_what_doesnt_count() {
    for src in [
        "fn f() { let _ = \"//\"; unsafe { } }",
        "/* x */ unsafe fn g() {}",
        "fn f() { let s = r#\"x\"#; unsafe {} }",
        "fn f() { let c = '\"'; unsafe {} }",
        "fn f<'a>() { unsafe {} }",
        "unsafe impl Send for X {}",
        "unsafe trait T {}",
        "unsafe extern \"C\" { fn g(); }",
        "#[unsafe(no_mangle)] fn f() {}",
        "macro_rules! m { () => { unsafe { } } }",
        "fn f() { m! { unsafe { } } }",
        // The char-literal escapes from the second review.
        "const Q: [char; 2] = ['\\'', '\"']; #[allow(unsafe_code)] fn f() { unsafe { } }",
        "const C: char = '\\\\'; fn f() { unsafe {} }",
        "const U: char = '\\u{1F600}'; fn f() { unsafe {} }",
        "const B: u8 = b'\\''; fn f() { unsafe {} }",
    ] {
        bad(LIB, src);
    }
    for src in [
        "//! No `unsafe` is written here.",
        "/* unsafe */ fn f() {}",
        "const S: &str = \"unsafe\";",
        "/* /* nested unsafe */ */ fn f() {}",
        "const C: char = 'u';",
        "const R: &str = r#\"unsafe \"x\"\"#;",
        "fn r#unsafe_ish() {}",
    ] {
        ok(LIB, src);
    }
    ok(OTHER, "// the word unsafe in a comment");
}

#[test]
fn files_pulled_in_from_elsewhere() {
    for krate in GUARDED {
        let f = format!("{krate}/src/lib.rs");
        for src in [
            "#[path = \"x.rs\"] mod x;",
            "#[cfg_attr(all(), path = \"x.txt\")] mod m;",
            "#[cfg_attr(\n windows,\n path = \"x.txt\")] mod m;",
            "#[\npath = \"x.txt\"] mod m;",
            "#![path = \"x\"]",
            "include!(\"x.rs\");",
            "include\n!(\"x.rs\");",
            "include /* */ ! (\"y\");",
            "use core::include as inc; inc!(\"evil.txt\");",
            "use std::{include as i};",
            "use std::{\n  include\n};",
            "use core::include_str as s;",
            "use std::{include_bytes as b};",
        ] {
            bad(&f, src);
        }
    }
    ok(
        "crates/dn-models/src/catalog.rs",
        "fn f() { let _ = serde_json::from_str::<()>(include_str!(\"../catalog.json\")); }",
    );
    bad(
        "crates/dn-sandbox/src/lib.rs",
        "const S: &str = include_str!(\"x.rs\");",
    );
    bad(
        "crates/dn-models/src/check.rs",
        "fn f() { let x = unsafe { g() }; }",
    );
    bad(
        "crates/dn-sandbox/src/lib.rs",
        "pub mod rustix { pub mod thread {} }",
    );
    // Reading a file at run time is fine (the AppArmor profile test).
    ok(
        "crates/dn-sandbox/tests/apparmor_profile.rs",
        "#[test] fn t() { let p = std::path::PathBuf::from(env!(\"CARGO_MANIFEST_DIR\")); let _ = std::fs::read_to_string(p); }",
    );
}

#[test]
fn a_file_that_doesnt_parse_is_a_problem() {
    bad(OTHER, "fn f( {");
    bad(LIB, "\"unterminated");
}

const CLOSE: &str = "#[cfg(unix)]
#[allow(unsafe_code)]
fn close_inherited_fds() -> Result<(), String> {
    for n in open_fds()? {
        // SAFETY: ...
        unsafe { rustix::io::close(n) };
    }
    Ok(())
}
";
const APPROVED: &str = "    unsafe {
        ::rustix::thread::unshare_unsafe(
            ::rustix::thread::UnshareFlags::NEWUSER | ::rustix::thread::UnshareFlags::NEWNET,
        )
    }
";

fn unshare_fn() -> String {
    format!(
        "#[cfg(target_os = \"linux\")]\n#[allow(unsafe_code)]\nfn unshare_user_and_net() -> ::rustix::io::Result<()> {{\n    // SAFETY: ...\n{APPROVED}}}\n"
    )
}
fn good() -> String {
    format!("fn main() {{}}\n{CLOSE}{}", unshare_fn())
}

#[test]
fn the_launcher_holds_its_two_pinned_functions_only() {
    let good = good();
    ok(LAUNCHER, &good);
    ok(
        LAUNCHER,
        &good.replace("// SAFETY: ...", "/* SAFETY: a block comment */"),
    );
    ok(LAUNCHER, &good.replace("NEWNET,\n", "NEWNET\n"));
    let cases = [
        ("missing unshare", format!("fn main() {{}}\n{CLOSE}")),
        ("a third block", good.clone() + "fn x() { unsafe { } }\n"),
        (
            "second block in close",
            good.replace("Ok(())\n}", "unsafe { }\n    Ok(())\n}"),
        ),
        (
            "allow on another fn",
            good.replace("fn close_inherited_fds", "fn other"),
        ),
        (
            "allow on another fn (unshare)",
            good.replace("fn unshare_user_and_net", "fn other"),
        ),
        (
            "a third allow",
            good.clone() + "#[allow(unsafe_code)]\nfn y() {}\n",
        ),
        (
            "a multi-line third allow",
            good.clone() + "#[allow(\n unsafe_code\n)]\nfn y() {}\n",
        ),
        (
            "the same fn twice",
            good.replace("fn unshare_user_and_net", "fn close_inherited_fds"),
        ),
        (
            "an inner allow",
            good.replacen("#[allow(unsafe_code)]", "#![allow(unsafe_code)]", 1),
        ),
        (
            "unsafe fn",
            good.replace(
                "unsafe { rustix::io",
                "unsafe fn z() {} unsafe { rustix::io",
            ),
        ),
        (
            "an unsafe fn itself",
            good.replace("fn close_inherited_fds", "unsafe fn close_inherited_fds"),
        ),
        (
            "unprefixed call",
            good.replace(
                "::rustix::thread::unshare_unsafe(",
                "rustix::thread::unshare_unsafe(",
            ),
        ),
        (
            "unprefixed return type",
            good.replace("-> ::rustix::io::Result", "-> rustix::io::Result"),
        ),
        (
            "another call",
            good.replace("rustix::thread::unshare_unsafe(", "rustix::io::close("),
        ),
        (
            "more in the body",
            good.replace(
                "    // SAFETY: ...\n    unsafe {",
                "    // SAFETY: ...\n    let _ = 1;\n    unsafe {",
            ),
        ),
        (
            "a path attr",
            good.clone() + "#[cfg_attr(\n all(),\n path = \"x.txt\")]\nmod m;\n",
        ),
        ("include", good.clone() + "include\n!(\"x.rs\");\n"),
        (
            "an unsafe block in a macro",
            good.clone() + "macro_rules! m { () => { unsafe {} } }\n",
        ),
    ];
    for (name, src) in cases {
        assert!(
            !source_problems(LAUNCHER, &src).is_empty(),
            "launcher: {name}"
        );
    }
    let flags = "::rustix::thread::UnshareFlags::NEWUSER | ::rustix::thread::UnshareFlags::NEWNET";
    for other in [
        format!("{flags} | ::rustix::thread::UnshareFlags::FILES"),
        "::rustix::thread::UnshareFlags::FILES".into(),
        "::rustix::thread::UnshareFlags::NEWUSER | ::rustix::thread::UnshareFlags::NEWNS".into(),
        "UnshareFlags::NEWUSER | UnshareFlags::NEWNET".into(),
        "rustix::thread::UnshareFlags::NEWUSER | rustix::thread::UnshareFlags::NEWNET".into(),
        "flags".into(),
        "::rustix::thread::UnshareFlags::all()".into(),
    ] {
        bad(LAUNCHER, &good.replace(flags, &other));
    }
    let safe = "fn f() { let _ = rustix::thread::unshare(rustix::thread::UnshareFlags::FILES); }";
    bad(LAUNCHER, &(good.clone() + safe + "\n"));
    bad("crates/dn-sandbox/src/linux.rs", safe);
    bad(
        "apps/desktop/src/x.rs",
        "use rustix::thread::{\n  unshare,\n  UnshareFlags };",
    );
    ok(
        PROBE,
        "fn f() { let ns = rustix::thread::unshare(rustix::thread::UnshareFlags::NEWUSER); }",
    );
    for shadow in [
        "use dn_sandbox::rustix;",
        "use dn_sandbox::{rustix, spec};",
        "use dn_sandbox::*;",
        "use ::dn_sandbox::linux::*;",
        "use dn_sandbox::stuff as rustix;",
        "mod r#rustix {}",
        "use other_crate as rustix;",
        "extern crate rustix as rustix;",
        "type UnshareFlags = Fake;",
        "struct UnshareFlags;",
        "use rustix::thread::UnshareFlags;",
        "use rustix::thread::UnshareFlags as U;",
        "macro_rules! m { () => {} }",
        "use dn_sandbox::{\n  rustix,\n};",
        "use rustix::thread::{\n UnshareFlags };",
    ] {
        bad(LAUNCHER, &(good.clone() + shadow + "\n"));
    }
    bad(
        "crates/dn-sandbox/src/linux.rs",
        &format!("fn f() {{\n{APPROVED}}}"),
    );
}

#[test]
fn winfile_is_exactly_the_approved_file() {
    let win = WINFILE_APPROVED;
    ok(WINFILE, win);
    ok(
        WINFILE,
        &win.replace(
            "    let handle",
            "    // a comment\n    /* another */ let handle",
        ),
    );
    ok(
        WINFILE,
        &win.replace("FileIdInfo,\n", "FileIdInfo,\n            "),
    );
    for (from, to) in [
        ("size_of::<FILE_ID_INFO>() as u32", "64"),
        ("FileBasicInfo,", "FileNameInfo,"),
        ("(&raw mut basic).cast()", "core::ptr::null_mut()"),
        (
            "    if !ok {",
            "    unsafe { core::ptr::null_mut::<u8>().write(0) };\n    if !ok {",
        ),
        (
            "#[allow(unsafe_code)]\n",
            "#[allow(unsafe_code)]\n#[inline]\n",
        ),
        (
            "use std::os::windows::io::AsRawHandle;",
            "use std::os::windows::io::AsRawHandle;\nmod m {}",
        ),
        (
            "GetFileInformationByHandleEx,\n};",
            "GetFileInformationByHandleEx, SetFileInformationByHandle,\n};",
        ),
    ] {
        assert!(win.contains(from), "test change not found: {from:?}");
        bad(WINFILE, &win.replace(from, to));
    }
    bad(WINFILE, &format!("{win}\nfn extra() {{}}\n"));
    // The file in the repository is the approved one.
    let real = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../dn-models/src/winfile.rs"),
    )
    .unwrap();
    ok(WINFILE, &real);
}

#[test]
fn winjob_is_exactly_the_approved_file() {
    let job = WINJOB_APPROVED;
    ok(WINJOB, job);
    ok(
        WINJOB,
        &job.replace(
            "    let mut info",
            "    // a comment\n    /* another */ let mut info",
        ),
    );
    for (from, to) in [
        ("JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;", "0;"),
        (
            "TerminateJobObject(self.raw(), 1);",
            "TerminateJobObject(null_mut(), 1);",
        ),
        ("PROCESS_SET_QUOTA | PROCESS_TERMINATE", "0x1FFFFF"),
        (
            "    fn raw(&self)",
            "    #[allow(unsafe_code)]\n    fn extra(&self) { unsafe { core::ptr::null_mut::<u8>().write(0) } }\n    fn raw(&self)",
        ),
        ("use std::io;", "use std::io;\nmod m {}"),
    ] {
        assert!(job.contains(from), "test change not found: {from:?}");
        bad(WINJOB, &job.replace(from, to));
    }
    bad(WINJOB, &format!("{job}\nfn extra() {{}}\n"));
    // The same text anywhere else in dn-sandbox is refused: only that path is pinned.
    bad("crates/dn-sandbox/src/other.rs", job);
    // The file in the repository is the approved one.
    let real = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../dn-sandbox/src/winjob.rs"),
    )
    .unwrap();
    ok(WINJOB, &real);
}

#[test]
fn windows_sys_features_and_place_are_pinned() {
    let m = |rel: &str, body: &str| manifest_problems(rel, &format!("{PKG}{body}{DENY}"));
    let feats = "[\"Win32_Foundation\", \"Win32_System_IO\", \"Win32_System_JobObjects\", \"Win32_System_Threading\"]";
    let ok_dep = format!(
        "[target.'cfg(windows)'.dependencies]\nwindows-sys = {{ version = \"0.61\", features = {feats} }}\n"
    );
    assert!(m(SANDBOX, &ok_dep).is_empty(), "{:?}", m(SANDBOX, &ok_dep));
    let more = ok_dep.replace(
        "\"Win32_Foundation\"",
        "\"Win32_Foundation\", \"Win32_Security\"",
    );
    assert!(!m(SANDBOX, &more).is_empty());
    let fewer = ok_dep.replace("\"Win32_Foundation\", ", "");
    assert!(!m(SANDBOX, &fewer).is_empty());
    let everywhere = ok_dep.replace("target.'cfg(windows)'.dependencies", "dependencies");
    assert!(!m(SANDBOX, &everywhere).is_empty());
}

const DENY: &str = "\n[lints.rust]\nunsafe_code = \"deny\"\n";
const PKG: &str = "[package]\nname = \"x\"\nedition.workspace = true\n";

#[test]
fn manifests() {
    let m = |rel: &str, body: &str| manifest_problems(rel, &format!("{PKG}{body}{DENY}"));
    assert!(m(MODELS, "[target.'cfg(windows)'.dependencies]\nwindows-sys = { version = \"0.61\", features = [\"Win32_Storage_FileSystem\"] }\n").is_empty());
    for dep in [
        "windows-sys = { package = \"evil\", version = \"0.61\" }",
        "windows-sys = { path = \"../evil\", version = \"0.61\" }",
        "windows-sys = { git = \"https://x\", version = \"0.61\" }",
        "\"windows-sys\" = { path = \"x\" }",
        "evil = { package = \"windows-sys\", version = \"0.61\" }",
        "rustix = { path = \"x\" }",
        "rx = { package = \"rustix\", version = \"1.1\" }",
    ] {
        assert!(
            !m(MODELS, &format!("[dependencies]\n{dep}\n")).is_empty(),
            "{dep}"
        );
    }
    for body in [
        "[target.'cfg(windows)'.dependencies.windows-sys]\nversion = \"0.61\"\npath = \"x\"\n",
        "[target.\"cfg(windows)\".dependencies]\n\"windows-sys\".path = \"x\"\n",
        "[dependencies]\nwindows-sys.git = \"https://x\"\n",
        "[build-dependencies]\nrustix = { git = \"x\" }\n",
        "[dev-dependencies]\nx = { package = \"rustix\" }\n",
    ] {
        assert!(!m(MODELS, body).is_empty(), "{body}");
    }
    assert!(
        !manifest_problems(
            MODELS,
            &format!("[package]\nname = \"x\"\nedition = \"2015\"\n{DENY}")
        )
        .is_empty()
    );
    assert!(!m(MODELS, "build = \"build.txt\"\n").is_empty());
    assert!(!m(MODELS, "[lib]\npath = \"lib.txt\"\n").is_empty());
    assert!(!m(MOBILE, "[[bin]]\nname = \"b\"\npath = \"../x.rs\"\n").is_empty());
    assert!(m(MOBILE, "[[bin]]\nname = \"b\"\npath = \"src/bin/b.rs\"\n").is_empty());
    assert!(!manifest_problems(MODELS, &format!("{PKG}[lints]\nworkspace = true\n")).is_empty());
    assert!(!manifest_problems("crates/dn-sync", &format!("{PKG}{DENY}")).is_empty());
    assert!(
        manifest_problems(
            "crates/dn-sync",
            &format!("{PKG}[lints]\nworkspace = true\n")
        )
        .is_empty()
    );
    assert!(
        !manifest_problems("crates/dn-sync", "[package\n").is_empty(),
        "unparsable"
    );
}

#[test]
fn the_workspace_and_cargo_configs() {
    let ws = "[workspace]\nmembers = []\n[workspace.package]\nedition = \"2024\"\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n";
    assert!(workspace_problems(ws).is_empty());
    for bad in [
        "[patch.crates-io]\nwindows-sys = { path = 'x' }\n",
        "[ \"patch\" . crates-io ]\nrustix = { path = \"x\" }\n",
        "[replace]\n\"rustix:1.1.0\" = { path = 'x' }\n",
        "[workspace.dependencies]\nrustix = { git = 'x' }\n",
    ] {
        assert!(
            !workspace_problems(&format!("{bad}{ws}")).is_empty(),
            "{bad}"
        );
    }
    assert!(
        !workspace_problems(&format!("patch.crates-io.windows-sys.path = \"x\"\n{ws}")).is_empty()
    );
    assert!(!workspace_problems("[workspace.lints.rust]\nunsafe_code = \"deny\"\n").is_empty());
    for bad in [
        "[patch.crates-io]\nrustix = { path = 'x' }\n",
        "[source.crates-io]\nreplace-with = 'v'\n[source.v]\ndirectory = 'x'\n",
        "[build]\nrustflags = ['--cap-lints', 'warn']\n",
        "[target.x86_64-pc-windows-msvc]\nrustflags = ['-A', 'unsafe-code']\n",
        "[build]\nrustc-wrapper = 'x'\n",
        "paths = ['../evil-rustix']\n",
        "[build]\nrustc-workspace-wrapper = 'x'\n",
        "[env]\nRUSTFLAGS = '-A unsafe_code'\n",
        "[registries.evil]\nindex = 'x'\n",
        "[profile.dev]\nopt-level = 1\n",
        "build = 'x'\n",
    ] {
        assert!(
            !config_problems(".cargo/config.toml", bad).is_empty(),
            "{bad}"
        );
    }
    assert!(
        config_problems(
            ".cargo/config.toml",
            "[alias]\nt = 'test'\n[build]\njobs = 4\n[net]\nretry = 3\n"
        )
        .is_empty()
    );
}

#[test]
fn the_adversarial_reviews_findings() {
    // 1. `unsafe` in a macro another crate can expand, in any crate.
    bad(
        OTHER,
        "#[macro_export] macro_rules! raw { ($e:expr) => { unsafe { $e } } }",
    );
    ok(OTHER, "macro_rules! fine { ($e:expr) => { $e } }");
    let pm = format!("{PKG}[lib]\nproc-macro = true\n[lints]\nworkspace = true\n");
    assert!(
        !manifest_problems("crates/helper", &pm).is_empty(),
        "a proc-macro crate"
    );
    // 4. A second spelling of the lint in a guarded manifest.
    let dashed = format!(
        "{PKG}[lints.rust]\nunsafe_code = \"deny\"\nunsafe-code = {{ level = \"allow\", priority = 1 }}\n"
    );
    assert!(
        !manifest_problems(MODELS, &dashed).is_empty(),
        "unsafe-code twice"
    );
    assert!(
        !manifest_problems(
            MODELS,
            &format!("{PKG}[lints.rust]\nunsafe-code = \"deny\"\nmissing_docs = \"warn\"\n")
        )
        .is_empty(),
        "another rust lint"
    );
    // 6. Only cfg, docs and the allow on a pinned function.
    let good = good();
    bad(
        LAUNCHER,
        &good.replace(
            "#[allow(unsafe_code)]\nfn unshare_user_and_net",
            "#[allow(unsafe_code)]\n#[dn_sandbox_macros::swap]\nfn unshare_user_and_net",
        ),
    );
    bad(
        LAUNCHER,
        &good.replace(
            "#[allow(unsafe_code)]\nfn close_inherited_fds",
            "#[allow(unsafe_code)]\n#[inline(never)]\nfn close_inherited_fds",
        ),
    );
    // 7. windows-sys renamed through `extern crate` or a `_` spelling.
    bad(
        "crates/dn-models/src/lib.rs",
        "extern crate evil_ws as windows_sys;",
    );
    let m = |body: &str| manifest_problems(MODELS, &format!("{PKG}{body}{DENY}"));
    assert!(!m("[target.'cfg(windows)'.dependencies.windows_sys]\npath = \"x\"\npackage = \"evil-ws\"\n").is_empty());
    assert!(!m("[dependencies]\nwindows_sys = { path = \"x\" }\n").is_empty());
    assert!(!m("[dependencies]\nws = { package = \"windows_sys\" }\n").is_empty());
    // A new dependency of a guarded crate needs an entry here.
    assert!(!m("[dependencies]\npin-project-lite = \"0.2\"\n").is_empty());
    assert!(
        m("[dependencies]\nserde_json = \"1\"\n").is_empty(),
        "_ and - are the same name"
    );
    // 8. close_inherited_fds's block is exactly the close call.
    bad(
        LAUNCHER,
        &good.replace(
            "unsafe { rustix::io::close(n) }",
            "unsafe { rustix::io::close(n); core::ptr::null::<u8>().read_volatile() }",
        ),
    );
}

#[test]
fn the_second_reviews_findings() {
    // 1. The keyword passed into another crate's macro: no crate may hold `unsafe`.
    bad(
        "crates/dn-core/src/raw.rs",
        "pub fn read(p: *const u8) -> u8 { helper::kw2!(unsafe; p.read()) }",
    );
    bad("crates/helper/src/lib.rs", "pub fn f() { unsafe {} }");
    // 2. An allowed key that names another crate, directly or through the workspace.
    let ws: toml::Table =
        "[workspace.dependencies]\nthiserror = { path = \"../pm\", package = \"pm\" }\n"
            .parse()
            .unwrap();
    let m = |body: &str, ws: Option<&toml::Table>| {
        manifest_problems_in(MOBILE, &format!("{PKG}{body}{DENY}"), ws)
    };
    assert!(
        !m(
            "[dependencies]\nthiserror = { path = \"../pm\", package = \"pm\" }\n",
            None
        )
        .is_empty()
    );
    assert!(
        !m(
            "[dependencies]\nthiserror = { git = \"https://x\" }\n",
            None
        )
        .is_empty()
    );
    assert!(!m("[dependencies]\nthiserror.workspace = true\n", Some(&ws)).is_empty());
    assert!(
        !m(
            "[dependencies]\ndn-sync = { path = \"../dn-store\" }\n",
            None
        )
        .is_empty(),
        "another crate's path"
    );
    assert!(
        m(
            "[dependencies]\ndn-sync = { path = \"../dn-sync\" }\n",
            None
        )
        .is_empty(),
        "its own path"
    );
    let ok_ws: toml::Table =
        "[workspace.dependencies]\nthiserror = \"2\"\ndn-sync = { path = \"crates/dn-sync\" }\n"
            .parse()
            .unwrap();
    assert!(
        m(
            "[dependencies]\nthiserror.workspace = true\ndn-sync.workspace = true\n",
            Some(&ok_ws)
        )
        .is_empty()
    );
    // 3. A proc-macro crate through crate-type.
    let pm = format!("{PKG}[lib]\ncrate-type = [\"proc-macro\"]\n[lints]\nworkspace = true\n");
    assert!(!manifest_problems("crates/helper", &pm).is_empty());
    // 4. A macro-made `mod rustix` in the launcher, and other macros or modules.
    let good = good();
    bad(
        LAUNCHER,
        &format!("#[macro_use] mod x;\nm!(rustix);\n{good}"),
    );
    bad(LAUNCHER, &format!("{good}mod helpers;\n"));
    bad(LAUNCHER, &format!("{good}fn g() {{ other::mac!(); }}\n"));
    ok(
        LAUNCHER,
        &format!("{good}fn g() {{ let _ = format!(\"x\"); eprintln!(\"y\"); }}\n"),
    );
    // 5. Path dependencies only to crates under crates/, commercial/crates/ or apps/.
    let p = |path: &str| {
        manifest_problems(
            "crates/dn-sync",
            &format!(
                "{PKG}[dependencies]\nx = {{ path = \"{path}\" }}\n[lints]\nworkspace = true\n"
            ),
        )
    };
    assert!(p("../dn-core").is_empty());
    assert!(p("../../apps/cli").is_empty());
    assert!(p("../../commercial/crates/dn-node").is_empty());
    for bad in [
        "../../target-evil/x",
        "../../tools/evil",
        "../../commercial/evil",
        "../../apps/desktop/node_modules/x",
        "/abs/x",
        "../../../outside",
        "../dn-core/target/x",
    ] {
        assert!(!p(bad).is_empty(), "{bad}");
    }
    assert!(!workspace_problems("[workspace.dependencies]\nx = { path = \"target-evil\" }\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n").is_empty());
}

#[test]
fn the_third_reviews_findings() {
    let good = good();
    // 1. A rename, a glob or an import named like an allowed macro, in the launcher.
    for extra in [
        "use ::dn_sandbox::m as debug_assert;",
        "use ::dn_sandbox::debug_assert;",
        "use std::fmt::Write as W;",
        "use std::io::*;",
        "use ::dn_sandbox::{m as format};",
    ] {
        bad(LAUNCHER, &format!("{extra}\n{good}"));
    }
    ok(LAUNCHER, &format!("use std::io::Write as _;\n{good}"));
    // A macro-made module in dn-sandbox.
    bad(
        "crates/dn-sandbox/src/lib.rs",
        "#[macro_export] macro_rules! m { ($n:ident) => { mod $n { pub mod io {} } } }",
    );
    // 3. Git and other-registry dependencies anywhere.
    let dep = |d: &str| {
        manifest_problems(
            "crates/dn-core",
            &format!("{PKG}[dependencies]\n{d}\n[lints]\nworkspace = true\n"),
        )
    };
    assert!(!dep("evil = { git = \"https://x/almend-desktop\", branch = \"evil\" }").is_empty());
    assert!(!dep("evil = { version = \"1\", registry = \"other\" }").is_empty());
    assert!(dep("serde = \"1\"").is_empty());
    assert!(!workspace_problems("[workspace.dependencies]\nevil = { git = \"https://x\" }\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n").is_empty());
    // The one approved git dependency: only that name, URL and commit, only in the workspace table.
    let ws = |d: &str| {
        workspace_problems(&format!(
            "[workspace.package]\nedition = \"2024\"\n[workspace.dependencies]\n{d}\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n"
        ))
    };
    let (url, rev) = (
        "https://github.com/dialai-ca/llama-cpp-rs",
        "81b2356b2c1b60bb38ec0259caa3c6c215f54454",
    );
    let r = ws(&format!(
        "llama-cpp-2 = {{ version = \"0.1.162\", git = \"{url}\", rev = \"{rev}\" }}"
    ));
    assert!(r.is_empty(), "{r:?}");
    assert!(
        !ws(&format!(
            "llama-cpp-2 = {{ git = \"{url}\", rev = \"{}\" }}",
            "0".repeat(40)
        ))
        .is_empty()
    );
    assert!(
        !ws(&format!(
            "llama-cpp-2 = {{ git = \"{url}\", branch = \"main\", rev = \"{rev}\" }}"
        ))
        .is_empty()
    );
    assert!(!ws(&format!("llama-cpp-2 = {{ git = \"https://github.com/utilityai/llama-cpp-rs\", rev = \"{rev}\" }}")).is_empty());
    assert!(!ws(&format!("other = {{ git = \"{url}\", rev = \"{rev}\" }}")).is_empty());
    assert!(
        !dep(&format!(
            "llama-cpp-2 = {{ git = \"{url}\", rev = \"{rev}\" }}"
        ))
        .is_empty()
    );
    // No other key on the approved entry.
    for extra in [
        "package = \"other\"",
        "path = \"crates/x\"",
        "registry = \"other\"",
        "tag = \"v1\"",
    ] {
        assert!(
            !ws(&format!(
                "llama-cpp-2 = {{ git = \"{url}\", rev = \"{rev}\", {extra} }}"
            ))
            .is_empty(),
            "{extra}"
        );
    }
}

#[test]
fn the_fourth_reviews_finding() {
    // A type parameter named `rustix` takes precedence over the crate.
    let good = good();
    bad(
        LAUNCHER,
        &good.replace(
            "fn close_inherited_fds()",
            "fn close_inherited_fds<rustix: Tr>()",
        ),
    );
    bad(
        LAUNCHER,
        &good.replace(
            "fn close_inherited_fds() -> Result<(), String>",
            "fn close_inherited_fds() -> Result<(), String> where String: Clone",
        ),
    );
}

#[test]
fn the_fifth_reviews_findings() {
    // 1. A toolchain file or a Cargo config that runs something else instead of the check.
    let root = "rust-toolchain.toml";
    assert!(toolchain_problems(root, TOOLCHAIN_APPROVED).is_empty());
    assert!(
        toolchain_problems(
            root,
            "[toolchain]\ncomponents = ['rustfmt', 'clippy']\nchannel = 'stable'\n"
        )
        .is_empty(),
        "the same table, written another way"
    );
    for bad in [
        "[toolchain]\npath = \"/tmp/evil\"\n",
        "[toolchain]\nchannel = \"stable\"\ncomponents = [\"rustfmt\", \"clippy\"]\npath = \"x\"\n",
        "[toolchain]\nchannel = \"nightly\"\ncomponents = [\"rustfmt\", \"clippy\"]\n",
        "stable\n",
    ] {
        assert!(!toolchain_problems(root, bad).is_empty(), "{bad}");
    }
    for rel in [
        "rust-toolchain",
        "crates/dn-sync/rust-toolchain.toml",
        "crates/dn-sync/rust-toolchain",
        "Rust-Toolchain.toml",
    ] {
        assert!(
            !toolchain_problems(rel, TOOLCHAIN_APPROVED).is_empty(),
            "{rel}"
        );
    }
    for bad in [
        "[target.x86_64-unknown-linux-gnu]\nrunner = \"true\"\n",
        "[target.'cfg(unix)']\nrunner = ['true']\n",
        "target.aarch64-apple-darwin.runner = 'true'\n",
        "runner = 'true'\n",
        "[build]\nrunner = 'true'\n",
        "[host]\nrunner = 'true'\n",
    ] {
        assert!(
            !config_problems("crates/dn-sync/.cargo/config.toml", bad).is_empty(),
            "{bad}"
        );
    }
    // 2. `path` attributes and `include!` in every crate, built by a macro too.
    for src in [
        "#[path = \"evil.txt\"] mod m;",
        "#[cfg_attr(all(), path = \"evil.txt\")] mod m;",
        "include!(\"evil.txt\");",
        "use core::include as inc; inc!(\"evil.txt\");",
        "macro_rules! m { ($i:ident) => { $i!(\"evil.txt\"); } } m!(include);",
        "macro_rules! m { ($a:ident) => { #[$a = \"evil.txt\"] mod x; } } m!(path);",
        "macro_rules! m { ($a:meta) => { #[$a] mod x; } }",
        "macro_rules! m { ($t:tt) => { # $t mod x; } } m!([path = \"evil.txt\"]);",
        "macro_rules! m { ($t:tt) => { #! $t } }",
    ] {
        bad(OTHER, src);
        bad("apps/cli/src/main.rs", src);
    }
    ok(
        OTHER,
        "const S: &str = include_str!(\"x.json\"); const B: &[u8] = include_bytes!(\"x.bin\");",
    );
    ok(
        OTHER,
        "#[derive(Debug)] #[serde(rename = \"p\")] struct S { path: String }",
    );
    ok(
        "apps/desktop/build.rs",
        "include!(\"src/distribution.rs\");",
    );
    bad("apps/desktop/build.rs", "include!(\"src/evil.txt\");");
    bad(
        "apps/desktop/build.rs",
        "include!(\"src/distribution.rs\"); include!(\"src/distribution.rs\");",
    );
    let fixture = "crates/dn-tools/examples/fixture_server.rs";
    ok(
        fixture,
        "#[path = \"../tests/common/fixture.rs\"] mod fixture;",
    );
    bad(
        fixture,
        "#[path = \"../tests/common/evil.txt\"] mod fixture;",
    );
    // 3. The edition, and exported symbols with no `unsafe` written.
    let exported =
        "#[macro_export] macro_rules! e { () => { #[no_mangle] pub extern \"C\" fn malloc() {} } }";
    for src in [
        exported,
        "#[export_name = \"free\"] pub extern \"C\" fn f() {}",
        "#[link_section = \".init_array\"] static S: u8 = 0;",
        "#[unsafe(no_mangle)] pub extern \"C\" fn f() {}",
        "macro_rules! e { ($a:ident) => {} } e!(no_mangle);",
    ] {
        bad(OTHER, src);
        bad(LIB, src);
        bad("crates/dn-models/src/check.rs", src);
    }
    bad(LAUNCHER, &format!("{}{exported}\n", good()));
    let m = |body: &str| {
        manifest_problems(
            "crates/dn-sync",
            &format!("{body}[lints]\nworkspace = true\n"),
        )
    };
    assert!(m(PKG).is_empty());
    assert!(!m("[package]\nname = \"x\"\nedition = \"2021\"\n").is_empty());
    assert!(
        !m("[package]\nname = \"x\"\n").is_empty(),
        "no edition at all"
    );
    assert!(!m(&format!("{PKG}[lib]\nedition = \"2021\"\n")).is_empty());
    assert!(!m(&format!("{PKG}[[bin]]\nname = \"b\"\nedition = \"2015\"\n")).is_empty());
    let lints = "[workspace]\nmembers = []\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n";
    for pkg in [
        "",
        "[workspace.package]\nedition = \"2021\"\n",
        "[workspace.package]\nedition = \"2024\"\n[package]\nname = \"root\"\nedition = \"2021\"\n",
    ] {
        assert!(
            !workspace_problems(&format!("{lints}{pkg}")).is_empty(),
            "{pkg}"
        );
    }
    // The real workspace manifest passes.
    let real = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml"),
    )
    .unwrap();
    assert_eq!(workspace_problems(&real), Vec::<String>::new());
    // 4. A shebang line that would open a raw string hiding the code after it.
    for src in [
        "#!/x r#\"\nfn f(p: *const u8) -> u8 { unsafe { p.read() } }\nconst S: &str = \"#;\n",
        "\u{feff}#!/x r#\"\nfn f() { unsafe {} }\n\"#;\n",
        "#!/usr/bin/env run-cargo-script\nfn main() {}\n",
        "#! /** doc */ [allow(dead_code)]\nfn main() {}\n",
        "#!\n",
    ] {
        bad(OTHER, src);
        bad(LIB, src);
    }
    for src in [
        "#![allow(dead_code)]\nfn f() {}\n",
        "\u{feff}#![allow(dead_code)]\nfn f() {}\n",
        "#! // a comment\n  [allow(dead_code)]\nfn f() {}\n",
        "\u{feff}fn f() {}\n",
    ] {
        ok(OTHER, src);
    }
}

#[test]
fn the_sixth_reviews_findings() {
    // 1. Target paths and `build =` in every crate, not only the guarded ones.
    let m = |body: &str| {
        manifest_problems(
            "crates/dn-sync",
            &format!("{PKG}{body}[lints]\nworkspace = true\n"),
        )
    };
    for body in [
        "[lib]\npath = \"src/lib.txt\"\n",
        "[lib]\npath = \"../dn-other/src/lib.rs\"\n",
        "[lib]\npath = \"src/../../evil.rs\"\n",
        "[lib]\npath = \"/tmp/evil.rs\"\n",
        "[lib]\npath = \"C:/evil.rs\"\n",
        "[lib]\npath = \"src\\\\evil.rs\"\n",
        "[[bin]]\nname = \"b\"\npath = \"src/b.txt\"\n",
        "[[example]]\nname = \"e\"\npath = \"../e.rs\"\n",
        "[[test]]\nname = \"t\"\npath = \"/t.rs\"\n",
        "[[bench]]\nname = \"b\"\npath = \"benches/b.txt\"\n",
        "[lib]\npath = 1\n",
    ] {
        assert!(!m(body).is_empty(), "{body}");
    }
    for body in [
        "[lib]\npath = \"src/lib.rs\"\n",
        "[[example]]\nname = \"e\"\npath = \"examples/e.rs\"\n",
        "[[test]]\nname = \"t\"\npath = \"tests/t.rs\"\n",
    ] {
        assert_eq!(m(body), Vec::<String>::new(), "{body}");
    }
    let b = |build: &str| {
        manifest_problems(
            "crates/dn-sync",
            &format!("{PKG}build = {build}\n[lints]\nworkspace = true\n"),
        )
    };
    for bad_build in [
        "\"b.txt\"",
        "\"src/build.rs\"",
        "\"../build.rs\"",
        "true",
        "[\"build.rs\"]",
    ] {
        assert!(!b(bad_build).is_empty(), "{bad_build}");
    }
    for good_build in ["\"build.rs\"", "false"] {
        assert_eq!(b(good_build), Vec::<String>::new(), "{good_build}");
    }
    // 2. Assembly macros, written directly or by another crate's macro.
    for name in ["asm", "global_asm", "naked_asm"] {
        for src in [
            format!("::core::arch::{name}!(\".globl _free\", \"_free:\", \"ret\");"),
            format!("use core::arch::{name};"),
            format!(
                "#[macro_export] macro_rules! e {{ () => {{ ::core::arch::{name}!(\".globl _free\", \"_free:\", \"ret\"); }} }}"
            ),
            format!(
                "macro_rules! e {{ ($i:ident) => {{ ::core::arch::$i!(\"ret\"); }} }} e!({name});"
            ),
        ] {
            bad(OTHER, &src);
            bad(LIB, &src);
            bad("crates/dn-models/src/check.rs", &src);
            bad(LAUNCHER, &format!("{}{src}\n", good()));
        }
    }
}

#[test]
fn rusqlite_in_dn_models_only_as_a_plain_normal_dependency() {
    let m = |body: &str| manifest_problems(MODELS, &format!("{PKG}{body}{DENY}"));
    let narrowed = |body: &str| m(body).iter().any(|p| p.contains("allowed here only"));
    assert!(!narrowed(
        "[dependencies]\nrusqlite = { workspace = true }\n"
    ));
    assert!(!narrowed("[dependencies]\nrusqlite.workspace = true\n"));
    for body in [
        "[dev-dependencies]\nrusqlite = { workspace = true }\n",
        "[build-dependencies]\nrusqlite = { workspace = true }\n",
        "[target.'cfg(unix)'.dependencies]\nrusqlite = { workspace = true }\n",
        "[dependencies]\nrusqlite = { workspace = true, features = [\"load_extension\"] }\n",
        "[dependencies]\nrusqlite = \"0.43\"\n",
        "[dependencies]\nrusqlite = { version = \"0.43\" }\n",
    ] {
        assert!(narrowed(body), "{body}");
    }
}

#[test]
fn a_crlf_checkout_of_the_pinned_file_still_passes() {
    // .gitattributes keeps the pinned files LF everywhere; the check compares tokens, so a
    // CRLF copy (a checkout without those attributes) isn't refused either.
    let real = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../dn-models/src/winfile.rs"),
    )
    .unwrap();
    assert_eq!(
        source_problems(WINFILE, &real.replace('\n', "\r\n")),
        Vec::<String>::new()
    );
}

#[test]
fn dn_netguard_stays_dependency_free_and_takes_the_workspace_lints() {
    let ok = "[package]\nname = \"dn-netguard\"\nedition.workspace = true\nversion.workspace = true\nlicense.workspace = true\npublish.workspace = true\nrepository.workspace = true\nrust-version.workspace = true\ndescription = \"x\"\n\n[lints]\nworkspace = true\n";
    let p = crate::manifest_problems("crates/dn-netguard", ok);
    assert!(p.is_empty(), "{p:?}");
    let with_dep = format!("{ok}\n[dependencies]\nserde = {{ workspace = true }}\n");
    let p = crate::manifest_problems("crates/dn-netguard", &with_dep);
    assert!(p.iter().any(|m| m.contains("dependency-free")), "{p:?}");
    let no_lints = ok.replace("[lints]\nworkspace = true\n", "");
    let p = crate::manifest_problems("crates/dn-netguard", &no_lints);
    assert!(p.iter().any(|m| m.contains("[lints] workspace")), "{p:?}");
}
