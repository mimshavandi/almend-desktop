import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { affects, crateDirs, watched } from "./affected.mjs";

const pkg = (name, deps = []) => ({
  name,
  manifest_path: `/r/${name === "app" ? "apps/app" : `crates/${name}`}/Cargo.toml`,
  dependencies: deps.map(([dep, kind]) => ({
    name: dep,
    kind: kind ?? null,
    path: dep === "serde" ? null : `/r/crates/${dep}`,
  })),
});

const metadata = {
  workspace_root: "/r",
  packages: [
    pkg("app", [["core"], ["serde"], ["testkit", "dev"]]),
    pkg("core", [["store"], ["serde"]]),
    pkg("store"),
    pkg("testkit"),
    pkg("cli", [["core"]]),
    pkg("phone"),
  ],
};

test("the app's crates are the app and what it depends on, through other crates", () => {
  assert.deepEqual(crateDirs(metadata, "app").sort(), ["apps/app/", "crates/core/", "crates/store/"]);
});

test("a dev-dependency, a crates.io dependency and a crate that only uses the app's crates are not part of it", () => {
  const dirs = crateDirs(metadata, "app");
  assert.equal(affects(["crates/testkit/src/lib.rs"], dirs), false);
  assert.equal(affects(["crates/cli/src/main.rs"], dirs), false);
  assert.equal(affects(["crates/phone/src/lib.rs"], dirs), false);
});

test("a dependency is checked by its directory, not by a name that starts the same", () => {
  assert.equal(affects(["crates/core-extra/src/lib.rs"], crateDirs(metadata, "app")), false);
});

test("a change to a crate, the UI, a skill or the inputs of the build is a change to the app", () => {
  const dirs = [...crateDirs(metadata, "app"), "ui/", "skills/", ".cargo/", "scripts/ci/"];
  for (const f of [
    "crates/store/src/lib.rs",
    "apps/app/e2e/specs/a.mjs",
    "ui/artifact-sandbox/src/main.ts",
    "skills/shared/answer.rules/prompt/v2.md",
    "Cargo.lock",
    "Cargo.toml",
    "rust-toolchain.toml",
    ".cargo/config.toml",
    ".github/workflows/ci.yml",
    "scripts/ci/affected.mjs",
  ]) {
    assert.equal(affects([f], dirs), true, f);
  }
});

test("docs, other workflows and the iPhone app are not", () => {
  const dirs = crateDirs(metadata, "app");
  for (const f of ["docs/adr/0001.md", "CHANGELOG.md", ".github/workflows/vulkan.yml", "apps/ios/App.swift", "scripts/release/x.mjs"]) {
    assert.equal(affects([f], dirs), false, f);
  }
  assert.equal(affects([], dirs), false);
});

test("one relevant file among irrelevant ones is enough", () => {
  assert.equal(affects(["docs/a.md", "crates/core/src/lib.rs"], crateDirs(metadata, "app")), true);
});

test("an unknown package is an error, not an empty answer", () => {
  assert.throws(() => crateDirs(metadata, "nope"), /no workspace package named nope/);
});

test("an unknown target is an error", () => {
  assert.throws(() => watched(metadata, "nope"), /unknown target nope/);
});

test("run on this repository, the app, the iPhone core and the docs are told apart", () => {
  const top = execFileSync("git", ["rev-parse", "--show-toplevel"], { encoding: "utf8" }).trim();
  const real = JSON.parse(
    execFileSync("cargo", ["metadata", "--no-deps", "--format-version", "1"], {
      cwd: top,
      encoding: "utf8",
      maxBuffer: 64 * 1024 * 1024,
    }),
  );
  const desktop = watched(real, "desktop");
  const ios = watched(real, "ios");
  assert.ok(desktop.includes("apps/desktop/") && desktop.includes("crates/dn-core/"));
  assert.ok(ios.includes("crates/dn-mobile/") && ios.includes("crates/dn-core/") && ios.includes("apps/ios/"));
  assert.equal(affects(["apps/desktop/ui/src/App.tsx"], desktop), true);
  assert.equal(affects(["apps/desktop/ui/src/App.tsx"], ios), false);
  assert.equal(affects(["apps/ios/Demios/App.swift"], ios), true);
  assert.equal(affects(["apps/ios/Demios/App.swift"], desktop), false);
  assert.equal(affects(["crates/dn-core/src/lib.rs"], ios), true);
  assert.equal(affects(["crates/dn-core/src/lib.rs"], desktop), true);
  assert.equal(affects(["crates/dn-memory/src/lib.rs"], ios), false);
  assert.equal(affects(["commercial/crates/dn-node/src/lib.rs"], desktop), true);
  assert.equal(affects(["evals/model-check/cases.json"], desktop), true);
  assert.equal(affects(["docs/README.md"], desktop), false);
  assert.equal(affects(["docs/README.md"], ios), false);
});
