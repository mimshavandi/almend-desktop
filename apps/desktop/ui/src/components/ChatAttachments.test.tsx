import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { textOf } from "../messages/useT";
import { AttachNotes, FileChips, fileSize, middleCut, providerHelp } from "./ChatAttachments";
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
};

describe("ChatAttachments", () => {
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
