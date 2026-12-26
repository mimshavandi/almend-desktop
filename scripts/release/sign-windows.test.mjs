import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { appendFileSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { ESIGNER_URL, REQUIRED, TIMESTAMP_URL, jsignCommand, readLog, signFile, summary } from "./sign-windows.mjs";

const SECRETS = { user: "owner@example.com", pass: "password-for-tests", totp: "totp-secret-for-tests", cred: "credential-id-for-tests" };

function setup() {
  const dir = mkdtempSync(join(tmpdir(), "sign-windows-"));
  const env = {
    JSIGN_JAR: join(dir, "jsign.jar"),
    ES_USERNAME: SECRETS.user,
    ES_PASSWORD: SECRETS.pass,
    ES_CREDENTIAL_ID: SECRETS.cred,
    ES_TOTP_SECRET: SECRETS.totp,
    ES_SIGN_LOG: join(dir, "signing.log"),
  };
  const file = (name, text) => {
    const p = join(dir, name);
    writeFileSync(p, text);
    return p;
  };
  return { dir, env, file };
}

// A stand-in for jsign: appends a "signature" to the file it is given (the last argument).
const fakeJsign = (calls, status = 0) => (cmd, args, opts) => {
  calls.push({ cmd, args, opts });
  if (status === 0) appendFileSync(args.at(-1), "\n<signature>");
  return { status };
};

test("the command line has no secret in it; the secrets go by environment reference", () => {
  const { env } = setup();
  const { args, extraEnv } = jsignCommand(env, "C:\\t\\app.exe");
  const line = args.join(" ");
  for (const v of [SECRETS.user, SECRETS.pass, SECRETS.totp]) assert.ok(!line.includes(v), `${v} on the command line`);
  assert.deepEqual(args.slice(args.indexOf("--storepass"), args.indexOf("--storepass") + 2), ["--storepass", "env:ES_STOREPASS"]);
  assert.deepEqual(args.slice(args.indexOf("--keypass"), args.indexOf("--keypass") + 2), ["--keypass", "env:ES_TOTP_SECRET"]);
  assert.equal(extraEnv.ES_STOREPASS, `${SECRETS.user}|${SECRETS.pass}`);
  assert.equal(args[args.indexOf("--storetype") + 1], "ESIGNER");
  assert.equal(args[args.indexOf("--keystore") + 1], ESIGNER_URL);
  assert.equal(args[args.indexOf("--alias") + 1], SECRETS.cred);
  assert.equal(args[args.indexOf("--tsaurl") + 1], TIMESTAMP_URL);
  assert.equal(args[args.indexOf("--tsmode") + 1], "RFC3161");
  assert.equal(args.at(-1), "C:\\t\\app.exe");
});

test("missing settings fail the signing and name only what is missing", () => {
  const { env } = setup();
  delete env.ES_TOTP_SECRET;
  env.ES_PASSWORD = " ";
  assert.throws(() => jsignCommand(env, "x.exe"), (e) => /needs ES_PASSWORD, ES_TOTP_SECRET/.test(e.message) && !e.message.includes(SECRETS.user));
  assert.deepEqual(REQUIRED.filter((k) => !(k in env)), ["ES_TOTP_SECRET"]);
});

test("a user name with \"|\" is refused, not silently split", () => {
  const { env } = setup();
  env.ES_USERNAME = "a|b";
  assert.throws(() => jsignCommand(env, "x.exe"), /can't contain "\|"/);
});

test("signing logs the file and its signed hash; the same product isn't signed twice", () => {
  const { env, file } = setup();
  const exe = file("app.exe", "MZ app");
  const calls = [];
  assert.equal(signFile(exe, env, fakeJsign(calls)), "signed");
  // Tauri asking again for a file this run already signed (for example a resource copy).
  assert.equal(signFile(exe, env, fakeJsign(calls)), "already signed");
  assert.equal(calls.length, 1);
  assert.equal(readLog(env.ES_SIGN_LOG).length, 1);
  assert.deepEqual(calls[0].opts.env.ES_STOREPASS, `${SECRETS.user}|${SECRETS.pass}`);
  const other = file("setup.exe", "MZ installer");
  assert.equal(signFile(other, env, fakeJsign(calls)), "signed");
  assert.match(summary(env.ES_SIGN_LOG), /^2 eSigner signings in this run \(240 a year\):\n- .*app\.exe\n- .*setup\.exe$/);
});

test("a failed jsign fails the signing and logs nothing", () => {
  const { env, file } = setup();
  const exe = file("app.exe", "MZ app");
  assert.throws(() => signFile(exe, env, fakeJsign([], 1)), /jsign failed \(exit 1\)/);
  assert.equal(readLog(env.ES_SIGN_LOG).length, 0);
  assert.throws(() => signFile(join(env.JSIGN_JAR, "..", "nope.exe"), env, fakeJsign([])), /no file to sign/);
  assert.throws(() => signFile(exe, env, () => ({ error: new Error("ENOENT") })), /couldn't run java: ENOENT/);
});

test("jsign reporting success without changing the file is an error", () => {
  const { env, file } = setup();
  const exe = file("app.exe", "MZ app");
  assert.throws(() => signFile(exe, env, () => ({ status: 0 })), /didn't change/);
  assert.equal(readLog(env.ES_SIGN_LOG).length, 0);
});

test("CLI: no settings → exit 1 naming them, no secret printed", () => {
  const script = fileURLToPath(new URL("./sign-windows.mjs", import.meta.url));
  const { env, file } = setup();
  const exe = file("app.exe", "MZ app");
  delete env.JSIGN_JAR;
  let err = "";
  try {
    execFileSync(process.execPath, [script, exe], { env: { ...env, PATH: process.env.PATH }, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  } catch (e) {
    err = String(e.stderr);
  }
  assert.match(err, /needs JSIGN_JAR/);
  for (const v of [SECRETS.user, SECRETS.pass, SECRETS.totp]) assert.ok(!err.includes(v));
  assert.equal(readFileSync(exe, "utf8"), "MZ app");
});
