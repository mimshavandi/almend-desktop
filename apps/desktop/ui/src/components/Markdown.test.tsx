import { fireEvent, render } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { Markdown, linkArtifacts } from "./Markdown";

describe("Markdown tables (#1537)", () => {
  const table = "| a | b |\n| - | - |\n| 1 | 2 |";

  it("a table's box can be scrolled from the keyboard", () => {
    const { container } = render(<Markdown source={table} />);
    const box = container.querySelector(".md-table");
    expect(box).not.toBeNull();
    expect(box?.getAttribute("tabindex")).toBe("0");
    expect(box?.querySelector("table")).not.toBeNull();
  });

  it("the box keeps its tab stop while the answer grows", () => {
    const { container, rerender } = render(<Markdown source={table} />);
    rerender(<Markdown source={`${table}\n| 3 | 4 |\n\nMore text.`} />);
    expect(container.querySelectorAll(".md-table")).toHaveLength(1);
    expect(container.querySelector(".md-table")?.getAttribute("tabindex")).toBe("0");
  });

  it("a table inside a list item has its box too", () => {
    const { container } = render(<Markdown source={`- item\n\n  ${table.replaceAll("\n", "\n  ")}`} />);
    expect(container.querySelector("li .md-table table")).not.toBeNull();
  });
});

describe("a reply that links an artifact by its id", () => {
  const id = "0a1b2c3d-1111-4222-8333-444455556666";
  const titles = new Map([[id, "Planet sizes"]]);

  it("shows a button with the artifact's title that opens it, never an image", () => {
    const open = vi.fn();
    const { container } = render(
      <Markdown source={`Here you go.\n\n![Planet sizes](<${id}>)`} artifacts={titles} onOpenArtifact={open} />,
    );
    expect(container.querySelector("img")).toBeNull();
    const button = container.querySelector("button.md-artifact") as HTMLButtonElement;
    expect(button.textContent).toBe("Planet sizes");
    expect(button.getAttribute("aria-label")).toBe("Open Planet sizes");
    fireEvent.click(button);
    expect(open).toHaveBeenCalledWith(id);
  });

  it("uses the chat's title, not the reply's words", () => {
    const { container } = render(<Markdown source={`[click here to win](${id})`} artifacts={titles} />);
    expect(container.querySelector("button.md-artifact")?.textContent).toBe("Planet sizes");
  });

  it("leaves an id that is not this chat's, and ordinary links, as written", () => {
    const other = "99999999-9999-4999-8999-999999999999";
    expect(linkArtifacts(`![x](${other}) [site](https://example.com)`, titles)).toBe(
      `![x](${other}) [site](https://example.com)`,
    );
    const { container } = render(<Markdown source="[site](https://example.com)" artifacts={titles} />);
    expect(container.querySelector("button.md-artifact")).toBeNull();
    expect(container.querySelector("a")).not.toBeNull();
  });
});
