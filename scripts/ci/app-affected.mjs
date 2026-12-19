// Does a pull request change anything the desktop app is built from? ci.yml runs the real-app
// e2e jobs only when it does (they need a debug build of the whole app on Linux and Windows).
//
//   node scripts/ci/app-affected.mjs <base> <head>     prints "true" or "false"
//
// The app is built from: its own directory (the UI and the e2e specs too), every workspace
// crate it depends on (read from `cargo metadata`, so a new dependency counts the day it is
// added), the UI files, bundled skills and sandbox shared with it, and the files that pick the
// dependencies and the compiler. A change to this script or to ci.yml counts as well.
// Everything else (docs, the CLI, the iPhone core, other packaging) does not.
//
// The two refs are compared with git; renames count under both names.

import { execFileSync } from "node:child_process";
import { relative } from "node:path";
import { fileURLToPath } from "node:url";

const PACKAGE = "demios-desktop";

/** Directories and files outside the crates that end up in the app (see apps/desktop/build.rs,
 * tauri.conf.json, vite.config.ts). */
const SHARED_DIRS = ["ui/", "skills/", ".cargo/", "scripts/ci/"];
const SHARED_FILES = ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".github/workflows/ci.yml"];

/** The directories (with a trailing slash) of `name` and of every workspace crate it needs to
 * build: normal and build dependencies, not dev-dependencies. `metadata` is `cargo metadata
 * --no-deps` output. */
export function crateDirs(metadata, name) {
  const root = metadata.workspace_root;
  const byDir = new Map(metadata.packages.map((p) => [dirOf(p.manifest_path), p]));
  const start = metadata.packages.find((p) => p.name === name);
  if (start === undefined) throw new Error(`no workspace package named ${name}`);
  const seen = new Set();
  const visit = (pkg) => {
    const dir = dirOf(pkg.manifest_path);
    if (seen.has(dir)) return;
    seen.add(dir);
    for (const dep of pkg.dependencies) {
      if (dep.kind === "dev" || dep.path == null) continue;
      const next = byDir.get(dep.path);
      if (next !== undefined) visit(next);
    }
  };
  visit(start);
  return [...seen].map((d) => `${relative(root, d)}/`);
}

function dirOf(manifest) {
  return manifest.replace(/\/Cargo\.toml$/, "");
}

/** Whether any of `files` (repo-relative, `/`-separated) is part of the app. */
export function affects(files, dirs) {
  const prefixes = [...dirs, ...SHARED_DIRS];
  return files.some((f) => SHARED_FILES.includes(f) || prefixes.some((p) => f.startsWith(p)));
}

function main(base, head) {
  const metadata = JSON.parse(
    execFileSync("cargo", ["metadata", "--no-deps", "--format-version", "1"], {
      encoding: "utf8",
      maxBuffer: 64 * 1024 * 1024,
    }),
  );
  const changed = execFileSync("git", ["diff", "--name-only", "--no-renames", "-z", base, head], {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  })
    .split("\0")
    .filter((f) => f !== "");
  process.stdout.write(`${affects(changed, crateDirs(metadata, PACKAGE))}\n`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [base, head] = process.argv.slice(2);
  if (base === undefined || head === undefined) {
    console.error("usage: node scripts/ci/app-affected.mjs <base> <head>");
    process.exit(2);
  }
  main(base, head);
}
