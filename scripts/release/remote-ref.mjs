// The commit a ref of `origin` names, matched by its exact name, an annotated tag peeled to
// its commit. Prints the commit, or nothing if there is no such ref.
//
//   node scripts/release/remote-ref.mjs refs/tags/v0.3.0
//
// `git ls-remote origin <pattern>` matches the END of ref names, so `refs/tags/v0.3.0` also
// matches a branch called `zz/refs/tags/v0.3.0`; taking its last line would let such a decoy
// decide which commit a release is. This keeps only the exact name and its `^{}`.

import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const REF = /^refs\/(tags|heads)\/[\w.\/-]+$/;

/** The commit `ref` names in `git ls-remote` output (peeled if it is an annotated tag), or "". */
export function refCommit(lsRemote, ref) {
  if (!REF.test(ref) || ref.includes("..")) throw new Error(`not a ref name: ${ref}`);
  let direct = "";
  let peeled = "";
  for (const line of lsRemote.split("\n")) {
    const m = /^([0-9a-f]{40,64})\t(\S+)$/.exec(line.trim());
    if (m === null) continue;
    if (m[2] === ref) direct = m[1];
    else if (m[2] === `${ref}^{}`) peeled = m[1];
  }
  return peeled || direct;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    const ref = process.argv[2];
    if (!ref) throw new Error("usage: remote-ref.mjs refs/tags/<tag> | refs/heads/<branch>");
    const out = execFileSync("git", ["ls-remote", "origin", ref, `${ref}^{}`], { encoding: "utf8" });
    const sha = refCommit(out, ref);
    if (sha) console.log(sha);
  } catch (e) {
    console.error(`::error::${e.message}`);
    process.exit(1);
  }
}
