import assert from "node:assert/strict";
import { test } from "node:test";
import { checkTag } from "./tag-check.mjs";

const CHANGELOG = "# Changelog\n\n## [Unreleased]\n\n## [0.2.0] - 2027-01-15\n\n- A thing.\n\n## [0.2.0-rc.1] - 2027-01-10\n\n- A candidate.\n";
const same = (v) => ({ "apps/desktop/tauri.conf.json": v, "apps/desktop/package.json": v, "Cargo.toml": v });

test("a tag whose version is everywhere and in the CHANGELOG passes", () => {
  assert.deepEqual(checkTag({ tag: "v0.2.0", versions: same("0.2.0"), changelog: CHANGELOG }), { version: "0.2.0", prerelease: false });
});

test("a version with a suffix is a pre-release", () => {
  assert.deepEqual(checkTag({ tag: "v0.2.0-rc.1", versions: same("0.2.0-rc.1"), changelog: CHANGELOG }), { version: "0.2.0-rc.1", prerelease: true });
});

test("a tag that isn't v<version> is refused", () => {
  for (const tag of ["0.2.0", "v0.2", "release-preview-check-1", "v0.2.0 ", "v0.2.0/x"]) {
    assert.throws(() => checkTag({ tag, versions: same("0.2.0"), changelog: CHANGELOG }), /not a release tag/, tag);
  }
});

test("a file with another version, or none, is named", () => {
  const v = { ...same("0.2.0"), "Cargo.toml": "0.1.0" };
  assert.throws(() => checkTag({ tag: "v0.2.0", versions: v, changelog: CHANGELOG }), /Cargo\.toml says 0\.1\.0, the tag says 0\.2\.0/);
  assert.throws(() => checkTag({ tag: "v0.2.0", versions: { ...same("0.2.0"), "Cargo.toml": undefined }, changelog: CHANGELOG }), /Cargo\.toml says no version/);
});

test("a version without a CHANGELOG section is refused", () => {
  assert.throws(() => checkTag({ tag: "v0.3.0", versions: same("0.3.0"), changelog: CHANGELOG }), /no section for 0\.3\.0/);
});
