import assert from "node:assert/strict";
import { test } from "node:test";
import { builtPath, hostTriple, stagedPath } from "./stage-sandbox-launcher.mjs";

const VV = `rustc 1.100.0 (abcdef 2026-11-01)
binary: rustc
host: aarch64-apple-darwin
release: 1.100.0
`;

test("the host triple comes from rustc -vV", () => {
  assert.equal(hostTriple(VV), "aarch64-apple-darwin");
  assert.throws(() => hostTriple("rustc 1.100.0\n"), /no host line/);
});

test("the staged name is the base name, a dash and the triple (what externalBin wants)", () => {
  assert.match(stagedPath("x86_64-apple-darwin"), /apps[\\/]desktop[\\/]binaries[\\/]dn-sandbox-launch-x86_64-apple-darwin$/);
  assert.match(stagedPath("x86_64-pc-windows-msvc"), /dn-sandbox-launch-x86_64-pc-windows-msvc\.exe$/);
});

test("the built launcher sits under the triple only for an explicit --target", () => {
  assert.match(builtPath("x86_64-unknown-linux-gnu", false, ""), /target[\\/]release[\\/]dn-sandbox-launch$/);
  assert.match(builtPath("x86_64-unknown-linux-gnu", true, ""), /target[\\/]x86_64-unknown-linux-gnu[\\/]release[\\/]dn-sandbox-launch$/);
});

test("the built launcher follows CARGO_TARGET_DIR (a shared build folder, or the Windows release build's C:\\t)", () => {
  const dir = process.platform === "win32" ? "C:\\t" : "/t";
  const p = builtPath("x86_64-apple-darwin", false, dir);
  assert.match(p, /^(C:\\t|\/t)[\\/]release[\\/]dn-sandbox-launch$/);
  assert.match(builtPath("x86_64-apple-darwin", true, dir), /^(C:\\t|\/t)[\\/]x86_64-apple-darwin[\\/]release[\\/]dn-sandbox-launch$/);
});
