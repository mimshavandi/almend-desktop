//! Which crates and functions may contain `unsafe` (ADR-0009, ADR-0019 §2, ADR-0021, #471),
//! checked on the real syntax tree (#591, replacing `scripts/check-unsafe.py`).
//!
//! Every crate keeps the workspace's `unsafe_code = "forbid"`, except three that set
//! `"deny"`, each for exactly what's approved:
//! - **dn-mobile:** only UniFFI's generated scaffolding. Its own sources contain no
//!   `unsafe` and never mention `unsafe_code`.
//! - **dn-sandbox:** the launcher binary, `src/bin/dn-sandbox-launch.rs`, has two functions
//!   with a plain `#[allow(unsafe_code)]` and one `unsafe { … }` block each:
//!   - `close_inherited_fds` (ADR-0021 §2);
//!   - `unshare_user_and_net` (ADR-0021 A3), whose signature and body must be exactly the
//!     approved call.
//!
//!   The launcher may not define, import or alias `rustix` or `UnshareFlags`, glob-import
//!   from `dn_sandbox`, or use `extern crate` or `macro_rules!`.
//! - **dn-sandbox, on Windows:** `src/winjob.rs` must be exactly the approved file (the job
//!   object that limits a local server's memory, #1243), doc comments aside.
//! - **dn-models:** `src/winfile.rs` must be exactly the approved file (#471), doc comments
//!   aside.
//!
//! **How sources are read.** Each file is tokenised by `proc-macro2`, Rust's own lexer
//! rules, so comments, strings and char literals can't hide or fake a token. On that token
//! stream, macro bodies and attributes included:
//! - `unsafe` and `unsafe_code` are counted, and `syn`'s syntax tree places them: only the
//!   pinned functions may hold them;
//! - in every other crate, `path` attributes and `include` are refused but for two pinned
//!   uses whose targets are tracked `.rs` files (`include_str!`/`include_bytes!` are data);
//! - `no_mangle`, `export_name` and `link_section` are refused everywhere, macro bodies
//!   included. dn-mobile's UniFFI symbols come from its `setup_scaffolding!` expansion,
//!   which isn't in the sources, so no crate needs an exception;
//! - an attribute built by a macro (`$` inside `#[…]`, a `#` not followed by `[…]`) is
//!   refused, since it could be `path` or `no_mangle` out of what a caller passes in;
//! - a file starting with a shebang line (rustc drops it, the lexer here wouldn't) is
//!   refused, after a leading BOM is dropped;
//! - in the three crates, any attribute naming `path` (`#[path]`, `cfg_attr`) is refused, so
//!   is the token `include` anywhere (the macro, or an import of it under another name), and
//!   so are `include_str`/`include_bytes`, except in dn-models (data), never renamed with
//!   `as`;
//! - an attribute anywhere that lowers `unsafe_code` (`allow`, `expect`, `warn`, also
//!   inside `cfg_attr`) is refused unless it's one of the pinned ones;
//! - rustix's deprecated safe `unshare` is refused everywhere but the sandbox's probe;
//! - a file that doesn't tokenise or parse is a problem, never skipped.
//!
//! **Manifests** are parsed (`toml`):
//! - `windows-sys` and `rustix` stay registry crates in every dependency table, and nothing
//!   else is named them;
//! - the guarded crates keep their targets as `.rs` files under `src/`, and set no `build =`;
//! - every other crate uses exactly `[lints] workspace = true`;
//! - the workspace has no `[patch]` or `[replace]` and keeps `forbid`;
//! - every crate takes `edition.workspace = true` (no target sets an edition), and the
//!   workspace sets `edition = "2024"`;
//! - a `.cargo/config*` may only set keys on an allow-list (no `runner`, no `target.*`);
//! - the only toolchain file is the root `rust-toolchain.toml`, exactly the approved one.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::ToTokens;
use std::str::FromStr;

pub const MOBILE: &str = "crates/dn-mobile";
pub const SANDBOX: &str = "crates/dn-sandbox";
pub const MODELS: &str = "crates/dn-models";
/// The address list dn-sandbox depends on; kept free of dependencies.
pub const NETGUARD: &str = "crates/dn-netguard";
pub const GUARDED: [&str; 3] = [MOBILE, SANDBOX, MODELS];
pub const LAUNCHER: &str = "crates/dn-sandbox/src/bin/dn-sandbox-launch.rs";
pub const PROBE: &str = "crates/dn-sandbox/src/bin/dn-sandbox-probe.rs";
pub const WINFILE: &str = "crates/dn-models/src/winfile.rs";
pub const WINJOB: &str = "crates/dn-sandbox/src/winjob.rs";
/// The only `windows-sys` features each guarded crate may enable, and that only under
/// `[target.'cfg(windows)'.dependencies]` (a feature is more unsafe-free API surface to review).
const WINDOWS_SYS_FEATURES: [(&str, &[&str]); 2] = [
    (
        SANDBOX,
        &[
            "Win32_Foundation",
            "Win32_System_IO",
            "Win32_System_JobObjects",
            "Win32_System_Threading",
        ],
    ),
    (MODELS, &["Win32_Storage_FileSystem"]),
];

const PROTECTED_CRATES: [&str; 2] = ["windows-sys", "rustix"];

/// A crate name as Cargo compares them: `-` and `_` are the same.
fn crate_name(name: &str) -> String {
    name.replace('_', "-").to_ascii_lowercase()
}

fn protected(name: &str) -> bool {
    PROTECTED_CRATES.contains(&crate_name(name).as_str())
}

/// The direct dependencies each guarded crate may have (dev and build included). A macro
/// from a dependency can expand to `unsafe` that the lint never reports, so a new
/// dependency of these crates is reviewed here as well as in docs/dependencies.md.
const ALLOWED_DEPS: [(&str, &[&str]); 3] = [
    (
        MOBILE,
        &[
            "dn-secrets",
            "dn-store",
            "dn-sync",
            "serde-json",
            "thiserror",
            "tokio",
            "uniffi",
        ],
    ),
    (
        SANDBOX,
        &[
            // dn-netguard: the address list, internal, no unsafe code and no dependencies
            // (checked below); reviewed when it was added.
            "dn-netguard",
            "landlock",
            "rustix",
            "seccompiler",
            "serde",
            "serde-json",
            "sysinfo",
            "thiserror",
            "tokio",
            "windows-sys",
        ],
    ),
    (
        MODELS,
        &[
            "dn-core",
            "dn-secrets",
            "reqwest",
            // The free space of one folder's volume, `statvfs` (#1620): the crate dn-sandbox
            // and dn-skillscan use; approved 2026-12-26. Its features are not checked
            // here: they are reviewed in dn-models' manifest and docs/dependencies.md.
            "rustix",
            // The adapter catalogue (#589): only as a normal dependency (NORMAL_ONLY).
            "rusqlite",
            "serde",
            "serde-json",
            "sha2",
            "sysinfo",
            "thiserror",
            "tokio",
            "windows-sys",
        ],
    ),
];

/// Allowed dependencies of a guarded crate that may only be a plain normal dependency:
/// `[dependencies] name = { workspace = true }`, nothing else (no features, no dev, build or
/// target tables). rusqlite in dn-models: approved 2026-11-30.
const NORMAL_ONLY: [(&str, &str); 1] = [(MODELS, "rusqlite")];

/// The `path` attributes and `include!` calls outside the guarded crates, per file, exactly
/// as `scan` records them. Their targets are tracked `.rs` files, which this check reads.
const PINNED_PULLS: [(&str, &[&str]); 2] = [
    (
        "apps/desktop/build.rs",
        &["include!(\"src/distribution.rs\")"],
    ),
    (
        "crates/dn-tools/examples/fixture_server.rs",
        &["path = \"../tests/common/fixture.rs\""],
    ),
];

/// The approved `src/winfile.rs` (#471, decided 2026-11-30). Doc comments
/// don't count; any other change must be approved and copied here.
const WINFILE_APPROVED: &str = include_str!("approved/winfile.rs.txt");

/// The approved `crates/dn-sandbox/src/winjob.rs` (decided 2026-12-20, #1243):
/// the Windows job object that limits a local server's memory. Doc comments don't count; any
/// other change must be approved and copied here.
const WINJOB_APPROVED: &str = include_str!("approved/winjob.rs.txt");

/// The approved `unshare_user_and_net` (ADR-0021 A3), signature and body.
const UNSHARE_APPROVED: &str = "fn unshare_user_and_net() -> ::rustix::io::Result<()> {
    unsafe {
        ::rustix::thread::unshare_unsafe(
            ::rustix::thread::UnshareFlags::NEWUSER | ::rustix::thread::UnshareFlags::NEWNET,
        )
    }
}";

// ---------------------------------------------------------------------------------------
// Tokens
// ---------------------------------------------------------------------------------------

/// What a file's tokens contain, macro bodies and attributes included.
#[derive(Default, Debug)]
struct Tokens {
    unsafe_kw: usize,
    unsafe_code: usize,
    /// An attribute lowering `unsafe_code`: its tokens, whitespace removed.
    lowering: Vec<String>,
    path_attr: bool,
    include_macro: bool,
    /// What may pull in another file: each attribute naming `path` (its tokens), and each
    /// `include` (`include!("…")` with its literal, or the bare name).
    pulls: Vec<String>,
    /// `no_mangle`, `export_name` or `link_section` anywhere.
    symbol_attr: bool,
    /// `asm`, `global_asm` or `naked_asm` anywhere: inline assembly with no `unsafe`
    /// written where another crate's macro expands it (`global_asm!` can define `free`).
    assembly: bool,
    /// `$` in an attribute, or a `#` not followed by `[…]`/`![…]`: in a macro body, either
    /// can build an attribute (`#[path]`, `#[no_mangle]`) out of what the caller passes in.
    built_attr: bool,
    include_data: bool,
    include_alias: bool,
    safe_unshare: bool,
    unshare_flags: usize,
    macro_rules: bool,
    /// The token `mod` anywhere.
    declares_mod: bool,
    /// `unsafe` inside a `macro_rules!` body: rustc doesn't lint it where another crate
    /// expands it, so it's refused everywhere.
    unsafe_in_macro: bool,
    /// `mod` inside a `macro_rules!` body: a macro-made module can stand in for a crate.
    mod_in_macro: bool,
    extern_crate: bool,
    mod_rustix: bool,
    as_shadow: bool,
}

fn ident_name(t: &TokenTree) -> Option<String> {
    match t {
        TokenTree::Ident(i) => Some(i.to_string()),
        _ => None,
    }
}

/// An identifier, with a raw `r#` prefix removed (`r#rustix` names `rustix`).
fn plain(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

fn idents(ts: &TokenStream, out: &mut Vec<String>) {
    for t in ts.clone() {
        match t {
            TokenTree::Ident(i) => out.push(i.to_string()),
            TokenTree::Group(g) => idents(&g.stream(), out),
            _ => {}
        }
    }
}

fn puncts(ts: &TokenStream, f: &mut impl FnMut(char)) {
    for t in ts.clone() {
        match t {
            TokenTree::Punct(p) => f(p.as_char()),
            TokenTree::Group(g) => puncts(&g.stream(), f),
            _ => {}
        }
    }
}

fn scan(ts: &TokenStream, in_attr: bool, out: &mut Tokens) {
    let trees: Vec<TokenTree> = ts.clone().into_iter().collect();
    let mut i = 0;
    while i < trees.len() {
        let next = trees.get(i + 1).and_then(ident_name);
        match &trees[i] {
            TokenTree::Punct(p) if p.as_char() == '#' => {
                // An attribute: `#[…]` or `#![…]`.
                let mut j = i + 1;
                if matches!(trees.get(j), Some(TokenTree::Punct(b)) if b.as_char() == '!') {
                    j += 1;
                }
                if let Some(TokenTree::Group(g)) = trees.get(j)
                    && g.delimiter() == Delimiter::Bracket
                {
                    let mut names = vec![];
                    idents(&g.stream(), &mut names);
                    let has = |n: &str| names.iter().any(|x| plain(x) == n);
                    if has("unsafe_code") && (has("allow") || has("expect") || has("warn")) {
                        out.lowering
                            .push(g.stream().to_string().split_whitespace().collect());
                    }
                    if has("path") {
                        out.pulls.push(g.stream().to_string());
                    }
                    let mut dollar = false;
                    puncts(&g.stream(), &mut |c| dollar |= c == '$');
                    if dollar {
                        out.built_attr = true;
                    }
                    scan(&g.stream(), true, out);
                    i = j + 1;
                    continue;
                }
                out.built_attr = true;
            }
            TokenTree::Ident(id) => {
                let name = id.to_string();
                match name.as_str() {
                    "unsafe" => out.unsafe_kw += 1,
                    "macro_rules" => {
                        out.macro_rules = true;
                        // `macro_rules! name { … }`: the body is the group after the name.
                        if let Some(TokenTree::Group(body)) = trees.get(i + 3) {
                            let mut inner = Tokens::default();
                            scan(&body.stream(), false, &mut inner);
                            if inner.unsafe_kw > 0 {
                                out.unsafe_in_macro = true;
                            }
                            if inner.declares_mod {
                                out.mod_in_macro = true;
                            }
                        }
                    }
                    "extern" if next.as_deref() == Some("crate") => out.extern_crate = true,
                    "mod" => {
                        out.declares_mod = true;
                        if next.as_deref().map(plain) == Some("rustix") {
                            out.mod_rustix = true;
                        }
                    }
                    "as" if matches!(
                        next.as_deref().map(plain),
                        Some("rustix" | "UnshareFlags")
                    ) =>
                    {
                        out.as_shadow = true
                    }
                    _ => {}
                }
                match plain(&name) {
                    "unsafe_code" => out.unsafe_code += 1,
                    "include" => {
                        out.include_macro = true;
                        // `include!("…")`: the name, `!`, and a group of one literal.
                        let call = match (trees.get(i + 1), trees.get(i + 2)) {
                            (Some(TokenTree::Punct(b)), Some(TokenTree::Group(g)))
                                if b.as_char() == '!' =>
                            {
                                let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                                match inner.as_slice() {
                                    [TokenTree::Literal(l)] => Some(format!("include!({l})")),
                                    _ => None,
                                }
                            }
                            _ => None,
                        };
                        out.pulls.push(call.unwrap_or_else(|| "include".into()));
                    }
                    "no_mangle" | "export_name" | "link_section" => out.symbol_attr = true,
                    "asm" | "global_asm" | "naked_asm" => out.assembly = true,
                    "include_str" | "include_bytes" => {
                        out.include_data = true;
                        if next.as_deref() == Some("as") {
                            out.include_alias = true;
                        }
                    }
                    "path" if in_attr => out.path_attr = true,
                    "unshare" => out.safe_unshare = true,
                    "UnshareFlags" => out.unshare_flags += 1,
                    _ => {}
                }
            }
            TokenTree::Group(g) => scan(&g.stream(), in_attr, out),
            _ => {}
        }
        i += 1;
    }
}

fn tokens_of(text: &str) -> Result<(TokenStream, Tokens), String> {
    // rustc drops a leading BOM, then a first line starting with `#!` unless what follows
    // (past whitespace and comments) is `[`. proc-macro2 doesn't, so such a line could
    // open a raw string that hides the code after it from this check: refuse it.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let ts = TokenStream::from_str(text).map_err(|e| format!("doesn't tokenise: {e}"))?;
    if text.starts_with("#!") {
        let first: Vec<TokenTree> = ts.clone().into_iter().take(3).collect();
        let inner_attr = matches!(
            first.as_slice(),
            [TokenTree::Punct(a), TokenTree::Punct(b), TokenTree::Group(g)]
                if a.as_char() == '#' && b.as_char() == '!' && g.delimiter() == Delimiter::Bracket
        );
        if !inner_attr {
            return Err(
                "starts with a shebang line (`#!` not followed by `[`), which rustc drops and this check would read".into(),
            );
        }
    }
    let mut t = Tokens::default();
    scan(&ts, false, &mut t);
    Ok((ts, t))
}

/// `ts` without doc attributes (`#[doc = …]`, `#![doc = …]`, from `///` and `//!`).
fn without_docs(ts: TokenStream) -> TokenStream {
    let trees: Vec<TokenTree> = ts.into_iter().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < trees.len() {
        if let TokenTree::Punct(p) = &trees[i]
            && p.as_char() == '#'
        {
            let mut j = i + 1;
            if matches!(trees.get(j), Some(TokenTree::Punct(b)) if b.as_char() == '!') {
                j += 1;
            }
            if let Some(TokenTree::Group(g)) = trees.get(j)
                && g.delimiter() == Delimiter::Bracket
                && g.stream()
                    .into_iter()
                    .next()
                    .and_then(|t| ident_name(&t))
                    .as_deref()
                    == Some("doc")
            {
                i = j + 1;
                continue;
            }
        }
        out.push(match &trees[i] {
            TokenTree::Group(g) => {
                let mut ng = proc_macro2::Group::new(g.delimiter(), without_docs(g.stream()));
                ng.set_span(g.span());
                TokenTree::Group(ng)
            }
            t => t.clone(),
        });
        i += 1;
    }
    out.into_iter().collect()
}

fn same_tokens(a: TokenStream, b: TokenStream) -> bool {
    without_docs(a).to_string() == without_docs(b).to_string()
}

// ---------------------------------------------------------------------------------------
// Sources
// ---------------------------------------------------------------------------------------

fn guarded_crate(rel: &str) -> Option<&'static str> {
    GUARDED
        .into_iter()
        .find(|g| rel.starts_with(&format!("{g}/")))
}

/// The problems in one source file (`rel` from the repository root, `/`-separated).
pub fn source_problems(rel: &str, text: &str) -> Vec<String> {
    let (ts, t) = match tokens_of(text) {
        Ok(x) => x,
        Err(e) => return vec![format!("{rel}: {e}")],
    };
    if let Err(e) = syn::parse_file(text) {
        return vec![format!("{rel}: doesn't parse: {e}")];
    }
    if rel == LAUNCHER {
        return launcher_problems(rel, text, &t);
    }
    if rel == WINFILE {
        return match TokenStream::from_str(WINFILE_APPROVED) {
            Ok(approved) if same_tokens(ts.clone(), approved.clone()) => vec![],
            _ => vec![format!(
                "{rel}: differs from the approved windows_file_identity (#471); copy it to crates/xtask-unsafe/src/approved/winfile.rs.txt only with an approved change"
            )],
        };
    }
    if rel == WINJOB {
        return match TokenStream::from_str(WINJOB_APPROVED) {
            Ok(approved) if same_tokens(ts.clone(), approved.clone()) => vec![],
            _ => vec![format!(
                "{rel}: differs from the approved Windows job (#1243); copy it to crates/xtask-unsafe/src/approved/winjob.rs.txt only with an approved change"
            )],
        };
    }
    let mut found = vec![];
    if !t.lowering.is_empty() {
        found.push(format!(
            "{rel}: lowering the unsafe_code lint isn't allowed"
        ));
    }
    if t.unsafe_in_macro {
        found.push(format!(
            "{rel}: `unsafe` in a macro_rules! body (rustc doesn't lint it where another crate expands it)"
        ));
    }
    if rel != PROBE && t.safe_unshare {
        found.push(format!(
            "{rel}: rustix's deprecated safe `unshare` isn't allowed (only the probe may call it)"
        ));
    }
    if t.symbol_attr {
        found.push(format!(
            "{rel}: `no_mangle`, `export_name` and `link_section` aren't allowed (an exported symbol can override a C library's, with no `unsafe` written where a macro adds it)"
        ));
    }
    if t.assembly {
        found.push(format!(
            "{rel}: `asm`, `global_asm` and `naked_asm` aren't allowed (assembly can define or override a symbol, with no `unsafe` written where a macro adds it)"
        ));
    }
    if t.built_attr {
        found.push(format!(
            "{rel}: an attribute built by a macro (`$` in an attribute, or `#` without `[…]`) could be `path` or `no_mangle`"
        ));
    }
    let Some(krate) = guarded_crate(rel) else {
        // `path` attributes and `include!` read a file the compiler takes as this crate's
        // code; only the pinned ones, whose targets are tracked `.rs` files, are allowed.
        let pinned = PINNED_PULLS
            .iter()
            .find(|(f, _)| *f == rel)
            .map(|(_, p)| *p)
            .unwrap_or(&[]);
        if t.pulls != pinned {
            found.push(format!(
                "{rel}: `path` attributes and `include!` could pull in code this check doesn't read (found {:?})",
                t.pulls
            ));
        }
        // Even under `forbid`, rustc doesn't report `unsafe` that another crate's macro
        // expands (also when the caller passes the keyword in), so no crate may hold it.
        if t.unsafe_kw > 0 {
            found.push(format!(
                "{rel}: `unsafe` outside the pinned functions (none is allowed in this crate)"
            ));
        }
        return found;
    };
    if t.unsafe_kw > 0 {
        let where_ = match krate {
            MOBILE => "dn-mobile (only UniFFI's generated code may use it)",
            SANDBOX => "dn-sandbox outside the launcher's two approved functions and src/winjob.rs",
            _ => "dn-models outside src/winfile.rs",
        };
        found.push(format!("{rel}: `unsafe` in {where_}"));
    }
    if t.unsafe_code > 0 && t.lowering.is_empty() {
        found.push(format!(
            "{rel}: `unsafe_code` is only named by the pinned functions"
        ));
    }
    if t.path_attr {
        found.push(format!(
            "{rel}: an attribute naming `path` could pull in a file this check doesn't read"
        ));
    }
    if t.include_macro {
        found.push(format!(
            "{rel}: `include` (the macro, or a name for it) could pull in code this check doesn't read"
        ));
    }
    if t.include_alias {
        found.push(format!(
            "{rel}: include_str!/include_bytes! may not be renamed"
        ));
    }
    if krate != MODELS && t.include_data {
        found.push(format!(
            "{rel}: include_str!/include_bytes! aren't allowed in {krate}"
        ));
    }
    if t.mod_in_macro {
        found.push(format!(
            "{rel}: a macro_rules! body may not declare a module (it could stand in for a crate)"
        ));
    }
    if t.extern_crate {
        found.push(format!(
            "{rel}: `extern crate` could rename a dependency the pinned code uses"
        ));
    }
    if krate == SANDBOX && t.mod_rustix {
        found.push(format!(
            "{rel}: dn-sandbox may not declare a module named rustix"
        ));
    }
    found
}

/// The launcher's pinned functions: their names, and whether the body is pinned too.
const LAUNCHER_FNS: [(&str, bool); 2] = [
    ("close_inherited_fds", false),
    ("unshare_user_and_net", true),
];

fn is_plain_allow(attr: &syn::Attribute) -> bool {
    matches!(attr.style, syn::AttrStyle::Outer)
        && attr.path().is_ident("allow")
        && matches!(&attr.meta, syn::Meta::List(l) if l.tokens.to_string() == "unsafe_code")
}

/// The approved `unsafe` block of `close_inherited_fds` (ADR-0021 §2).
const CLOSE_BLOCK_APPROVED: &str = "unsafe { rustix::io::close(n) }";

struct BlockTokens(Vec<TokenStream>);
impl<'a> syn::visit::Visit<'a> for BlockTokens {
    fn visit_expr_unsafe(&mut self, e: &'a syn::ExprUnsafe) {
        let mut e = e.clone();
        e.attrs.clear();
        self.0.push(e.to_token_stream());
    }
}

struct UnsafeBlocks(usize);
impl<'a> syn::visit::Visit<'a> for UnsafeBlocks {
    fn visit_expr_unsafe(&mut self, e: &'a syn::ExprUnsafe) {
        self.0 += 1;
        syn::visit::visit_expr_unsafe(self, e);
    }
}

/// The macros the launcher may call: std's, and rustix's `cmsg_space!`.
const LAUNCHER_MACROS: [&str; 14] = [
    "cfg",
    "eprintln",
    "format",
    "println",
    "rustix::cmsg_space",
    "vec",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "panic",
    "unreachable",
    "write",
    "writeln",
];

#[derive(Default)]
struct LauncherItems {
    mods: usize,
    macro_use: bool,
    macros: Vec<String>,
}
impl<'a> syn::visit::Visit<'a> for LauncherItems {
    fn visit_item_mod(&mut self, m: &'a syn::ItemMod) {
        self.mods += 1;
        syn::visit::visit_item_mod(self, m);
    }
    fn visit_attribute(&mut self, a: &'a syn::Attribute) {
        if a.path().is_ident("macro_use") {
            self.macro_use = true;
        }
    }
    fn visit_macro(&mut self, m: &'a syn::Macro) {
        let path: String = m
            .path
            .to_token_stream()
            .to_string()
            .split_whitespace()
            .collect();
        self.macros.push(path);
    }
}

struct Uses {
    bad: bool,
}

/// Whether an import could bring in a `rustix` or an `UnshareFlags` that isn't the crate's:
/// `rustix` anywhere but as the first segment (`use x::rustix`, `use x::{rustix}`, `use y as
/// rustix`), `UnshareFlags` at all, or a glob from `dn_sandbox`.
fn shadowing_use(tree: &syn::UseTree, first: bool, under_dn_sandbox: bool) -> bool {
    use syn::UseTree::*;
    match tree {
        Path(p) => {
            let name = p.ident.to_string();
            (plain(&name) == "rustix" && !first)
                || plain(&name) == "UnshareFlags"
                || shadowing_use(
                    &p.tree,
                    false,
                    under_dn_sandbox || (first && plain(&name) == "dn_sandbox"),
                )
        }
        Name(n) => {
            let name = n.ident.to_string();
            plain(&name) == "UnshareFlags"
                || (plain(&name) == "rustix" && !first)
                // An import named like a macro the launcher may call would stand in for it.
                || LAUNCHER_MACROS.iter().any(|m| m.rsplit("::").next() == Some(plain(&name)))
        }
        // No renames at all (but `as _`): a rename can give an allowed name to anything.
        Rename(r) => r.rename != "_",
        // No globs: they can bring in a macro named like an allowed one.
        Glob(_) => {
            let _ = under_dn_sandbox;
            true
        }
        Group(g) => g
            .items
            .iter()
            .any(|t| shadowing_use(t, first, under_dn_sandbox)),
    }
}

impl<'a> syn::visit::Visit<'a> for Uses {
    fn visit_item_use(&mut self, u: &'a syn::ItemUse) {
        if shadowing_use(&u.tree, true, false) {
            self.bad = true;
        }
    }
}

fn launcher_problems(rel: &str, text: &str, t: &Tokens) -> Vec<String> {
    let mut found = vec![];
    let file = match syn::parse_file(text) {
        Ok(f) => f,
        Err(e) => return vec![format!("{rel}: doesn't parse: {e}")],
    };
    if t.path_attr || t.include_macro || t.include_data {
        found.push(format!(
            "{rel}: `path` attributes and include macros could pull in what this check doesn't read"
        ));
    }
    if t.safe_unshare {
        found.push(format!(
            "{rel}: rustix's deprecated safe `unshare` isn't allowed (only the probe may call it)"
        ));
    }
    if t.symbol_attr || t.built_attr || t.assembly {
        found.push(format!(
            "{rel}: no `no_mangle`, `export_name`, `link_section`, assembly macros, or attributes built by a macro"
        ));
    }
    let mut items = LauncherItems::default();
    syn::visit::Visit::visit_file(&mut items, &file);
    if items.mods > 0 || items.macro_use {
        found.push(format!(
            "{rel}: the launcher may not declare modules or use #[macro_use] (a macro-made `mod rustix` would stand in for the crate)"
        ));
    }
    for m in &items.macros {
        if !LAUNCHER_MACROS.contains(&m.as_str()) {
            found.push(format!(
                "{rel}: the launcher may only call these macros: {} (found {m}!)",
                LAUNCHER_MACROS.join(", ")
            ));
        }
    }
    let mut uses = Uses { bad: false };
    syn::visit::Visit::visit_file(&mut uses, &file);
    if uses.bad || t.macro_rules || t.extern_crate || t.mod_rustix || t.as_shadow {
        found.push(format!(
            "{rel}: nothing in the launcher may define, import or alias UnshareFlags or rustix (no use of them, mod rustix, extern crate, macro_rules!, or a glob from dn_sandbox)"
        ));
    }
    // The pinned functions, at the top level only.
    let mut seen_unsafe = 0;
    let mut seen_code = 0;
    let mut seen_flags = 0;
    for (name, pinned) in LAUNCHER_FNS {
        let fns: Vec<&syn::ItemFn> = file
            .items
            .iter()
            .filter_map(|i| match i {
                syn::Item::Fn(f) if f.sig.ident == name => Some(f),
                _ => None,
            })
            .collect();
        let [f] = fns.as_slice() else {
            found.push(format!("{rel}: exactly one `fn {name}` is required"));
            continue;
        };
        // No generics: a type parameter named `rustix` would take precedence over the crate.
        if !f.sig.generics.params.is_empty() || f.sig.generics.where_clause.is_some() {
            found.push(format!("{rel}: {name} may not be generic"));
        }
        let allows = f.attrs.iter().filter(|a| is_plain_allow(a)).count();
        // Nothing else: an attribute macro could replace the function.
        let others = f
            .attrs
            .iter()
            .filter(|a| {
                !(is_plain_allow(a)
                    || (matches!(a.style, syn::AttrStyle::Outer)
                        && (a.path().is_ident("cfg") || a.path().is_ident("doc"))))
            })
            .count();
        if others > 0 {
            found.push(format!(
                "{rel}: {name} may carry only `cfg`, doc comments and its `#[allow(unsafe_code)]`"
            ));
        }
        if !pinned {
            // close_inherited_fds: its one block is exactly the close call.
            let mut blocks = BlockTokens(vec![]);
            syn::visit::Visit::visit_item_fn(&mut blocks, f);
            let approved =
                TokenStream::from_str(CLOSE_BLOCK_APPROVED).expect("the approved text tokenises");
            if blocks.0.len() != 1 || !same_tokens(blocks.0[0].clone(), approved) {
                found.push(format!(
                    "{rel}: {name}'s `unsafe` block must be exactly `unsafe {{ rustix::io::close(n) }}`"
                ));
            }
        }
        let mut ft = Tokens::default();
        scan(&f.to_token_stream(), false, &mut ft);
        if allows != 1 || ft.unsafe_code != 1 {
            found.push(format!(
                "{rel}: {name} must carry exactly one plain `#[allow(unsafe_code)]`"
            ));
        }
        let mut blocks = UnsafeBlocks(0);
        syn::visit::Visit::visit_item_fn(&mut blocks, f);
        if ft.unsafe_kw != 1 || blocks.0 != 1 || f.sig.unsafety.is_some() {
            found.push(format!(
                "{rel}: {name} must hold exactly one `unsafe {{ … }}` block"
            ));
        }
        if pinned {
            // The signature and body, without the function's attributes (cfg, allow).
            let mut bare = (*f).clone();
            bare.attrs
                .retain(|a| !matches!(a.style, syn::AttrStyle::Outer));
            let got = bare.to_token_stream();
            // rustfmt may add a trailing comma after the flags; either form is the approved one.
            let approved = [
                UNSHARE_APPROVED.to_string(),
                UNSHARE_APPROVED.replace("NEWNET,", "NEWNET"),
            ]
            .map(|t| TokenStream::from_str(&t).expect("the approved text tokenises"));
            if !approved.into_iter().any(|a| same_tokens(got.clone(), a)) {
                found.push(format!(
                    "{rel}: {name} must be exactly the approved call (::rustix::thread::unshare_unsafe with ::rustix::thread::UnshareFlags::NEWUSER | NEWNET), nothing else"
                ));
            }
        }
        seen_unsafe += ft.unsafe_kw;
        seen_code += ft.unsafe_code;
        seen_flags += ft.unshare_flags;
    }
    if t.unsafe_kw != seen_unsafe {
        found.push(format!(
            "{rel}: `unsafe` only inside {} ({} found in the file)",
            LAUNCHER_FNS.map(|f| f.0).join(" and "),
            t.unsafe_kw
        ));
    }
    if t.unsafe_code != seen_code || t.lowering.len() != seen_code {
        found.push(format!(
            "{rel}: `unsafe_code` may only be named by the pinned functions' `#[allow(unsafe_code)]`"
        ));
    }
    if t.unshare_flags != seen_flags {
        found.push(format!(
            "{rel}: UnshareFlags may only appear in the approved call"
        ));
    }
    found
}

// ---------------------------------------------------------------------------------------
// Manifests and Cargo configuration
// ---------------------------------------------------------------------------------------

const REDIRECTS: [&str; 7] = ["path", "git", "registry", "branch", "tag", "rev", "package"];

fn dependency_tables(doc: &toml::Table) -> Vec<(String, &toml::Table)> {
    let mut out = vec![];
    for kind in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(t) = doc.get(kind).and_then(|v| v.as_table()) {
            out.push((kind.to_string(), t));
        }
        if let Some(targets) = doc.get("target").and_then(|v| v.as_table()) {
            for (name, spec) in targets {
                if let Some(t) = spec.get(kind).and_then(|v| v.as_table()) {
                    out.push((format!("target.{name}.{kind}"), t));
                }
            }
        }
    }
    if let Some(t) = doc
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|v| v.as_table())
    {
        out.push(("workspace.dependencies".into(), t));
    }
    out
}

fn dependency_problems(rel: &str, doc: &toml::Table) -> Vec<String> {
    let mut found = vec![];
    for (where_, table) in dependency_tables(doc) {
        for (name, spec) in table {
            let Some(spec) = spec.as_table() else {
                continue;
            };
            if let Some(pkg) = spec.get("package").and_then(|v| v.as_str())
                && protected(pkg)
                && crate_name(name) != crate_name(pkg)
            {
                found.push(format!(
                    "{rel}: [{where_}] {name}: another name for {pkg} isn't allowed"
                ));
            }
            if protected(name) && REDIRECTS.iter().any(|k| spec.contains_key(*k)) {
                found.push(format!(
                    "{rel}: [{where_}] {name} must be the registry crate (no {})",
                    REDIRECTS.join(", ")
                ));
            }
        }
    }
    found
}

fn parse_toml(rel: &str, text: &str) -> Result<toml::Table, String> {
    text.parse::<toml::Table>()
        .map_err(|e| format!("{rel}: doesn't parse: {e}"))
}

/// `path`, relative to the directory `base` (from the repository root), as a normalised
/// repository path; `None` if it leaves the repository or is absolute.
fn resolve(base: &str, path: &str) -> Option<String> {
    if path.starts_with('/') || path.contains(':') || path.contains('\\') {
        return None;
    }
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for c in path.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            c => parts.push(c),
        }
    }
    Some(parts.join("/"))
}

/// A target `path`: relative, a `.rs` file, with no `..`, absolute or Windows-style part.
fn target_path_ok(p: &str) -> bool {
    p.ends_with(".rs")
        && !p.starts_with('/')
        && !p.contains(':')
        && !p.contains('\\')
        && !p.split('/').any(|c| c == "..")
}

/// The one git dependency allowed: name, repository and the full commit it is pinned to. Only in
/// the workspace table, so no crate can name another source; a changed URL or commit fails here
/// until this line is changed in a reviewed PR. Temporary: it goes when a crates.io release of
/// llama-cpp-2 has llama.cpp's `inkling2` tokenizer.
const APPROVED_GIT: [(&str, &str, &str); 1] = [(
    "llama-cpp-2",
    "https://github.com/dialai-ca/llama-cpp-rs",
    "81b2356b2c1b60bb38ec0259caa3c6c215f54454",
)];

fn git_dep_approved(name: &str, spec: &toml::Value) -> bool {
    let get = |k: &str| spec.get(k).and_then(|v| v.as_str());
    // Only these keys: a `package` (renaming another package from the repository), `path`,
    // `registry`, `branch`, `tag` and anything else fail.
    spec.as_table().is_some_and(|t| {
        t.keys().all(|k| {
            ["git", "rev", "version", "default-features", "features"].contains(&k.as_str())
        })
    }) && APPROVED_GIT
        .iter()
        .any(|(n, git, rev)| *n == name && get("git") == Some(git) && get("rev") == Some(rev))
}

/// Where a path dependency may point: a folder under `crates/`, `commercial/crates/` or `apps/`
/// (all read in full), never into a build folder or an npm project's `node_modules`.
fn path_dep_problems(file: &str, base: &str, doc: &toml::Table) -> Vec<String> {
    let mut found = vec![];
    for (where_, table) in dependency_tables(doc) {
        for (name, spec) in table {
            // A git or other-registry dependency is code no check here reads.
            let approved_git = where_ == "workspace.dependencies" && git_dep_approved(name, spec);
            if (spec.get("git").is_some() && !approved_git) || spec.get("registry").is_some() {
                found.push(format!(
                    "{file}: [{where_}] {name}: git and other-registry dependencies aren't allowed (no check reads them)"
                ));
            }
            let Some(path) = spec.get("path").and_then(|v| v.as_str()) else {
                continue;
            };
            let base = if where_ == "workspace.dependencies" {
                ""
            } else {
                base
            };
            let ok = resolve(base, path).is_some_and(|t| {
                (t.starts_with("crates/")
                    || t.starts_with("commercial/crates/")
                    || t.starts_with("apps/"))
                    && !t
                        .split('/')
                        .any(|c| c == "node_modules" || c == "target" || c.starts_with("target-"))
            });
            if !ok {
                found.push(format!(
                    "{file}: [{where_}] {name}: path {path:?} must be a crate under crates/, commercial/crates/ or apps/"
                ));
            }
        }
    }
    found
}

/// One crate's manifest (`rel`: the crate's directory), without the workspace's.
pub fn manifest_problems(rel: &str, text: &str) -> Vec<String> {
    manifest_problems_in(rel, text, None)
}

/// One crate's manifest, with the workspace manifest to follow `workspace = true`.
pub fn manifest_problems_in(rel: &str, text: &str, workspace: Option<&toml::Table>) -> Vec<String> {
    let file = format!("{rel}/Cargo.toml");
    let doc = match parse_toml(&file, text) {
        Ok(d) => d,
        Err(e) => return vec![e],
    };
    let mut found = dependency_problems(&file, &doc);
    found.extend(path_dep_problems(&file, rel, &doc));
    let lib = doc.get("lib");
    let proc_macro = lib
        .and_then(|l| l.get("proc-macro").or_else(|| l.get("proc_macro")))
        .and_then(|v| v.as_bool())
        == Some(true)
        || lib
            .and_then(|l| l.get("crate-type").or_else(|| l.get("crate_type")))
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.iter().any(|t| t.as_str() == Some("proc-macro")));
    if proc_macro {
        found.push(format!(
            "{file}: a proc-macro crate could expand to `unsafe` the lint never reports"
        ));
    }
    let lints = doc.get("lints").and_then(|v| v.as_table());
    // Every crate takes the workspace's edition (2024, where `no_mangle` and `extern` blocks
    // need `unsafe`), and no target sets its own.
    let package = doc.get("package").and_then(|v| v.as_table());
    let edition_ws = package
        .and_then(|p| p.get("edition"))
        .and_then(|e| e.get("workspace"))
        .and_then(|w| w.as_bool())
        == Some(true);
    if !edition_ws {
        found.push(format!("{file}: must take edition.workspace = true"));
    }
    let mut targets: Vec<&toml::Table> = doc
        .get("lib")
        .and_then(|v| v.as_table())
        .into_iter()
        .collect();
    for kind in ["bin", "test", "bench", "example"] {
        if let Some(list) = doc.get(kind).and_then(|v| v.as_array()) {
            targets.extend(list.iter().filter_map(|t| t.as_table()));
        }
    }
    if targets.iter().any(|t| t.contains_key("edition")) {
        found.push(format!("{file}: a target may not set its own edition"));
    }
    // In every crate: a target's `path` and `build =` name a file the compiler builds; it
    // must be a `.rs` file inside the crate, which this check reads like any source.
    for t in &targets {
        if let Some(p) = t.get("path")
            && !p.as_str().is_some_and(target_path_ok)
        {
            found.push(format!(
                "{file}: target path {p} must be a relative .rs path inside the crate (no `..`)"
            ));
        }
    }
    if let Some(b) = package.and_then(|p| p.get("build"))
        && !(b.as_str() == Some("build.rs") || b.as_bool() == Some(false))
    {
        found.push(format!("{file}: build = {b} must be \"build.rs\" or false"));
    }
    if rel == NETGUARD {
        // Reviewed into dn-sandbox's dependencies on these terms: nothing else may come in
        // through it unreviewed.
        for (where_, table) in dependency_tables(&doc) {
            for name in table.keys() {
                found.push(format!(
                    "{file}: [{where_}] {name}: dn-netguard stays dependency-free (dn-sandbox depends on it)"
                ));
            }
        }
        let inherits = lints
            .and_then(|l| l.get("workspace"))
            .and_then(|w| w.as_bool())
            == Some(true);
        if !inherits {
            found.push(format!(
                "{file}: must take `[lints] workspace = true` (the workspace forbids unsafe code)"
            ));
        }
    }
    if GUARDED.contains(&rel) {
        // `[lints.rust]` exactly `unsafe_code = "deny"`: no second spelling (`unsafe-code`)
        // with another level or priority.
        let rust = lints.and_then(|l| l.get("rust")).and_then(|r| r.as_table());
        let deny = rust.is_some_and(|r| {
            r.len() == 1
                && r.iter().all(|(k, v)| {
                    k.replace('-', "_") == "unsafe_code" && v.as_str() == Some("deny")
                })
        });
        let allowed = ALLOWED_DEPS
            .iter()
            .find(|(c, _)| *c == rel)
            .map(|(_, d)| *d)
            .unwrap_or(&[]);
        for (where_, table) in dependency_tables(&doc) {
            for (name, spec) in table {
                if !allowed.contains(&crate_name(name).as_str()) {
                    found.push(format!(
                        "{file}: [{where_}] {name}: a new dependency of this crate needs a review and an entry in crates/xtask-unsafe (its macros can bring in `unsafe`)"
                    ));
                    continue;
                }
                let plain_workspace = spec.as_table().is_some_and(|t| {
                    t.len() == 1 && t.get("workspace").and_then(|w| w.as_bool()) == Some(true)
                });
                if NORMAL_ONLY.contains(&(rel, crate_name(name).as_str()))
                    && !(where_ == "dependencies" && plain_workspace)
                {
                    found.push(format!(
                        "{file}: [{where_}] {name}: allowed here only as `[dependencies] {name} = {{ workspace = true }}`"
                    ));
                    continue;
                }
                // The key is allowed; so must be the crate it names. Follow
                // `workspace = true` into the workspace's table.
                let inherited = spec.get("workspace").and_then(|w| w.as_bool()) == Some(true);
                let resolved = if inherited {
                    workspace
                        .and_then(|w| w.get("workspace"))
                        .and_then(|w| w.get("dependencies"))
                        .and_then(|d| d.get(name))
                } else {
                    Some(spec)
                };
                let Some(resolved) = resolved else {
                    found.push(format!(
                        "{file}: [{where_}] {name}: `workspace = true` but the workspace doesn't list it"
                    ));
                    continue;
                };
                if crate_name(name) == "windows-sys" {
                    let mut got: Vec<&str> = resolved
                        .get("features")
                        .and_then(|f| f.as_array())
                        .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                        .unwrap_or_default();
                    got.sort_unstable();
                    let mut want: Vec<&str> = WINDOWS_SYS_FEATURES
                        .iter()
                        .find(|(c, _)| *c == rel)
                        .map(|(_, f)| f.to_vec())
                        .unwrap_or_default();
                    want.sort_unstable();
                    if where_ != "target.cfg(windows).dependencies" || got != want {
                        found.push(format!(
                            "{file}: [{where_}] {name}: only under [target.'cfg(windows)'.dependencies], with exactly the features {want:?} (found {got:?})"
                        ));
                    }
                }
                if let Some(t) = resolved.as_table() {
                    if let Some(pkg) = t.get("package").and_then(|v| v.as_str())
                        && crate_name(pkg) != crate_name(name)
                    {
                        found.push(format!(
                            "{file}: [{where_}] {name} names another package ({pkg})"
                        ));
                    }
                    if t.contains_key("git") || t.contains_key("registry") {
                        found.push(format!(
                            "{file}: [{where_}] {name} must come from crates.io or the workspace"
                        ));
                    }
                    if let Some(path) = t.get("path").and_then(|v| v.as_str()) {
                        let base = if inherited { "" } else { rel };
                        let target = resolve(base, path);
                        if target.as_deref() != Some(&format!("crates/{name}")) {
                            found.push(format!(
                                "{file}: [{where_}] {name}: a path dependency of this crate must be crates/{name}"
                            ));
                        }
                    }
                }
            }
        }
        if !deny || lints.is_some_and(|l| l.contains_key("workspace")) {
            found.push(format!(
                "{file}: [lints.rust] must set unsafe_code = \"deny\" (and not use the workspace lints)"
            ));
        }
        if package.is_some_and(|p| p.contains_key("build")) {
            found.push(format!(
                "{file}: no `build =`; a build.rs Cargo finds is read like any source"
            ));
        }
        for t in targets {
            if let Some(p) = t.get("path") {
                let ok = p.as_str().is_some_and(|p| {
                    p.starts_with("src/") && p.ends_with(".rs") && !p.contains("..")
                });
                if !ok {
                    found.push(format!(
                        "{file}: target path {p} must be a .rs file under src/"
                    ));
                }
            }
        }
    } else {
        let only_ws = lints.is_some_and(|l| {
            l.len() == 1 && l.get("workspace").and_then(|w| w.as_bool()) == Some(true)
        });
        if !only_ws {
            found.push(format!(
                "{file}: must use the workspace lints ([lints] workspace = true) and nothing else"
            ));
        }
    }
    found
}

/// The workspace manifest.
pub fn workspace_problems(text: &str) -> Vec<String> {
    let doc = match parse_toml("Cargo.toml", text) {
        Ok(d) => d,
        Err(e) => return vec![e],
    };
    let mut found: Vec<String> = ["patch", "replace"]
        .into_iter()
        .filter(|k| doc.contains_key(*k))
        .map(|k| {
            format!(
                "Cargo.toml: [{k}] isn't allowed (it could replace a crate this check relies on)"
            )
        })
        .collect();
    found.extend(dependency_problems("Cargo.toml", &doc));
    found.extend(path_dep_problems("Cargo.toml", "", &doc));
    let forbid = doc
        .get("workspace")
        .and_then(|w| w.get("lints"))
        .and_then(|l| l.get("rust"))
        .and_then(|r| r.get("unsafe_code"))
        .and_then(|v| v.as_str())
        == Some("forbid");
    if !forbid {
        found.push("Cargo.toml: [workspace.lints.rust] must set unsafe_code = \"forbid\"".into());
    }
    let edition = doc
        .get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("edition"))
        .and_then(|v| v.as_str());
    if edition != Some("2024") {
        found.push("Cargo.toml: [workspace.package] must set edition = \"2024\"".into());
    }
    // A root package would be a crate whose manifest no other rule here reads.
    if doc.contains_key("package") {
        found.push("Cargo.toml: the workspace manifest may not be a package too".into());
    }
    found
}

/// The one toolchain file: `rust-toolchain.toml` at the root, exactly this. Another
/// channel, a `path =` or a file elsewhere could run a toolchain that skips this check.
const TOOLCHAIN_APPROVED: &str =
    "[toolchain]\nchannel = \"stable\"\ncomponents = [\"rustfmt\", \"clippy\"]\n";

/// A tracked `rust-toolchain` or `rust-toolchain.toml`, at `rel`.
pub fn toolchain_problems(rel: &str, text: &str) -> Vec<String> {
    if rel != "rust-toolchain.toml" {
        return vec![format!(
            "{rel}: only the root rust-toolchain.toml may choose the toolchain"
        )];
    }
    let approved = TOOLCHAIN_APPROVED.parse::<toml::Table>().ok();
    match parse_toml(rel, text) {
        Ok(doc) if Some(&doc) == approved.as_ref() => vec![],
        Ok(_) => vec![format!(
            "{rel}: must be exactly channel = \"stable\" with rustfmt and clippy (the toolchain runs this check)"
        )],
        Err(e) => vec![e],
    }
}

/// What a `.cargo/config*` may set: everything else (patch, paths, source, env,
/// registries, rustflags, any rustc or rustdoc wrapper, profiles, targets) is refused.
const CONFIG_ALLOWED: [(&str, Option<&[&str]>); 7] = [
    ("alias", None),
    ("term", None),
    ("net", None),
    ("http", None),
    ("cargo-new", None),
    ("future-incompat-report", None),
    ("build", Some(&["jobs", "target-dir", "incremental"])),
];

/// A `.cargo/config*`.
pub fn config_problems(rel: &str, text: &str) -> Vec<String> {
    let doc = match parse_toml(rel, text) {
        Ok(d) => d,
        Err(e) => return vec![e],
    };
    let mut found = vec![];
    for (key, value) in &doc {
        let Some((_, sub)) = CONFIG_ALLOWED.iter().find(|(k, _)| k == key) else {
            found.push(format!("{rel}: `{key}` isn't allowed in a Cargo config"));
            continue;
        };
        if let Some(sub) = sub {
            match value.as_table() {
                Some(t) => {
                    for k in t.keys() {
                        if !sub.contains(&k.as_str()) {
                            found.push(format!(
                                "{rel}: `{key}.{k}` isn't allowed in a Cargo config"
                            ));
                        }
                    }
                }
                None => found.push(format!("{rel}: `{key}` must be a table")),
            }
        }
    }
    found
}

#[cfg(test)]
mod tests;
