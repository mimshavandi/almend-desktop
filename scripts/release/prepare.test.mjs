import assert from "node:assert/strict";
import { test } from "node:test";
import { addMetainfoRelease, bumpCargoToml, bumpJson, cutChangelog, entrySummaries, isNewer } from "./prepare.mjs";
import { checkTag } from "./tag-check.mjs";

const R = "https://github.com/o/r";
const CHANGELOG = [
  "# Changelog",
  "",
  "## [Unreleased]",
  "",
  "### Added",
  "",
  `- **Performance:** a new tab ([#12](${R}/pull/12)).`,
  "",
  "## [0.2.0] - 2026-12-27",
  "",
  "- Old.",
  "",
  `[Unreleased]: ${R}/compare/v0.2.0...main`,
  `[0.2.0]: ${R}/compare/v0.1.0...v0.2.0`,
  "",
].join("\n");

test("a later version is newer; the same, an earlier one or a pre-release of a released one isn't", () => {
  assert.equal(isNewer("0.2.0", "0.2.1"), true);
  assert.equal(isNewer("0.2.0", "0.3.0"), true);
  assert.equal(isNewer("0.2.0", "1.0.0"), true);
  assert.equal(isNewer("0.2.0", "0.3.0-rc.1"), true);
  assert.equal(isNewer("0.3.0-rc.1", "0.3.0"), true);
  assert.equal(isNewer("0.3.0-rc.1", "0.3.0-rc.2"), true);
  assert.equal(isNewer("0.3.0-rc.9", "0.3.0-rc.10"), true);
  assert.equal(isNewer("0.2.0", "0.2.0"), false);
  assert.equal(isNewer("0.2.0", "0.1.9"), false);
  assert.equal(isNewer("0.10.0", "0.9.0"), false);
  assert.equal(isNewer("0.3.0", "0.3.0-rc.1"), false);
  assert.throws(() => isNewer("0.2.0", "v0.3.0"), /isn't a version/);
  assert.throws(() => isNewer("0.2.0", "0.3"), /isn't a version/);
  for (const v of ["0.3.0-", "0.3.0-rc..1", "0.3.0-rc.", "0.3.0-.rc"]) assert.throws(() => isNewer("0.2.0", v), /isn't a version/, v);
  assert.equal(isNewer("0.2.0", "0.3.0-rc-x.1"), true);
});

test("the CHANGELOG cut names the version and date, adds an empty Unreleased and fixes the links", () => {
  const { text, previous, section } = cutChangelog(CHANGELOG, "0.3.0", "2027-01-15");
  assert.equal(previous, "0.2.0");
  assert.match(section, /Performance/);
  assert.match(text, /## \[Unreleased\]\n\n## \[0\.3\.0\] - 2027-01-15\n\n### Added\n/);
  assert.match(text, new RegExp(`\\[Unreleased\\]: ${R}/compare/v0\\.3\\.0\\.\\.\\.main\\n\\[0\\.3\\.0\\]: ${R}/compare/v0\\.2\\.0\\.\\.\\.v0\\.3\\.0\\n\\[0\\.2\\.0\\]:`));
  // The result is what the release workflow's tag check accepts.
  const v = { "apps/desktop/tauri.conf.json": "0.3.0", "apps/desktop/package.json": "0.3.0", "Cargo.toml": "0.3.0" };
  assert.deepEqual(checkTag({ tag: "v0.3.0", versions: v, changelog: text }), { version: "0.3.0", prerelease: false });
});

test("the CHANGELOG cut refuses an empty Unreleased, a version it already has and a bad date", () => {
  const empty = CHANGELOG.replace(/### Added\n\n- \*\*Performance.*\n/, "");
  assert.throws(() => cutChangelog(empty, "0.3.0", "2027-01-15"), /nothing to release/);
  assert.throws(() => cutChangelog(CHANGELOG, "0.2.0", "2027-01-15"), /already has a section/);
  assert.throws(() => cutChangelog(CHANGELOG, "0.3.0", "15.01.2027"), /isn't a date/);
  assert.throws(() => cutChangelog(CHANGELOG.replace(/\[Unreleased\]: .*\n/, ""), "0.3.0", "2027-01-15"), /no \[Unreleased\] link/);
});

test("Cargo.toml: the workspace version and our path dependencies move, other crates' versions don't", () => {
  const t = [
    "[workspace.package]",
    'edition = "2021"',
    'version = "0.2.0"',
    "",
    "[workspace.dependencies]",
    'dn-core = { path = "crates/dn-core", version = "0.2.0" }',
    'serde = { version = "0.2.0" }',
    'other = "0.2.0"',
    "",
  ].join("\n");
  const out = bumpCargoToml(t, "0.2.0", "0.3.0-rc.1");
  assert.match(out, /\[workspace\.package\]\nedition = "2021"\nversion = "0\.3\.0-rc\.1"/);
  assert.match(out, /dn-core = \{ path = "crates\/dn-core", version = "0\.3\.0-rc\.1" \}/);
  assert.match(out, /serde = \{ version = "0\.2\.0" \}/);
  assert.match(out, /other = "0\.2\.0"/);
  // A crate's own Cargo.toml without [workspace.package] only has its path dependencies moved.
  assert.equal(bumpCargoToml('[package]\nversion.workspace = true\n\n[dependencies]\nx = { path = "../x", version = "0.2.0" }\n', "0.2.0", "0.3.0"),
    '[package]\nversion.workspace = true\n\n[dependencies]\nx = { path = "../x", version = "0.3.0" }\n');
});

test("JSON: only the named version fields change, and the formatting stays", () => {
  const lock = '{\n  "name": "ui",\n  "version": "0.2.0",\n  "packages": {\n    "": {\n      "name": "ui",\n      "version": "0.2.0"\n    },\n    "node_modules/a": {\n      "version": "0.2.0"\n    }\n  }\n}\n';
  const out = bumpJson(lock, [["version"], ["packages", "", "version"]], "0.2.0", "0.3.0");
  assert.equal(out, lock.replace('"version": "0.2.0",\n  "packages"', '"version": "0.3.0",\n  "packages"').replace('"name": "ui",\n      "version": "0.2.0"', '"name": "ui",\n      "version": "0.3.0"'));
  assert.match(out, /"node_modules\/a": \{\n {6}"version": "0\.2\.0"/);
  assert.throws(() => bumpJson('{ "version": "0.1.0" }', [["version"]], "0.2.0", "0.3.0"), /not 0\.2\.0/);
  // A dependency listed before the field to change would be edited instead: refused.
  assert.throws(() => bumpJson('{ "a": { "version": "0.2.0" }, "version": "0.2.0" }', [["version"]], "0.2.0", "0.3.0"), /more than the version/);
});

test("entry summaries: the bold title, else the first sentence without Markdown", () => {
  const s = [
    `- **Performance, models and graphics:** shows more ([#1](${R}/pull/1)).`,
    `- Keys are kept in the [keychain](${R}). Never in logs ([#4](${R}/pull/4)).`,
    "- **`dn eval`:** writes logs.",
    `- Plain line ([#5](${R}/pull/5), [#6](${R}/pull/6)).`,
  ].join("\n");
  assert.deepEqual(entrySummaries(s), { items: ["Performance, models and graphics", "Keys are kept in the keychain", "dn eval", "Plain line"], more: false });
  assert.deepEqual(entrySummaries(s, 2).more, true);
});

test("metainfo: a release above the newest, stable or development, with escaped text", () => {
  const mi = '<releases>\n    <release version="0.2.0" type="stable" date="2026-12-27">\n    </release>\n  </releases>\n';
  const out = addMetainfoRelease(mi, { version: "0.3.0", date: "2027-01-15", prerelease: false, section: "- **Search & find:** x" });
  assert.match(out, /<releases>\n {4}<release version="0\.3\.0" type="stable" date="2027-01-15">\n {6}<description>\n {8}<p>Changes in this version:<\/p>\n {8}<ul>\n {10}<li>Search &amp; find<\/li>\n/);
  assert.ok(out.indexOf('version="0.3.0"') < out.indexOf('version="0.2.0"'));
  assert.match(addMetainfoRelease(mi, { version: "0.3.0-rc.1", date: "2027-01-15", prerelease: true, section: "- a" }), /type="development"/);
  assert.throws(() => addMetainfoRelease(mi, { version: "0.2.0", date: "2027-01-15", prerelease: false, section: "- a" }), /already has/);
});
