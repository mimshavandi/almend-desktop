// The version edits of a release pull request (docs/releasing.md, steps 2 to 4), made by the
// workflow `release-prepare` and runnable by hand:
//
//   node scripts/release/prepare.mjs 0.3.0 [--date 2027-01-15]
//
// - CHANGELOG.md: **Unreleased** becomes `## [<version>] - <date>`, a new empty **Unreleased**
//   goes above it, and the links at the bottom compare the new tag against the previous one and
//   **Unreleased** against the new tag.
// - The version goes into the workspace `Cargo.toml` (and every `path` dependency between our
//   own crates that names it), `apps/desktop/tauri.conf.json`, `apps/desktop/package.json` and
//   `apps/desktop/package-lock.json`. Cargo.lock is for `cargo update --workspace` afterwards.
// - The Flatpak metainfo gets a `<release>` for it, newest first, listing the CHANGELOG
//   section's entries by their bold title. It goes in here, not in a later Linux run, because a
//   Linux build of this version is built from the same tagged commit and must find it there.
//
// It refuses a version that isn't newer than the current one and an empty **Unreleased**, and
// prints a JSON summary (`previous`, `version`, `prerelease`, `files`).

import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const VERSION = /^(\d+)\.(\d+)\.(\d+)(-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;
const DATE = /^\d{4}-\d{2}-\d{2}$/;
const METAINFO = "packaging/flatpak/ai.almend.app.metainfo.xml";

/** True when `next` is a later version than `current` (a pre-release comes before its release). */
export function isNewer(current, next) {
  const a = VERSION.exec(current);
  const b = VERSION.exec(next);
  if (a === null) throw new Error(`the current version ${current} isn't a version`);
  if (b === null) throw new Error(`${next} isn't a version (<major>.<minor>.<patch>, for example 0.3.0 or 0.3.0-rc.1)`);
  for (let i = 1; i <= 3; i++) {
    if (Number(b[i]) !== Number(a[i])) return Number(b[i]) > Number(a[i]);
  }
  // Same numbers: 0.3.0-rc.1 → 0.3.0 and 0.3.0-rc.1 → 0.3.0-rc.2 move on; 0.3.0 → 0.3.0-rc.1 doesn't.
  if (a[4] === undefined) return false;
  if (b[4] === undefined) return true;
  return b[4] !== a[4] && b[4].localeCompare(a[4], "en", { numeric: true }) > 0;
}

/** The CHANGELOG with **Unreleased** cut to `version`. Returns `{ text, previous, section }`. */
export function cutChangelog(text, version, date) {
  if (!DATE.test(date)) throw new Error(`${date} isn't a date (YYYY-MM-DD)`);
  const lines = text.split("\n");
  const start = lines.findIndex((l) => l.trim() === "## [Unreleased]");
  if (start < 0) throw new Error("CHANGELOG.md has no ## [Unreleased] section");
  if (lines.some((l) => l.startsWith(`## [${version}]`))) throw new Error(`CHANGELOG.md already has a section for ${version}`);
  let end = lines.findIndex((l, i) => i > start && (l.startsWith("## ") || /^\[[^\]]+\]:\s/.test(l)));
  if (end < 0) end = lines.length;
  const section = lines.slice(start + 1, end).join("\n").trim();
  if (!/^\s*- /m.test(section)) throw new Error("Unreleased has no entries: there is nothing to release");

  const link = lines.findIndex((l) => l.startsWith("[Unreleased]: "));
  if (link < 0) throw new Error("CHANGELOG.md has no [Unreleased] link at the bottom");
  const m = /^\[Unreleased\]: (https:\/\/github\.com\/[\w.-]+\/[\w.-]+)\/compare\/v(.+)\.\.\.main\s*$/.exec(lines[link]);
  if (m === null) throw new Error(`the [Unreleased] link isn't <repo>/compare/v<previous>...main: ${lines[link]}`);
  const [, repo, previous] = m;

  const out = [...lines];
  out[link] = `[Unreleased]: ${repo}/compare/v${version}...main`;
  out.splice(link + 1, 0, `[${version}]: ${repo}/compare/v${previous}...v${version}`);
  out.splice(start, 1, "## [Unreleased]", "", `## [${version}] - ${date}`);
  return { text: out.join("\n"), previous, section };
}

/** A Cargo.toml with `old` → `version` in `[workspace.package]` and in our crates' `path` dependencies. */
export function bumpCargoToml(text, old, version) {
  const esc = old.replace(/[.+-]/g, "\\$&");
  let out = text.replace(new RegExp(`(\\[workspace\\.package\\][^[]*?\\nversion = ")${esc}(")`), `$1${version}$2`);
  out = out
    .split("\n")
    .map((l) => (/\bpath = "/.test(l) ? l.replace(new RegExp(`(\\bversion = ")${esc}(")`), `$1${version}$2`) : l))
    .join("\n");
  return out;
}

const get = (obj, path) => path.reduce((o, k) => o?.[k], obj);
function set(obj, path, value) {
  const copy = structuredClone(obj);
  path.slice(0, -1).reduce((o, k) => o[k], copy)[path.at(-1)] = value;
  return copy;
}

/**
 * A JSON file's text with `"version": "<old>"` set to `version` at exactly `paths` (each a list
 * of keys), keeping the file's own formatting. Throws if anything else would change.
 */
export function bumpJson(text, paths, old, version) {
  const before = JSON.parse(text);
  for (const p of paths) {
    if (get(before, p) !== old) throw new Error(`${p.join(".") || "version"} is ${get(before, p)}, not ${old}`);
  }
  const needle = `"version": "${old}"`;
  let out = text;
  let from = 0;
  for (let i = 0; i < paths.length; i++) {
    const at = out.indexOf(needle, from);
    if (at < 0) throw new Error(`fewer than ${paths.length} "version" fields`);
    out = out.slice(0, at) + `"version": "${version}"` + out.slice(at + needle.length);
    from = at + needle.length;
  }
  let want = before;
  for (const p of paths) want = set(want, p, version);
  if (JSON.stringify(JSON.parse(out)) !== JSON.stringify(want)) throw new Error("the edit would change more than the version fields");
  return out;
}

const xml = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** One short line per CHANGELOG entry: its bold title, or its first sentence without Markdown. */
export function entrySummaries(section, max = 8) {
  const items = [];
  for (const line of section.split("\n")) {
    const m = /^- (.*)$/.exec(line);
    if (m === null) continue;
    const title = /^\*\*(.+?):?\*\*/.exec(m[1]);
    let s = title
      ? title[1].replace(/:$/, "")
      : m[1]
          .replace(/\s*\(\[#\d+\]\([^)]*\)(,\s*\[#\d+\]\([^)]*\))*\)/g, "")
          .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
          .replace(/[*`]/g, "")
          .split(/(?<=\.)\s/)[0]
          .replace(/\.$/, "");
    s = s.replace(/[*`]/g, "").trim();
    if (s.length > 120) s = `${s.slice(0, 117).trimEnd()}…`;
    if (s !== "" && !items.includes(s)) items.push(s);
  }
  return { items: items.slice(0, max), more: items.length > max };
}

/** The metainfo with a `<release>` for `version` above the newest one. */
export function addMetainfoRelease(text, { version, date, prerelease, section }) {
  if (text.includes(`<release version="${version}"`)) throw new Error(`${METAINFO} already has a release ${version}`);
  const at = text.search(/^[ \t]*<release /m);
  if (at < 0) throw new Error(`${METAINFO} has no <release> to add above`);
  const indent = /^[ \t]*/.exec(text.slice(at))[0];
  const { items, more } = entrySummaries(section);
  const i2 = `${indent}  `;
  const i3 = `${i2}  `;
  const body = [
    `${indent}<release version="${version}" type="${prerelease ? "development" : "stable"}" date="${date}">`,
    `${i2}<description>`,
    `${i3}<p>${more ? "Among the changes in this version:" : "Changes in this version:"}</p>`,
    `${i3}<ul>`,
    ...items.map((s) => `${i3}  <li>${xml(s)}</li>`),
    `${i3}</ul>`,
    `${i2}</description>`,
    `${i2}<url type="details">https://github.com/mimshavandi/almend-desktop/blob/main/CHANGELOG.md</url>`,
    `${indent}</release>`,
    "",
  ].join("\n");
  return text.slice(0, at) + body + text.slice(at);
}

function main(argv) {
  const version = argv[0];
  const d = argv.indexOf("--date");
  const date = d >= 0 ? argv[d + 1] : new Date().toISOString().slice(0, 10);
  if (!version) throw new Error("usage: prepare.mjs <version> [--date YYYY-MM-DD]");
  const read = (f) => readFileSync(f, "utf8");
  const old = JSON.parse(read("apps/desktop/tauri.conf.json")).version;
  if (!isNewer(old, version)) throw new Error(`${version} isn't newer than the current version ${old}`);
  const prerelease = VERSION.exec(version)[4] !== undefined;

  const files = [];
  const write = (f, before, after) => {
    if (after !== before) {
      writeFileSync(f, after);
      files.push(f);
    }
  };

  const cl = read("CHANGELOG.md");
  const cut = cutChangelog(cl, version, date);
  write("CHANGELOG.md", cl, cut.text);

  const cargoFiles = execFileSync("git", ["ls-files", "Cargo.toml", "**/Cargo.toml"], { encoding: "utf8" }).split("\n").filter(Boolean);
  for (const f of cargoFiles) {
    const t = read(f);
    write(f, t, bumpCargoToml(t, old, version));
  }
  if (!/\[workspace\.package\][^[]*?\nversion = "/.test(read("Cargo.toml")) || !files.includes("Cargo.toml")) {
    throw new Error(`the workspace Cargo.toml doesn't say ${old}`);
  }

  for (const [f, paths] of [
    ["apps/desktop/tauri.conf.json", [["version"]]],
    ["apps/desktop/package.json", [["version"]]],
    ["apps/desktop/package-lock.json", [["version"], ["packages", "", "version"]]],
  ]) {
    const t = read(f);
    write(f, t, bumpJson(t, paths, old, version));
  }

  const mi = read(METAINFO);
  write(METAINFO, mi, addMetainfoRelease(mi, { version, date, prerelease, section: cut.section }));

  console.log(JSON.stringify({ previous: old, version, prerelease, date, files }, null, 2));
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    console.error(`::error::${e.message}`);
    process.exit(1);
  }
}
