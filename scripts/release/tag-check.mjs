// Checks a release tag before anything is built (#120), so a wrong tag fails in seconds
// and not after an hour of builds.
//
//   node scripts/release/tag-check.mjs v0.2.0
//
// - The tag is `v<version>`, a version like 0.2.0 or 0.2.0-rc.1.
// - The version in `apps/desktop/tauri.conf.json`, `apps/desktop/package.json` and the
//   workspace `Cargo.toml` is that version (docs/releasing.md, step 4).
// - CHANGELOG.md has a non-empty section for it (it becomes the release notes).
//
// In GitHub Actions the result goes to $GITHUB_OUTPUT (`version`, `prerelease`: a version with
// a `-` part is a pre-release, which the draft is marked as and `releases/latest` never serves).

import { appendFileSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { changelogSection } from "./latest-json.mjs";

const TAG = /^v(\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?)$/;

/** `{ version, prerelease }`, or throws saying what is wrong. `versions` maps a file to its version. */
export function checkTag({ tag, versions, changelog }) {
  const m = TAG.exec(tag);
  if (m === null) throw new Error(`${tag} is not a release tag (v<major>.<minor>.<patch>, for example v0.2.0)`);
  const version = m[1];
  for (const [file, found] of Object.entries(versions)) {
    if (found !== version) throw new Error(`${file} says ${found ?? "no version"}, the tag says ${version}`);
  }
  changelogSection(changelog, version);
  return { version, prerelease: m[2] !== undefined };
}

function main(argv) {
  const tag = argv[0];
  if (!tag) throw new Error("usage: tag-check.mjs v<version>");
  const cargo = /\[workspace\.package\][^[]*?\nversion = "([^"]+)"/.exec(readFileSync("Cargo.toml", "utf8"));
  const r = checkTag({
    tag,
    versions: {
      "apps/desktop/tauri.conf.json": JSON.parse(readFileSync("apps/desktop/tauri.conf.json", "utf8")).version,
      "apps/desktop/package.json": JSON.parse(readFileSync("apps/desktop/package.json", "utf8")).version,
      "Cargo.toml": cargo?.[1],
    },
    changelog: readFileSync("CHANGELOG.md", "utf8"),
  });
  console.log(`${tag}: version ${r.version}${r.prerelease ? " (pre-release)" : ""}`);
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `version=${r.version}\nprerelease=${r.prerelease}\n`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    console.error(`::error::${e.message}`);
    process.exit(1);
  }
}
