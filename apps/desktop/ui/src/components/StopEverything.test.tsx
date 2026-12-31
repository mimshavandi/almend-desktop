import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { StopRunning, StopSummary } from "../ipc/types";
import { textOf } from "../messages/useT";
import { TooltipProvider } from "./primitives";
import { StopEverythingButton, stopsText, summaryToast, useStopEverything } from "./StopEverything";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const en = textOf("common", "en");

const summary = (over: Partial<StopSummary> = {}): StopSummary => ({
  idle: false,
  answers: 2,
  answers_left: 0,
  job_stopped: false,
  model_calls: 0,
  job_left: false,
  jobs_paused: true,
  jobs_were_paused: false,
  jobs_error: null,
  node: { state: "not_paired" },
  ...over,
});

describe("what Stop everything says (design StopEverything)", () => {
  it("counts what it would stop", () => {
    expect(stopsText({ answers: 1, jobs: 2, model_calls: 0 }, en)).toBe("Stops 1 answer and 2 background jobs");
    expect(stopsText({ answers: 3, jobs: 0, model_calls: 0 }, en)).toBe("Stops 3 answers");
    expect(stopsText({ answers: 1, jobs: 1, model_calls: 2 }, en)).toBe(
      "Stops 1 answer, 1 background job and 2 model requests",
    );
  });

  it("says what was stopped and that jobs are paused, with Resume jobs", () => {
    const resume = vi.fn();
    const t = summaryToast(summary(), resume, en);
    expect(t.tone).toBe("success");
    expect(t.title).toBe("Stopped 2 answers and paused background jobs.");
    expect(t.action?.label).toBe("Resume jobs");
    t.action?.onAction();
    expect(resume).toHaveBeenCalledWith(true, false);
  });

  it("says a job that was stopped, and when only the jobs were", () => {
    expect(summaryToast(summary({ answers: 0, job_stopped: true }), vi.fn(), en).title).toBe(
      "Stopped a background job and paused background jobs.",
    );
  });

  it("says nothing was running when it did nothing, with no Resume jobs", () => {
    const t = summaryToast(summary({ idle: true, answers: 0, jobs_paused: false }), vi.fn(), en);
    expect(t).toEqual({ tone: "info", title: "Nothing was running." });
  });

  it("names what didn't stop: an answer, the jobs here, the Node", () => {
    const resume = vi.fn();
    const one = summaryToast(summary({ answers_left: 1 }), resume, en);
    expect(one.tone).toBe("warning");
    expect(one.title).toContain("One answer didn't stop in time and may still be saved.");
    const two = summaryToast(summary({ answers: 3, answers_left: 2 }), resume, en);
    expect(two.title).toContain("2 answers didn't stop in time and may still be saved.");
    const node = summaryToast(summary({ node: { state: "no_answer", message: "x" } }), resume, en);
    expect(node.title).toContain("Your Node didn't answer, so its jobs are still running.");
    const jobs = summaryToast(summary({ jobs_paused: false, jobs_error: "No database." }), resume, en);
    expect(jobs.title).toContain("Background jobs weren't paused. No database.");
    // A reason with spaces at its edges loses them; one of only spaces counts as none.
    const padded = summaryToast(summary({ jobs_paused: false, jobs_error: "  No database.  " }), resume, en);
    expect(padded.title).toContain("Background jobs weren't paused. No database.");
    expect(padded.title).not.toContain("  ");
    const blank = summaryToast(summary({ jobs_paused: false, jobs_error: "   " }), resume, en);
    expect(blank.title).toContain("Background jobs weren't paused.");
    expect(blank.title).not.toMatch(/paused\.\s+\S/);
    expect(jobs.action).toBeUndefined();
  });

  it("resumes the Node's jobs too when it paused them", () => {
    const resume = vi.fn();
    summaryToast(summary({ node: { state: "paused", resumable: true } }), resume, en).action?.onAction();
    expect(resume).toHaveBeenCalledWith(true, true);
  });
});

function fake(running: StopRunning, result: StopSummary = summary()) {
  const calls: string[] = [];
  const api = {
    stopEverythingRunning: async () => running,
    stopEverything: vi.fn(async () => {
      calls.push("stop");
      running = { answers: 0, jobs: 0, model_calls: 0 };
      return result;
    }),
    addonsSetPaused: vi.fn(async (p: boolean) => {
      calls.push(`paused:${p}`);
      return null;
    }),
    nodeAddonsSetPaused: vi.fn(async (p: boolean) => {
      calls.push(`node:${p}`);
      return p;
    }),
  };
  return { api: api as unknown as Api & typeof api, calls };
}

let harness: { stop: () => Promise<void> } = { stop: async () => {} };

function Harness({ api }: { api: Api }) {
  const busy = useRef(false);
  const s = useStopEverything(api, null, busy);
  harness = s;
  return (
    <StopEverythingButton running={s.running} stopping={s.stopping} onStop={() => void s.stop()} shortcut="Ctrl+Shift+." />
  );
}

const mount = (api: Api) =>
  render(
    <ToastProvider>
      <TooltipProvider>
        <Harness api={api} />
      </TooltipProvider>
    </ToastProvider>,
  );

describe("the Stop everything button", () => {
  it("is not there while nothing runs", async () => {
    const { api } = fake({ answers: 0, jobs: 0, model_calls: 0 });
    mount(api);
    await act(async () => {});
    expect(screen.queryByRole("button", { name: "Stop everything" })).toBeNull();
  });

  it("shows while an answer runs, stops, says so politely and offers Resume jobs", async () => {
    const { api, calls } = fake({ answers: 2, jobs: 0, model_calls: 0 });
    mount(api);
    const button = await screen.findByRole("button", { name: "Stop everything" });
    expect(button.getAttribute("aria-keyshortcuts")).toBe("Ctrl+Shift+.");
    fireEvent.click(button);
    expect(await screen.findByText("Stopped 2 answers and paused background jobs.")).toBeTruthy();
    expect(api.stopEverything).toHaveBeenCalledTimes(1);
    // The result is a status, not an alert.
    expect(screen.queryByRole("alert")).toBeNull();
    // Resume jobs turns the switch off again, here only (no Node was paused).
    fireEvent.click(screen.getByRole("button", { name: "Resume jobs" }));
    await waitFor(() => expect(calls).toEqual(["stop", "paused:false"]));
    expect(await screen.findByText("Background jobs resumed.")).toBeTruthy();
  });

  it("is disabled and says Stopping… while it works, and a second request does nothing", async () => {
    const { api } = fake({ answers: 1, jobs: 1, model_calls: 0 });
    let release: (s: StopSummary) => void = () => {};
    api.stopEverything.mockImplementationOnce(() => new Promise<StopSummary>((r) => (release = r)));
    mount(api);
    const button = await screen.findByRole("button", { name: "Stop everything" });
    fireEvent.click(button);
    const busy = await screen.findByRole("button", { name: "Stopping…" });
    expect((busy as HTMLButtonElement).disabled).toBe(true);
    // The keyboard and the Mac menu call stop() too: it is refused while one runs.
    await act(async () => {
      await harness.stop();
    });
    expect(api.stopEverything).toHaveBeenCalledTimes(1);
    await act(async () => release(summary()));
    expect(await screen.findByText("Stopped 2 answers and paused background jobs.")).toBeTruthy();
  });

  it("leaves a Node pause the person set alone: no Resume jobs for it", () => {
    const t = summaryToast(
      summary({ jobs_were_paused: true, node: { state: "paused", resumable: false } }),
      vi.fn(),
      en,
    );
    expect(t.action).toBeUndefined();
  });

  it("says a job that hadn't ended in time may still finish, and doesn't call it stopped", () => {
    const t = summaryToast(summary({ job_left: true, job_stopped: false, answers: 0 }), vi.fn(), en);
    expect(t.tone).toBe("warning");
    expect(t.title).toContain("A background job didn't end in time and may still finish.");
    expect(t.title).not.toContain("Stopped a background job");
  });

  it("leaves a pause the person set alone: no Resume jobs for it", () => {
    const t = summaryToast(summary({ jobs_were_paused: true }), vi.fn(), en);
    expect(t.title).toBe("Stopped 2 answers and background jobs were already paused.");
    expect(t.action).toBeUndefined();
  });

  it("says why it could not stop, keeping the button for another try", async () => {
    const { api } = fake({ answers: 1, jobs: 0, model_calls: 0 });
    api.stopEverything.mockRejectedValueOnce({ code: "node", message: "Boom." });
    mount(api);
    fireEvent.click(await screen.findByRole("button", { name: "Stop everything" }));
    expect(await screen.findByText(/Couldn't stop everything\. .*Boom\./)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Stop everything" })).toBeTruthy();
  });
});
