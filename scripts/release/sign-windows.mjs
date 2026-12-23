// Signs one Windows file (exe, dll, installer) with the owner's SSL.com code-signing
// certificate through eSigner cloud signing, using jsign (#55).
//
//   node scripts/release/sign-windows.mjs <file>     sign the file
//   node scripts/release/sign-windows.mjs --summary  print how many signings this run made
//
// Tauri calls the first form for the app and its external binaries and for the installer
// (`bundle.windows.signCommand` in tauri.windows-sign.conf.json); the release workflow calls
// it for the Vulkan loader, which Tauri only copies. The secrets come from the `release`
// environment and are read here from the environment, never taken from arguments, and never
// printed: jsign gets them as `env:` references, so they aren't on its command line either.
//
// Every eSigner signing counts against the certificate's yearly allowance (240), so each
// signing is logged to ES_SIGN_LOG. A file that is the product of a signing in this run (same
// SHA-256 as logged) is not signed twice, whichever step asks. Missing settings fail the
// signing with their names, so a release is never half signed by accident.

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, existsSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

export const REQUIRED = ["JSIGN_JAR", "ES_USERNAME", "ES_PASSWORD", "ES_CREDENTIAL_ID", "ES_TOTP_SECRET", "ES_SIGN_LOG"];

/**
 * SSL.com's eSigner API (jsign's eSigner documentation, https://ebourg.github.io/jsign/, names it;
 * its test service is https://cs-try.ssl.com), and its time-stamp server: a signature outlives
 * the certificate only with one. SSL.com's own page gives the server as `/tr http://ts.ssl.com`:
 * https://ssl.com/how-to/automate-ev-code-signing-with-signtool-or-certutil-esigner/ (read
 * 2026-12-23; it offers no https URL). That is `signtool /tr`, an RFC 3161 request, so jsign
 * is told `--tsmode RFC3161`.
 */
export const ESIGNER_URL = "https://cs.ssl.com";
export const TIMESTAMP_URL = "http://ts.ssl.com";

const set = (env, k) => typeof env[k] === "string" && env[k].trim() !== "";
export const sha256 = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");

/** The signings logged so far: `[{ file, sha256 }]`, the hash being the signed file's. */
export function readLog(path) {
  if (!existsSync(path)) return [];
  return readFileSync(path, "utf8")
    .split("\n")
    .filter((l) => l.trim() !== "")
    .map((l) => JSON.parse(l));
}

/** The jsign command line and the extra environment it needs. Secrets only by `env:` reference. */
export function jsignCommand(env, file) {
  const missing = REQUIRED.filter((k) => !set(env, k));
  if (missing.length > 0) throw new Error(`Windows signing needs ${missing.join(", ")} (set them in the release environment)`);
  if (env.ES_USERNAME.includes("|")) throw new Error("ES_USERNAME can't contain \"|\" (jsign joins the user name and password with it)");
  return {
    cmd: env.JAVA_BIN || "java",
    args: [
      "-jar", env.JSIGN_JAR,
      "--storetype", "ESIGNER",
      "--keystore", ESIGNER_URL,
      "--storepass", "env:ES_STOREPASS",
      "--alias", env.ES_CREDENTIAL_ID,
      "--keypass", "env:ES_TOTP_SECRET",
      "--alg", "SHA-256",
      "--tsaurl", TIMESTAMP_URL,
      "--tsmode", "RFC3161",
      file,
    ],
    extraEnv: { ES_STOREPASS: `${env.ES_USERNAME}|${env.ES_PASSWORD}` },
  };
}

/** Signs `file` unless this run already did. Returns "signed" or "already signed". */
export function signFile(file, env, run = spawnSync) {
  if (!existsSync(file)) throw new Error(`no file to sign at ${file}`);
  const { cmd, args, extraEnv } = jsignCommand(env, file);
  const before = sha256(file);
  if (readLog(env.ES_SIGN_LOG).some((e) => e.sha256 === before)) return "already signed";
  const r = run(cmd, args, { env: { ...env, ...extraEnv }, stdio: "inherit" });
  if (r.error) throw new Error(`couldn't run ${cmd}: ${r.error.message}`);
  if (r.status !== 0) throw new Error(`jsign failed (exit ${r.status}) on ${file}`);
  const after = sha256(file);
  if (after === before) throw new Error(`jsign reported success but ${file} didn't change`);
  appendFileSync(env.ES_SIGN_LOG, `${JSON.stringify({ file, sha256: after })}\n`);
  return "signed";
}

export function summary(logPath) {
  const log = readLog(logPath);
  const lines = [`${log.length} eSigner signing${log.length === 1 ? "" : "s"} in this run (240 a year):`, ...log.map((e) => `- ${e.file}`)];
  return lines.join("\n");
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    if (process.argv[2] === "--summary") {
      const text = summary(process.env.ES_SIGN_LOG);
      console.log(text);
      if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${text}\n`);
    } else {
      const file = process.argv[2];
      if (!file) throw new Error("usage: sign-windows.mjs <file> | --summary");
      console.log(`${file}: ${signFile(file, process.env)}`);
    }
  } catch (e) {
    console.error(`::error::${e.message}`);
    process.exit(1);
  }
}
