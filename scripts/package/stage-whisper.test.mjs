import assert from "node:assert/strict";
import { test } from "node:test";
import { builtPath, stagedPath } from "./stage-whisper.mjs";

test("the staged helper is the base name, a dash and the triple", () => {
  assert.match(stagedPath("aarch64-apple-darwin"), /apps[\\/]desktop[\\/]binaries[\\/]almend-whisper-aarch64-apple-darwin$/);
  assert.match(stagedPath("x86_64-pc-windows-msvc"), /almend-whisper-x86_64-pc-windows-msvc\.exe$/);
});

test("the built helper sits under the triple only for an explicit --target", () => {
  assert.match(builtPath("x86_64-unknown-linux-gnu", false, ""), /target[\\/]release[\\/]almend-whisper$/);
  assert.match(builtPath("x86_64-pc-windows-msvc", true, ""), /target[\\/]x86_64-pc-windows-msvc[\\/]release[\\/]almend-whisper\.exe$/);
});

test("the built helper follows CARGO_TARGET_DIR (the Windows release build sets C:\\t)", () => {
  const dir = process.platform === "win32" ? "C:\\t" : "/t";
  const p = builtPath("x86_64-pc-windows-msvc", false, dir);
  assert.match(p, /^(C:\\t|\/t)[\\/]release[\\/]almend-whisper\.exe$/);
});
