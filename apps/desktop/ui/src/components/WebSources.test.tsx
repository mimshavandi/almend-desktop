import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { WebSources } from "./WebSources";

afterEach(cleanup);

describe("WebSources", () => {
  it("shows nothing without citations", () => {
    const { container } = render(<WebSources citations={[]} />);
    expect(container.innerHTML).toBe("");
  });

  it("shows titles and passages as text only, and opens a page only through onOpenLink", () => {
    const opened: string[] = [];
    render(
      <WebSources
        citations={[
          { url: "https://example.org/a", title: "<img src=x onerror=alert(1)>", cited_text: "<b>quoted</b>" },
          { url: "https://news.example/b", title: null, cited_text: null },
        ]}
        onOpenLink={(u) => opened.push(u)}
      />,
    );
    expect(screen.getAllByTestId("web-source")).toHaveLength(2);
    expect(screen.getByText("<img src=x onerror=alert(1)>")).toBeTruthy();
    expect(screen.getByText("<b>quoted</b>")).toBeTruthy();
    expect(document.querySelector("img, b")).toBeNull();
    // No anchor the webview could follow by itself.
    expect(document.querySelector("a")).toBeNull();
    expect(screen.getByText("news.example", { selector: ".sources-file" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Open example.org" }));
    expect(opened).toEqual(["https://example.org/a"]);
  });
});
