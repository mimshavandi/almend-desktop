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
