import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ToolCallCard } from "./ToolCards";

afterEach(cleanup);

const head = () => document.querySelector(".tool-name")?.textContent;

describe("ToolCallCard labels (design ToolCallCard)", () => {
  it.each([
    ["artifact_create", "Create artifact"],
    ["artifact_rewrite", "Rewrite artifact"],
    ["artifact_update", "Edit artifact"],
    ["artifact_guide", "Read the artifact guide"],
  ])("shows %s as %s in every state", (name, label) => {
    for (const status of ["running", "done", "error"] as const) {
      render(<ToolCallCard name={name} args={{}} status={status} result="" />);
      expect(head()).toBe(label);
      cleanup();
    }
  });

  it("keeps the raw tool name in the expanded card, as Tool", () => {
    render(<ToolCallCard name="artifact_rewrite" args={{ id: "a" }} status="done" result="ok" />);
    expect(screen.queryByText("artifact_rewrite")).toBeNull();
    fireEvent.click(screen.getByRole("button"));
    expect(screen.getByText("Tool")).toBeTruthy();
    expect(screen.getByText("artifact_rewrite")).toBeTruthy();
  });

  it("leaves a connected server's tool, and any other tool, as it is", () => {
    render(<ToolCallCard name="mcp__files__read_file" args={{}} status="done" result="" />);
    expect(head()).toBe("files · read_file");
    cleanup();
    render(<ToolCallCard name="web_search" args={{}} status="done" result="" />);
    expect(head()).toBe("web_search");
    fireEvent.click(screen.getByRole("button"));
    expect(screen.queryByText("Tool")).toBeNull();
  });
});

describe("ToolCallAttempts (design)", () => {
  const tries = [
    { args: { id: "a" }, result: "The model left out a required field, “content”." },
    { args: { id: "a", content: "" }, result: "content is empty\nmore detail" },
  ];

  it("shows the try number while it retries, and nothing red", () => {
    render(<ToolCallCard name="artifact_rewrite" args={{}} status="running" result="" tries={tries} />);
    expect(document.querySelector(".tool-status")?.textContent).toMatch(/Running \d+ s · try 3/);
    expect(document.querySelector(".tool-status-error")).toBeNull();
    expect(screen.getByRole("button").getAttribute("aria-label")).toBe("Rewrite artifact, running, try 3");
  });

  it("says done after N tries in the head, and lists every try when opened", () => {
    render(<ToolCallCard name="artifact_rewrite" args={{ id: "a", content: "x" }} status="done" result="ok" tries={tries} />);
    const head = screen.getByRole("button", { name: "Rewrite artifact, done after 3 tries" });
    expect(head.textContent).toContain("Doneafter 3 tries");
    expect(head.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(head);
    const list = screen.getByRole("list", { name: "Attempts" });
    const rows = [...list.querySelectorAll("summary")].map((r) => r.textContent);
    expect(rows).toEqual([
      "Try 1The model left out a required field, “content”.Failed",
      "Try 2content is emptyFailed",
      "Try 3RanDone",
    ]);
  });

  it("opens by itself with the cause when every try failed", () => {
    render(<ToolCallCard name="mcp__files__write_file" args={{}} status="error" result="Permission denied" tries={tries} />);
    const head = screen.getByRole("button", { name: "files · write_file, failed after 3 tries" });
    expect(head.getAttribute("aria-expanded")).toBe("true");
    expect(document.querySelector(".tool-status-error")?.textContent).toBe(" Failed after 3 tries");
    expect(screen.getAllByText("Permission denied").length).toBeGreaterThan(0);
    expect(screen.getByRole("list", { name: "Attempts" })).toBeTruthy();
  });

  it("keeps a single failure closed and unchanged", () => {
    render(<ToolCallCard name="web_search" args={{}} status="error" result="Timed out" />);
    const head = screen.getByRole("button");
    expect(head.getAttribute("aria-expanded")).toBe("false");
    expect(head.getAttribute("aria-label")).toBeNull();
    expect(document.querySelector(".tool-status-error")?.textContent).toBe(" Failed");
  });

  it("announces only the final outcome, in live regions that are always there", () => {
    const { rerender } = render(<ToolCallCard name="web_search" args={{}} status="running" result="" tries={tries} />);
    const said = screen.getByTestId("tool-outcome");
    const alert = screen.getByTestId("tool-outcome-failed");
    expect(said.getAttribute("role")).toBe("status");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(said.textContent).toBe("");
    rerender(<ToolCallCard name="web_search" args={{}} status="done" result="ok" tries={tries} />);
    expect(screen.getByTestId("tool-outcome")).toBe(said);
    expect(said.textContent).toBe("web_search, done after 3 tries");
    expect(alert.textContent).toBe("");
    cleanup();
    const failed = render(<ToolCallCard name="web_search" args={{}} status="running" result="" tries={tries} />);
    failed.rerender(<ToolCallCard name="web_search" args={{}} status="error" result="Timed out" tries={tries} />);
    expect(screen.getByTestId("tool-outcome-failed").textContent).toBe("web_search, failed after 3 tries");
    expect(screen.getByTestId("tool-outcome").textContent).toBe("");
  });

  it("shows each failed try's full error in its row", () => {
    render(<ToolCallCard name="artifact_rewrite" args={{}} status="done" result="ok" tries={tries} />);
    fireEvent.click(screen.getByRole("button", { name: "Rewrite artifact, done after 3 tries" }));
    const rows = [...screen.getByRole("list", { name: "Attempts" }).querySelectorAll("li")];
    expect(rows[1]?.querySelector("pre:last-of-type")?.textContent).toBe("content is empty\nmore detail");
    expect(rows[2]?.textContent).not.toContain("Error");
  });

  it("offers Retry on a failed call when the answer can be retried", () => {
    let retried = 0;
    render(<ToolCallCard name="web_search" args={{}} status="error" result="Timed out" tries={tries} onRetry={() => retried++} />);
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(retried).toBe(1);
    cleanup();
    render(<ToolCallCard name="web_search" args={{}} status="error" result="Timed out" tries={tries} />);
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });
});

describe("Why a call failed (declined, refused, unreachable)", () => {
  it("says Not approved for a declined call, and offers no Retry", () => {
    render(<ToolCallCard name="web_search" args={{}} status="error" result="You declined it." failure="declined" onRetry={() => {}} />);
    expect(document.querySelector(".tool-status-error")?.textContent).toBe(" Not approved");
    fireEvent.click(screen.getByRole("button"));
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("says Didn't run for a refused call", () => {
    render(<ToolCallCard name="web_search" args={{}} status="error" result="It's off." failure="refused" />);
    expect(document.querySelector(".tool-status-error")?.textContent).toBe(" Didn't run");
  });

  it("says Cut off, in plain words and not the model's text, for a call the output limit cut off", () => {
    render(<ToolCallCard name="artifact_create" args={{}} status="error" result="Not run: your reply hit its output limit" failure="cut_off" onRetry={() => {}} />);
    expect(document.querySelector(".tool-status-error")?.textContent).toBe(" Cut off");
    fireEvent.click(screen.getByRole("button"));
    expect(screen.getByText("Cut off at the model's output limit. It's continuing in smaller steps.")).toBeTruthy();
    expect(screen.queryByText(/your reply hit/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("offers Reconnect when a connected server couldn't be reached, next to Retry", () => {
    let reconnected = 0;
    render(
      <ToolCallCard
        name="mcp__files__read_file"
        args={{}}
        status="error"
        result="Couldn't reach files."
        failure="unreachable"
        onRetry={() => {}}
        onReconnect={() => reconnected++}
      />,
    );
    fireEvent.click(screen.getByRole("button"));
    fireEvent.click(screen.getByRole("button", { name: "Reconnect" }));
    expect(reconnected).toBe(1);
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });

  it("offers no Reconnect for the app's own tools, or for a call that ran and failed", () => {
    render(<ToolCallCard name="web_search" args={{}} status="error" result="x" failure="unreachable" onReconnect={() => {}} />);
    fireEvent.click(screen.getByRole("button"));
    expect(screen.queryByRole("button", { name: "Reconnect" })).toBeNull();
    cleanup();
    render(<ToolCallCard name="mcp__files__read_file" args={{}} status="error" result="x" failure="failed" onReconnect={() => {}} />);
    fireEvent.click(screen.getByRole("button"));
    expect(screen.queryByRole("button", { name: "Reconnect" })).toBeNull();
  });

  it("says a call asked first after outside content, also when it was refused, and not while it runs", () => {
    const { rerender } = render(
      <ToolCallCard name="mcp__chat__post" args={{}} status="error" failure="declined" afterRead result="" />,
    );
    expect(screen.getByTestId("tool-after-read").textContent).toContain("Asked first because this chat had read content from outside.");
    rerender(<ToolCallCard name="mcp__chat__post" args={{}} status="running" afterRead result="" />);
    expect(screen.queryByTestId("tool-after-read")).toBeNull();
    rerender(<ToolCallCard name="mcp__chat__post" args={{}} status="done" result="" />);
    expect(screen.queryByTestId("tool-after-read")).toBeNull();
  });
});
