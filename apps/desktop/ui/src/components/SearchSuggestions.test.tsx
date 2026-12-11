import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { SearchSuggestions } from "./SearchSuggestions";

afterEach(cleanup);

function post(source: MessageEventSource | null, data: unknown) {
  window.dispatchEvent(new MessageEvent("message", { data, source }));
}

describe("SearchSuggestions", () => {
  it("loads Google's suggestions from the artifact origin in a sandbox without same-origin, popups or top navigation", () => {
    render(<SearchSuggestions messageId="m1" />);
    const f = screen.getByTitle("Google search suggestions") as HTMLIFrameElement;
    expect(f.getAttribute("src")).toBe("artifact://localhost/suggestions/m1");
    expect(f.getAttribute("sandbox")).toBe("allow-scripts");
  });

  it("opens only https links from its own frame, through the link confirmation", () => {
    const opened: string[] = [];
    render(<SearchSuggestions messageId="m1" onOpenLink={(h) => opened.push(h)} />);
    const f = screen.getByTitle("Google search suggestions") as HTMLIFrameElement;
    const own = f.contentWindow;
    post(own, { almendSuggestionLink: "javascript:alert(1)" });
    post(own, { almendSuggestionLink: "http://example.org/" });
    post(window, { almendSuggestionLink: "https://evil.example/" });
    post(own, { almendSuggestionLink: "https://www.google.com/search?q=rust" });
    expect(opened).toEqual(["https://www.google.com/search?q=rust"]);
  });

  it("takes its height from its own frame, within a limit", () => {
    render(<SearchSuggestions messageId="m1" />);
    const f = screen.getByTitle("Google search suggestions") as HTMLIFrameElement;
    act(() => post(f.contentWindow, { almendSuggestionHeight: 5000 }));
    expect(f.style.height).toBe("400px");
  });

  it("stops listening once the frame has left Google's document", () => {
    const opened: string[] = [];
    render(<SearchSuggestions messageId="m1" onOpenLink={(h) => opened.push(h)} />);
    const f = screen.getByTitle("Google search suggestions") as HTMLIFrameElement;
    f.dispatchEvent(new Event("load"));
    f.dispatchEvent(new Event("load"));
    post(f.contentWindow, { almendSuggestionLink: "https://elsewhere.example/" });
    expect(opened).toEqual([]);
  });
});
