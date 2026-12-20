// node --test scripts/models/*.test.mjs
import { generateKeyPairSync, sign } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import assert from "node:assert/strict";
import { rawPublicKey, REPO } from "../connect/lib.mjs";
import { checkRelease, unenforceable } from "./denylist.mjs";

const pair = () => {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  return { privateKey, pub: rawPublicKey(publicKey).toString("hex") };
};
const body = Buffer.from('{"format":1,"serial":1,"issued":"2026-12-20","entries":[]}\n');
function dir({ pub = "", sig = "", text = body } = {}) {
  const d = mkdtempSync(join(tmpdir(), "denylist-check-"));
  writeFileSync(join(d, "denylist.json"), text);
  writeFileSync(join(d, "denylist.pub"), pub);
  writeFileSync(join(d, "denylist.json.sig"), sig);
  return d;
}
const sigOf = (key, text = body) => sign(null, text, key).toString("hex") + "\n";

test("no key yet: the release goes ahead and blocks nothing", () => {
  const r = checkRelease(dir());
  assert.equal(r.ok, true);
  assert.match(r.message, /blocks no models/);
});

test("signed with the current key: ok", () => {
  const k = pair();
  assert.equal(checkRelease(dir({ pub: k.pub + "\n", sig: sigOf(k.privateKey) })).ok, true);
});

test("a key but no signature: refused", () => {
  const r = checkRelease(dir({ pub: pair().pub }));
  assert.equal(r.ok, false);
  assert.match(r.message, /isn't signed/);
});

test("the list changed after signing: refused", () => {
  const k = pair();
  const r = checkRelease(dir({ pub: k.pub, sig: sigOf(k.privateKey), text: Buffer.concat([body, Buffer.from(" ")]) }));
  assert.equal(r.ok, false);
  assert.match(r.message, /doesn't match/);
});

test("signed with another key: refused", () => {
  const r = checkRelease(dir({ pub: pair().pub, sig: sigOf(pair().privateKey) }));
  assert.equal(r.ok, false);
});

test("a garbled key or signature: refused", () => {
  assert.match(checkRelease(dir({ pub: "xyz" })).message, /64 hex/);
  assert.match(checkRelease(dir({ pub: pair().pub, sig: "abc" })).message, /128 hex/);
});

test("the shipped list passes the release check", () => {
  const r = spawnSync("node", [join(REPO, "scripts/models/denylist.mjs"), "check"], { encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
});

test("new-key refuses a path inside the repository", () => {
  const r = spawnSync("node", [join(REPO, "scripts/models/denylist.mjs"), "new-key", join(REPO, "scripts/models/k.pem")], { encoding: "utf8" });
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /inside the repository/);
});

test("a file_sha256 entry for a repo outside the catalogue is refused (it would do nothing)", () => {
  const cat = join(mkdtempSync(join(tmpdir(), "denylist-cat-")), "catalog.json");
  writeFileSync(cat, JSON.stringify({ models: [{ repo: "Known/Repo-GGUF" }] }));
  const entry = (repo) => ({ repo, file_sha256: "a".repeat(64), reason: "x", listed: "2026-12-01" });
  const list = (...entries) => Buffer.from(JSON.stringify({ format: 1, serial: 1, issued: "2026-12-20", entries }));
  assert.deepEqual(unenforceable(list(entry("known/repo-gguf")), cat), []);
  assert.deepEqual(unenforceable(list(entry("Other/Repo")), cat), ["Other/Repo"]);
  assert.deepEqual(unenforceable(list({ repo: "Other/Repo", reason: "x", listed: "2026-12-01" }), cat), []);
  const k = pair();
  const body2 = list(entry("Other/Repo"));
  const r = checkRelease(dir({ pub: k.pub, sig: sigOf(k.privateKey, body2), text: body2 }), cat);
  assert.equal(r.ok, false);
  assert.match(r.message, /aren't in the catalogue/);
});
