import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import { ArtifactPane, MAX_TABS, NO_ARTIFACT_TOOLS, appTheme, askedCapabilities, sha256Hex, splitTabs } from "./ArtifactPane";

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
    render(<ArtifactPane {...props} artifacts={sixty} />);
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
    render(<ArtifactPane {...props} artifacts={many} onOpen={onOpen} />);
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
