import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import { ArtifactPane, NO_ARTIFACT_TOOLS, askedCapabilities, sha256Hex } from "./ArtifactPane";

afterEach(cleanup);

const props = {
  api: {} as Api,
  artifacts: [],
  detail: null,
  frameUrl: "http://localhost:4175/frame/",
  onOpen: () => {},
  onRestore: () => {},
  onFix: () => {},
  modelName: (r: string) => r,
  modelLine: () => null,
  onClose: () => {},
  onStale: () => {},
};

describe("sha256Hex", () => {
  // The same as the bridge's `content_hash` in Rust, which refuses a copy from before a removal.
  it("matches the bridge's content hash", async () => {
    expect(await sha256Hex("abc")).toBe("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
  });
});

describe("ArtifactPane", () => {
  it("says when the chat model can't make artifacts", () => {
    render(<ArtifactPane {...props} notice={NO_ARTIFACT_TOOLS} />);
    expect(screen.getByTestId("artifacts-notice").textContent).toContain(
      "This model can't make artifacts: it doesn't support tool calls.",
    );
  });

  it("shows no notice for a model with tool calling", () => {
    render(<ArtifactPane {...props} notice={null} />);
    expect(screen.queryByTestId("artifacts-notice")).toBeNull();
  });
});

describe("askedCapabilities", () => {
  const all = ["storage", "model", "files.open", "files.save", "network", "other"];
  it("offers the file items everywhere but the Windows artifact webview", () => {
    expect(askedCapabilities(all, false)).toEqual(["storage", "model", "files.open", "files.save"]);
    expect(askedCapabilities(all, true)).toEqual(["storage", "model"]);
  });
});
