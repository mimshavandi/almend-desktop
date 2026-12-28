// Checks every update signature of a release against the updater's public key (#120), before
// the draft release is created: a key pair that doesn't match fails the run here, not on
// every installed app.
//
//   ALMEND_UPDATER_PUBKEY=<public key> node scripts/release/verify-sigs.mjs <dir>
//
// Every `X.sig` in <dir> must be the signature of the file `X` next to it, made with the key
// pair of ALMEND_UPDATER_PUBKEY. Both are what Tauri writes: the base64 of a minisign
// public key file and of a minisign signature file (what the app's updater reads, with
// `plugins.updater.pubkey` and `latest.json`). The check is the updater's own: a prehashed
// ("ED") Ed25519 signature over the file's BLAKE2b-512, the same key id in both, and the
// signature over the trusted comment. It uses node:crypto only, no new dependency.

import { createHash, createPublicKey, verify } from "node:crypto";
import { createReadStream, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// The fixed start of an Ed25519 public key in SPKI DER form; the 32 key bytes follow.
const SPKI_ED25519 = Buffer.from("302a300506032b6570032100", "hex");

function unwrap(b64, what) {
  const text = Buffer.from(String(b64).trim(), "base64").toString("utf8");
  const lines = text.split(/\r?\n/);
  if (!lines[0]?.startsWith("untrusted comment:")) throw new Error(`${what} isn't a Tauri/minisign file (base64 of a minisign file)`);
  return lines;
}

/** The key id (hex) when `signature` is a valid signature of the data whose BLAKE2b-512 is `hash`, else throws. */
export function verifyUpdateSignature({ pubkey, signature, hash }) {
  const pub = Buffer.from(unwrap(pubkey, "the public key")[1] ?? "", "base64");
  if (pub.length !== 42 || pub.toString("latin1", 0, 2) !== "Ed") throw new Error("the public key isn't a minisign Ed25519 key");
  const sigLines = unwrap(signature, "the signature");
  const sig = Buffer.from(sigLines[1] ?? "", "base64");
  if (sig.length !== 74) throw new Error("the signature isn't a minisign signature");
  // "ED" is prehashed, the only kind the updater accepts; "Ed" (legacy) is refused.
  if (sig.toString("latin1", 0, 2) !== "ED") throw new Error("the signature isn't a prehashed (ED) minisign signature");
  const keyId = pub.subarray(2, 10);
  if (!keyId.equals(sig.subarray(2, 10))) {
    throw new Error(`the signature is made with key ${sig.subarray(2, 10).toString("hex")}, the public key is ${keyId.toString("hex")}`);
  }
  const key = createPublicKey({ key: Buffer.concat([SPKI_ED25519, pub.subarray(10)]), format: "der", type: "spki" });
  if (!verify(null, hash, key, sig.subarray(10))) throw new Error("the signature doesn't match the file");
  const comment = sigLines[2] ?? "";
  if (!comment.startsWith("trusted comment: ")) throw new Error("the signature has no trusted comment");
  const global = Buffer.from(sigLines[3] ?? "", "base64");
  const signed = Buffer.concat([sig.subarray(10), Buffer.from(comment.slice("trusted comment: ".length), "utf8")]);
  if (global.length !== 64 || !verify(null, signed, key, global)) throw new Error("the signature's trusted comment doesn't match it");
  return keyId.toString("hex");
}

function blake2b(path) {
  return new Promise((resolve, reject) => {
    const h = createHash("blake2b512");
    createReadStream(path).on("error", reject).on("data", (c) => h.update(c)).on("end", () => resolve(h.digest()));
  });
}

async function main(argv) {
  const dir = argv[0];
  const pubkey = process.env.ALMEND_UPDATER_PUBKEY;
  if (!dir) throw new Error("usage: verify-sigs.mjs <dir>");
  if (!pubkey || pubkey.trim() === "") throw new Error("ALMEND_UPDATER_PUBKEY isn't set");
  // Regular files only: a symlinked `.sig` never brings another file's contents in.
  const sigs = readdirSync(dir, { withFileTypes: true }).filter((e) => e.isFile() && e.name.endsWith(".sig"));
  if (sigs.length === 0) throw new Error(`no .sig files in ${dir}`);
  const { readFileSync } = await import("node:fs");
  for (const e of sigs) {
    const file = e.name.slice(0, -".sig".length);
    try {
      const keyId = verifyUpdateSignature({
        pubkey,
        signature: readFileSync(join(dir, e.name), "utf8"),
        hash: await blake2b(join(dir, file)),
      });
      console.log(`ok: ${file} (key ${keyId})`);
    } catch (err) {
      throw new Error(`${file}: ${err.message}. The update key pair (TAURI_SIGNING_PRIVATE_KEY and ALMEND_UPDATER_PUBKEY) doesn't match, or the file changed after it was signed`);
    }
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).catch((e) => {
    console.error(`::error::${e.message}`);
    process.exit(1);
  });
}
