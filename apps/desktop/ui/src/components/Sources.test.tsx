import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { MessageSources } from "../ipc/types";
import { textOf } from "../messages/useT";
import { Sources, configureSources } from "./Sources";

afterEach(cleanup);

const en = textOf("chat", "en");

const cite = { label: "S1", chunk_id: 1, file_id: "f", display_path: "docs/plan.md", start_line: 3, end_line: 9 };

describe("Sources", () => {
  it("shows loading, then the files and lines the answer was given", async () => {
    let resolve: (s: MessageSources | null) => void = () => {};
    configureSources(() => new Promise((r) => (resolve = r)));
    render(<Sources messageId="m1" />);
    expect(screen.getByTestId("sources-loading")).toBeTruthy();
    resolve({ mode: "hybrid", citations: [cite] });
    await waitFor(() => expect(screen.getByTestId("source").textContent).toBe("[S1] docs/plan.md lines 3–9"));
    expect(screen.queryByTestId("sources-keyword-only")).toBeNull();
  });

  it("says the project's files weren't searched, not that nothing matched, while the search model is missing", async () => {
    configureSources(async () => ({ mode: "keyword", citations: [], project_unsearched: true }));
    render(<Sources messageId="m2" />);
    await waitFor(() => expect(screen.getByTestId("sources-keyword-only")).toBeTruthy());
    expect(screen.getByTestId("sources-keyword-only").textContent).toBe(en("sources-keyword-only"));
    expect(screen.queryByTestId("sources-empty")).toBeNull();
  });

  it("says the project's files weren't searched even when an attached document was read; not for a chat outside a project", async () => {
    const doc = { ...cite, label: "S1", display_path: "report.pdf", document: true };
    configureSources(async () => ({ mode: "keyword", citations: [doc], project_unsearched: true }));
    const first = render(<Sources messageId="m5" />);
    await waitFor(() => expect(screen.getByTestId("source")).toBeTruthy());
    expect(screen.getByTestId("sources-keyword-only").textContent).toBe(en("sources-keyword-only"));
    first.unmount();
    configureSources(async () => ({ mode: "keyword", citations: [doc] }));
    render(<Sources messageId="m6" />);
    await waitFor(() => expect(screen.getByTestId("source")).toBeTruthy());
    expect(screen.queryByTestId("sources-keyword-only")).toBeNull();
  });

  it("says when passages of the documents didn't fit, and lists a document without line numbers", async () => {
    const doc = { ...cite, label: "S2", display_path: "terms.pdf", document: true };
    configureSources(async () => ({ mode: "keyword", citations: [doc], documents_left_out: 2 }));
    const first = render(<Sources messageId="m7" />);
    await waitFor(() => expect(screen.getByTestId("source").textContent).toBe("[S2] terms.pdf"));
    expect(screen.getByTestId("sources-left-out").textContent).toContain("2 passages of your documents didn't fit");
    first.unmount();
    configureSources(async () => ({ mode: "keyword", citations: [], documents_left_out: 1 }));
    render(<Sources messageId="m8" />);
    await waitFor(() => expect(screen.getByTestId("sources-left-out")).toBeTruthy());
    expect(screen.queryByTestId("sources-empty")).toBeNull();
  });

  it("shows nothing outside a project chat", async () => {
    configureSources(async () => null);
    const { container } = render(<Sources messageId="m3" />);
    await waitFor(() => expect(container.textContent).toBe(""));
  });

  it("says when the sources can't be loaded, and can try again", async () => {
    let fail = true;
    configureSources(async () => {
      if (fail) throw new Error("db");
      return { mode: "hybrid", citations: [cite] };
    });
    render(<Sources messageId="m4" />);
    await waitFor(() => expect(screen.getByTestId("sources-error")).toBeTruthy());
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.getByTestId("source")).toBeTruthy());
  });
});
