import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Markdown } from "./Markdown";

describe("Markdown tables (#1537)", () => {
  it("a table's box can be scrolled from the keyboard and is named", () => {
    const { container } = render(<Markdown source={"| a | b |\n| - | - |\n| 1 | 2 |"} />);
    const box = container.querySelector(".md-table");
    expect(box).not.toBeNull();
    expect(box?.getAttribute("tabindex")).toBe("0");
    expect(box?.getAttribute("role")).toBe("region");
    expect(box?.getAttribute("aria-label")).toBe("Table");
    expect(box?.querySelector("table")).not.toBeNull();
  });
});
