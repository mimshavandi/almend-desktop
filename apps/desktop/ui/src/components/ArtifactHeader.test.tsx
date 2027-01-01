// Design System ArtifactHeader: the bar's "…" menu, Back to latest lives in
// the sandbox view (its own tests), the shortcuts and what is announced.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { ArtifactDetail, ArtifactVersionView } from "../ipc/types";
import { artifactMenuEntries, artifactMenuLabel, permissionStatus } from "./ArtifactMenu";
import { ArtifactPane, frameKeyAction, frameKeyGate, versionKey } from "./ArtifactPane";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

type FrameKey = { key: string; ctrl: boolean; meta: boolean; alt: boolean; shift: boolean };
const view = vi.hoisted(() => ({
  shown: [] as number[],
  barSlot: null as HTMLElement | null,
  /** The frame's key reports, as the sandbox passes them to the pane. */
  onKey: null as ((k: FrameKey) => void) | null,
}));

vi.mock("@dn-artifacts", () => ({
  ArtifactView: class {
    readonly barSlot = document.createElement("div");
    readonly noticeSlot = document.createElement("div");
    private a: { versions: { n: number }[] } | null = null;
    constructor(
      el: HTMLElement,
      private opts: { onShow?: (a: unknown, v: unknown) => void; onKey?: (k: FrameKey) => void },
    ) {
      el.append(this.barSlot, this.noticeSlot);
      view.barSlot = this.barSlot;
      view.onKey = opts.onKey ?? null;
    }
    setArtifact(a: { versions: { n: number }[] }) {
      this.a = a;
      return this.showVersion(a.versions[a.versions.length - 1]!.n);
    }
    showVersion(n: number) {
      view.shown.push(n);
      this.opts.onShow?.(this.a, this.a?.versions.find((v) => v.n === n));
      return Promise.resolve();
    }
    reload() {
      return Promise.resolve();
    }
    destroy() {}
  },
  versionLabel: (v: { n: number; author: string }) => `v${v.n} · ${v.author === "user" ? "you" : "model"}`,
}));

Element.prototype.hasPointerCapture ??= () => false;
Element.prototype.releasePointerCapture ??= () => {};
Element.prototype.scrollIntoView ??= () => {};

afterEach(() => {
  cleanup();
  view.shown = [];
});

const version = (n: number, author: "model" | "user" = "model", parent_n: number | null = n > 1 ? n - 1 : null): ArtifactVersionView =>
  ({ n, author, parent_n, content: `<p>${n}</p>`, created_at: "2026-12-19T13:52:00Z", model: author === "model" ? "local:gpt-oss-20b" : null, capabilities: [] }) as unknown as ArtifactVersionView;

const detail = (versions: ArtifactVersionView[]): ArtifactDetail => ({
  id: "a1",
  conversation_id: "c1",
  artifact_type: { kind: "react" },
  title: "Pomodoro timer",
  versions,
});

const base = {
  versionLabel: (v: ArtifactVersionView) => `v${v.n}`,
  madeBy: (v: ArtifactVersionView) => (v.author === "model" ? "gpt-oss 20B" : null),
  onShow: () => {},
  onRestore: () => {},
  permissions: null,
  onOpenPermissions: () => {},
};

describe("the artifact menu's entries", () => {
  const labels = (e: ReturnType<typeof artifactMenuEntries>) =>
    e.map((x) => (x.kind === "separator" ? "—" : x.kind === "item" ? `${x.label}${x.disabled !== undefined ? ` (${x.disabled})` : ""}` : x.kind === "radio" ? x.groupLabel : x.label));

  it("on the latest version: About, Versions, Next disabled, Previous, and no Restore", () => {
    const e = artifactMenuEntries({ ...base, detail: detail([version(1), version(2), version(3)]), shown: 3 });
    expect(labels(e)).toEqual(["About this artifact", "—", "Versions", "Next version (This is the latest)", "Previous version"]);
    const about = e[0];
    expect(about?.kind === "info" && about.lines).toEqual(["React · v3 of 3", "AI-generated · Made by gpt-oss 20B", "v3"]);
    const versions = e[2];
    expect(versions?.kind === "choice" && versions.options.map((o) => o.label)).toEqual(["v3", "v2", "v1"]);
  });

  it("on an older version: Restore, and Previous disabled at the first", () => {
    const e = artifactMenuEntries({ ...base, detail: detail([version(1), version(2)]), shown: 1 });
    expect(labels(e)).toEqual(["About this artifact", "—", "Versions", "Next version", "Previous version (This is the first)", "Restore v1"]);
  });

  it("leaves the model out of About for the person's own restore", () => {
    const e = artifactMenuEntries({ ...base, detail: detail([version(1), version(2, "user", 1)]), shown: 2 });
    const about = e[0];
    expect(about?.kind === "info" && about.lines).toEqual(["React · v2 of 2", "v2"]);
  });

  it("adds Permissions… with what is waiting or allowed", () => {
    const e = artifactMenuEntries({ ...base, detail: detail([version(1)]), shown: 1, permissions: { waiting: 0, allowed: ["Storage"] } });
    expect(labels(e).slice(-2)).toEqual(["—", "Permissions…"]);
    expect(permissionStatus({ waiting: 1, allowed: ["Storage"] })).toBe("1 waiting");
    expect(permissionStatus({ waiting: 0, allowed: ["Storage"] })).toBe("Storage allowed");
    expect(permissionStatus({ waiting: 0, allowed: ["Storage", "Model"] })).toBe("2 allowed");
    expect(permissionStatus({ waiting: 0, allowed: [] })).toBe("Nothing allowed");
  });

  it("names the trigger with the title, and a waiting permission", () => {
    expect(artifactMenuLabel("Pomodoro timer", false)).toBe("Artifact options for “Pomodoro timer”");
    expect(artifactMenuLabel("Pomodoro timer", true)).toBe("Artifact options for “Pomodoro timer”, a permission is waiting");
  });
});

describe("version shortcuts", () => {
  const k = (key: string, m: { ctrl?: boolean; meta?: boolean; alt?: boolean; shift?: boolean }) => ({
    key,
    ctrl: m.ctrl ?? false,
    meta: m.meta ?? false,
    alt: m.alt ?? false,
    shift: m.shift ?? false,
  });

  it("are ⌥⌘← and ⌥⌘→ on macOS, Ctrl+Alt+← and → elsewhere", () => {
    expect(versionKey(k("ArrowLeft", { meta: true, alt: true }), true)).toBe("prev");
    expect(versionKey(k("ArrowRight", { meta: true, alt: true }), true)).toBe("next");
    expect(versionKey(k("ArrowLeft", { ctrl: true, alt: true }), true)).toBeNull();
    expect(versionKey(k("ArrowLeft", { ctrl: true, alt: true }), false)).toBe("prev");
    expect(versionKey(k("ArrowRight", { ctrl: true, alt: true }), false)).toBe("next");
    expect(versionKey(k("ArrowLeft", { meta: true, alt: true }), false)).toBeNull();
    expect(versionKey(k("ArrowLeft", { meta: true, alt: true, shift: true }), true)).toBeNull();
    expect(versionKey(k("ArrowLeft", { meta: true }), true)).toBeNull();
  });

  it("work from inside the frame too, rate-limited like the app shortcuts", () => {
    expect(frameKeyAction(k("ArrowLeft", { meta: true, alt: true }), true)).toBe("prev");
    let t = 0;
    const gate = frameKeyGate(() => t);
    expect(gate(k("ArrowRight", { meta: true, alt: true }), true)).toBe("next");
    t = 100;
    expect(gate(k("ArrowRight", { meta: true, alt: true }), true)).toBeNull();
    t = 700;
    expect(gate(k("ArrowRight", { meta: true, alt: true }), true)).toBe("next");
  });
});

describe("the artifact pane's header", () => {
  const paneProps = (d: ArtifactDetail) => ({
    api: {} as Api,
    artifacts: [{ id: d.id, conversation_id: d.conversation_id, artifact_type: d.artifact_type, title: d.title }] as never,
    openTabs: [d.id],
    onCloseTab: () => {},
    detail: d,
    frameUrl: "http://localhost:4175/frame/",
    onOpen: () => {},
    onRestore: vi.fn(),
    onFix: () => {},
    modelName: () => "gpt-oss 20B",
    modelLine: () => null,
    onClose: () => {},
    onStale: () => {},
  });
  const show = (d: ArtifactDetail, over: Partial<ReturnType<typeof paneProps>> = {}) => {
    const props = { ...paneProps(d), ...over };
    render(
      <TooltipProvider>
        <ToastProvider>
          <ArtifactPane {...props} />
        </ToastProvider>
      </TooltipProvider>,
    );
    return props;
  };
  const openMenu = async () => {
    const trigger = await screen.findByRole("button", { name: "Artifact options for “Pomodoro timer”" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    return { trigger, menu: await screen.findByRole("menu") };
  };

  it("draws the “…” menu in the view's bar, with About first", async () => {
    show(detail([version(1), version(2)]));
    const { menu } = await openMenu();
    expect(within(view.barSlot!).getByTestId("artifact-menu")).toBeTruthy();
    const about = within(menu).getByRole("group", { name: "About this artifact" });
    expect(about.textContent).toBe("React · v2 of 2AI-generated · Made by gpt-oss 20Bv2 · model");
    expect(within(menu).getByRole("menuitem", { name: /Next version/ }).getAttribute("aria-disabled")).toBe("true");
  });

  it("shows a version chosen in Versions, and says so", async () => {
    show(detail([version(1), version(2)]));
    await openMenu();
    const sub = screen.getByRole("menuitem", { name: /^Versions/ });
    sub.focus();
    fireEvent.keyDown(sub, { key: "ArrowRight" });
    fireEvent.click(await screen.findByRole("menuitemradio", { name: "v1 · model" }));
    await waitFor(() => expect(view.shown.at(-1)).toBe(1));
    expect(screen.getByTestId("artifact-version-announce").textContent).toBe("Showing v1 of 2");
  });

  it("names the shown version on the pane's host, as the Versions list does", async () => {
    show(detail([version(1), version(2)]));
    await openMenu();
    expect(screen.getByTestId("artifact-host").getAttribute("data-version-label")).toBe("v2 · model");
  });

  it("Esc closes the menu, not the pane, and puts focus back on the “…”", async () => {
    const onClose = vi.fn();
    show(detail([version(1)]), { onClose });
    const { trigger, menu } = await openMenu();
    fireEvent.keyDown(menu, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(document.activeElement).toBe(trigger);
    expect(onClose).not.toHaveBeenCalled();
    // Esc on the pane itself still closes it.
    fireEvent.keyDown(trigger, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("steps through versions with the shortcuts while focus is in the pane", async () => {
    show(detail([version(1), version(2), version(3)]));
    await screen.findByTestId("artifact-menu");
    const pane = screen.getByRole("complementary", { name: "Artifacts" });
    const mac = navigator.platform.toLowerCase().includes("mac");
    const back = { key: "ArrowLeft", altKey: true, ...(mac ? { metaKey: true } : { ctrlKey: true }) };
    act(() => void fireEvent.keyDown(pane, back));
    await waitFor(() => expect(view.shown.at(-1)).toBe(2));
    act(() => void fireEvent.keyDown(pane, back));
    await waitFor(() => expect(view.shown.at(-1)).toBe(1));
    // At the first version there is nothing before it.
    const count = view.shown.length;
    act(() => void fireEvent.keyDown(pane, back));
    expect(view.shown.length).toBe(count);
    expect(screen.getByTestId("artifact-version-announce").textContent).toBe("Showing v1 of 3");
  });

  // The artifact's own code can send key reports from the frame (rate-limited to one step a
  // half second). They may step versions, but never under an open menu or dialog, and the live
  // region never speaks for them.
  const mac = navigator.platform.toLowerCase().includes("mac");
  const frameBack = (): FrameKey => ({ key: "ArrowLeft", alt: true, shift: false, meta: mac, ctrl: !mac });

  it("a forged frame step can't change the version under the open menu, so Restore keeps its version", async () => {
    const props = show(detail([version(1), version(2), version(3)]));
    await screen.findByTestId("artifact-menu");
    const pane = screen.getByRole("complementary", { name: "Artifacts" });
    act(() => void fireEvent.keyDown(pane, { key: "ArrowLeft", altKey: true, ...(mac ? { metaKey: true } : { ctrlKey: true }) }));
    await waitFor(() => expect(view.shown.at(-1)).toBe(2));
    await openMenu();
    const count = view.shown.length;
    act(() => view.onKey?.(frameBack()));
    expect(view.shown.length).toBe(count);
    fireEvent.click(screen.getByRole("menuitem", { name: "Restore v2" }));
    expect(props.onRestore).toHaveBeenCalledWith("a1", 2);
  });

  it("a forged frame step can't change the version while a dialog (Permissions) is open", async () => {
    show(detail([version(1), version(2)]));
    await screen.findByTestId("artifact-menu");
    const dialog = document.createElement("div");
    dialog.setAttribute("role", "dialog");
    document.body.append(dialog);
    const count = view.shown.length;
    act(() => view.onKey?.(frameBack()));
    expect(view.shown.length).toBe(count);
    dialog.remove();
  });

  it("a frame step with nothing open changes the version but isn't announced", async () => {
    show(detail([version(1), version(2)]));
    await screen.findByTestId("artifact-menu");
    act(() => view.onKey?.(frameBack()));
    await waitFor(() => expect(view.shown.at(-1)).toBe(1));
    expect(screen.getByTestId("artifact-version-announce").textContent).toBe("");
  });

  it("restores an older version from the menu", async () => {
    const props = show(detail([version(1), version(2)]));
    await screen.findByTestId("artifact-menu");
    await act(async () => {
      fireEvent.keyDown(screen.getByRole("complementary", { name: "Artifacts" }), {
        key: "ArrowLeft",
        altKey: true,
        ...(navigator.platform.toLowerCase().includes("mac") ? { metaKey: true } : { ctrlKey: true }),
      });
    });
    await openMenu();
    fireEvent.click(screen.getByRole("menuitem", { name: /^Restore v\d+$/ }));
    expect(props.onRestore).toHaveBeenCalledWith("a1", 1);
  });
});

describe("the badge on a narrow window", () => {
  // jsdom applies no media queries: read the stylesheet. Where the pane covers the chat, the
  // badge keeps its icon and its name for screen readers, and the title keeps the room.
  const css = readFileSync(join(dirname(new URL(import.meta.url).pathname), "..", "styles.css"), "utf8");
  it("shrinks to its icon under 1024 px", () => {
    const start = css.indexOf("@media (max-width: 1023px) {");
    const block = css.slice(start, css.indexOf("\n}\n", start));
    expect(block).toContain(".artifacts .dn-av-ai-text {");
  });
});
