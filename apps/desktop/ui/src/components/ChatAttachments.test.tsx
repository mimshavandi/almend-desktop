import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { textOf } from "../messages/useT";
import { AttachNotes, FileChips, fileSize, middleCut, notAttached, providerHelp, scrollToShow } from "./ChatAttachments";
import { TooltipProvider } from "./primitives";

afterEach(cleanup);

const t = textOf("chat", "en");
const COPY_HELP = "Almend keeps a copy in this chat. Changes to the original file don't show here.";
const MISSING_HELP = "This file can't be read any more. Remove it and attach it again.";

const file = {
  id: "f1",
  conversation_id: "c1",
  name: "umsatz-filialen-2026-quartal-3.csv",
  media_type: "text/csv",
  size: 2_400_000,
  sha256: "0".repeat(64),
  created_at: 0,
  missing: false,
  thumbnail: null,
};

describe("ChatAttachments", () => {
  it("a refusal notice is one sentence for one file, else a lead-in and at most five lines (#2053)", () => {
    const why = (name: string) => ({ name, reason: "it's larger than 50 MB." });
    expect(notAttached([why("a.csv")], 1, t)).toEqual({ title: "a.csv wasn't attached: it's larger than 50 MB." });
    expect(notAttached([why("a.csv")], 3, t)).toEqual({
      title: "1 of 3 files wasn't attached:",
      lines: ["a.csv: it's larger than 50 MB."],
    });
    const eight = ["1", "2", "3", "4", "5", "6", "7", "8"].map((n) => why(`${n}.csv`));
    const all = notAttached(eight, 8, t);
    expect(all.title).toBe("8 files weren't attached:");
    expect(all.lines).toHaveLength(6);
    expect(all.lines?.[4]).toBe("5.csv: it's larger than 50 MB.");
    expect(all.lines?.[5]).toBe("and 3 more");
  });

  it("a picture too large for any model is refused in the window's own words, not the engine's (#2079)", () => {
    const big = { name: "scan.png", reason: "the engine's words", code: "picture_too_large" };
    expect(notAttached([big], 1, t)).toEqual({
      title: "scan.png wasn't attached: even made smaller, it's over 3.75 MB, the most a model can be sent.",
    });
    expect(notAttached([big], 2, t).lines).toEqual([
      "scan.png: even made smaller, it's over 3.75 MB, the most a model can be sent.",
    ]);
  });

  it("a focused chip scrolls the row as little as it can to show it whole, clear of the fade", () => {
    // A 300 px row scrolled to 100, with a 32 px fade.
    expect(scrollToShow(100, 300, 150, 80, 32)).toBe(100);
    expect(scrollToShow(100, 300, 110, 80, 32)).toBe(78);
    expect(scrollToShow(100, 300, 350, 80, 32)).toBe(162);
    expect(scrollToShow(10, 300, 20, 80, 32)).toBe(0);
  });

  it("the chips sit in one row: ←/→, Home and End move between them, and the copy text is behind the ⓘ (#2053)", () => {
    const files = ["a.csv", "b.csv", "c.csv"].map((name, i) => ({ ...file, id: `f${i}`, name }));
    render(
      <TooltipProvider>
        <FileChips files={files} copying={[]} provider={null} onRemove={() => {}} removeRef={() => {}} />
      </TooltipProvider>,
    );
    const remove = (name: string) => screen.getByRole("button", { name: `Remove ${name}` });
    remove("a.csv").focus();
    fireEvent.keyDown(remove("a.csv"), { key: "ArrowRight" });
    expect(document.activeElement).toBe(remove("b.csv"));
    fireEvent.keyDown(remove("b.csv"), { key: "End" });
    expect(document.activeElement).toBe(remove("c.csv"));
    fireEvent.keyDown(remove("c.csv"), { key: "ArrowRight" });
    expect(document.activeElement).toBe(remove("c.csv"));
    fireEvent.keyDown(remove("c.csv"), { key: "Home" });
    expect(document.activeElement).toBe(remove("a.csv"));
    fireEvent.keyDown(remove("a.csv"), { key: "ArrowLeft" });
    expect(document.activeElement).toBe(remove("a.csv"));
    // The label is for screen readers; the copy text describes the ⓘ at the end of the row.
    expect(screen.getByText("Files in this chat").className).toBe("sr-only");
    const about = screen.getByRole("button", { name: "About attached files" });
    expect(document.getElementById(about.getAttribute("aria-describedby") ?? "")?.textContent).toBe(COPY_HELP);
  });

  it("sizes and long names read as designed", () => {
    expect(fileSize(676, t)).toBe("676 B");
    expect(fileSize(2_458, t)).toBe("2.5 KB");
    expect(fileSize(2_400_000, t)).toBe("2.4 MB");
    expect(middleCut("orders.csv")).toBe("orders.csv");
    const cut = middleCut(file.name);
    expect(cut).toHaveLength(28);
    expect(cut.endsWith("quartal-3.csv")).toBe(true);
    expect(cut).toContain("…");
  });

  it("names the provider only when the model isn't on this device", () => {
    const chips = (provider: string | null) =>
      render(
        <TooltipProvider>
          <FileChips files={[file]} copying={[]} provider={provider} onRemove={() => {}} removeRef={() => {}} />
        </TooltipProvider>,
      );
    chips(null);
    expect(screen.getByText(COPY_HELP)).toBeTruthy();
    expect(screen.queryByText(/gets what the data tools compute/)).toBeNull();
    expect(screen.getByTitle(file.name)).toBeTruthy();
    expect(screen.getByRole("list", { name: "Files in this chat" })).toBeTruthy();
    cleanup();
    chips("Anthropic");
    expect(screen.getByText(new RegExp(providerHelp("Anthropic", [file], t).slice(0, 40)))).toBeTruthy();
    expect(screen.getByText(/A narrow question can show single entries\./)).toBeTruthy();
  });

  it("a picture whose thumbnail can't be drawn shows the picture icon, still marked for the next message", () => {
    const pic = { ...file, id: "p", name: "scan.png", media_type: "image/png", thumbnail: null };
    const { container } = render(
      <TooltipProvider>
        <FileChips files={[pic]} copying={[]} provider={null} onRemove={() => {}} removeRef={() => {}} />
      </TooltipProvider>,
    );
    expect(container.querySelector(".chat-file-thumb img")).toBeNull();
    expect(container.querySelector(".chat-file-thumb svg.lucide-image")).not.toBeNull();
    expect(container.querySelector(".chat-file-next")).not.toBeNull();
    expect(screen.getByTitle("scan.png, goes with your next message")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Remove scan.png" })).toBeTruthy();
  });

  it("a file whose copy is gone warns, and can still be removed", () => {
    render(
      <TooltipProvider>
        <FileChips files={[{ ...file, missing: true }]} copying={[]} provider={null} onRemove={() => {}} removeRef={() => {}} />
      </TooltipProvider>,
    );
    expect(screen.getByRole("img", { name: MISSING_HELP })).toBeTruthy();
    expect(screen.getByTitle(MISSING_HELP)).toBeTruthy();
    expect(screen.getByRole("button", { name: `Remove ${file.name}` })).toBeTruthy();
  });
});

describe("documents", () => {
  const pdf = { ...file, id: "d1", name: "report.pdf", media_type: "application/pdf" };

  it("tell a provider about passages, and a table about computed numbers, each only when attached", () => {
    expect(providerHelp("Anthropic", [pdf], t)).toBe(
      "Anthropic gets the passages of the documents that match each question, as text, or the whole text of a short document.",
    );
    const both = providerHelp("Anthropic", [pdf, file], t);
    expect(both).toMatch(/^Anthropic gets what the data tools compute/);
    expect(both).toMatch(/gets the passages of the documents/);
  });

  it("show a document chip with no table help", () => {
    render(
      <TooltipProvider>
        <FileChips files={[pdf]} copying={[]} provider="Anthropic" onRemove={() => {}} removeRef={() => {}} />
      </TooltipProvider>,
    );
    expect(screen.getByTitle("report.pdf")).toBeTruthy();
    expect(screen.queryByText(/data tools compute/)).toBeNull();
    expect(screen.getByText(/gets the passages of the documents/)).toBeTruthy();
  });

  it("notes say what was left out, and can be dismissed", () => {
    const onDismiss = vi.fn();
    render(
      <TooltipProvider>
        <AttachNotes notes={[{ name: "report.pdf", note: "Images in the file are not read." }]} onDismiss={onDismiss} />
      </TooltipProvider>,
    );
    expect(screen.getByText("report.pdf: Images in the file are not read.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(onDismiss).toHaveBeenCalled();
  });
});
