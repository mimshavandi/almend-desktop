import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import {
  ArtifactPane,
  MAX_HELD_CALLS,
  MAX_TABS,
  NO_ARTIFACT_TOOLS,
  appTheme,
  askedCapabilities,
  callUntilAnswered,
  wakeOnceOpen,
  sha256Hex,
  splitTabs,
  typeLabel,
} from "./ArtifactPane";

afterEach(cleanup);

const props = {
  api: {} as Api,
  artifacts: [],
  openTabs: [],
  onCloseTab: () => {},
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

describe("callUntilAnswered", () => {
  const wait = { Err: { code: "awaiting_answer", message: "Waiting" } };

  it("holds a call while the prompt is open and asks again after the answer", async () => {
    const replies = [wait, { Ok: "stored" }];
    const once = vi.fn(async () => replies.shift() as { Ok: string } | typeof wait);
    let answer = () => {};
    const nextAnswer = vi.fn(() => new Promise<void>((resolve) => (answer = resolve)));
    const done = callUntilAnswered(once, nextAnswer, () => 0, () => true);
    await Promise.resolve();
    await Promise.resolve();
    expect(once).toHaveBeenCalledTimes(1);
    expect(nextAnswer).toHaveBeenCalledTimes(1);
    answer();
    expect(await done).toEqual({ Ok: "stored" });
    expect(once).toHaveBeenCalledTimes(2);
  });

  it("refuses instead of holding when no prompt is open, and does not miss an answer given in flight", async () => {
    const nextAnswer = vi.fn(async () => {});
    const r = await callUntilAnswered(async () => wait, nextAnswer, () => 0, () => false);
    expect(r).toMatchObject({ Err: { code: "not_allowed" } });
    expect(nextAnswer).not.toHaveBeenCalled();
    let count = 0;
    const replies = [wait, { Ok: "x" }];
    const once = async () => {
      count += 1; // an answer lands while the first reply is on its way
      return replies.shift() as { Ok: string } | typeof wait;
    };
    expect(await callUntilAnswered(once, nextAnswer, () => count, () => true)).toEqual({ Ok: "x" });
    expect(nextAnswer).not.toHaveBeenCalled();
  });

  it("refuses at once once too many calls are held", async () => {
    // The pane's own rule: a call is held only while fewer than MAX_HELD_CALLS are waiting.
    const held = new Set<() => void>();
    const hold = () => new Promise<void>((resolve) => held.add(resolve));
    const canWait = () => held.size < MAX_HELD_CALLS;
    for (let i = 0; i < MAX_HELD_CALLS; i++) void callUntilAnswered(async () => wait, hold, () => 0, canWait);
    await new Promise((r) => setTimeout(r, 0));
    expect(held.size).toBe(MAX_HELD_CALLS);
    const extra = await callUntilAnswered(async () => wait, hold, () => 0, canWait);
    expect(extra).toMatchObject({ Err: { code: "not_allowed" } });
    expect(held.size).toBe(MAX_HELD_CALLS);
  });

  it("returns the host's refusal as it is, without waiting", async () => {
    const no = { Err: { code: "not_allowed", message: "Storage isn't allowed for this artifact" } };
    const nextAnswer = vi.fn(async () => {});
    expect(await callUntilAnswered(async () => no, nextAnswer, () => 0, () => true)).toEqual(no);
    expect(nextAnswer).not.toHaveBeenCalled();
  });
});

describe("wakeOnceOpen", () => {
  // #2004: Keep starts a new render and saves the answer. A held call woken before the new
  // render is open still finds the old one live, runs, and the new page is told "busy".
  it("wakes held calls only after the new render is open", async () => {
    let opened!: () => void;
    const log: string[] = [];
    wakeOnceOpen(new Promise<void>((r) => (opened = r)), () => log.push("wake"));
    await Promise.resolve();
    await Promise.resolve();
    expect(log).toEqual([]);
    opened();
    await vi.waitFor(() => expect(log).toEqual(["wake"]));
  });

  it("wakes them too when the render could not be opened, so none is held for good", async () => {
    const log: string[] = [];
    wakeOnceOpen(Promise.reject(new Error("stale")), () => log.push("wake"));
    await vi.waitFor(() => expect(log).toEqual(["wake"]));
  });
});

describe("typeLabel", () => {
  it("calls an svg artifact a drawing, never an image", () => {
    expect(typeLabel({ kind: "svg" })).toBe("Drawing (SVG)");
  });
});

describe("appTheme", () => {
  it("is the system's unless the app forces light or dark", () => {
    const root = document.createElement("html");
    expect(appTheme(root)).toBe("system");
    root.dataset["theme"] = "dark";
    expect(appTheme(root)).toBe("dark");
    root.dataset["theme"] = "light";
    expect(appTheme(root)).toBe("light");
    root.dataset["theme"] = "other";
    expect(appTheme(root)).toBe("system");
  });
});

describe("splitTabs", () => {
  const ids = (n: number) => Array.from({ length: n }, (_, i) => ({ id: `a${i}` }));

  it("gives every artifact a tab while there are few", () => {
    expect(splitTabs(ids(MAX_TABS), "a0")).toEqual({ tabs: ids(MAX_TABS), more: [] });
  });

  it("keeps the open one and the newest, in order, and puts the rest behind 'more'", () => {
    const r = splitTabs(ids(60), "a2");
    expect(r.tabs.map((a) => a.id)).toEqual(["a2", "a57", "a58", "a59"]);
    expect(r.more).toHaveLength(56);
    expect(r.tabs.length + r.more.length).toBe(60);
  });

  it("with none open, shows the newest", () => {
    expect(splitTabs(ids(10), undefined).tabs.map((a) => a.id)).toEqual(["a6", "a7", "a8", "a9"]);
  });
});

describe("the tab strip with sixty artifacts", () => {
  const sixty = Array.from({ length: 60 }, (_, i) => ({
    id: `00000000-0000-0000-0000-${String(i).padStart(12, "0")}`,
    title: i % 2 ? "Shopping List" : "Meal Plan",
    artifact_type: { kind: "code", language: "text" },
  })) as never;

  it("is one short row and a 'more' menu, never sixty chips", () => {
    render(<ArtifactPane {...props} artifacts={sixty} openTabs={(sixty as { id: string }[]).map((a) => a.id)} />);
    expect(screen.getAllByTestId("artifact-tab")).toHaveLength(MAX_TABS);
    expect(screen.getByTestId("artifact-more").textContent).toContain("56 more");
  });
});

describe("the 'more' menu", () => {
  const many = Array.from({ length: 8 }, (_, i) => ({
    id: `id-${i}`,
    title: i === 0 ? "Weekly Meal Plan" : "Shopping List",
    artifact_type: { kind: "code", language: "text" },
  })) as never;

  it("opens the artifacts that have no tab, and choosing one opens it", async () => {
    const onOpen = vi.fn();
    render(<ArtifactPane {...props} artifacts={many} openTabs={(many as { id: string }[]).map((a) => a.id)} onOpen={onOpen} />);
    const more = screen.getByTestId("artifact-more");
    more.focus();
    fireEvent.keyDown(more, { key: "Enter" });
    const items = await screen.findAllByRole("menuitem");
    expect(items).toHaveLength(4);
    // The oldest is at the bottom of the list, newest first.
    expect(items.at(-1)?.textContent).toContain("Weekly Meal Plan");
    fireEvent.click(items.at(-1)!);
    expect(onOpen).toHaveBeenCalledWith("id-0");
  });
});

describe("closing a tab", () => {
  const three = [
    { id: "a", title: "Snake Game", artifact_type: { kind: "html" } },
    { id: "b", title: "Airport Dashboard", artifact_type: { kind: "html" } },
    { id: "c", title: "Meal Plan", artifact_type: { kind: "markdown" } },
  ] as never;
  const detail = { id: "b", conversation_id: "chat", versions: [] } as never;
  const view = (extra: Partial<React.ComponentProps<typeof ArtifactPane>> = {}) => (
    <ArtifactPane {...props} artifacts={three} openTabs={["a", "b", "c"]} detail={detail} {...extra} />
  );
  const tab = (title: string) => screen.getByRole("button", { name: new RegExp(`^${title}$`) });

  it("gives each tab a × named for it, and a click closes that tab", () => {
    const onCloseTab = vi.fn();
    render(view({ onCloseTab }));
    expect(screen.getAllByTestId("artifact-tab-close").map((b) => b.getAttribute("aria-label"))).toEqual([
      "Close Snake Game",
      "Close Airport Dashboard",
      "Close Meal Plan",
    ]);
    fireEvent.click(screen.getByRole("button", { name: "Close Meal Plan" }));
    expect(onCloseTab).toHaveBeenCalledExactlyOnceWith("c");
  });

  it("shows the tabs that are open, in their order, and the closed artifacts in the menu", async () => {
    const onOpen = vi.fn();
    render(view({ openTabs: ["c", "a"], onOpen }));
    expect(screen.getAllByTestId("artifact-tab").map((t) => t.textContent)).toEqual(["Meal Plan", "Snake Game"]);
    const more = screen.getByTestId("artifact-more");
    expect(more.textContent).toContain("1 more");
    more.focus();
    fireEvent.keyDown(more, { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: /Airport Dashboard/ }));
    expect(onOpen).toHaveBeenCalledWith("b");
  });

  it("has a × on a lone tab, so the last one can be closed", () => {
    const onCloseTab = vi.fn();
    render(view({ openTabs: ["b"], onCloseTab }));
    fireEvent.click(screen.getByRole("button", { name: "Close Airport Dashboard" }));
    expect(onCloseTab).toHaveBeenCalledWith("b");
  });

  it("closes on a middle click, and a left click only opens", () => {
    const onCloseTab = vi.fn();
    const onOpen = vi.fn();
    render(view({ onCloseTab, onOpen }));
    fireEvent.click(tab("Snake Game"));
    expect(onOpen).toHaveBeenCalledWith("a");
    expect(onCloseTab).not.toHaveBeenCalled();
    fireEvent(tab("Meal Plan"), new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 1 }));
    expect(onCloseTab).toHaveBeenCalledExactlyOnceWith("c");
    fireEvent(tab("Meal Plan"), new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 2 }));
    expect(onCloseTab).toHaveBeenCalledTimes(1);
  });

  it("closes on ⌘W or Ctrl+W in the tab or its ×, and not on a bare W, other combinations or a held key", () => {
    const onCloseTab = vi.fn();
    render(view({ onCloseTab }));
    const press = (el: HTMLElement, init: KeyboardEventInit) =>
      fireEvent.keyDown(el, { key: "w", bubbles: true, cancelable: true, ...init });
    press(tab("Snake Game"), { metaKey: true });
    expect(onCloseTab).toHaveBeenLastCalledWith("a");
    press(tab("Airport Dashboard"), { ctrlKey: true });
    expect(onCloseTab).toHaveBeenLastCalledWith("b");
    press(screen.getByRole("button", { name: "Close Meal Plan" }), { ctrlKey: true });
    expect(onCloseTab).toHaveBeenLastCalledWith("c");
    expect(onCloseTab).toHaveBeenCalledTimes(3);
    press(tab("Snake Game"), {});
    press(tab("Snake Game"), { metaKey: true, shiftKey: true });
    press(tab("Snake Game"), { ctrlKey: true, altKey: true });
    press(tab("Snake Game"), { ctrlKey: true, repeat: true });
    expect(onCloseTab).toHaveBeenCalledTimes(3);
  });

  it("moves focus to the tab that is shown after a close", () => {
    const onCloseTab = vi.fn();
    const { rerender } = render(view({ onCloseTab }));
    const x = screen.getByRole("button", { name: "Close Airport Dashboard" });
    x.focus();
    fireEvent.click(x);
    // The app closed it and now shows the next tab.
    rerender(view({ onCloseTab, openTabs: ["a", "c"], detail: { id: "c", conversation_id: "chat", versions: [] } as never }));
    expect(document.activeElement).toBe(tab("Meal Plan"));
  });

  it("offers the menu when every tab is closed", () => {
    render(view({ openTabs: [], detail: null }));
    expect(screen.queryAllByTestId("artifact-tab")).toHaveLength(0);
    expect(screen.getByTestId("artifact-more").textContent).toContain("Open an artifact");
  });
});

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

describe("ArtifactPane on a narrow window (design system §3: under 1024 px it is an overlay with a back button)", () => {
  it("has a back button that closes the pane, and Esc does the same", () => {
    const onClose = vi.fn();
    render(<ArtifactPane {...props} onClose={onClose} />);
    fireEvent.click(screen.getByRole("button", { name: "Back to chat" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(screen.getByRole("complementary", { name: "Artifacts" }), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  // jsdom doesn't lay out or apply media queries, so this reads the stylesheet. The bug it guards
  // (#1047): the under-1280 rule has a :not(), so a plainer under-1024 rule lost to it, the grid
  // kept three columns, the title bar covered only the first two and the chat was squeezed away.
  // The columns are the variable --app-cols (#1113): the title bar uses the same one.
  const css = readFileSync(join(dirname(new URL(import.meta.url).pathname), "..", "styles.css"), "utf8");
  const block = (query: string) => {
    const start = css.indexOf(`@media (${query}) {`);
    expect(start).toBeGreaterThan(-1);
    let depth = 0;
    for (let i = css.indexOf("{", start); i < css.length; i++) {
      if (css[i] === "{") depth++;
      if (css[i] === "}" && --depth === 0) return css.slice(start, i + 1);
    }
    throw new Error(`unclosed @media (${query})`);
  };

  it("drops the third column and spans the title bar over both, with the sidebar open", () => {
    expect(block("max-width: 1023px")).toContain(
      '.app.artifacts-open:not(.sidebar-collapsed) { --app-cols: var(--dn-sidebar-width) minmax(0, 1fr); grid-template-areas: "title title" "side main"; }',
    );
  });

  it("does the same with the sidebar hidden, and floats the pane over the chat", () => {
    const narrow = block("max-width: 1023px");
    expect(narrow).toContain('.app.artifacts-open.sidebar-collapsed { --app-cols: minmax(0, 1fr); grid-template-areas: "title" "main"; }');
    expect(narrow).toContain("position: fixed");
    expect(narrow).toMatch(/\.artifacts-back \{ display: inline-flex;/);
  });

  it("shows the back button only there", () => {
    expect(css).toMatch(/^\.artifacts-back \{ display: none; \}$/m);
  });
});

describe("askedCapabilities", () => {
  const all = ["storage", "model", "files.open", "files.save", "network", "other"];
  it("offers the file items everywhere but the Windows artifact webview", () => {
    expect(askedCapabilities(all, false)).toEqual(["storage", "model", "files.open", "files.save"]);
    expect(askedCapabilities(all, true)).toEqual(["storage", "model"]);
  });
});
