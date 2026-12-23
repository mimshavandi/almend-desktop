import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import { ArtifactPane, NO_ARTIFACT_TOOLS, MAX_HELD_CALLS, askedCapabilities, callUntilAnswered, sha256Hex } from "./ArtifactPane";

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
