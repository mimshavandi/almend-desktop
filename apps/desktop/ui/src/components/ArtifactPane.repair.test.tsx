// The app repairing an artifact's error on its own (autoRepair.ts) through the pane: when it
// sends, when it waits, and when it stops. The view is a stand-in that hands over its options.
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { ArtifactDetail } from "../ipc/types";

type Opts = { onIssues: (r: unknown) => void; onFix: (r: unknown) => void };
const views: { opts: Opts }[] = [];
const repairReact = vi.fn();
// A rejection is made outside the spy, which would leave its own copy of it unhandled.
let refuse: Error | null = null;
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
  repairReact: (...a: unknown[]) => (refuse !== null ? Promise.reject(refuse) : repairReact(...a)),
}));

import { ArtifactPane } from "./ArtifactPane";
import { autoRepairs, liveVersions } from "../autoRepair";

afterEach(cleanup);
beforeEach(() => {
  views.length = 0;
  autoRepairs.reset();
  liveVersions.clear();
});

const detail = (n: number, content: string, id = "a1", chat = "chat1"): ArtifactDetail =>
  ({
    id,
    conversation_id: chat,
    title: "T",
    artifact_type: { kind: "mermaid" },
    versions: Array.from({ length: n }, (_, i) => ({ n: i + 1, content: i + 1 === n ? content : `old${i}`, author: "model", model: null, capabilities: [] })),
  }) as unknown as ArtifactDetail;

const props = {
  api: {} as Api,
  artifacts: [{ id: "a1", title: "T", artifact_type: { kind: "mermaid" } }] as never,
  openTabs: ["a1"],
  onCloseTab: () => {},
  frameUrl: "http://localhost:4175/frame/",
  onOpen: () => {},
  onRestore: () => {},
  modelName: (r: string) => r,
  modelLine: () => null,
  onClose: () => {},
  onStale: () => {},
  chatId: "chat1",
};

/** What the view reports for a version: `promptFor` stamps the automatic count on the message. */
const report = (version: number, content: string, message: string, artifactId = "a1") => ({
  artifactId,
  version,
  issues: [{ kind: "render", message }],
  content,
  prompt: "manual prompt",
  promptFor: (m: { auto?: { n: number; of: number } }) => `prompt auto=${m.auto ? `${m.auto.n}/${m.auto.of}` : "no"}`,
});

/** The model made these versions in this session (the app saw `artifact_changed`). */
const made = (id: string, ...versions: number[]) => versions.forEach((n) => liveVersions.note(id, n));

async function mount(d: ArtifactDetail = detail(1, "c1"), extra: Record<string, unknown> = {}) {
  const onFix = vi.fn();
  const r = render(<ArtifactPane {...props} detail={d} onFix={onFix} {...extra} />);
  await vi.waitFor(() => expect(views.length).toBeGreaterThan(0));
  const view = () => views[views.length - 1]!.opts;
  return { onFix, r, view };
}
const again = (r: ReturnType<typeof render>, onFix: () => void, d: ArtifactDetail, extra: Record<string, unknown> = {}) =>
  r.rerender(<ArtifactPane {...props} detail={d} onFix={onFix} {...extra} />);

describe("automatic repair", () => {
  it("repairs the newest version's error once, counting it", async () => {
    made("a1", 1);
    const { onFix, view } = await mount();
    act(() => view().onIssues(report(1, "c1", "Mermaid error: line 1")));
    expect(onFix).toHaveBeenCalledTimes(1);
    expect(onFix).toHaveBeenCalledWith("prompt auto=1/2");
  });

  it("never repairs an old artifact on its own (not made by the model in this session)", async () => {
    const { onFix, view } = await mount();
    act(() => view().onIssues(report(1, "c1", "boom")));
    expect(onFix).not.toHaveBeenCalled();
    expect(screen.queryByTestId("artifacts-repair-stopped")).toBeNull();
  });

  it("never repairs a version the model made long ago", async () => {
    liveVersions.note("a1", 1, Date.now() - 6 * 60_000);
    const { onFix, view } = await mount();
    act(() => view().onIssues(report(1, "c1", "boom")));
    expect(onFix).not.toHaveBeenCalled();
  });

  it("leaves a version that asks for a permission to the person (its error may be a refusal awaiting Allow)", async () => {
    made("a1", 1);
    const d = detail(1, "c1");
    (d.versions[0] as { capabilities: string[] }).capabilities = ["model"];
    const { onFix, view } = await mount(d);
    act(() => view().onIssues(report(1, "c1", 'dn-model {"ask":"not_allowed"}')));
    expect(onFix).not.toHaveBeenCalled();
  });

  it("refuses an artifact of another chat", async () => {
    made("a1", 1);
    const { onFix, view } = await mount(detail(1, "c1", "a1", "other-chat"));
    act(() => view().onIssues(report(1, "c1", "boom")));
    expect(onFix).not.toHaveBeenCalled();
  });

  it("leaves an older version's error to the person", async () => {
    made("a1", 1, 2);
    const { onFix, view } = await mount(detail(2, "c2"));
    act(() => view().onIssues(report(1, "old0", "boom")));
    expect(onFix).not.toHaveBeenCalled();
  });

  it("waits while the model is answering, then repairs", async () => {
    made("a1", 1);
    const { onFix, view, r } = await mount(detail(1, "c1"), { busy: true });
    act(() => view().onIssues(report(1, "c1", "boom")));
    expect(onFix).not.toHaveBeenCalled();
    again(r, onFix, detail(1, "c1"), { busy: false });
    expect(onFix).toHaveBeenCalledTimes(1);
  });

  it("stops when the same error comes back, and says so", async () => {
    made("a1", 1, 2);
    const { onFix, view, r } = await mount();
    act(() => view().onIssues(report(1, "c1", "No diagram type detected at line 3")));
    again(r, onFix, detail(2, "c2"));
    act(() => view().onIssues(report(2, "c2", "No diagram type detected at line 4")));
    expect(onFix).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("artifacts-repair-stopped").textContent).toMatch(/same error came back/);
    expect(screen.getByTestId("artifacts-repair-stopped").textContent).toMatch(/Ask to fix/);
  });

  it("stops when the repair changed nothing", async () => {
    made("a1", 1, 2);
    const { onFix, view, r } = await mount();
    act(() => view().onIssues(report(1, "c1", "first error")));
    again(r, onFix, detail(2, "c1"));
    act(() => view().onIssues(report(2, "c1", "another error")));
    expect(onFix).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("artifacts-repair-stopped").textContent).toMatch(/changed nothing/);
  });

  it("does not call a reload of the same version a repair that changed nothing", async () => {
    made("a1", 1);
    const { onFix, view } = await mount();
    act(() => view().onIssues(report(1, "c1", "boom")));
    act(() => view().onIssues(report(1, "c1", "boom")));
    expect(onFix).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("artifacts-repair-stopped")).toBeNull();
  });

  it("makes at most two repairs of different errors, then stops", async () => {
    made("a1", 1, 2, 3);
    const { onFix, view, r } = await mount();
    act(() => view().onIssues(report(1, "c1", "error one")));
    again(r, onFix, detail(2, "c2"));
    act(() => view().onIssues(report(2, "c2", "error two")));
    again(r, onFix, detail(3, "c3"));
    act(() => view().onIssues(report(3, "c3", "error three")));
    expect(onFix.mock.calls.map((c) => c[0])).toEqual(["prompt auto=1/2", "prompt auto=2/2"]);
    expect(screen.getByTestId("artifacts-repair-stopped").textContent).toMatch(/Tried 2 repairs/);
  });

  it("makes at most two repairs across two artifacts between the person's messages", async () => {
    made("a1", 1);
    made("a2", 1);
    made("a3", 1);
    const { onFix, view, r } = await mount();
    act(() => view().onIssues(report(1, "x", "one")));
    again(r, onFix, detail(1, "y", "a2"));
    act(() => view().onIssues(report(1, "y", "two", "a2")));
    again(r, onFix, detail(1, "z", "a3"));
    act(() => view().onIssues(report(1, "z", "three", "a3")));
    expect(onFix).toHaveBeenCalledTimes(2);
    expect(screen.getByTestId("artifacts-repair-stopped").textContent).toMatch(/since your last message/);
  });

  it("does not give a fresh count when the pane is closed and opened again", async () => {
    made("a1", 1, 2, 3);
    const first = await mount();
    act(() => first.view().onIssues(report(1, "c1", "error one")));
    first.r.unmount();
    views.length = 0;
    const second = await mount(detail(2, "c2"));
    act(() => second.view().onIssues(report(2, "c2", "error two")));
    cleanup();
    views.length = 0;
    const third = await mount(detail(3, "c3"));
    act(() => third.view().onIssues(report(3, "c3", "error three")));
    // Two repairs in all, whatever the pane did in between.
    expect(first.onFix.mock.calls.length + second.onFix.mock.calls.length + third.onFix.mock.calls.length).toBe(2);
  });

  it("starts fresh when the person asks to fix, or says something", async () => {
    made("a1", 1, 2, 3);
    const { onFix, view, r } = await mount();
    act(() => view().onIssues(report(1, "c1", "error one")));
    again(r, onFix, detail(2, "c2"));
    act(() => view().onIssues(report(2, "c2", "error one")));
    expect(screen.getByTestId("artifacts-repair-stopped")).toBeTruthy();
    act(() => view().onFix(report(2, "c2", "error one")));
    expect(onFix).toHaveBeenLastCalledWith("manual prompt");
    expect(screen.queryByTestId("artifacts-repair-stopped")).toBeNull();
    autoRepairs.reset(); // what the app does when the person sends a message
    again(r, onFix, detail(3, "c3"));
    act(() => view().onIssues(report(3, "c3", "error one")));
    expect(onFix).toHaveBeenLastCalledWith("prompt auto=1/2");
  });
});

describe("the app's repair of the lines a React error names", () => {
  const react = (n: number, content: string): ArtifactDetail => {
    const d = detail(n, content);
    (d as { artifact_type: { kind: string } }).artifact_type = { kind: "react" };
    return d;
  };
  const err = (version: number, content: string, message = "React artifact has a syntax error") => ({
    ...report(version, content, message),
    issues: [{ kind: "error", message, detail: "Unexpected token (3:17)" }],
  });
  const wired = () => ({ askRepair: vi.fn(async () => "x"), saveRepair: vi.fn(async () => {}) });

  beforeEach(() => {
    repairReact.mockReset();
    refuse = null;
  });

  it("repairs through the tool-free turn, not the chat's tool loop, and counts it", async () => {
    made("a1", 1);
    repairReact.mockResolvedValue({ fixed: true, tries: 1 });
    const w = wired();
    const { onFix, view } = await mount(react(1, "c1"), w);
    act(() => view().onIssues(err(1, "c1")));
    await vi.waitFor(() => expect(repairReact).toHaveBeenCalledTimes(1));
    expect(repairReact.mock.calls[0]!.slice(0, 3)).toEqual([1, "c1", "Unexpected token (3:17)"]);
    expect(onFix).not.toHaveBeenCalled();
    // The model and the save it is given are the pane's: the save is bound to the artifact.
    const deps = repairReact.mock.calls[0]![3] as {
      ask: (f: number, t: number, e: string, l: string | undefined) => Promise<string | null>;
      save: (b: number, f: number, t: number, o: string, n: string) => Promise<void>;
      more: () => boolean;
    };
    // Both go to the artifact's own chat, whatever chat is open.
    await deps.ask(2, 3, "err", undefined);
    expect(w.askRepair).toHaveBeenCalledWith("a1", "chat1", 1, 2, 3, "err", undefined);
    await deps.save(1, 2, 3, "old", "new");
    expect(w.saveRepair).toHaveBeenCalledWith("a1", "chat1", 1, 2, 3, "old", "new");
    // The widened retry spends the same two turns the app allows itself: one was the first try.
    expect(deps.more()).toBe(true);
    expect(deps.more()).toBe(false);
  });

  it("a repair that fails shows why and sends no second, tool-using, attempt", async () => {
    made("a1", 1);
    repairReact.mockResolvedValue({ fixed: false, tries: 2, why: "Unexpected token" });
    const { onFix, view } = await mount(react(1, "c1"), wired());
    act(() => view().onIssues(err(1, "c1")));
    expect((await screen.findByTestId("artifacts-repair-stopped")).textContent).toContain("did not work");
    expect(onFix).not.toHaveBeenCalled();
  });

  it("a save that is refused (the page moved) is shown, and nothing else is sent", async () => {
    made("a1", 1);
    refuse = new Error("The page changed while it was being repaired, so the repair was dropped.");
    const { onFix, view } = await mount(react(1, "c1"), wired());
    act(() => view().onIssues(err(1, "c1")));
    expect((await screen.findByTestId("artifacts-repair-stopped")).textContent).toContain("dropped");
    expect(onFix).not.toHaveBeenCalled();
  });

  it("shares the limit of two with the other automatic repairs", async () => {
    made("a1", 1, 2, 3);
    repairReact.mockResolvedValue({ fixed: true, tries: 1 });
    const w = wired();
    const { onFix, r, view } = await mount(react(1, "c1"), w);
    act(() => view().onIssues(err(1, "c1", "error one")));
    again(r, onFix, react(2, "c2"), w);
    act(() => view().onIssues(err(2, "c2", "error two")));
    again(r, onFix, react(3, "c3"), w);
    act(() => view().onIssues(err(3, "c3", "error three")));
    await vi.waitFor(() => expect(repairReact).toHaveBeenCalledTimes(2));
    expect(onFix).not.toHaveBeenCalled();
    expect((await screen.findByTestId("artifacts-repair-stopped")).textContent).toMatch(/Tried 2|Already made 2/);
  });

  it("an error with no line to repair, or another kind of page, keeps today's path", async () => {
    made("a1", 1);
    const { onFix, view } = await mount(react(1, "c1"), wired());
    act(() => view().onIssues(report(1, "c1", "boom")));
    expect(onFix).toHaveBeenCalledWith("prompt auto=1/2");
    expect(repairReact).not.toHaveBeenCalled();
  });
});
