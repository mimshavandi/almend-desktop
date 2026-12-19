// The app repairing an artifact's error on its own (autoRepair.ts) through the pane: when it
// sends, when it waits, and when it stops. The view is a stand-in that hands over its options.
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { ArtifactDetail } from "../ipc/types";

type Opts = { onIssues: (r: unknown) => void; onFix: (r: unknown) => void };
const views: { opts: Opts }[] = [];
vi.mock("@dn-artifacts", () => ({
  ArtifactView: class {
    opts: Opts;
    constructor(_host: unknown, opts: Opts) {
      this.opts = opts;
      views.push(this);
    }
    setArtifact() {
      return Promise.resolve();
    }
    destroy() {}
  },
}));

import { ArtifactPane } from "./ArtifactPane";

afterEach(cleanup);
beforeEach(() => {
  views.length = 0;
});

const detail = (n: number, content: string): ArtifactDetail =>
  ({
    id: "a1",
    title: "T",
    artifact_type: { kind: "mermaid" },
    versions: Array.from({ length: n }, (_, i) => ({ n: i + 1, content: i + 1 === n ? content : `old${i}`, author: "model", model: null, capabilities: [] })),
  }) as unknown as ArtifactDetail;

const props = {
  api: {} as Api,
  artifacts: [{ id: "a1", title: "T", artifact_type: { kind: "mermaid" } }] as never,
  frameUrl: "http://localhost:4175/frame/",
  onOpen: () => {},
  onRestore: () => {},
  modelName: (r: string) => r,
  modelLine: () => null,
  onClose: () => {},
  onStale: () => {},
};

/** What the view reports for a version: `promptFor` stamps the automatic count on the message. */
const report = (version: number, content: string, message: string) => ({
  artifactId: "a1",
  version,
  issues: [{ kind: "render", message }],
  content,
  prompt: "manual prompt",
  promptFor: (m: { auto?: { n: number; of: number } }) => `prompt auto=${m.auto ? `${m.auto.n}/${m.auto.of}` : "no"}`,
});

async function mount(extra: Record<string, unknown> = {}) {
  const onFix = vi.fn();
  const r = render(<ArtifactPane {...props} detail={detail(1, "c1")} onFix={onFix} {...extra} />);
  await vi.waitFor(() => expect(views.length).toBe(1));
  const view = () => views[0]!.opts;
  return { onFix, r, view };
}

describe("automatic repair", () => {
  it("repairs the newest version's error once, counting it", async () => {
    const { onFix, view } = await mount();
    act(() => view().onIssues(report(1, "c1", "Mermaid error: line 1")));
    expect(onFix).toHaveBeenCalledTimes(1);
    expect(onFix).toHaveBeenCalledWith("prompt auto=1/2");
  });

  it("leaves an older version's error to the person", async () => {
    const onFix = vi.fn();
    render(<ArtifactPane {...props} detail={detail(2, "c2")} onFix={onFix} />);
    await vi.waitFor(() => expect(views.length).toBe(1));
    act(() => views[0]!.opts.onIssues(report(1, "old0", "boom")));
    expect(onFix).not.toHaveBeenCalled();
  });

  it("waits while the model is answering, then repairs", async () => {
    const { onFix, view, r } = await mount({ busy: true });
    act(() => view().onIssues(report(1, "c1", "boom")));
    expect(onFix).not.toHaveBeenCalled();
    r.rerender(<ArtifactPane {...props} detail={detail(1, "c1")} onFix={onFix} busy={false} />);
    expect(onFix).toHaveBeenCalledTimes(1);
  });

  it("stops when the same error comes back, and says so", async () => {
    const { onFix, view, r } = await mount();
    act(() => view().onIssues(report(1, "c1", "No diagram type detected at line 3")));
    r.rerender(<ArtifactPane {...props} detail={detail(2, "c2")} onFix={onFix} />);
    act(() => view().onIssues(report(2, "c2", "No diagram type detected at line 4")));
    expect(onFix).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("artifacts-repair-stopped").textContent).toMatch(/same error came back/);
    expect(screen.getByTestId("artifacts-repair-stopped").textContent).toMatch(/Ask to fix/);
  });

  it("stops when the repair changed nothing", async () => {
    const { onFix, view, r } = await mount();
    act(() => view().onIssues(report(1, "c1", "first error")));
    r.rerender(<ArtifactPane {...props} detail={detail(2, "c1")} onFix={onFix} />);
    act(() => view().onIssues(report(2, "c1", "another error")));
    expect(onFix).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("artifacts-repair-stopped").textContent).toMatch(/changed nothing/);
  });

  it("makes at most two repairs of different errors, then stops", async () => {
    const { onFix, view, r } = await mount();
    act(() => view().onIssues(report(1, "c1", "error one")));
    r.rerender(<ArtifactPane {...props} detail={detail(2, "c2")} onFix={onFix} />);
    act(() => view().onIssues(report(2, "c2", "error two")));
    r.rerender(<ArtifactPane {...props} detail={detail(3, "c3")} onFix={onFix} />);
    act(() => view().onIssues(report(3, "c3", "error three")));
    expect(onFix.mock.calls.map((c) => c[0])).toEqual(["prompt auto=1/2", "prompt auto=2/2"]);
    expect(screen.getByTestId("artifacts-repair-stopped").textContent).toMatch(/Tried 2 repairs/);
  });

  it("starts a fresh chain when the person asks to fix, or says something", async () => {
    const { onFix, view, r } = await mount();
    act(() => view().onIssues(report(1, "c1", "error one")));
    r.rerender(<ArtifactPane {...props} detail={detail(2, "c2")} onFix={onFix} />);
    act(() => view().onIssues(report(2, "c2", "error one")));
    expect(screen.getByTestId("artifacts-repair-stopped")).toBeTruthy();
    act(() => view().onFix(report(2, "c2", "error one")));
    expect(onFix).toHaveBeenLastCalledWith("manual prompt");
    expect(screen.queryByTestId("artifacts-repair-stopped")).toBeNull();
    r.rerender(<ArtifactPane {...props} detail={detail(3, "c3")} onFix={onFix} repairEpoch={1} />);
    act(() => view().onIssues(report(3, "c3", "error one")));
    expect(onFix).toHaveBeenLastCalledWith("prompt auto=1/2");
  });
});
