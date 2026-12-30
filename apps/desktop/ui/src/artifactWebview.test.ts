// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const calls: Array<{ bounds: { x: number; y: number; width: number; height: number } | null; done: () => void; fail: (e: unknown) => void }> = [];

vi.mock("@tauri-apps/api/core", () => ({ Channel: class { onmessage: unknown = null; } }));

vi.mock("./ipc/commands", () => ({
  api: {
    artifactChildOpen: vi.fn(() => Promise.resolve()),
    artifactChildBounds: vi.fn(
      (bounds: (typeof calls)[number]["bounds"]) =>
        new Promise<void>((resolve, reject) => {
          calls.push({ bounds, done: resolve, fail: reject });
        }),
    ),
    artifactChildClose: vi.fn(() => Promise.resolve()),
    artifactChildFocus: vi.fn(() => Promise.resolve()),
    artifactChildRender: vi.fn(() => Promise.resolve()),
  },
}));

import { ArtifactWebviewFrame } from "./artifactWebview";

const flush = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

describe("ArtifactWebviewFrame placement", () => {
  let rect = { left: 100, top: 140, right: 400, bottom: 800 };
  let frame: ArtifactWebviewFrame;

  beforeEach(() => {
    calls.length = 0;
    rect = { left: 100, top: 140, right: 400, bottom: 800 };
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      cb(0);
      return 0; // run at once; 0 so the watcher sees no frame pending
    });
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      return this.className === "dn-artifact-webview" ? ({ ...rect, width: rect.right - rect.left, height: rect.bottom - rect.top, x: rect.left, y: rect.top, toJSON: () => ({}) } as DOMRect) : new DOMRect(0, 0, 0, 0);
    });
    Object.defineProperty(window, "innerWidth", { value: 1280, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: 820, configurable: true });
    frame = new ArtifactWebviewFrame({} as never, document.body, {} as never);
  });

  afterEach(() => {
    frame.destroy();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("sends the next position only after the previous call has finished, in the order they happened", async () => {
    await flush();
    expect(calls.map((c) => c.bounds?.y)).toEqual([140]);

    // The layout moves while the first call is still running: nothing is sent yet.
    rect = { left: 100, top: 112, right: 400, bottom: 800 };
    window.dispatchEvent(new Event("resize"));
    rect = { left: 100, top: 140, right: 400, bottom: 800 };
    window.dispatchEvent(new Event("resize"));
    await flush();
    expect(calls.length).toBe(1);

    calls[0]!.done();
    await flush();
    expect(calls.map((c) => c.bounds?.y)).toEqual([140, 112]);
    calls[1]!.done();
    await flush();
    expect(calls.map((c) => c.bounds?.y)).toEqual([140, 112, 140]);
  });

  it("sends nothing queued once the frame is destroyed", async () => {
    await flush();
    rect = { left: 100, top: 112, right: 400, bottom: 800 };
    window.dispatchEvent(new Event("resize"));
    await flush();
    expect(calls.length).toBe(1);

    frame.destroy(); // the second position is queued behind the first call
    calls[0]!.done();
    await flush();
    expect(calls.map((c) => c.bounds?.y)).toEqual([140]);
  });

  it("sends a position again after a call failed", async () => {
    const err = vi.spyOn(console, "error").mockImplementation(() => {});
    await flush();
    calls[0]!.fail(new Error("webview gone"));
    await flush();
    expect(err).toHaveBeenCalled();

    window.dispatchEvent(new Event("resize"));
    await flush();
    expect(calls.map((c) => c.bounds?.y)).toEqual([140, 140]);
  });
});
