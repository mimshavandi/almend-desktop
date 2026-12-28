#!/usr/bin/env node
// The list of models Almend won't run (#1248): make the owner's key, sign the list, check the
// signature. Works like scripts/connect/ (ADR-0018). Zero dependencies (node:crypto).
//
//   node scripts/models/denylist.mjs new-key <path-outside-the-repo>.pem
//       Makes the key. The private half goes where you say (never inside the repository, CI or
//       repo secrets); the public half to apps/desktop/models/denylist.pub (commit it).
//   node scripts/models/denylist.mjs sign <private-key.pem>
//       The owner, by hand: writes denylist.json.sig; the key must match denylist.pub.
//   node scripts/models/denylist.mjs sign --test
//       Anyone, after editing denylist.json: a throwaway key pair signs it into
//       denylist.json.test-sig and test-key.pub; the private half is dropped. Only debug builds
//       with the `connect-test-key` feature, and tests, trust it.
//   node scripts/models/denylist.mjs check
//       The release check: is denylist.json.sig the owner's signature with the key in
//       denylist.pub? No key yet is ok (releases then block nothing and say so).
import { createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from "node:crypto";
import { existsSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { REPO, publicKeyFromHex, rawPublicKey, read } from "../connect/lib.mjs";

const DIR = join(REPO, "apps/desktop/models");
const isHex = (s, len) => s.length === len && /^[0-9a-f]+$/i.test(s);
const text = (name, dir = DIR) => (read(dir, name) ?? Buffer.alloc(0)).toString("utf8").trim();
const list = (dir = DIR) => {
  const bytes = read(dir, "denylist.json");
  if (bytes === null) fail("apps/desktop/models/denylist.json is missing.");
  JSON.parse(bytes.toString("utf8")); // refuse to sign something that isn't JSON
  return bytes;
};
function fail(msg, code = 1) {
  console.error(msg);
  process.exit(code);
}

const CATALOGUE = join(REPO, "crates/dn-models/catalog.json");

/**
 * Entries that would do nothing: a `file_sha256` entry for a repo that isn't in Almend's
 * catalogue is matched only by the command line and the Node (by the file's hash), not by the
 * app's list of models added from Hugging Face, so the owner is told before signing it. Name
 * the whole repo instead (leave out `file_sha256`).
 */
export function unenforceable(bytes, catalogueFile = CATALOGUE) {
  const repos = new Set(JSON.parse(readFileSync(catalogueFile, "utf8")).models.map((m) => m.repo.toLowerCase()));
  return (JSON.parse(bytes.toString("utf8")).entries ?? [])
    .filter((e) => e.file_sha256 && !repos.has(String(e.repo).toLowerCase()))
    .map((e) => e.repo);
}

export function checkRelease(dir = DIR, catalogueFile = CATALOGUE) {
  const bytes = list(dir);
  const loose = unenforceable(bytes, catalogueFile);
  if (loose.length > 0) {
    return {
      ok: false,
      message: `denylist.json has file_sha256 entries for repos that aren't in the catalogue (${loose.join(", ")}): the app can't enforce them. Block the whole repo instead (remove file_sha256).`,
    };
  }
  const pub = text("denylist.pub", dir);
  if (pub === "") return { ok: true, message: "No denylist key yet (models/denylist.pub is empty): this release blocks no models and says so." };
  if (!isHex(pub, 64)) return { ok: false, message: "apps/desktop/models/denylist.pub isn't 64 hex digits." };
  const resign = "The owner signs it by hand: node scripts/models/denylist.mjs sign <private-key.pem> (docs/releasing.md).";
  const sig = text("denylist.json.sig", dir);
  if (sig === "") return { ok: false, message: `The list of blocked models isn't signed (denylist.json.sig is empty). ${resign}` };
  if (!isHex(sig, 128)) return { ok: false, message: `denylist.json.sig isn't a signature (128 hex digits). ${resign}` };
  if (verify(null, bytes, publicKeyFromHex(pub), Buffer.from(sig, "hex"))) {
    return { ok: true, message: "The list of blocked models is signed with the current key." };
  }
  const test = text("test-key.pub", dir);
  const testNote = test !== "" && verify(null, bytes, publicKeyFromHex(test), Buffer.from(sig, "hex")) ? " It was made with the TEST key." : "";
  return { ok: false, message: `denylist.json.sig doesn't match denylist.json and the key in denylist.pub.${testNote} ${resign}` };
}

const [cmd, arg] = process.argv.slice(2);
if (import.meta.url === `file://${process.argv[1]}`) {
  if (cmd === "new-key") {
    if (!arg) fail("usage: node scripts/models/denylist.mjs new-key <path-outside-the-repo>.pem", 2);
    let path;
    try {
      path = join(realpathSync(dirname(resolve(arg))), basename(arg));
    } catch {
      fail(`The folder for ${arg} doesn't exist.`, 2);
    }
    const rel = relative(realpathSync(REPO), path);
    if (!rel.startsWith("..") && !isAbsolute(rel)) fail("Refusing to write the private key inside the repository. Choose a path outside it.", 2);
    if (existsSync(path)) fail(`${path} already exists. Refusing to overwrite a key.`, 2);
    const { privateKey, publicKey } = generateKeyPairSync("ed25519");
    writeFileSync(path, privateKey.export({ format: "pem", type: "pkcs8" }), { mode: 0o600, flag: "wx" });
    const pub = rawPublicKey(publicKey).toString("hex");
    writeFileSync(join(DIR, "denylist.pub"), pub + "\n");
    console.log(`Private key: ${path} (keep it on your own hardware; never commit it or add it to CI).`);
    console.log(`Public key:  ${pub}`);
    console.log("Written to apps/desktop/models/denylist.pub: commit it, then sign the list.");
  } else if (cmd === "sign") {
    if (!arg) fail("usage: node scripts/models/denylist.mjs sign <private-key.pem> | --test", 2);
    const test = arg === "--test";
    const bytes = list();
    const loose = unenforceable(bytes);
    if (loose.length > 0) fail(`Refusing to sign: file_sha256 entries for repos that aren't in the catalogue do nothing in the app (${loose.join(", ")}). Block the whole repo instead (remove file_sha256).`, 2);
    const key = test ? generateKeyPairSync("ed25519").privateKey : createPrivateKey(readFileSync(arg));
    if (key.asymmetricKeyType !== "ed25519") fail(`not an Ed25519 key: ${key.asymmetricKeyType}`, 2);
    const pub = rawPublicKey(createPublicKey(key)).toString("hex");
    if (!test) {
      const expected = text("denylist.pub");
      if (expected === "") fail("apps/desktop/models/denylist.pub is empty: make the key first (new-key).", 2);
      if (expected !== pub) fail(`This key (${pub}) isn't the one in denylist.pub (${expected}).`, 2);
    }
    const out = test ? "denylist.json.test-sig" : "denylist.json.sig";
    writeFileSync(join(DIR, out), sign(null, bytes, key).toString("hex") + "\n");
    if (test) writeFileSync(join(DIR, "test-key.pub"), pub + "\n");
    console.log(`Signed ${bytes.length} bytes into apps/desktop/models/${out} (public key ${pub}).`);
    if (!test) {
      const { ok, message } = checkRelease();
      console.log(message);
      if (!ok) process.exit(1);
    }
  } else if (cmd === "check") {
    const { ok, message } = checkRelease();
    if (ok) console.log(message);
    else fail(`::error title=Blocked models list::${message}`);
  } else {
    fail("usage: node scripts/models/denylist.mjs new-key <pem> | sign <pem>|--test | check", 2);
  }
}
