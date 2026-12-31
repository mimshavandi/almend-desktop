import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { shownLang, textOf, useT } from "./useT";

afterEach(cleanup);

describe("the text a screen reads", () => {
  it("shows English in an area that doesn't list the language", () => {
    expect(shownLang("chat", "de")).toBe("en");
    expect(textOf("chat", "de").lang).toBe("en");
    expect(shownLang("tour", "de")).toBe("de");
  });

  it("writes the repair line and the skill chip as whole sentences, in English as before", () => {
    const t = textOf("chat", "en");
    const kinds = ["page", "app", "diagram", "image", "document", "code"];
    expect(kinds.map((kind) => t("fix-auto", { kind, n: "1", of: "3" }))).toEqual([
      "Fixing a page error (1 of 3)…",
      "Fixing an app error (1 of 3)…",
      "Fixing a diagram error (1 of 3)…",
      "Fixing an image error (1 of 3)…",
      "Fixing a document error (1 of 3)…",
      "Fixing code error (1 of 3)…",
    ]);
    expect(kinds.map((kind) => t("fix-asked", { kind }))).toEqual([
      "Asked to fix a page error",
      "Asked to fix an app error",
      "Asked to fix a diagram error",
      "Asked to fix an image error",
      "Asked to fix a document error",
      "Asked to fix code error",
    ]);
    expect(t("skill-chip-missing", { name: "Summarize" })).toBe("Skill: Summarize · missing");
    expect(t("skill-help", { hasDescription: "yes", description: "Shortens text." })).toBe("Shortens text. Applies from the next answer. It never skips a tool approval.");
    expect(t("skill-help", { hasDescription: "no", description: "" })).toBe("Applies from the next answer. It never skips a tool approval.");
  });

  it("shows a message's id, and logs once, when the message can't be read, so the screen stays up", () => {
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const t = textOf("chat", "en");
      expect(t("no-such-message")).toBe("no-such-message");
      expect(t("no-such-message")).toBe("no-such-message");
      expect(t("skill-chip")).toBe("skill-chip");
      expect(t.attr("menu-pin", "title")).toBe("menu-pin.title");
      expect(log.mock.calls.map((c) => String(c[0]))).toEqual([
        expect.stringContaining("no message no-such-message"),
        expect.stringContaining("skill-chip"),
        expect.stringContaining("menu-pin has no .title"),
      ]);
    } finally {
      log.mockRestore();
    }
  });

  it("keeps a component on screen when its id is missing, next to the text that is there", () => {
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const Screen = ({ id }: { id: string }) => {
        const t = useT("chat");
        return (
          <main>
            <h1>{t("welcome-title")}</h1>
            <p data-testid="bad">{t(id)}</p>
          </main>
        );
      };
      render(<Screen id="typo-in-id" />);
      expect(screen.getByTestId("bad").textContent).toBe("typo-in-id");
      expect(screen.getByRole("heading").textContent).not.toBe("welcome-title");
    } finally {
      log.mockRestore();
    }
  });
});
