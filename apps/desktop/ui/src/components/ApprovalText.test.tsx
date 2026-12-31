import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { ApprovalPrompt, RiskTier, UnknownOutcome } from "../ipc/types";
import { mod } from "../platform";
import { ApprovalCard, RiskBadge, UnknownOutcomeCard } from "./ToolCards";

// Every word of an approval prompt, pinned. These are security prompts: what the person reads
// before allowing a tool must not change when the text moves into a catalogue.

afterEach(cleanup);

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
/** The reason line, without the space after its icon. */
const why = () => screen.getByTestId("approval-why").textContent?.trim();

describe("the approval card's text", () => {
  it("says what the call is, what it will receive, and the three choices", () => {
    render(<ApprovalCard prompt={prompt()} onDecide={async () => {}} />);
    expect(within(card()).getByRole("heading").textContent).toBe("Write a file");
    expect(card().querySelector(".approval-head")?.textContent).toBe("Write a fileActs outside the app");
    expect(card().querySelector(".dn-help")?.textContent).toBe("Saves text to a file.");
    expect(card().querySelector(".tool-label")?.textContent).toBe("files · write_file will receive");
    const buttons = within(card()).getAllByRole("button");
    expect(buttons.map((b) => b.textContent)).toEqual([`Allow once ${mod}↵`, "Allow 8 hours", "Deny Esc"]);
    expect(screen.queryByTestId("approval-why")).toBeNull();
  });

  it("names the capability itself when it isn't a tool server's", () => {
    render(<ApprovalCard prompt={prompt({ capability_id: "web_search" })} onDecide={async () => {}} />);
    expect(card().querySelector(".tool-label")?.textContent).toBe("web_search will receive");
  });

  it("a tool that always asks says so, and offers no Allow 8 hours", () => {
    render(<ApprovalCard prompt={prompt({ approval_required: true })} onDecide={async () => {}} />);
    expect(why()).toBe("This tool always asks, and each use is recorded.");
    expect(within(card()).queryByText("Allow 8 hours")).toBeNull();
  });

  it("a tool that always asks, after the chat read from outside, says both", () => {
    render(
      <ApprovalCard
        prompt={prompt({ approval_required: true, read: [{ kind: "web_search", name: "web search" }] })}
        onDecide={async () => {}}
      />,
    );
    expect(why()).toBe(
      "This tool always asks, and each use is recorded. This chat has also read content from outside.",
    );
  });

  it("after the chat read from outside it asks first, and says which standing choice is paused", () => {
    const read = [{ kind: "tool_server" as const, name: "files" }];
    const { rerender } = render(<ApprovalCard prompt={prompt({ read })} onDecide={async () => {}} />);
    expect(why()).toBe("This chat has read content from outside, so it asks first.");
    rerender(<ApprovalCard prompt={prompt({ read, paused: "chat_grant" })} onDecide={async () => {}} />);
    expect(why()).toBe(
      "This chat has read content from outside, so it asks first. Your “Allow 8 hours” for this tool is paused for this call.",
    );
    rerender(<ApprovalCard prompt={prompt({ read, paused: "run_without_asking" })} onDecide={async () => {}} />);
    expect(why()).toBe(
      "This chat has read content from outside, so it asks first. Your “Run without asking” for this tool is paused for this call.",
    );
    expect(within(card()).queryByText("Allow 8 hours")).toBeNull();
  });

  it("lists what it read, each by kind and name", () => {
    const read = [
      { kind: "web_search" as const, name: "web search" },
      { kind: "addon" as const, name: "notes" },
      { kind: "document" as const, name: "plan.pdf" },
      { kind: "tool_server" as const, name: "files" },
    ];
    render(<ApprovalCard prompt={prompt({ read })} onDecide={async () => {}} />);
    const list = screen.getByTestId("approval-read");
    expect(list.querySelector("summary")?.textContent).toBe("What it read");
    expect([...list.querySelectorAll("li")].map((li) => li.textContent)).toEqual([
      "Web search",
      "Add-on · notes",
      "Attached document · plan.pdf",
      "Tool server · files",
    ]);
  });

  it("shows the exact arguments as text, escaping invisible characters", () => {
    render(<ApprovalCard prompt={prompt({ arguments: { cmd: "rm -rf /‮" } })} onDecide={async () => {}} />);
    expect(card().querySelector(".tool-args")?.textContent).toBe('{\n  "cmd": "rm -rf /\\u{202E}"\n}');
  });

  it("names every risk in plain words", () => {
    const words: Record<RiskTier, string> = {
      read: "Reads data",
      low_write: "Changes local data",
      external_write: "Acts outside the app",
      destructive: "Can delete or overwrite",
      sensitive: "Sensitive",
    };
    for (const risk of Object.keys(words) as RiskTier[]) {
      const { container, unmount } = render(<RiskBadge risk={risk} />);
      expect(container.textContent).toBe(words[risk]);
      unmount();
    }
  });
});

describe("the outcome-unknown card's text", () => {
  const outcome: UnknownOutcome = {
    key: "k",
    capability_id: "mcp.mail.send",
    arguments: { to: "a@b.c" },
    error: null,
    updated_at_ms: 0,
  };

  it("asks whether it went through, names the capability as code, and offers two answers", () => {
    render(<UnknownOutcomeCard outcome={outcome} onResolve={async () => {}} />);
    const c = screen.getByTestId("unknown-outcome-card");
    expect(c.getAttribute("aria-label")).toBe("Outcome unknown");
    expect(within(c).getByRole("heading").textContent).toBe("Did this go through?");
    expect(c.querySelector(".dn-badge, [class*='badge']")?.textContent).toBe("Outcome unknown");
    const help = c.querySelector("p.dn-help");
    expect(help?.querySelector("code")?.textContent).toBe("mcp.mail.send");
    expect(help?.textContent).toBe(
      "mcp.mail.send was interrupted, so it may or may not have happened. Check, then tell the app. It won't run this again until you do.",
    );
    expect(within(c).getAllByRole("button").map((b) => b.textContent)).toEqual(["It went through", "It didn't happen"]);
  });
});
