//! The sandbox launcher's AppArmor profile is pinned (ADR-0021 Amendment B): the person's
//! consent covers exactly one right, user namespaces for `/usr/bin/dn-sandbox-launch`. A
//! profile that grants anything more must not ship as a quiet refresh: it needs the person to
//! agree again, so changing these rules has to fail this test first.

/// A packaging file, read at run time (check-unsafe.py refuses `include_str!` in dn-sandbox).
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
