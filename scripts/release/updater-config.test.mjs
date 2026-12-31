import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { generateKeyPairSync } from "node:crypto";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { updaterConfig } from "./updater-config.mjs";

const b64 = (s) => Buffer.from(s).toString("base64");

/** A public key the way Tauri writes it: the base64 of a minisign public key file. */
function pubkey(id = "0102030405060708") {
  const raw = generateKeyPairSync("ed25519").publicKey.export({ format: "der", type: "spki" }).subarray(-32);
  const line = Buffer.concat([Buffer.from("Ed"), Buffer.from(id, "hex"), raw]).toString("base64");
  return b64(`untrusted comment: minisign public key: ${id}\n${line}\n`);
}

test("puts the key in plugins.updater.pubkey", () => {
  const key = pubkey();
  assert.deepEqual(updaterConfig(key), { plugins: { updater: { pubkey: key } } });
  assert.deepEqual(updaterConfig(`  ${key}\n`), { plugins: { updater: { pubkey: key } } });
});

test("refuses a missing or malformed key", () => {
  assert.throws(() => updaterConfig(undefined), /isn't set/);
  assert.throws(() => updaterConfig("  "), /isn't set/);
  assert.throws(() => updaterConfig("not base64!"), /isn't base64/);
  // The bare key line, without the comment line: what the Tauri CLI refuses.
  const bare = Buffer.from(pubkey(), "base64").toString("utf8").split("\n")[1];
  assert.throws(() => updaterConfig(bare), /no "untrusted comment:" line/);
  assert.throws(() => updaterConfig(b64("untrusted comment: x\nAAAA\n")), /Ed25519/);
});

test("the script writes the config file and fails without a key", () => {
  const script = fileURLToPath(new URL("./updater-config.mjs", import.meta.url));
  const out = join(mkdtempSync(join(tmpdir(), "updater-config-")), "key.conf.json");
  const key = pubkey();
  const ok = spawnSync(process.execPath, [script, out], { env: { ...process.env, ALMEND_UPDATER_PUBKEY: key }, encoding: "utf8" });
  assert.equal(ok.status, 0, ok.stderr);
  assert.equal(JSON.parse(readFileSync(out, "utf8")).plugins.updater.pubkey, key);
  const bad = spawnSync(process.execPath, [script, out], { env: { ...process.env, ALMEND_UPDATER_PUBKEY: "" }, encoding: "utf8" });
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /::error::ALMEND_UPDATER_PUBKEY isn't set/);
});
