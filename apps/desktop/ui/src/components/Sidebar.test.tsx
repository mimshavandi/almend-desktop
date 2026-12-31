import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Conversation } from "../ipc/types";
import { TooltipProvider } from "./primitives";
import { Sidebar } from "./Sidebar";

// The getting-started card needs the tour's provider; these tests are about the chat rows.
vi.mock("../tour/GettingStarted", () => ({ GettingStarted: () => null }));
afterEach(cleanup);

const css = readFileSync(
  join(dirname(fileURLToPath(import.meta.url)), "..", "styles.css"),
  "utf8",
);

/** The declarations of every top-level rule whose selector list has `selector`. */
function declarations(selector: string): string {
  const top = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const out: string[] = [];
  for (const m of top.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (
      m[1]!
        .split(",")
        .map((s) => s.trim())
        .includes(selector)
    )
      out.push(m[2]!);
  }
  return out.join(";");
}

const chat = (id: string, title: string): Conversation => ({
  id,
  title,
  model: null,
  project_id: null,
  incognito: false,
  created_at: 1,
  updated_at: 1,
});

function renderSidebar() {
  const noop = () => {};
  render(
    <TooltipProvider>
      <Sidebar
        conversations={[chat("a", "First chat"), chat("b", "Second chat")]}
        state={{ kind: "ready" }}
        activeId="a"
        projects={[]}
        projectsState={{ kind: "ready" }}
        pinnedProjects={[]}
        pinnedChats={[]}
        onTogglePinChat={async () => true}
        activeProject={null}
        projectsOpen={false}
        onSearch={noop}
        onOpenProjects={noop}
        artifactsOpen={false}
        onOpenArtifacts={noop}
        onOpenProject={noop}
        onRetryProjects={noop}
        settingsOpen={false}
        onNew={noop}
        onNewIncognito={noop}
        onOpen={noop}
        onDelete={noop}
        onExport={noop}
        onMove={async () => {}}
        onRename={async () => {}}
        onRetry={noop}
        onSettings={noop}
      />
    </TooltipProvider>,
  );
}

describe("a sidebar chat row", () => {
  it("is one row: the selected style is on the row, which holds the chat and its … button", () => {
    renderSidebar();
    const [first, second] = screen.getAllByTestId("conversation-item");
    const row = first!.closest("li")!;
    expect(row.className).toBe("conv active");
    expect(first!.getAttribute("aria-current")).toBe("page");
    expect(
      row.contains(
        screen.getByRole("button", { name: "More actions for “First chat”" }),
      ),
    ).toBe(true);
    expect(second!.closest("li")!.className).toBe("conv");
  });

  it("Tab reaches the chat, then its … button, then the next chat", () => {
    renderSidebar();
    // Tab follows document order among elements that aren't taken out of it.
    const tabbable = [
      ...document.querySelectorAll<HTMLElement>(
        "button, [href], input, [tabindex]",
      ),
    ].filter((e) => e.tabIndex >= 0 && !(e as HTMLButtonElement).disabled);
    const [first, second] = screen.getAllByTestId("conversation-item");
    const menu = screen.getByRole("button", {
      name: "More actions for “First chat”",
    });
    const at = tabbable.indexOf(first!);
    expect(at).toBeGreaterThanOrEqual(0);
    expect(tabbable.slice(at, at + 3)).toEqual([first, menu, second]);
  });
});

describe("sidebar row focus styles", () => {
  it("the selected style is drawn on the whole row, with tokens", () => {
    expect(declarations(".conv.active")).toMatch(
      /background:\s*var\(--dn-color-surface\)/,
    );
    expect(declarations(".conv.active")).toMatch(
      /box-shadow:\s*var\(--dn-shadow-1\)/,
    );
  });

  it.each([
    [".conv:has(> .conv-open:focus-visible)", ".conv-open:focus-visible"],
    [
      ".project-chat-row:has(> .project-chat:focus-visible)",
      ".project-chat:focus-visible",
    ],
  ])(
    "keyboard focus rings the whole row (%s) inside its edge, not the button alone",
    (row, button) => {
      const ring = declarations(row);
      expect(ring).toMatch(/outline:\s*2px solid var\(--dn-color-focus\)/);
      // Inside the edge, so the scroll area doesn't clip it.
      expect(ring).toMatch(/outline-offset:\s*-2px/);
      expect(declarations(button)).toMatch(/outline:\s*none/);
    },
  );

  it("the … button's own ring is drawn inside it, so it isn't clipped either", () => {
    expect(declarations(".conv .conv-menu:focus-visible")).toMatch(
      /outline-offset:\s*-2px/,
    );
  });

  it("no row or card draws a ring for mouse focus", () => {
    // :focus-within also matches after a click; rings follow :focus-visible only.
    for (const s of [
      ".conv:focus-within",
      ".project-chat-row:focus-within",
      ".lib-card:focus-within",
    ]) {
      expect(declarations(s)).not.toMatch(/outline/);
    }
    expect(declarations(".lib-card:has(.lib-open:focus-visible)")).toMatch(
      /outline:\s*2px solid var\(--dn-color-focus/,
    );
    // In list view the rows sit in a list that clips its overflow: the ring is drawn inside.
    expect(declarations(".lib-row:has(.lib-open:focus-visible)")).toMatch(
      /outline-offset:\s*-2px/,
    );
  });
});
