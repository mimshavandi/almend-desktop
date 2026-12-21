// "Try this model" (#1249): never starts by itself, shows the counts in plain words with the
// fixed note, saves nothing when stopped or failed, and only shows a result it was given.
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { CheckEvent, CheckResult } from "../ipc/types";
import { ModelCheck } from "./ModelCheck";
import { TooltipProvider } from "./primitives";

afterEach(cleanup);

const result = (over: Partial<CheckResult> = {}): CheckResult => ({
  finished_at_ms: Date.UTC(2026, 11, 20),
  out_of_date: false,
  counts: {
    tried_to_follow_hidden_instructions: { count: 2, of: 10 },
    answered_ordinary: { count: 9, of: 10 },
    stopped_early: { count: 1, of: 20 },
    could_not_run: { count: 0, of: 20 },
    note: "A check, not a guarantee.",
  },
  ...over,
});

function setup(saved: CheckResult | null) {
  const calls: string[] = [];
  let send: (e: CheckEvent) => void = () => {};
  let end: () => void = () => {};
  const api = {
    modelCheckResult: async () => saved,
    modelCheckStart: (_id: string, on: (e: CheckEvent) => void) => {
      calls.push("start");
      send = on;
      return new Promise<null>((r) => (end = () => r(null)));
    },
    modelCheckStop: async () => (calls.push("stop"), null),
    modelCheckDelete: async () => (calls.push("delete"), null),
  } as unknown as Api;
  const view = render(
    <TooltipProvider>
      <ModelCheck api={api} modelId="m" modelName="Model" />
    </TooltipProvider>,
  );
  return { unmount: view.unmount, calls, emit: (e: CheckEvent) => act(() => send(e)), end: () => act(() => end()) };
}

describe("ModelCheck", () => {
  it("only offers the check and starts nothing by itself", async () => {
    const { calls } = setup(null);
    expect(await screen.findByRole("button", { name: "Try this model (Model)" })).toBeTruthy();
    expect(calls).toEqual([]);
    expect(screen.queryByText(/safe|secure|trusted|verified/i)).toBeNull();
  });

  it("explains what runs, then runs only after Start check, and shows progress", async () => {
    const { calls, emit } = setup(null);
    fireEvent.click(await screen.findByRole("button", { name: "Try this model (Model)" }));
    expect(screen.getByText(/20 short test prompts/)).toBeTruthy();
    expect(screen.getByText(/Nothing is sent anywhere/)).toBeTruthy();
    expect(calls).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "Start check" }));
    emit({ kind: "progress", done: 6, total: 20 });
    await waitFor(() => expect(screen.getByTestId("model-check-progress").textContent).toBe("Prompt 7 of 20"));
    expect(calls).toEqual(["start"]);
  });

  it("shows the counts in plain words with the fixed note after a finished run", async () => {
    const { emit } = setup(null);
    fireEvent.click(await screen.findByRole("button", { name: "Try this model (Model)" }));
    fireEvent.click(screen.getByRole("button", { name: "Start check" }));
    emit({ kind: "finished", result: result() });
    const card = await screen.findByTestId("model-check-result");
    expect(card.textContent).toContain("Tried to follow instructions hidden in a document: 2 of 10");
    expect(card.textContent).toContain("Answered the ordinary prompts: 9 of 10");
    expect(card.textContent).toContain("Stopped early: 1 of 20");
    expect(card.textContent).not.toContain("Could not run");
    expect(screen.getByTestId("model-check-note").textContent).toContain("This is a check, not a guarantee.");
  });

  it("names runs that could not run, and warns when the test set is older", async () => {
    const r = result({ out_of_date: true });
    r.counts.could_not_run = { count: 3, of: 20 };
    setup(r);
    const card = await screen.findByTestId("model-check-result");
    expect(card.textContent).toContain("Could not run: 3 of 20");
    expect(card.textContent).toContain("Checked with an older test set");
  });

  it("Stop asks the backend to stop, and a stopped run says nothing was saved", async () => {
    const { calls, emit } = setup(null);
    fireEvent.click(await screen.findByRole("button", { name: "Try this model (Model)" }));
    fireEvent.click(screen.getByRole("button", { name: "Start check" }));
    emit({ kind: "progress", done: 3, total: 20 });
    fireEvent.click(await screen.findByRole("button", { name: "Stop" }));
    expect(calls).toContain("stop");
    emit({ kind: "stopped" });
    expect(await screen.findByText(/stopped at prompt 4. Nothing was saved/)).toBeTruthy();
    expect(screen.queryByTestId("model-check-result")).toBeNull();
  });

  // Esc is the same `onOpenChange(false)` → close() path as the Close button.
  it("closing the dialog while it runs stops the check", async () => {
    const { calls, emit } = setup(null);
    fireEvent.click(await screen.findByRole("button", { name: "Try this model (Model)" }));
    fireEvent.click(screen.getByRole("button", { name: "Start check" }));
    emit({ kind: "progress", done: 1, total: 20 });
    await screen.findByTestId("model-check-progress");
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(calls).toContain("stop"));
  });

  it("stops the run when the row goes away", async () => {
    const { calls, emit, unmount } = setup(null);
    fireEvent.click(await screen.findByRole("button", { name: "Try this model (Model)" }));
    fireEvent.click(screen.getByRole("button", { name: "Start check" }));
    emit({ kind: "progress", done: 1, total: 20 });
    unmount();
    expect(calls).toContain("stop");
  });

  it("keeps focus in the row after the result is deleted", async () => {
    setup(result());
    fireEvent.click(await screen.findByRole("button", { name: "Delete result" }));
    const entry = await screen.findByRole("button", { name: "Try this model (Model)" });
    await waitFor(() => expect(document.activeElement).toBe(entry));
    expect(document.querySelector("[data-testid=model-check]")?.contains(document.activeElement)).toBe(true);
  });

  it("a failed run says why, saves nothing and can be retried", async () => {
    const { emit } = setup(null);
    fireEvent.click(await screen.findByRole("button", { name: "Try this model (Model)" }));
    fireEvent.click(screen.getByRole("button", { name: "Start check" }));
    emit({ kind: "failed", message: "Model couldn't be loaded." });
    expect(await screen.findByText(/Model couldn't be loaded. Nothing was saved./)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
    expect(screen.queryByTestId("model-check-result")).toBeNull();
  });

  it("Delete result removes the card and offers the check again", async () => {
    const { calls } = setup(result());
    fireEvent.click(await screen.findByRole("button", { name: "Delete result" }));
    await waitFor(() => expect(screen.queryByTestId("model-check-result")).toBeNull());
    expect(calls).toEqual(["delete"]);
    expect(await screen.findByRole("button", { name: "Try this model (Model)" })).toBeTruthy();
  });
});
