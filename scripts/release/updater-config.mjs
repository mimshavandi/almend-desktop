// Writes the updater's public key into a Tauri config file for a release build:
//
//   ALMEND_UPDATER_PUBKEY=<public key> node scripts/release/updater-config.mjs <out.json>
//
// With `createUpdaterArtifacts` the Tauri CLI signs the update bundle and then reads
// `plugins.updater.pubkey` from the merged config to check the signature's key. That key is
// empty in tauri.conf.json (the app gets ALMEND_UPDATER_PUBKEY at compile time instead), so
// the CLI fails with "Missing comment in public key". The build passes <out.json> with
// `--config` after tauri.updater.conf.json. The key is public; nothing secret is written.

import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** The config for `pubkey` (the base64 of a minisign public key file, what Tauri writes), or throws. */
export function updaterConfig(pubkey) {
  const key = String(pubkey ?? "").trim();
  if (key === "") throw new Error("ALMEND_UPDATER_PUBKEY isn't set");
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(key)) throw new Error("ALMEND_UPDATER_PUBKEY isn't base64 (the base64 of the minisign public key file)");
  const lines = Buffer.from(key, "base64").toString("utf8").split(/\r?\n/);
  if (!lines[0]?.startsWith("untrusted comment:")) {
    throw new Error("ALMEND_UPDATER_PUBKEY isn't the base64 of a minisign public key file (no \"untrusted comment:\" line)");
  }
  const raw = Buffer.from(lines[1] ?? "", "base64");
  if (raw.length !== 42 || raw.toString("latin1", 0, 2) !== "Ed") throw new Error("ALMEND_UPDATER_PUBKEY isn't a minisign Ed25519 public key");
  return { plugins: { updater: { pubkey: key } } };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    const out = process.argv[2];
    if (!out) throw new Error("usage: updater-config.mjs <out.json>");
    writeFileSync(out, `${JSON.stringify(updaterConfig(process.env.ALMEND_UPDATER_PUBKEY), null, 2)}\n`);
    console.log(`wrote ${out}`);
  } catch (e) {
    console.error(`::error::${e.message}`);
    process.exit(1);
  }
}
