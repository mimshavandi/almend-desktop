// Decides how a release job signs (T-REL-02, #120), from which secrets the `release`
// environment has. It never prints a value, only names.
//
//   node scripts/release/signing-check.mjs macos|windows|updater
//
// - macos / windows: every secret present → `mode=signed`; none → `mode=unsigned` and
//   `suffix=-unsigned` (the asset names and the run summary say so: a labelled unsigned build,
//   not a silent one). Some but not all → the run fails and names the missing ones, so a
//   half-configured account never ships unsigned by accident.
// - updater: all three required. A release without the updater key isn't built.
// - Extra checks: APPLE_TEAM_ID (optional) must match the team in APPLE_SIGNING_IDENTITY;
//   ES_USERNAME can't contain "|" (jsign joins the SSL.com user name and password with it).
//
// In GitHub Actions the result goes to $GITHUB_OUTPUT (`mode`, `suffix`); it is also printed.

import { appendFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

export const REQUIRED = {
  macos: [
    "APPLE_CERTIFICATE",
    "APPLE_CERTIFICATE_PASSWORD",
    "APPLE_SIGNING_IDENTITY",
    "APPLE_API_KEY_P8",
    "APPLE_API_KEY",
    "APPLE_API_ISSUER",
  ],
  // SSL.com eSigner cloud signing, through jsign (scripts/release/sign-windows.mjs).
  windows: ["ES_USERNAME", "ES_PASSWORD", "ES_CREDENTIAL_ID", "ES_TOTP_SECRET"],
  updater: ["TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "ALMEND_UPDATER_PUBKEY"],
};

const set = (env, k) => typeof env[k] === "string" && env[k].trim() !== "";

/** `{ mode: "signed" | "unsigned", suffix }`, or throws with the names that are missing or wrong. */
export function signingMode(platform, env) {
  const names = REQUIRED[platform];
  if (names === undefined) throw new Error(`unknown platform ${platform} (macos, windows or updater)`);
  const missing = names.filter((k) => !set(env, k));
  if (platform === "updater") {
    if (missing.length > 0) throw new Error(`the updater needs ${missing.join(", ")}: a release isn't built without its update key`);
    return { mode: "signed", suffix: "" };
  }
  if (missing.length === names.length) return { mode: "unsigned", suffix: "-unsigned" };
  if (missing.length > 0) {
    throw new Error(`${platform} signing is only partly set up: missing ${missing.join(", ")} in the release environment`);
  }
  if (platform === "macos" && set(env, "APPLE_TEAM_ID")) {
    const team = env.APPLE_TEAM_ID.trim();
    if (!env.APPLE_SIGNING_IDENTITY.includes(`(${team})`)) {
      throw new Error("APPLE_SIGNING_IDENTITY is not an identity of APPLE_TEAM_ID (expected \"Developer ID Application: … (TEAMID)\")");
    }
  }
  if (platform === "macos" && !env.APPLE_SIGNING_IDENTITY.startsWith("Developer ID Application:")) {
    throw new Error("APPLE_SIGNING_IDENTITY must be a \"Developer ID Application: …\" identity for direct downloads");
  }
  if (platform === "windows" && env.ES_USERNAME.includes("|")) {
    throw new Error("ES_USERNAME can't contain \"|\" (jsign joins the user name and password with it)");
  }
  return { mode: "signed", suffix: "" };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const platform = process.argv[2];
  try {
    const r = signingMode(platform, process.env);
    console.log(`${platform}: ${r.mode}`);
    if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `mode=${r.mode}\nsuffix=${r.suffix}\n`);
  } catch (e) {
    console.error(`::error::${e.message}`);
    process.exit(1);
  }
}
