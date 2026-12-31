// Adds platforms to a release that is already out (release-add-platforms.yml): merges the
// published `latest.json` and `SHA256SUMS.txt` with the new platforms' files, checks that a
// Windows installer published unsigned carries no Authenticode signature, and writes the notes
// section for the added platforms.
//
//   node scripts/release/add-platforms.mjs merge-latest <published latest.json> <added latest.json>
//   node scripts/release/add-platforms.mjs merge-sums <published SHA256SUMS.txt> <added sums> [<new latest.json>]
//   node scripts/release/add-platforms.mjs pe-unsigned <file.exe>
//   node scripts/release/add-platforms.mjs published-body <release.json>
//   node scripts/release/add-platforms.mjs notes <release.json> --version 0.2.1 --commit c2349a1 \
//     [--windows <installer name>] [--linux]
//
// `notes` prints the release's new body: the published body, without the "Before Publish"
// checklist release-macos.yml puts at the end of a draft (if it is still there), then the
// section for the added platforms. The rest of the published body is kept byte for byte.
// <release.json> is the GitHub API's release object (`gh api repos/<repo>/releases/tags/<tag>`),
// read exactly as served.
//
// The merges never change what is published: every published platform, the version, the notes
// and the date stay as they are (the merged file without the added platforms is the published
// one, byte for byte), and every published line of SHA256SUMS.txt stays as it is, except the
// one for latest.json when latest.json itself is replaced: that line gets the new file's hash, in
// its place. A platform or a file name that is already published fails the run.

import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** The published manifest plus `added`'s platforms, as the text the release serves. */
export function mergeLatest(publishedText, addedText) {
  const published = JSON.parse(publishedText);
  const added = JSON.parse(addedText);
  if (typeof published.version !== "string" || published.version !== added.version) {
    throw new Error(`latest.json: the published version is ${published.version}, the added one ${added.version}`);
  }
  if (published.platforms === null || typeof published.platforms !== "object") throw new Error("latest.json: the published file has no platforms");
  const names = Object.keys(added.platforms ?? {});
  if (names.length === 0) throw new Error("latest.json: nothing to add");
  const merged = structuredClone(published);
  for (const p of names) {
    if (Object.hasOwn(published.platforms, p)) throw new Error(`latest.json: ${p} is already published`);
    merged.platforms[p] = added.platforms[p];
  }
  const text = `${JSON.stringify(merged, null, 2)}\n`;
  // Nothing published changed: without the added platforms it is the published file.
  const back = structuredClone(merged);
  for (const p of names) delete back.platforms[p];
  if (`${JSON.stringify(back, null, 2)}\n` !== publishedText) {
    throw new Error("latest.json: the published file isn't in the form this script writes, so the merge can't prove it keeps it unchanged");
  }
  return text;
}

const SUM = /^([0-9a-f]{64}) [ *](\S.*)$/;

function sumNames(text, what) {
  const names = [];
  for (const line of text.split("\n")) {
    if (line === "") continue;
    const m = SUM.exec(line);
    if (m === null) throw new Error(`${what}: not a sha256sum line: ${line}`);
    names.push(m[2]);
  }
  return names;
}

/**
 * The published SHA256SUMS.txt with the added lines after it. With `latestHash` (latest.json is
 * replaced), the published latest.json line gets that hash; every other published line is kept.
 */
export function mergeSums(publishedText, addedText, latestHash) {
  const names = sumNames(publishedText, "SHA256SUMS.txt");
  const have = new Set(names);
  const add = sumNames(addedText, "added sums");
  if (add.length === 0) throw new Error("SHA256SUMS.txt: nothing to add");
  for (const n of add) {
    if (have.has(n)) throw new Error(`SHA256SUMS.txt: ${n} is already published`);
    if (n === "latest.json" || n === "SHA256SUMS.txt") throw new Error(`SHA256SUMS.txt: ${n} can't be an added file`);
  }
  let base = publishedText === "" || publishedText.endsWith("\n") ? publishedText : `${publishedText}\n`;
  if (latestHash !== undefined) {
    if (!/^[0-9a-f]{64}$/.test(latestHash)) throw new Error(`SHA256SUMS.txt: not a sha256: ${latestHash}`);
    if (names.filter((n) => n === "latest.json").length !== 1) throw new Error("SHA256SUMS.txt: the published file has no single latest.json line to update");
    base = base
      .split("\n")
      .map((l) => (SUM.exec(l)?.[2] === "latest.json" ? `${latestHash}${l.slice(64)}` : l))
      .join("\n");
  }
  const lines = addedText.split("\n").filter((l) => l !== "");
  return `${base}${lines.join("\n")}\n`;
}

/** The size of a PE file's Authenticode signature (its certificate table); 0 when it has none. */
export function peSignatureSize(buf) {
  if (buf.length < 0x40 || buf.readUInt16LE(0) !== 0x5a4d) throw new Error("not a PE file (no MZ header)");
  const pe = buf.readUInt32LE(0x3c);
  if (pe + 24 > buf.length || buf.readUInt32LE(pe) !== 0x00004550) throw new Error("not a PE file (no PE signature)");
  const opt = pe + 24;
  const magic = buf.readUInt16LE(opt);
  let count;
  let dirs;
  if (magic === 0x10b) {
    count = opt + 92;
    dirs = opt + 96;
  } else if (magic === 0x20b) {
    count = opt + 108;
    dirs = opt + 112;
  } else {
    throw new Error(`not a PE file (optional header magic 0x${magic.toString(16)})`);
  }
  if (count + 4 > buf.length) throw new Error("not a PE file (truncated optional header)");
  // The certificate table is data directory 4.
  if (buf.readUInt32LE(count) <= 4) return 0;
  const entry = dirs + 4 * 8;
  if (entry + 8 > buf.length) throw new Error("not a PE file (truncated data directories)");
  return buf.readUInt32LE(entry + 4);
}

// Lines end in \n, or in \r\n once the body was edited on GitHub's web page.
const CHECKLIST =
  /\r?\n---\r?\n\r?\n\*\*Before Publish \(remove this list when done\):\*\*\r?\n\r?\n(?:- \[[ xX]\] [^\r\n]*\r?\n)*- \[[ xX]\] [^\r\n]*(?:\r?\n)?$/;

/**
 * The body without release-macos.yml's "Before Publish" checklist at its end; the rest is kept
 * byte for byte. A body without it is returned as it is; one that names it in another form fails.
 */
export function stripChecklist(body) {
  const m = CHECKLIST.exec(body);
  if (m !== null) return { body: body.slice(0, m.index), removed: true };
  if (body.includes("Before Publish")) throw new Error("notes: the body has a \"Before Publish\" list that isn't the one release-macos.yml writes at its end; edit it by hand");
  return { body, removed: false };
}

/**
 * The release's new body: the published one without the checklist, then the added section,
 * written with the body's own line ends.
 */
export function releaseBody(published, section) {
  const { body } = stripChecklist(published);
  const eol = body.includes("\r\n") ? "\r\n" : "\n";
  const base = body === "" || body.endsWith("\n") ? body : `${body}${eol}`;
  return `${base}${eol}${section.replace(/\r?\n/g, eol)}`;
}

// What the app shows when the update information has no entry for its platform and package
// (apps/desktop/src/updates.rs: the updater's TargetsNotFound is shown as `update_unreachable`).
const UPDATE_ERROR = "Couldn't get the update information from GitHub. Try again later.";

/** The notes section for the platforms added to a release. */
export function notesSection({ version, commit, windows, linux }) {
  if (!windows && !linux) throw new Error("notes: no platform");
  const out = [];
  const what = [windows && "Windows", linux && "Linux"].filter(Boolean).join(" and ");
  out.push(`### ${what}`, "");
  out.push(`Added after the macOS release, built from the same commit (\`${commit}\`) as the macOS files of ${version}. Check a download against SHA256SUMS.txt.`, "");
  if (windows) {
    out.push(
      `**Windows is not signed.** The installer \`${windows}\` has no code signature, so Windows can't tell who made it and gives it no automatic trust. When you open it, Microsoft Defender SmartScreen shows "Windows protected your PC" with the publisher "Unknown publisher"; to install anyway, select **More info**, then **Run anyway**. Your browser may also warn that the file isn't commonly downloaded.`,
      "",
      `Updates must be signed, so this installer is never offered as an update. Until a version with a signed Windows installer is out, **Check for updates** in this Windows build says "${UPDATE_ERROR}", because the update information has no Windows entry yet; download newer versions from this releases page. Once there is a signed Windows installer, Check for updates offers it.`,
      "",
    );
  }
  if (linux) {
    out.push(
      `**Linux:** an AppImage, a \`.deb\` and an \`.rpm\`. Linux packages aren't code-signed. The AppImage updates itself, and its updates are signed with the app's update key. The \`.deb\` and \`.rpm\` are updated by installing the new package; in them, **Check for updates** says "${UPDATE_ERROR}", because only the AppImage has an entry in the update information. They replace the 0.1.0 preview's \`demios-desktop\` package.`,
      "",
    );
  }
  return out.join("\n");
}

/** A flag's value; a flag given without one (or followed by another flag) is an error. */
function arg(argv, name) {
  const i = argv.indexOf(name);
  if (i < 0) return undefined;
  const v = argv[i + 1];
  if (v === undefined || v.startsWith("--") || v.trim() === "") throw new Error(`${name} needs a value`);
  return v;
}

/** The `body` of a GitHub API release object, exactly as served. */
function releaseJsonBody(path) {
  const body = JSON.parse(readFileSync(path, "utf8")).body;
  if (typeof body !== "string") throw new Error(`${path}: the release has no body`);
  return body;
}

function main(argv) {
  const [cmd, ...rest] = argv;
  if (cmd === "merge-latest" && rest.length === 2) {
    process.stdout.write(mergeLatest(readFileSync(rest[0], "utf8"), readFileSync(rest[1], "utf8")));
  } else if (cmd === "merge-sums" && (rest.length === 2 || rest.length === 3)) {
    const latest = rest[2] === undefined ? undefined : createHash("sha256").update(readFileSync(rest[2])).digest("hex");
    process.stdout.write(mergeSums(readFileSync(rest[0], "utf8"), readFileSync(rest[1], "utf8"), latest));
  } else if (cmd === "pe-unsigned" && rest.length === 1) {
    const size = peSignatureSize(readFileSync(rest[0]));
    if (size !== 0) throw new Error(`${rest[0]} carries an Authenticode signature (${size} bytes): it isn't the unsigned build`);
    console.log(`${rest[0]}: no Authenticode signature`);
  } else if (cmd === "published-body" && rest.length === 1) {
    process.stdout.write(releaseJsonBody(rest[0]));
  } else if (cmd === "notes" && rest[0] !== undefined && !rest[0].startsWith("--")) {
    const version = arg(rest, "--version");
    const commit = arg(rest, "--commit");
    if (!version || !commit) throw new Error("notes: --version and --commit are required");
    const section = notesSection({ version, commit, windows: arg(rest, "--windows"), linux: rest.includes("--linux") });
    process.stdout.write(releaseBody(releaseJsonBody(rest[0]), section));
  } else {
    throw new Error("usage: merge-latest <published> <added> | merge-sums <published> <added> [<new latest.json>] | pe-unsigned <file> | published-body <release.json> | notes <release.json> --version V --commit C [--windows NAME] [--linux]");
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    console.error(`::error::add-platforms: ${e.message}`);
    process.exit(1);
  }
}
