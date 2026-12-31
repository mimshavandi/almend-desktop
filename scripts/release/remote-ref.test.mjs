import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { refCommit } from "./remote-ref.mjs";

const A = "a".repeat(40);
const B = "b".repeat(40);
const C = "c".repeat(40);

test("the exact ref wins over a decoy whose name ends the same way", () => {
  const out = [`${A}\trefs/tags/v0.3.0`, `${B}\trefs/heads/zz/refs/tags/v0.3.0`, `${C}\trefs/tags/zz/refs/tags/v0.3.0`].join("\n");
  assert.equal(refCommit(out, "refs/tags/v0.3.0"), A);
  assert.equal(refCommit(`${out.split("\n").reverse().join("\n")}\n`, "refs/tags/v0.3.0"), A);
});

test("an annotated tag is peeled to its commit; no such ref is empty", () => {
  assert.equal(refCommit(`${A}\trefs/tags/v0.3.0\n${B}\trefs/tags/v0.3.0^{}\n`, "refs/tags/v0.3.0"), B);
  assert.equal(refCommit(`${B}\trefs/heads/zz/refs/tags/v0.3.0\n`, "refs/tags/v0.3.0"), "");
  assert.equal(refCommit("", "refs/heads/release/v0.3.0"), "");
  assert.throws(() => refCommit("", "v0.3.0"), /not a ref name/);
  assert.throws(() => refCommit("", "refs/tags/../x"), /not a ref name/);
});

test("the command against a real remote with a decoy branch and an annotated tag", () => {
  const dir = mkdtempSync(join(tmpdir(), "remote-ref-"));
  const git = (cwd, ...a) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "init.defaultBranch=main", ...a], { cwd, encoding: "utf8" }).trim();
  try {
    const origin = join(dir, "origin");
    const work = join(dir, "work");
    execFileSync("git", ["init", "-q", "--bare", origin]);
    execFileSync("git", ["init", "-q", work]);
    writeFileSync(join(work, "f"), "1");
    git(work, "add", "f");
    git(work, "commit", "-q", "-m", "one");
    const one = git(work, "rev-parse", "HEAD");
    git(work, "tag", "-a", "v0.3.0", "-m", "release");
    writeFileSync(join(work, "f"), "2");
    git(work, "commit", "-q", "-am", "two");
    git(work, "push", "-q", origin, "HEAD:refs/heads/main", "HEAD:refs/heads/zz/refs/tags/v0.3.0", "refs/tags/v0.3.0");
    git(work, "remote", "add", "origin", origin);
    const script = fileURLToPath(new URL("./remote-ref.mjs", import.meta.url));
    const run = (ref) => execFileSync(process.execPath, [script, ref], { cwd: work, encoding: "utf8" }).trim();
    assert.equal(run("refs/tags/v0.3.0"), one);
    assert.equal(run("refs/tags/v9.9.9"), "");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
