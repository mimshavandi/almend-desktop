// Builds the document reader and stages it where Tauri's `externalBin` expects it (#1190):
// `apps/desktop/binaries/almend-docs-<target triple>[.exe]`.
//
//   node scripts/package/stage-docs.mjs [--target <triple>]
//
// A release build then lists it through `tauri.sandbox.conf.json` (macOS, Linux) or
// `tauri.vulkan-windows.conf.json` (Windows), and Tauri puts it next to the app's own
// executable: macOS Contents/MacOS, signed with the app, hardened runtime and notarised with
// it; Linux /usr/bin; Windows the install folder. Development builds find the one
// `cargo build -p dn-docs` puts in the same `target` folder.

import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { hostTriple } from "./stage-sandbox-launcher.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const NAME = "almend-docs";
// The package that builds it (dn-docs, which also holds the reader itself).
const PACKAGE = "dn-docs";

/**
 * Where the built helper sits: `<target dir>/[<triple>/]release/almend-docs[.exe]`. The
 * target dir is `CARGO_TARGET_DIR` when set (the Windows release build uses a short one).
 */
export function builtPath(triple, explicitTarget, targetDir = process.env.CARGO_TARGET_DIR) {
  const exe = triple.includes("windows") ? ".exe" : "";
  const dir = targetDir ? resolve(root, targetDir) : join(root, "target");
  return join(dir, ...(explicitTarget ? [triple] : []), "release", `${NAME}${exe}`);
}

/** The name Tauri's `externalBin` wants: the base name, a dash and the target triple. */
export function stagedPath(triple) {
  const exe = triple.includes("windows") ? ".exe" : "";
  return join(root, "apps", "desktop", "binaries", `${NAME}-${triple}${exe}`);
}

function main(argv) {
  const i = argv.indexOf("--target");
  const explicitTarget = i >= 0 ? argv[i + 1] : undefined;
  if (i >= 0 && !explicitTarget) throw new Error("--target needs a triple");
  const triple = explicitTarget ?? hostTriple(execFileSync("rustc", ["-vV"], { encoding: "utf8" }));
  // Without the app's client (dn-docs `client` feature): the helper links no random source or
  // process-watching code.
  const args = ["build", "--release", "--locked", "-p", PACKAGE, "--bin", NAME, "--no-default-features"];
  if (explicitTarget) args.push("--target", explicitTarget);
  execFileSync("cargo", args, { cwd: root, stdio: "inherit" });
  const from = builtPath(triple, explicitTarget !== undefined);
  if (!existsSync(from)) throw new Error(`the document reader wasn't built at ${from}`);
  const to = stagedPath(triple);
  mkdirSync(dirname(to), { recursive: true });
  copyFileSync(from, to);
  console.log(`staged ${to}`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2));
}
