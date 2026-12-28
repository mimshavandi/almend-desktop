import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Markdown } from "./Markdown";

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
