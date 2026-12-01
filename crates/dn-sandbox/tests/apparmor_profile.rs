//! The sandbox launcher's AppArmor profile is pinned (ADR-0021 Amendment B): the person's
//! consent covers exactly one right, user namespaces for `/usr/bin/dn-sandbox-launch`. A
//! profile that grants anything more must not ship as a quiet refresh: it needs the person to
//! agree again, so changing these rules has to fail this test first.

/// A packaging file, read at run time (the unsafe-code check, crates/xtask-unsafe, refuses
/// `include_str!` in dn-sandbox).
fn packaging(path: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packaging/linux")
        .join(path);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The profile's rules: comments and blank lines dropped, whitespace trimmed.
fn rules(text: &str) -> Vec<&str> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .collect()
}

/// The profile, byte for byte. AppArmor still honours the legacy `#include <…>` form, so a
/// rule can hide in what looks like a comment: the whole file is pinned, not only its rules.
/// Changing it means the person must agree again (the app shows Needs your review).
const PINNED: &str = r#"# AppArmor profile for Almend's sandbox launcher (ADR-0021 Amendment B, Option 1).
#
# Ubuntu 23.10 and later give a program no rights inside a user namespace it creates,
# unless its profile allows `userns`. This profile attaches to the installed launcher and
# allows that, and nothing else: the launcher otherwise stays unconfined, as it is without
# the profile.
#
# Residual risk: like Ubuntu's own browser profiles, an unconfined profile with `userns` can
# be entered by local code already running as the person (`aa-exec -p dn-sandbox-launch`
# where kernel.apparmor_restrict_unprivileged_unconfined is 0, LD_PRELOAD into the launcher,
# or ptracing a launcher it started). A sandboxed server can't do any of that.
#
# What it doesn't do: take the right away from what the launcher starts. A program the
# launcher execs inherits this profile, so it could create user namespaces too. The
# launcher's seccomp filter is what denies a server new namespaces (every call that makes or
# enters one: clone with CLONE_NEW*, setns, clone3), before the server starts.
#
# The package ships this file inactive, under /usr/share/almend/apparmor/. It's copied to
# /etc/apparmor.d/ and loaded only after the person agrees in the app, and only where
# AppArmor 4 is present (abi/4.0): older parsers (Ubuntu 22.04, Debian 12) can't read the
# `userns` rule, and don't restrict user namespaces anyway.
abi <abi/4.0>,
include <tunables/global>

profile dn-sandbox-launch /usr/bin/dn-sandbox-launch flags=(unconfined) {
  userns,

  include if exists <local/dn-sandbox-launch>
}
"#;

#[test]
fn the_profile_is_exactly_the_one_the_person_agreed_to() {
    assert_eq!(
        packaging("apparmor/usr.bin.dn-sandbox-launch"),
        PINNED,
        "the profile changed: a different profile needs the person's consent again \
         (ADR-0021 Amendment B), so the app must ask, not the package refresh it"
    );
}

#[test]
fn no_include_hides_in_a_comment() {
    for (n, line) in packaging("apparmor/usr.bin.dn-sandbox-launch")
        .lines()
        .enumerate()
    {
        let l = line.trim_start();
        assert!(
            !l.starts_with("#include") && !l.starts_with("# include"),
            "line {}: AppArmor honours `#include`, even though it looks like a comment",
            n + 1
        );
    }
}

#[test]
fn the_profile_grants_user_namespaces_to_the_launcher_and_nothing_else() {
    assert_eq!(
        rules(&packaging("apparmor/usr.bin.dn-sandbox-launch")),
        [
            "abi <abi/4.0>,",
            "include <tunables/global>",
            "profile dn-sandbox-launch /usr/bin/dn-sandbox-launch flags=(unconfined) {",
            "userns,",
            "include if exists <local/dn-sandbox-launch>",
            "}",
        ],
        "the profile's rules changed: a wider profile needs the person's consent again \
         (ADR-0021 Amendment B), so the app must ask, not the package refresh it"
    );
}

#[test]
fn the_package_never_installs_it_and_only_the_allow_helper_does() {
    let postinst = packaging("deb/postinst");
    let allow = packaging("libexec/almend-sandbox-allow");
    // postinst refreshes an agreed profile, never installs one: its install is guarded by
    // the profile already being in /etc/apparmor.d.
    assert!(
        postinst.contains(r#"if [ -e "$DST" ] && [ -e /etc/apparmor.d/abi/4.0 ]"#),
        "postinst must only refresh a profile the person already agreed to"
    );
    // The allow helper installs the package's own copy, takes no arguments, and fixes PATH.
    assert!(allow.contains("SRC=/usr/share/almend/apparmor/$PROFILE"));
    assert!(allow.contains(r#"if [ "$#" -ne 0 ]; then"#));
    assert!(allow.contains("PATH=/usr/sbin:/usr/bin:/sbin:/bin"));
}
