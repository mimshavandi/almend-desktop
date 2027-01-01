// Does a pull request change anything a heavy CI job is built from? ci.yml runs those jobs
// only when it does.
//
//   node scripts/ci/affected.mjs <desktop|ios> <base> <head>     prints "true" or "false"
//
// desktop: the real-app e2e jobs (a debug build of the whole app on Linux and Windows). The
//   app is built from its own directory (the UI and the e2e specs too), every workspace crate
//   it depends on (read from `cargo metadata`, so a new dependency counts the day it is
//   added), the UI files, bundled skills and sandbox shared with it.
// ios: the iPhone core and app (a macOS runner). Built from apps/ios and the crates dn-mobile
//   depends on.
// Both also depend on the files that pick the dependencies and the compiler, and on this script
// and ci.yml. Everything else (docs, the CLI, other packaging) is in neither.
//
// The two refs are compared with git; renames count under both names.

import { execFileSync } from "node:child_process";
import { relative } from "node:path";
import { fileURLToPath } from "node:url";

const COMMON_DIRS = [".cargo/", "scripts/ci/"];
const COMMON_FILES = ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".github/workflows/ci.yml"];

/** What each answer is about: the workspace package, and the directories outside its crates
 * that end up in it (desktop: see apps/desktop/build.rs, tauri.conf.json, vite.config.ts). */
export const TARGETS = {
  // evals/model-check/ is compiled into dn-modelcheck (include_str!).
  desktop: { package: "almend-desktop", dirs: ["ui/", "skills/", "evals/model-check/"] },
  ios: { package: "dn-mobile", dirs: ["apps/ios/"] },
};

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

/** The directories (trailing slash) whose files, with the common files, are part of `target`. */
export function watched(metadata, target) {
  const t = TARGETS[target];
  if (t === undefined) throw new Error(`unknown target ${target}`);
  return [...crateDirs(metadata, t.package), ...t.dirs, ...COMMON_DIRS];
}

/** Whether any of `files` (repo-relative, `/`-separated) is in one of `dirs` or is a common file. */
export function affects(files, dirs) {
  return files.some((f) => COMMON_FILES.includes(f) || dirs.some((d) => f.startsWith(d)));
}

function main(target, base, head) {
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
  process.stdout.write(`${affects(changed, watched(metadata, target))}\n`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [target, base, head] = process.argv.slice(2);
  if (!(target in TARGETS) || base === undefined || head === undefined) {
    console.error("usage: node scripts/ci/affected.mjs <desktop|ios> <base> <head>");
    process.exit(2);
  }
  main(target, base, head);
}
