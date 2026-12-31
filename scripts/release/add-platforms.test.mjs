import assert from "node:assert/strict";
import { test } from "node:test";
import { mergeLatest, mergeSums, notesSection, peSignatureSize, releaseBody, stripChecklist } from "./add-platforms.mjs";

const json = (o) => `${JSON.stringify(o, null, 2)}\n`;
const mac = {
  version: "0.2.1",
  notes: "Notes.",
  pub_date: "2026-12-30T15:00:00Z",
  platforms: {
    "darwin-aarch64": { signature: "sig-a", url: "https://example.test/a.app.tar.gz" },
    "darwin-x86_64": { signature: "sig-x", url: "https://example.test/x.app.tar.gz" },
  },
};
const linux = {
  version: "0.2.1",
  notes: "Other notes.",
  pub_date: "2026-12-31T10:00:00Z",
  platforms: { "linux-x86_64-appimage": { signature: "sig-l", url: "https://example.test/l.AppImage" } },
};

test("latest.json gains the added platform and keeps everything published", () => {
  const out = JSON.parse(mergeLatest(json(mac), json(linux)));
  assert.deepEqual(Object.keys(out.platforms), ["darwin-aarch64", "darwin-x86_64", "linux-x86_64-appimage"]);
  assert.deepEqual(out.platforms["darwin-aarch64"], mac.platforms["darwin-aarch64"]);
  assert.equal(out.notes, "Notes.");
  assert.equal(out.pub_date, mac.pub_date);
  assert.ok(mergeLatest(json(mac), json(linux)).startsWith(json(mac).slice(0, json(mac).lastIndexOf('"darwin-x86_64"'))));
});

test("latest.json refuses another version, a published platform, nothing to add, or a file in another form", () => {
  assert.throws(() => mergeLatest(json(mac), json({ ...linux, version: "0.2.2" })), /version/);
  assert.throws(() => mergeLatest(json(mac), json({ ...linux, platforms: { "darwin-x86_64": { signature: "s", url: "u" } } })), /already published/);
  assert.throws(() => mergeLatest(json(mac), json({ ...linux, platforms: {} })), /nothing to add/);
  assert.throws(() => mergeLatest(JSON.stringify(mac), json(linux)), /isn't in the form/);
});

const h = (c) => c.repeat(64);

test("SHA256SUMS.txt keeps the published lines first and adds the new ones", () => {
  const published = `${h("a")}  Almend-Desktop-0.2.1-macos-arm64.dmg\n${h("b")}  latest.json\n`;
  const added = `${h("c")}  Almend-Desktop-0.2.1-linux-amd64.deb\n`;
  assert.equal(mergeSums(published, added), published + added);
  assert.equal(mergeSums(published.trimEnd(), added), published + added);
});

test("SHA256SUMS.txt gives the latest.json line the replaced file's hash and keeps every other line", () => {
  const published = `${h("a")}  a.dmg\n${h("b")}  latest.json\n${h("d")}  b.dmg\n`;
  const added = `${h("c")}  x.deb\n`;
  assert.equal(mergeSums(published, added, h("e")), `${h("a")}  a.dmg\n${h("e")}  latest.json\n${h("d")}  b.dmg\n${added}`);
  assert.throws(() => mergeSums(`${h("a")}  a.dmg\n`, added, h("e")), /no single latest.json line/);
  assert.throws(() => mergeSums(published, added, "xyz"), /not a sha256/);
});

test("SHA256SUMS.txt refuses a published name, the manifests, a bad line or nothing to add", () => {
  const published = `${h("a")}  a.dmg\n`;
  assert.throws(() => mergeSums(published, `${h("b")}  a.dmg\n`), /already published/);
  assert.throws(() => mergeSums(published, `${h("b")}  latest.json\n`), /can't be an added file/);
  assert.throws(() => mergeSums(published, "nonsense\n"), /not a sha256sum line/);
  assert.throws(() => mergeSums(published, ""), /nothing to add/);
});

/** A minimal PE32+ header with the certificate table (data directory 4) of `size` bytes. */
function pe({ size = 0, magic = 0x20b, dirs = 16 } = {}) {
  const b = Buffer.alloc(512);
  b.writeUInt16LE(0x5a4d, 0);
  b.writeUInt32LE(0x80, 0x3c);
  b.writeUInt32LE(0x00004550, 0x80);
  const opt = 0x80 + 24;
  b.writeUInt16LE(magic, opt);
  const count = magic === 0x10b ? opt + 92 : opt + 108;
  const table = magic === 0x10b ? opt + 96 : opt + 112;
  b.writeUInt32LE(dirs, count);
  b.writeUInt32LE(size === 0 ? 0 : 0x1000, table + 32);
  b.writeUInt32LE(size, table + 36);
  return b;
}

test("a PE file without a certificate table is unsigned; with one it is signed", () => {
  assert.equal(peSignatureSize(pe()), 0);
  assert.equal(peSignatureSize(pe({ size: 9000 })), 9000);
  assert.equal(peSignatureSize(pe({ size: 9000, magic: 0x10b })), 9000);
  assert.equal(peSignatureSize(pe({ size: 9000, dirs: 4 })), 0);
});

test("a file that isn't PE is refused, not called unsigned", () => {
  assert.throws(() => peSignatureSize(Buffer.from("not an exe at all, just some text here to be long enough for the header check")), /not a PE file/);
  const b = pe();
  b.writeUInt32LE(0, 0x80);
  assert.throws(() => peSignatureSize(b), /no PE signature/);
  assert.throws(() => peSignatureSize(pe({ magic: 0x107 })), /magic/);
});

const NOTES = "Intro.\n\n### Fixed\n\n- **A:** b ([#1](https://example.test/1)).\n";
const LIST =
  "\n---\n\n**Before Publish (remove this list when done):**\n\n- [ ] Dictation's first use.\n- [ ] The run summary says \"x\".\n- [ ] The assets.\n";

test("the Before Publish checklist is removed and the rest of the body kept byte for byte", () => {
  assert.deepEqual(stripChecklist(NOTES + LIST), { body: NOTES, removed: true });
  assert.deepEqual(stripChecklist(NOTES + LIST.trimEnd()), { body: NOTES, removed: true });
  assert.deepEqual(stripChecklist(NOTES), { body: NOTES, removed: false });
  assert.equal(releaseBody(NOTES + LIST, "### Linux\n"), `${NOTES}\n### Linux\n`);
  assert.equal(releaseBody(NOTES.trimEnd(), "### Linux\n"), `${NOTES}\n### Linux\n`);
});

test("a body with \\r\\n line ends (edited on GitHub) loses only the checklist and keeps its line ends", () => {
  const crlf = (s) => s.replace(/\n/g, "\r\n");
  assert.deepEqual(stripChecklist(crlf(NOTES + LIST)), { body: crlf(NOTES), removed: true });
  assert.equal(releaseBody(crlf(NOTES + LIST), "### Linux\n\nText.\n"), crlf(`${NOTES}\n### Linux\n\nText.\n`));
});

test("a Before Publish list in another form, or not at the end, is refused, not guessed at", () => {
  assert.throws(() => stripChecklist(NOTES + LIST + "\nMore text.\n"), /edit it by hand/);
  assert.throws(() => stripChecklist(`${NOTES}\n**Before Publish:**\n\n- [ ] x\n`), /edit it by hand/);
});

test("the notes say Windows is unsigned, what SmartScreen shows, and how updates work", () => {
  const n = notesSection({ version: "0.2.1", commit: "c2349a1", windows: "Almend-Desktop-0.2.1-windows-x64-unsigned-setup.exe", linux: true });
  assert.match(n, /^### Windows and Linux/);
  assert.match(n, /Windows is not signed/);
  assert.match(n, /Windows protected your PC/);
  assert.match(n, /Unknown publisher/);
  assert.match(n, /More info\*\*, then \*\*Run anyway/);
  assert.match(n, /no automatic trust/);
  assert.match(n, /never offered as an update/);
  assert.match(n, /Couldn't get the update information from GitHub\. Try again later\./);
  assert.match(n, /no Windows entry yet/);
  assert.match(n, /only the AppImage has an entry/);
  assert.match(n, /demios-desktop/);
  assert.doesNotMatch(notesSection({ version: "0.2.1", commit: "c", linux: true }), /SmartScreen/);
  assert.throws(() => notesSection({ version: "0.2.1", commit: "c" }), /no platform/);
});
