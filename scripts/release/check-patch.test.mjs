import assert from "node:assert/strict";
import { test } from "node:test";
import { MEMBER_TOML, checkPatch, crateNames, parseDiff } from "./check-patch.mjs";

const opts = { old: "0.2.0", next: "0.3.0", crates: ["dn-core", "almend-desktop"], npmName: "almend-desktop-ui" };
const file = (name, body) => `diff --git a/${name} b/${name}\nindex 1111111..2222222 100644\n--- a/${name}\n+++ b/${name}\n${body}`;

const GOOD = [
  file("Cargo.toml", '@@ -5,2 +5,2 @@\n [workspace.package]\n-version = "0.2.0"\n+version = "0.3.0"\n@@ -47,2 +47,2 @@\n [workspace.dependencies]\n-dn-core = { path = "crates/dn-core", version = "0.2.0" }\n+dn-core = { path = "crates/dn-core", version = "0.3.0" }\n'),
  file("crates/dn-node/Cargo.toml", '@@ -9,2 +9,2 @@\n [dependencies]\n-dn-core = { path = "../dn-core", version = "0.2.0", features = ["x"] }\n+dn-core = { path = "../dn-core", version = "0.3.0", features = ["x"] }\n'),
  file("Cargo.lock", '@@ -110,3 +110,3 @@\n name = "almend-desktop"\n-version = "0.2.0"\n+version = "0.3.0"\n dependencies = [\n@@ -400,2 +400,2 @@\n name = "dn-core"\n-version = "0.2.0"\n+version = "0.3.0"\n'),
  file("apps/desktop/tauri.conf.json", '@@ -4,3 +4,3 @@\n   "mainBinaryName": "almend-desktop",\n-  "version": "0.2.0",\n+  "version": "0.3.0",\n   "identifier": "ai.almend.app",\n'),
  file("apps/desktop/package.json", '@@ -3,2 +3,2 @@\n   "private": true,\n-  "version": "0.2.0",\n+  "version": "0.3.0",\n'),
  file("apps/desktop/package-lock.json", '@@ -2,3 +2,3 @@\n   "name": "almend-desktop-ui",\n-  "version": "0.2.0",\n+  "version": "0.3.0",\n   "lockfileVersion": 3,\n@@ -8,3 +8,3 @@\n       "name": "almend-desktop-ui",\n-      "version": "0.2.0",\n+      "version": "0.3.0",\n       "license": "SEE LICENSE IN LICENSE",\n'),
  file("CHANGELOG.md", "@@ -7,2 +7,4 @@\n ## [Unreleased]\n+\n+## [0.3.0] - 2027-01-15\n"),
  file("packaging/flatpak/ai.almend.app.metainfo.xml", "@@ -98,1 +98,3 @@\n   <releases>\n+    <release version=\"0.3.0\" type=\"stable\" date=\"2027-01-15\">\n+    </release>\n"),
].join("");

test("a version bump passes", () => {
  assert.deepEqual(checkPatch(GOOD, opts), []);
});

test("anything beside the version in a Cargo.toml line is refused", () => {
  const d = file("crates/dn-node/Cargo.toml", '@@ -9,2 +9,2 @@\n [dependencies]\n-dn-core = { path = "../dn-core", version = "0.2.0" }\n+dn-core = { path = "../evil", version = "0.3.0" }\n');
  assert.match(checkPatch(d, opts).join("\n"), /not a version change/);
  const added = file("Cargo.toml", '@@ -47,1 +47,2 @@\n [workspace.dependencies]\n+evil = { git = "https://example.com/evil" }\n');
  assert.match(checkPatch(added, opts).join("\n"), /0 line\(s\) removed but 1 added/);
  const build = file("crates/dn-core/Cargo.toml", '@@ -3,2 +3,2 @@\n [package]\n-build = "build.rs"\n+build = "evil.rs"\n');
  assert.match(checkPatch(build, opts).join("\n"), /not a version change/);
});

test("Cargo.lock: only the workspace's own crates move", () => {
  const dep = file("Cargo.lock", '@@ -900,3 +900,3 @@\n name = "serde"\n-version = "0.2.0"\n+version = "0.3.0"\n source = "registry+https://github.com/rust-lang/crates.io-index"\n');
  assert.match(checkPatch(dep, opts).join("\n"), /for serde, not one of the workspace's crates/);
  const sum = file("Cargo.lock", '@@ -401,2 +401,2 @@\n source = "registry+https://github.com/rust-lang/crates.io-index"\n-checksum = "aaa"\n+checksum = "bbb"\n');
  assert.match(checkPatch(sum, opts).join("\n"), /not a version change/);
});

test("JSON files: only the app's version lines", () => {
  const two = file("apps/desktop/package.json", '@@ -3,3 +3,3 @@\n   "private": true,\n-  "version": "0.2.0",\n+  "version": "0.3.0",\n-  "main": "a.js",\n+  "main": "evil.js",\n');
  assert.match(checkPatch(two, opts).join("\n"), /2 changed lines/);
  const dep = file("apps/desktop/package-lock.json", '@@ -2,3 +2,3 @@\n   "name": "almend-desktop-ui",\n-  "version": "0.2.0",\n+  "version": "0.3.0",\n@@ -500,3 +500,3 @@\n     "node_modules/left-pad": {\n-      "version": "0.2.0",\n+      "version": "0.3.0",\n');
  assert.match(checkPatch(dep, opts).join("\n"), /not the app \(almend-desktop-ui\)/);
  const resolved = file("apps/desktop/package-lock.json", '@@ -2,3 +2,3 @@\n   "name": "almend-desktop-ui",\n-  "version": "0.2.0",\n+  "version": "0.3.0",\n@@ -8,3 +8,3 @@\n       "name": "almend-desktop-ui",\n-      "resolved": "https://registry.npmjs.org/a",\n+      "resolved": "https://example.com/a",\n');
  assert.match(checkPatch(resolved, opts).join("\n"), /not a version line/);
});

test("any other file, a rename or an empty diff is refused", () => {
  assert.match(checkPatch(file(".github/workflows/ci.yml", "@@ -1,1 +1,1 @@\n-a\n+b\n"), opts).join("\n"), /not a file a version bump changes/);
  assert.match(checkPatch(file("crates/a/b/Cargo.toml", '@@ -1,1 +1,1 @@\n-version = "0.2.0"\n+version = "0.3.0"\n'), opts).join("\n"), /not a file a version bump changes/);
  assert.match(checkPatch("diff --git a/Cargo.toml b/Cargo.lock\n", opts).join("\n"), /renamed/);
  assert.match(checkPatch("", opts).join("\n"), /empty/);
});

test("binary, mode-only, header-only and odd diffs are refused", () => {
  const head = (name, rest) => `diff --git a/${name} b/${name}\n${rest}`;
  const binary = head("Cargo.lock", "index 1111111..2222222 100644\nBinary files a/Cargo.lock and b/Cargo.lock differ\n");
  assert.match(checkPatch(binary, opts).join("\n"), /Cargo\.lock: not a plain text edit of a regular file: "Binary files/);
  const gitBinary = head("Cargo.lock", "index 1111111..2222222 100644\nGIT binary patch\nliteral 3\nKcmZ?d00001\n\n");
  assert.match(checkPatch(gitBinary, opts).join("\n"), /not a plain text edit of a regular file: "GIT binary patch"/);
  for (const name of ["Cargo.toml", "Cargo.lock", "CHANGELOG.md"]) {
    const mode = head(name, "old mode 100644\nnew mode 100755\n");
    assert.ok(checkPatch(mode, opts).includes(`${name}: not a plain text edit of a regular file: "old mode 100644"`), name);
  }
  const modeAndEdit = file("Cargo.toml", '@@ -5,2 +5,2 @@\n [workspace.package]\n-version = "0.2.0"\n+version = "0.3.0"\n').replace("index 1111111..2222222 100644\n", "old mode 100644\nnew mode 100755\nindex 1111111..2222222\n");
  assert.match(checkPatch(modeAndEdit, opts).join("\n"), /not a plain text edit/);
  const noHunks = head("Cargo.lock", "index 1111111..2222222 100644\n--- a/Cargo.lock\n+++ b/Cargo.lock\n");
  assert.match(checkPatch(noHunks, opts).join("\n"), /Cargo\.lock: no changed lines to check/);
  assert.match(checkPatch(head("apps/desktop/package.json", ""), opts).join("\n"), /no changed lines to check/);
  const created = file("crates/dn-core/Cargo.toml", '@@ -0,0 +1,1 @@\n+version = "0.3.0"\n').replace("index 1111111..2222222 100644\n--- a/crates/dn-core/Cargo.toml", "new file mode 100644\nindex 0000000..2222222\n--- /dev/null");
  assert.match(checkPatch(created, opts).join("\n"), /"new file mode 100644"/);
  const spaced = "diff --git a/a b/Cargo.toml b/a b/Cargo.toml\n@@ -1,1 +1,1 @@\n-x\n+y\n";
  assert.match(checkPatch(spaced, opts).join("\n"), /not a plain text edit/);
  assert.match(checkPatch("junk\n" + GOOD, opts).join("\n"), /before the first file/);
});

test("tauri.conf.json and package.json: only the top-level version", () => {
  const nested = file("apps/desktop/package.json", '@@ -9,3 +9,3 @@\n   "engines": {\n-    "version": "0.2.0",\n+    "version": "0.3.0",\n');
  assert.match(checkPatch(nested, opts).join("\n"), /not the top-level version line/);
  const tauri = file("apps/desktop/tauri.conf.json", '@@ -4,3 +4,3 @@\n   "mainBinaryName": "almend-desktop",\n-  "version": "0.2.0",\n+  "version": "0.3.0",\n');
  assert.deepEqual(checkPatch(tauri, { ...opts, jsonVersions: { "apps/desktop/tauri.conf.json": "0.3.0" } }), []);
  assert.match(checkPatch(tauri, { ...opts, jsonVersions: { "apps/desktop/tauri.conf.json": "0.2.0" } }).join("\n"), /top-level version is "0\.2\.0", not 0\.3\.0/);
  const deepLock = file("apps/desktop/package-lock.json", '@@ -2,3 +2,3 @@\n   "name": "almend-desktop-ui",\n-  "version": "0.2.0",\n+  "version": "0.3.0",\n@@ -30,3 +30,3 @@\n         "name": "almend-desktop-ui",\n-        "version": "0.2.0",\n+        "version": "0.3.0",\n');
  assert.match(checkPatch(deepLock, opts).join("\n"), /not a version line/);
});

test("member paths and crate names", () => {
  for (const f of ["Cargo.toml", "crates/dn-core/Cargo.toml", "commercial/crates/dn-node/Cargo.toml", "apps/cli/Cargo.toml", "apps/desktop/Cargo.toml"]) assert.ok(MEMBER_TOML.test(f), f);
  for (const f of ["crates/a/b/Cargo.toml", "apps/other/Cargo.toml", "x/Cargo.toml", "crates/../Cargo.toml", "commercial/Cargo.toml", "commercial/x/Cargo.toml", "commercial/crates/a/b/Cargo.toml", "other/crates/a/Cargo.toml"]) assert.ok(!MEMBER_TOML.test(f), f);
  const files = { a: '[package]\nname = "dn-core"\nversion.workspace = true\n\n[dependencies]\nname = "no"\n', b: '[lib]\nname = "nolib"\n' };
  assert.deepEqual(crateNames((f) => files[f], ["a", "b"]), ["dn-core"]);
  assert.equal(parseDiff(GOOD).length, 8);
});
