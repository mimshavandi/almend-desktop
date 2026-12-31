import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ApprovalPrompt, UnknownOutcome } from "../ipc/types";
import { isMac, mod } from "../platform";
import { ApprovalCard, KEY_GUARD_MS, UnknownOutcomeCard } from "./ToolCards";

// The states of the approval card that ApprovalText.test.tsx doesn't reach: which combinations
// of reason lines show, when "Allow 8 hours" is offered (its presence and exact label, not only
// its absence), the buttons while a decision is being sent, the keyboard shortcuts they announce,
// and what each choice passes on. Pinned on the code before the words moved into a catalogue.

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(0);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const prompt = (over: Partial<ApprovalPrompt> = {}): ApprovalPrompt => ({
  request_id: "r1",
  scope: "conv:c1",
  capability_id: "mcp.files.write_file",
  title: "Write a file",
  description: "Saves text to a file.",
  risk: "external_write",
  policy: "ask_once_per_conversation",
  arguments: { path: "/tmp/a.txt" },
  requester: { kind: "model" },
  ...over,
});

const card = () => screen.getByTestId("approval-card");
const why = () => screen.getByTestId("approval-why").textContent?.trim();
const labels = () => within(card()).getAllByRole("button").map((b) => b.textContent);
const web = [{ kind: "web_search" as const, name: "web search" }];
const noop = async () => {};

describe("which reason lines show", () => {
  it("a tool that always asks keeps its own line when the chat also read from outside, even with a paused choice", () => {
    for (const paused of ["chat_grant", "run_without_asking"] as const) {
      const { unmount } = render(<ApprovalCard prompt={prompt({ approval_required: true, read: web, paused })} onDecide={noop} />);
      expect(why()).toBe("This tool always asks, and each use is recorded. This chat has also read content from outside.");
      expect(card().textContent).not.toContain("paused");
      unmount();
    }
  });

  it("a tool that always asks and isn't a tool server's names its capability, and describes the reason", () => {
    render(<ApprovalCard prompt={prompt({ capability_id: "send_email", approval_required: true })} onDecide={noop} />);
    expect(card().querySelector(".tool-label")?.textContent).toBe("send_email will receive");
    expect(why()).toBe("This tool always asks, and each use is recorded.");
    expect(card().getAttribute("aria-describedby")).toBe("approval-why-r1");
    expect(screen.getByTestId("approval-why").id).toBe("approval-why-r1");
    expect(labels()).toEqual([`Allow once ${mod}↵`, "Deny Esc"]);
  });

  it("with no reason it points nothing out and names the card by its title", () => {
    render(<ApprovalCard prompt={prompt()} onDecide={noop} />);
    expect(card().getAttribute("aria-describedby")).toBeNull();
    expect(card().getAttribute("aria-labelledby")).toBe("approval-r1");
    expect(screen.queryByTestId("approval-read")).toBeNull();
  });

  it("a paused choice is named only when the chat read from outside, and only the one that is paused", () => {
    render(<ApprovalCard prompt={prompt({ paused: "chat_grant" })} onDecide={noop} />);
    expect(screen.queryByTestId("approval-why")).toBeNull();
    cleanup();
    render(<ApprovalCard prompt={prompt({ read: web, paused: null })} onDecide={noop} />);
    expect(why()).toBe("This chat has read content from outside, so it asks first.");
  });

  it("an empty description shows no description line", () => {
    render(<ApprovalCard prompt={prompt({ description: "" })} onDecide={noop} />);
    expect(card().querySelector("p.dn-help")).toBeNull();
    expect(card().querySelector(".approval-head")?.textContent).toBe("Write a fileActs outside the app");
  });
});

describe("when Allow 8 hours is offered", () => {
  it("is offered, with that exact label, for reads and local writes and for outside writes", () => {
    for (const risk of ["read", "low_write", "external_write"] as const) {
      const { unmount } = render(<ApprovalCard prompt={prompt({ risk })} onDecide={noop} />);
      expect(labels()).toEqual([`Allow once ${mod}↵`, "Allow 8 hours", "Deny Esc"]);
      unmount();
    }
  });

  it("is not offered for a destructive or sensitive tool, or when the policy is always ask or auto, or after outside content", () => {
    const hidden: Partial<ApprovalPrompt>[] = [
      { risk: "destructive" },
      { risk: "sensitive" },
      { policy: "always_ask" },
      { policy: "auto" },
      { read: web },
      { approval_required: true },
    ];
    for (const over of hidden) {
      const { unmount } = render(<ApprovalCard prompt={prompt(over)} onDecide={noop} />);
      expect(labels()).toEqual([`Allow once ${mod}↵`, "Deny Esc"]);
      unmount();
    }
  });
});

describe("the buttons while a decision is sent, and the keys they announce", () => {
  it("announces the keys: Allow once the modifier plus Enter, Deny Escape, Allow 8 hours none", () => {
    render(<ApprovalCard prompt={prompt()} onDecide={noop} />);
    const [once, hours, deny] = within(card()).getAllByRole("button");
    expect(once?.getAttribute("aria-keyshortcuts")).toBe(isMac ? "Meta+Enter" : "Control+Enter");
    expect(hours?.getAttribute("aria-keyshortcuts")).toBeNull();
    expect(deny?.getAttribute("aria-keyshortcuts")).toBe("Escape");
  });

  it("ignores a click in the first half second, then passes each choice on and shows only that button busy", async () => {
    const decided: string[] = [];
    let release: () => void = () => {};
    const onDecide = (d: string) =>
      new Promise<void>((resolve) => {
        decided.push(d);
        release = resolve;
      });
    render(<ApprovalCard prompt={prompt()} onDecide={onDecide} />);
    const [once, hours, deny] = within(card()).getAllByRole("button");
    fireEvent.click(once as HTMLElement);
    expect(decided).toEqual([]);
    vi.setSystemTime(KEY_GUARD_MS + 1);
    for (const [button, choice, at] of [
      [once, "approve", 0],
      [hours, "approve_for_conversation", 1],
      [deny, "deny", 2],
    ] as const) {
      fireEvent.click(button as HTMLElement);
      expect(decided.at(-1)).toBe(choice);
      const all = within(card()).getAllByRole("button");
      expect(all.map((b) => b.getAttribute("aria-busy"))).toEqual(all.map((_, i) => (i === at ? "true" : null)));
      // A second click while it is being sent changes nothing.
      fireEvent.click(all[(at + 1) % 3] as HTMLElement);
      expect(decided.length).toBe(at + 1);
      await act(async () => release());
      expect(within(card()).getAllByRole("button").every((b) => b.getAttribute("aria-busy") === null)).toBe(true);
    }
  });

  it("⌘/Ctrl+Enter allows once and Escape denies, but not in the first half second", async () => {
    const decided: string[] = [];
    render(<ApprovalCard prompt={prompt()} onDecide={async (d) => void decided.push(d)} />);
    const press = (key: string) =>
      fireEvent.keyDown(card(), { key, ...(isMac ? { metaKey: true } : { ctrlKey: true }) });
    press("Enter");
    fireEvent.keyDown(card(), { key: "Escape" });
    expect(decided).toEqual([]);
    vi.setSystemTime(KEY_GUARD_MS + 1);
    press("Enter");
    await act(async () => {});
    fireEvent.keyDown(card(), { key: "Escape" });
    await act(async () => {});
    fireEvent.keyDown(card(), { key: "Enter" });
    expect(decided).toEqual(["approve", "deny"]);
  });
});

describe("the outcome-unknown card's buttons", () => {
  const outcome: UnknownOutcome = { key: "k", capability_id: "mcp.mail.send", arguments: {}, error: null, updated_at_ms: 0 };

  it("passes each answer on and shows only that button busy while it is sent", async () => {
    const answered: boolean[] = [];
    let release: () => void = () => {};
    const onResolve = (happened: boolean) =>
      new Promise<void>((resolve) => {
        answered.push(happened);
        release = resolve;
      });
    render(<UnknownOutcomeCard outcome={outcome} onResolve={onResolve} />);
    const [yes, no] = within(screen.getByTestId("unknown-outcome-card")).getAllByRole("button");
    fireEvent.click(yes as HTMLElement);
    expect(answered).toEqual([true]);
    expect([yes?.getAttribute("aria-busy"), no?.getAttribute("aria-busy")]).toEqual(["true", null]);
    await act(async () => release());
    fireEvent.click(no as HTMLElement);
    expect(answered).toEqual([true, false]);
    expect([yes?.getAttribute("aria-busy"), no?.getAttribute("aria-busy")]).toEqual([null, "true"]);
  });
});
