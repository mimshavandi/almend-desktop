import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { REQUIRED, signingMode } from "./signing-check.mjs";

const all = (p, extra = {}) => ({ ...Object.fromEntries(REQUIRED[p].map((k) => [k, "x"])), ...extra });
const mac = (extra = {}) => all("macos", { APPLE_SIGNING_IDENTITY: "Developer ID Application: Mahdi Shavandi (ABCDE12345)", ...extra });
const win = (extra = {}) => all("windows", extra);

test("no secrets: a labelled unsigned build", () => {
  assert.deepEqual(signingMode("macos", {}), { mode: "unsigned", suffix: "-unsigned" });
  assert.deepEqual(signingMode("windows", { ES_USERNAME: "  " }), { mode: "unsigned", suffix: "-unsigned" });
});

test("every secret: signed", () => {
  assert.deepEqual(signingMode("macos", mac()), { mode: "signed", suffix: "" });
  assert.deepEqual(signingMode("macos", mac({ APPLE_TEAM_ID: "ABCDE12345" })).mode, "signed");
  assert.deepEqual(signingMode("windows", win()), { mode: "signed", suffix: "" });
});

test("some secrets: the run fails and names only what is missing", () => {
  const env = mac();
  delete env.APPLE_API_ISSUER;
  env.APPLE_API_KEY_P8 = "";
  assert.throws(() => signingMode("macos", env), /partly set up: missing APPLE_API_KEY_P8, APPLE_API_ISSUER/);
  const w = win();
  delete w.ES_TOTP_SECRET;
  assert.throws(() => signingMode("windows", w), /missing ES_TOTP_SECRET in the release environment/);
});

test("identity and user name are checked", () => {
  assert.throws(() => signingMode("macos", mac({ APPLE_TEAM_ID: "ZZZZZ99999" })), /not an identity of APPLE_TEAM_ID/);
  assert.throws(() => signingMode("macos", mac({ APPLE_SIGNING_IDENTITY: "Apple Development: x (ABCDE12345)" })), /Developer ID Application/);
  assert.throws(() => signingMode("windows", win({ ES_USERNAME: "a|b" })), /can't contain/);
});

test("the updater key is required for a release", () => {
  assert.equal(signingMode("updater", all("updater")).mode, "signed");
  assert.throws(() => signingMode("updater", {}), /updater needs TAURI_SIGNING_PRIVATE_KEY, TAURI_SIGNING_PRIVATE_KEY_PASSWORD, ALMEND_UPDATER_PUBKEY/);
  assert.throws(() => signingMode("linux", {}), /unknown platform/);
});

test("CLI writes GITHUB_OUTPUT and never prints a secret value", () => {
  const script = fileURLToPath(new URL("./signing-check.mjs", import.meta.url));
  const dir = mkdtempSync(join(tmpdir(), "signing-check-"));
  const out = join(dir, "out");
  const secret = "SUPER-SECRET-VALUE-123";
  const stdout = execFileSync(process.execPath, [script, "windows"], {
    env: { ...win({ ES_PASSWORD: secret }), GITHUB_OUTPUT: out, PATH: process.env.PATH },
    encoding: "utf8",
  });
  assert.equal(stdout.trim(), "windows: signed");
  assert.equal(readFileSync(out, "utf8"), "mode=signed\nsuffix=\n");
  let err = "";
  try {
    execFileSync(process.execPath, [script, "windows"], {
      env: { ES_PASSWORD: secret, PATH: process.env.PATH },
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch (e) {
    err = String(e.stderr);
  }
  assert.match(err, /partly set up/);
  assert.ok(!err.includes(secret));
});
