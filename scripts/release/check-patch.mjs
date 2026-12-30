// Checks the staged release edits before release-prepare's `open` job commits them: in the
// files a version bump touches by machine, every changed line may only swap the old version
// for the new one.
//
//   git diff --cached -U1 | node scripts/release/check-patch.mjs --old 0.2.0 --new 0.3.0
//
// - `Cargo.toml` (the workspace's and its members'): a line with `version = "<old>"`, the
//   workspace version or a path dependency between our own crates, becomes the same line with
//   `version = "<new>"`. Nothing else in the line changes.
// - `Cargo.lock`: `version = "<old>"` → `"<new>"`, only for a package that is one of the
//   workspace's own crates (the `name = ` line just above it).
// - `apps/desktop/tauri.conf.json` and `package.json`: their one top-level `"version"` line
//   (two spaces in, and the patched file's top-level `version` is the new one).
// - `apps/desktop/package-lock.json`: the two `"version"` lines of the app itself (top level
//   and `packages[""]`), each just below the app's `"name"`.
// - `CHANGELOG.md` and the Flatpak metainfo are text for people and are reviewed in the pull
//   request; any other file is refused.
// - Every file must be a plain text change of a file that stays a regular file: a binary
//   change, a mode change, a new, deleted, renamed or copied file, a file with no hunks or any
//   header line git doesn't print for a plain edit is refused.
//
// The job runs it after it has checked that the patch touches only those files, so the patch
// can't have changed this script. It reads the patched working tree only for the workspace's
// crate names, the app's npm name and the JSON files' top-level versions. Exits 1 naming
// every line it refuses.

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const VERSION = /^\d+\.\d+\.\d+(-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;
// The members of the root Cargo.toml: crates/*, commercial/crates/*, apps/cli and apps/desktop.
export const MEMBER_TOML = /^(Cargo\.toml|(commercial\/)?crates\/[A-Za-z0-9_-]+\/Cargo\.toml|apps\/(cli|desktop)\/Cargo\.toml)$/;
const FREE_TEXT = new Set(["CHANGELOG.md", "packaging/flatpak/ai.almend.app.metainfo.xml"]);

/**
 * The diff split per file: `{ file, from, hunks: [[{ kind: ' '|'-'|'+', text }]], odd: [] }`.
 * `odd` holds the header lines a plain text edit of a regular file doesn't have (binary
 * markers, modes, new or deleted files, renames, copies), and any line before the first file.
 */
export function parseDiff(text) {
  const files = [];
  const stray = [];
  let cur = null;
  let hunk = null;
  for (const line of text.split("\n")) {
    if (line.startsWith("diff ")) {
      const g = /^diff --git a\/(\S+) b\/(\S+)$/.exec(line);
      cur = { file: g?.[2] ?? line, from: g?.[1] ?? line, hunks: [], odd: g ? [] : [line] };
      files.push(cur);
      hunk = null;
      continue;
    }
    if (cur === null) {
      if (line !== "") stray.push(line);
      continue;
    }
    if (line.startsWith("@@")) {
      hunk = [];
      cur.hunks.push(hunk);
      continue;
    }
    if (hunk === null) {
      const plain =
        line === "" || // the end of the text
        /^index [0-9a-f]+\.\.[0-9a-f]+ 100644$/.test(line) ||
        line === `--- a/${cur.from}` ||
        line === `+++ b/${cur.file}`;
      if (!plain) cur.odd.push(line);
      continue;
    }
    if (line === "\\ No newline at end of file") continue;
    const kind = line[0];
    if (kind === " " || kind === "-" || kind === "+") hunk.push({ kind, text: line.slice(1) });
  }
  if (stray.length > 0) files.unshift({ file: "(before the first file)", from: "(before the first file)", hunks: [], odd: stray });
  return files;
}

/** Each run of removed lines with the run of added lines after it, and the line just above. */
function changes(hunk) {
  const out = [];
  let above = null;
  for (let i = 0; i < hunk.length; ) {
    if (hunk[i].kind === " ") {
      above = hunk[i].text;
      i++;
      continue;
    }
    const minus = [];
    const plus = [];
    while (i < hunk.length && hunk[i].kind === "-") minus.push(hunk[i++].text);
    while (i < hunk.length && hunk[i].kind === "+") plus.push(hunk[i++].text);
    out.push({ above, minus, plus });
    above = plus.at(-1) ?? minus.at(-1) ?? above;
  }
  return out;
}

/**
 * The problems with the diff, an empty list if none. `crates` are the workspace's crate names,
 * `npmName` the app's package name.
 */
export function checkPatch(diff, { old, next, crates, npmName, jsonVersions = {} }) {
  if (!VERSION.test(old) || !VERSION.test(next)) throw new Error(`not versions: ${old}, ${next}`);
  const problems = [];
  const swapToml = (l) => l.replace(`version = "${old}"`, `version = "${next}"`);
  const swapJson = (l) => l.replace(`"version": "${old}"`, `"version": "${next}"`);
  const files = parseDiff(diff);
  if (files.length === 0) problems.push("the diff is empty");
  for (const { file, from, hunks, odd } of files) {
    const bad = (why, line) => problems.push(`${file}: ${why}${line === undefined ? "" : `: ${JSON.stringify(line)}`}`);
    if (from !== file) {
      bad(`renamed from ${from}`);
      continue;
    }
    if (odd.length > 0) {
      for (const l of odd) bad("not a plain text edit of a regular file", l);
      continue;
    }
    if (hunks.length === 0) {
      bad("no changed lines to check");
      continue;
    }
    if (FREE_TEXT.has(file)) continue;
    const all = hunks.flatMap(changes);
    const pairs = [];
    for (const c of all) {
      if (c.minus.length !== c.plus.length) {
        bad(`${c.minus.length} line(s) removed but ${c.plus.length} added`, (c.minus[0] ?? c.plus[0]));
        continue;
      }
      c.minus.forEach((m, k) => pairs.push({ above: k === 0 ? c.above : c.minus[k - 1], minus: m, plus: c.plus[k] }));
    }
    if (MEMBER_TOML.test(file)) {
      for (const p of pairs) {
        if (!p.minus.includes(`version = "${old}"`) || swapToml(p.minus) !== p.plus) bad("not a version change", p.plus);
      }
    } else if (file === "Cargo.lock") {
      for (const p of pairs) {
        const name = /^name = "([^"]+)"$/.exec(p.above ?? "")?.[1];
        if (p.minus !== `version = "${old}"` || p.plus !== `version = "${next}"`) bad("not a version change", p.plus);
        else if (name === undefined || !crates.includes(name)) bad(`a version change for ${name ?? "an unknown package"}, not one of the workspace's crates`, p.plus);
      }
    } else if (file === "apps/desktop/tauri.conf.json" || file === "apps/desktop/package.json") {
      if (pairs.length !== 1) bad(`${pairs.length} changed lines, not the one version line`);
      for (const p of pairs) {
        if (!/^ {2}"version": "[^"]+",?$/.test(p.minus) || swapJson(p.minus) !== p.plus || p.minus === p.plus) bad("not the top-level version line", p.plus);
      }
      if (file in jsonVersions && jsonVersions[file] !== next) bad(`the top-level version is ${JSON.stringify(jsonVersions[file])}, not ${next}`);
    } else if (file === "apps/desktop/package-lock.json") {
      if (pairs.length !== 2) bad(`${pairs.length} changed lines, not the app's two version lines`);
      for (const p of pairs) {
        const name = /^\s*"name": "([^"]+)",$/.exec(p.above ?? "")?.[1];
        if (!/^( {2}| {6})"version": "[^"]+",?$/.test(p.minus) || swapJson(p.minus) !== p.plus || p.minus === p.plus) bad("not a version line", p.plus);
        else if (name !== npmName) bad(`a version change for ${name ?? "an unknown package"}, not the app (${npmName})`, p.plus);
      }
    } else {
      bad("not a file a version bump changes");
    }
  }
  return problems;
}

/** The workspace's crate names, from the `[package]` of each member's Cargo.toml in `files`. */
export function crateNames(read, files) {
  const names = [];
  for (const f of files) {
    const t = read(f);
    const pkg = /^\[package\]\s*\n([\s\S]*?)(?=^\[|(?![\s\S]))/m.exec(t);
    const name = pkg && /^name = "([^"]+)"/m.exec(pkg[1]);
    if (name) names.push(name[1]);
  }
  return names;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    const arg = (k) => {
      const i = process.argv.indexOf(k);
      if (i < 0 || !process.argv[i + 1]) throw new Error("usage: check-patch.mjs --old <version> --new <version> --members <file>... < diff");
      return process.argv[i + 1];
    };
    const old = arg("--old");
    const next = arg("--new");
    const m = process.argv.indexOf("--members");
    const members = m < 0 ? [] : process.argv.slice(m + 1).filter((f) => MEMBER_TOML.test(f) && f !== "Cargo.toml");
    if (members.length === 0) throw new Error("--members: list the workspace members' Cargo.toml files");
    const read = (f) => readFileSync(f, "utf8");
    const json = (f) => JSON.parse(read(f));
    const problems = checkPatch(readFileSync(0, "utf8"), {
      old,
      next,
      crates: crateNames(read, members),
      npmName: json("apps/desktop/package.json").name,
      jsonVersions: {
        "apps/desktop/tauri.conf.json": json("apps/desktop/tauri.conf.json").version,
        "apps/desktop/package.json": json("apps/desktop/package.json").version,
      },
    });
    for (const p of problems) console.error(`::error::${p}`);
    if (problems.length > 0) process.exit(1);
    console.log("Only version lines changed.");
  } catch (e) {
    console.error(`::error::${e.message}`);
    process.exit(1);
  }
}
