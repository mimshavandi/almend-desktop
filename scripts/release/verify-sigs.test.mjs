import assert from "node:assert/strict";
import { createHash, createPrivateKey, generateKeyPairSync, sign } from "node:crypto";
import { mkdtempSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { verifyUpdateSignature } from "./verify-sigs.mjs";

const b64 = (s) => Buffer.from(s).toString("base64");
const blake = (data) => createHash("blake2b512").update(data).digest();

/** A minisign key pair and signer, the way Tauri writes them (base64 of the minisign files). */
function keyPair(id = "0102030405060708") {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const raw = publicKey.export({ format: "der", type: "spki" }).subarray(-32);
  const keyId = Buffer.from(id, "hex");
  const pubkey = b64(`untrusted comment: minisign public key: ${id}\n${Buffer.concat([Buffer.from("Ed"), keyId, raw]).toString("base64")}\n`);
  const signData = (data, { alg = "ED", comment = "timestamp:1" } = {}) => {
    const sig = sign(null, blake(data), privateKey);
    const global = sign(null, Buffer.concat([sig, Buffer.from(comment)]), privateKey);
    const line = Buffer.concat([Buffer.from(alg), keyId, sig]).toString("base64");
    return b64(`untrusted comment: signature from tauri secret key\n${line}\ntrusted comment: ${comment}\n${global.toString("base64")}\n`);
  };
  return { pubkey, signData, privateKey };
}

const data = Buffer.from("the installer bytes");

test("a signature made with the key pair passes and names the key id", () => {
  const k = keyPair();
  assert.equal(verifyUpdateSignature({ pubkey: k.pubkey, signature: k.signData(data), hash: blake(data) }), "0102030405060708");
});

test("a file that changed after it was signed fails", () => {
  const k = keyPair();
  assert.throws(() => verifyUpdateSignature({ pubkey: k.pubkey, signature: k.signData(data), hash: blake(Buffer.from("other")) }), /doesn't match the file/);
});

test("a signature from another key pair fails, with the same or another key id", () => {
  const a = keyPair("0102030405060708");
  const b = keyPair("1112131415161718");
  assert.throws(() => verifyUpdateSignature({ pubkey: a.pubkey, signature: b.signData(data), hash: blake(data) }), /is made with key 1112131415161718, the public key is 0102030405060708/);
  const c = keyPair("0102030405060708");
  assert.throws(() => verifyUpdateSignature({ pubkey: a.pubkey, signature: c.signData(data), hash: blake(data) }), /doesn't match the file/);
});

test("a legacy (non-prehashed) signature and a changed trusted comment are refused", () => {
  const k = keyPair();
  assert.throws(() => verifyUpdateSignature({ pubkey: k.pubkey, signature: k.signData(data, { alg: "Ed" }), hash: blake(data) }), /prehashed/);
  const text = Buffer.from(k.signData(data), "base64").toString().replace("timestamp:1", "timestamp:2");
  assert.throws(() => verifyUpdateSignature({ pubkey: k.pubkey, signature: b64(text), hash: blake(data) }), /trusted comment doesn't match/);
});

test("input that isn't a Tauri key or signature is refused", () => {
  const k = keyPair();
  assert.throws(() => verifyUpdateSignature({ pubkey: "not base64 of a key", signature: k.signData(data), hash: blake(data) }), /public key isn't a Tauri\/minisign file/);
  assert.throws(() => verifyUpdateSignature({ pubkey: k.pubkey, signature: b64("hello"), hash: blake(data) }), /signature isn't a Tauri\/minisign file/);
});

test("the command checks every .sig in a directory and fails naming the file and the key pair", () => {
  const k = keyPair();
  const dir = mkdtempSync(join(tmpdir(), "sigs-"));
  writeFileSync(join(dir, "a.exe"), data);
  writeFileSync(join(dir, "a.exe.sig"), k.signData(data));
  const script = fileURLToPath(new URL("./verify-sigs.mjs", import.meta.url));
  const run = (pubkey) => spawnSync(process.execPath, [script, dir], { env: { ...process.env, ALMEND_UPDATER_PUBKEY: pubkey }, encoding: "utf8" });
  const ok = run(k.pubkey);
  assert.equal(ok.status, 0, ok.stderr);
  assert.match(ok.stdout, /ok: a\.exe \(key 0102030405060708\)/);
  const bad = run(keyPair("1112131415161718").pubkey);
  assert.equal(bad.status, 1);
  assert.match(bad.stderr, /a\.exe: .*key pair .*doesn't match/);
  assert.equal(run("").status, 1);
});
