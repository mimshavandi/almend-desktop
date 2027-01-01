// Builds the sandbox launcher and stages it where Tauri's `externalBin` expects it
// (ADR-0021 Amendment A, #515): `apps/desktop/binaries/dn-sandbox-launch-<target triple>`.
//
//   node scripts/package/stage-sandbox-launcher.mjs [--target <triple>]
//
// A release build then passes `--config tauri.sandbox.conf.json`, and Tauri puts the launcher
// next to the app's own executable (macOS: Contents/MacOS, signed with the app, hardened runtime
// and notarised with it; Linux: /usr/bin in the .deb and .rpm, usr/bin in the AppImage).
//
// Only release builds do this. `tauri.conf.json` doesn't list the launcher, so development builds,
// `cargo test` and clippy never need the staged file. Windows has no launcher yet: the sandbox
// isn't available there, and a local tool server says so (it never runs unsandboxed).

import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

/** The host target triple from `rustc -vV` output. */
export function hostTriple(rustcVV) {
  const m = /^host:\s*(\S+)\s*$/m.exec(rustcVV);
  if (!m) throw new Error("rustc -vV has no host line");
  return m[1];
}

/**
 * Where the built launcher sits: `<target dir>/[<triple>/]release/dn-sandbox-launch[.exe]`. The
 * target dir is `CARGO_TARGET_DIR` when set (a shared build folder), else `target`.
 */
export function builtPath(triple, explicitTarget, targetDir = process.env.CARGO_TARGET_DIR) {
  const exe = triple.includes("windows") ? ".exe" : "";
  const dir = targetDir ? resolve(root, targetDir) : join(root, "target");
  return join(dir, ...(explicitTarget ? [triple] : []), "release", `dn-sandbox-launch${exe}`);
}

/** The name Tauri's `externalBin` wants: the base name, a dash and the target triple. */
export function stagedPath(triple) {
  const exe = triple.includes("windows") ? ".exe" : "";
  return join(root, "apps", "desktop", "binaries", `dn-sandbox-launch-${triple}${exe}`);
}

function main(argv) {
  const i = argv.indexOf("--target");
  const explicitTarget = i >= 0 ? argv[i + 1] : undefined;
  if (i >= 0 && !explicitTarget) throw new Error("--target needs a triple");
  const triple = explicitTarget ?? hostTriple(execFileSync("rustc", ["-vV"], { encoding: "utf8" }));
  if (triple.includes("windows")) throw new Error("there is no sandbox launcher for Windows yet");
  const args = ["build", "--release", "--locked", "-p", "dn-sandbox", "--bin", "dn-sandbox-launch"];
  if (explicitTarget) args.push("--target", explicitTarget);
  execFileSync("cargo", args, { cwd: root, stdio: "inherit" });
  const from = builtPath(triple, explicitTarget !== undefined);
  if (!existsSync(from)) throw new Error(`the launcher wasn't built at ${from}`);
  const to = stagedPath(triple);
  mkdirSync(dirname(to), { recursive: true });
  copyFileSync(from, to);
  console.log(`staged ${to}`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2));
}
