import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { ActivityRow, ActivityView, NodeActivityStatus } from "../ipc/types";
import { ActivityLog } from "./ActivityLog";

afterEach(() => {
  cleanup();
  localStorage.clear();
});

// The older tests read the two-line rows; the compact rows have their own tests below.
beforeEach(() => localStorage.setItem("dn.activityDensity", "comfortable"));

const NONE = { total: 0, by_result: [], by_tool: [] };
const NOW = new Date(2026, 11, 15, 15, 0);
const at = (h: number, day = 15) => new Date(2026, 11, day, h, 0).getTime();

function row(over: Partial<ActivityRow>): ActivityRow {
  return {
    id: 1,
    at_ms: at(14),
    source: "local",
    capability_id: "mcp.issues.create",
    title: "Create issue",
    server_id: "issues",
    risk: "LowWrite",
    who: { kind: "chat", id: "c1" },
    approval: "this_call",
    outcome: "done",
    reason: null,
    arguments: '{"title":"Bug"}',
    fingerprint: null,
    via_device: null,
    settle_key: null,
    confirmed: false,
    answered_at_ms: null,
    chat_title: "Planning",
    incognito: false,
    output: null,
    output_fingerprint: null,
    ...over,
  };
}

/** Matches the smallest element whose whole text (across <bdi> parts) fits. */
const whole = (re: RegExp) => (_: string, el: Element | null) =>
  el !== null && re.test(el.textContent ?? "") && ![...el.children].some((c) => re.test(c.textContent ?? ""));

const NO_NODE: NodeActivityStatus = {
  paired: false,
  name: null,
  last_copied_ms: null,
  problem: null,
  delete_pending: false,
  failures: 0,
};
const NODE: NodeActivityStatus = { ...NO_NODE, paired: true, name: "Home server", last_copied_ms: NOW.getTime() - 12 * 60_000 };

function api(view: Partial<ActivityView>, extra: Partial<Api> = {}): Api {
  return {
    listActivity: vi.fn(async () => ({ entries: [], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0, ...view })),
    deleteActivity: vi.fn(async () => null),
    setActivityFullText: vi.fn(async () => null),
    nodeActivityStatus: vi.fn(async () => NO_NODE),
    retryNodeActivity: vi.fn(async () => NO_NODE),
    ...extra,
  } as unknown as Api;
}

describe("ActivityLog", () => {
  it("shows counts per result and per tool, the latest rows, and says the rest is in the export", async () => {
    render(
      <ActivityLog
        now={() => NOW}
        api={api({
          entries: [row({ id: 3 })],
          summary: {
            total: 12,
            by_result: [
              { outcome: "done", count: 10 },
              { outcome: "failed", count: 2 },
            ],
            by_tool: [{ server_id: "issues", title: "Create issue", count: 12 }],
          },
        })}
      />,
    );
    const summary = await screen.findByTestId("activity-summary");
    expect(summary.textContent).toBe("12Calls in 90 days10Done2Failed");
    expect(screen.getByText("Create issue", { selector: ".tool-line span" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
  });

  it("exports the log with the filters that are on, and is off when there is nothing to export", async () => {
    const exportActivity = vi.fn(async () => "/tmp/almend-activity.jsonl");
    const full = { total: 1, by_result: [{ outcome: "done" as const, count: 1 }], by_tool: [{ server_id: "c", title: "T", count: 1 }] };
    const { unmount } = render(<ActivityLog now={() => NOW} api={api({ entries: [row({})], summary: full }, { exportActivity } as Partial<Api>)} />);
    const button = await screen.findByRole("button", { name: "Export activity log" });
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(button);
    await waitFor(() => expect(exportActivity).toHaveBeenCalledWith({ who_kind: null, outcome: null, text: null, before_id: null }));
    expect(await screen.findByText("Activity log exported")).toBeTruthy();
    unmount();
    render(<ActivityLog now={() => NOW} api={api({})} />);
    await screen.findByText("Nothing yet");
    expect((screen.getByRole("button", { name: "Export activity log" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("lists rows by day with who asked, who allowed it and the result", async () => {
    render(
      <ActivityLog
        now={() => NOW}
        api={api({
          entries: [
            row({ id: 3 }),
            row({ id: 2, at_ms: at(9, 14), who: { kind: "addon", id: "d", name: "Digest", job: "Morning" }, approval: "held", outcome: "refused", reason: "Not approved", arguments: null }),
          ],
        })}
      />,
    );
    expect((await screen.findAllByText("Create issue")).length).toBe(2);
    expect(screen.getByText("Today")).toBeTruthy();
    expect(screen.getByText("Yesterday")).toBeTruthy();
    expect(screen.getByText(/Chat · Planning · You \(this call\)/)).toBeTruthy();
    expect(screen.getByText(whole(/Add-on · Digest · Morning · A held answer/))).toBeTruthy();
    expect(screen.getByText("Refused")).toBeTruthy();
    expect(screen.getByText("Not approved")).toBeTruthy();
  });

  it("shows arguments behind Show, and says a sensitive row keeps only a fingerprint", async () => {
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 2, arguments: null, fingerprint: "7f3a9c21d4e5b6a7", risk: "Sensitive" }), row({ id: 1 })] })} />);
    const [first, second] = await screen.findAllByRole("button", { name: /^What .* was given/ });
    fireEvent.click(second!);
    expect(screen.getByText('{"title":"Bug"}')).toBeTruthy();
    fireEvent.click(first!);
    expect(screen.getByText(/Almend kept a fingerprint of what it was given/)).toBeTruthy();
    expect(screen.getByText("7f3a9c21d4e5b6a7")).toBeTruthy();
  });

  it("waits for a pause in typing before it searches", async () => {
    const list = vi.fn(async () => ({ entries: [row({ id: 1 })], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 }));
    render(<ActivityLog api={api({}, { listActivity: list } as Partial<Api>)} />);
    await screen.findByText("Create issue", { selector: "b" });
    const box = screen.getByLabelText("Search tools and chats");
    fireEvent.change(box, { target: { value: "z" } });
    fireEvent.change(box, { target: { value: "zz" } });
    expect(list).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
    expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ text: "zz" }));
  });

  it("drops a late answer to an older filter", async () => {
    const view = (title: string) => ({ entries: [row({ id: 1, title })], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 });
    let release: (v: ReturnType<typeof view>) => void = () => {};
    const list = vi
      .fn()
      .mockResolvedValueOnce(view("First"))
      .mockImplementationOnce(() => new Promise((r) => (release = r)))
      .mockResolvedValue(view("Third"));
    render(<ActivityLog now={() => NOW} api={api({}, { listActivity: list } as Partial<Api>)} />);
    await screen.findByText("First");
    fireEvent.click(screen.getByRole("switch", { name: /Keep full text/ }));
    fireEvent.change(screen.getByLabelText("Search tools and chats"), { target: { value: "q" } });
    expect(await screen.findByText("Third")).toBeTruthy();
    release(view("Stale"));
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.queryByText("Stale")).toBeNull();
    expect(screen.getByText("Third")).toBeTruthy();
  });

  it("says when nothing was recorded, with no filters to use", async () => {
    const list = vi.fn(async () => ({ entries: [], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 }));
    render(<ActivityLog api={api({}, { listActivity: list } as Partial<Api>)} />);
    expect(await screen.findByText(/Almend's own tools for/)).toBeTruthy();
    expect(screen.queryByLabelText("Search tools and chats")).toBeNull();
  });

  it("says when a filter matches nothing, and clears it", async () => {
    const some = { entries: [row({ id: 1 })], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 };
    const list = vi.fn(async (f: { text: string | null }) => (f.text === "zzz" ? { ...some, entries: [] } : some));
    render(<ActivityLog api={api({}, { listActivity: list } as Partial<Api>)} />);
    await screen.findByText("Create issue", { selector: "b" });
    fireEvent.change(screen.getByLabelText("Search tools and chats"), { target: { value: "zzz" } });
    expect(await screen.findByText("No activity matches.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    await waitFor(() => expect(screen.queryByText("No activity matches.")).toBeNull());
  });

  it("the three filters share one pattern, a label above the control, and Delete sits in the header", async () => {
    const { container } = render(<ActivityLog api={api({ entries: [row({ id: 1 })] })} />);
    await screen.findByText("Create issue", { selector: "b" });
    const filters = container.querySelector(".filter-bar")!;
    const fields = [...filters.children];
    expect(fields).toHaveLength(3);
    for (const [i, label] of ["Search tools and chats", "Who asked", "Result"].entries()) {
      // The search sits in a wrapper that also holds the magnifier, inside the input's box.
      const field = i === 0 ? fields[0]!.querySelector(".dn-field")! : fields[i]!;
      expect(field.classList.contains("dn-field")).toBe(true);
      // The label is the field's first child, so it is drawn above the control.
      expect(field.firstElementChild?.tagName).toBe("LABEL");
      expect(field.firstElementChild?.textContent).toBe(label);
    }
    const del = screen.getByRole("button", { name: "Delete activity" });
    expect(filters.contains(del)).toBe(false);
    expect(del.closest(".act-head")).not.toBeNull();
  });

  it("warns when calls couldn't be recorded, with the count, and hides it at zero", async () => {
    const { unmount } = render(<ActivityLog api={api({ unrecorded: 3 })} />);
    expect(
      await screen.findByText(/Some activity couldn't be recorded \(3 calls since Almend started or the list was last deleted\)\. The tools still ran, but these calls aren't listed here\./),
    ).toBeTruthy();
    unmount();
    render(<ActivityLog api={api({ unrecorded: 0 })} />);
    await screen.findByText(/Almend.s own tools for/);
    expect(screen.queryByText(/couldn't be recorded/)).toBeNull();
  });

  it("deletes everything after a confirmation, and toggles full text", { timeout: 15000 }, async () => {
    const a = api({ entries: [row({})] });
    render(<ActivityLog now={() => NOW} api={a} />);
    await screen.findByText("Create issue");
    fireEvent.click(screen.getByRole("switch", { name: /Keep full text/ }));
    await waitFor(() => expect(a.setActivityFullText).toHaveBeenCalledWith(true));
    fireEvent.click(screen.getByRole("button", { name: "Delete activity" }));
    expect(await screen.findByText("Delete all activity?")).toBeTruthy();
    await new Promise((r) => setTimeout(r, 700));
    const buttons = screen.getAllByRole("button", { name: "Delete activity" });
    fireEvent.click(buttons[buttons.length - 1]!);
    await waitFor(() => expect(a.deleteActivity).toHaveBeenCalled());
    expect(await screen.findByText("Activity deleted")).toBeTruthy();
    await waitFor(() => expect(screen.queryByText("Activity deleted")).toBeNull(), { timeout: 6000 });
  });

  it("shows a load error with Retry", async () => {
    const list = vi.fn().mockRejectedValueOnce({ code: "x", message: "Couldn't read activity." }).mockResolvedValue({ entries: [], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 });
    render(<ActivityLog api={api({}, { listActivity: list } as Partial<Api>)} />);
    expect(await screen.findByText("Couldn't read activity.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText(/Almend's own tools for/)).toBeTruthy();
  });

  const withNode = (status: NodeActivityStatus, extra: Partial<Api> = {}) =>
    api({ entries: [] }, { nodeActivityStatus: vi.fn(async () => status), ...extra } as Partial<Api>);

  it("shows nothing about a Node when none is paired", async () => {
    render(<ActivityLog now={() => NOW} api={api({})} />);
    await screen.findByText("Nothing yet");
    expect(screen.queryByText(/copied/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("shows nothing about a Node, and no error, in a build without the paid features", async () => {
    const status = vi.fn(async () => {
      throw { code: "not_in_this_build", message: "This copy of Almend was built without the paid features." };
    });
    render(<ActivityLog now={() => NOW} api={api({}, { nodeActivityStatus: status } as Partial<Api>)} />);
    await screen.findByText("Nothing yet");
    await waitFor(() => expect(status).toHaveBeenCalled());
    expect(screen.queryByText(/paid features/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("says when a reachable Node's rows last came across, with no button", async () => {
    render(<ActivityLog now={() => NOW} api={withNode(NODE)} />);
    expect(await screen.findByText(whole(/^Home server: copied 12 minutes ago\.$/))).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("says a Node isn't reachable, that it is tried again, and that a Delete is still to be heard; Retry asks again", async () => {
    const down = { ...NODE, failures: 1, delete_pending: true, last_copied_ms: NOW.getTime() - 2 * 3_600_000, problem: { code: "node_unreachable", message: "x" } };
    const retry = vi.fn(async () => NODE);
    const list = vi.fn(async () => ({ entries: [], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 }));
    render(<ActivityLog now={() => NOW} api={withNode(down, { retryNodeActivity: retry, listActivity: list } as Partial<Api>)} />);
    expect(
      await screen.findByText(whole(/Home server isn't reachable, so its latest activity isn't shown \(last copied 2 hours ago\)\. We keep\s+trying\./)),
    ).toBeTruthy();
    expect(screen.getByText(whole(/^Your Delete hasn't reached Home server yet\. It will when the Node is back\.$/))).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(retry).toHaveBeenCalled());
    expect(await screen.findByText(whole(/^Home server: copied 12 minutes ago\.$/))).toBeTruthy();
    expect(screen.queryByText(/hasn't reached/)).toBeNull();
    // Rows that came across with that try are listed.
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
  });

  it("gives a refusal's reason without promising another try, and a too-old Node its own words", async () => {
    const refused = { ...NODE, failures: 1, problem: { code: "node_refused", message: "The Node's clock is 5 hours behind this computer's. Set it right." } };
    const view = render(<ActivityLog now={() => NOW} api={withNode(refused)} />);
    expect(await screen.findByText(/clock is 5 hours behind/)).toBeTruthy();
    expect(screen.queryByText(/We keep/)).toBeNull();
    view.unmount();
    const old = { ...NODE, failures: 1, problem: { code: "node_version", message: "Your Node is too old." } };
    render(<ActivityLog now={() => NOW} api={withNode(old)} />);
    expect(await screen.findByText(whole(/^Home server is too old to share its activity\. Update it\.$/))).toBeTruthy();
    expect(screen.queryByText(/We keep/)).toBeNull();
  });

  it("names a Node's rows and the device that answered, and asks for them by the Node option", async () => {
    const copied = row({
      id: 5,
      source: "n1",
      who: { kind: "addon", id: "d", name: "Digest", job: "Morning" },
      approval: "held",
      via_device: "Work laptop",
    });
    Element.prototype.scrollIntoView = vi.fn();
    const list = vi.fn(async () => ({ entries: [copied], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 }));
    render(<ActivityLog now={() => NOW} api={withNode(NODE, { listActivity: list } as Partial<Api>)} />);
    expect(await screen.findByText(whole(/Node · Home server · Digest · Morning · A held answer from Work laptop/))).toBeTruthy();
    fireEvent.click(screen.getByRole("combobox", { name: /Who asked/ }));
    fireEvent.click(await screen.findByRole("option", { name: "Node" }));
    await waitFor(() => expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ who_kind: "node" })));
  });

  it("words the Delete dialog for a paired Node, and leaves the Node sentences out without one", { timeout: 15000 }, async () => {
    const open = async (a: Api) => {
      render(<ActivityLog now={() => NOW} api={a} />);
      await screen.findByText("Create issue");
      await waitFor(() => expect((screen.getByRole("button", { name: "Delete activity" }) as HTMLButtonElement).disabled).toBe(false));
      fireEvent.click(screen.getByRole("button", { name: "Delete activity" }));
      await screen.findByText("Delete all activity?");
    };
    await open(withNode(NODE, { listActivity: vi.fn(async () => ({ entries: [row({})], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 })) } as Partial<Api>));
    expect(screen.getByText(/A paired Node keeps its own entries; Delete activity asks it to drop them too/)).toBeTruthy();
    expect(screen.getByText("If you unpair the Node before then, it keeps its entries until you delete them on it.")).toBeTruthy();
    expect(screen.getByText("A Node you pair later is also asked to drop its entries from before this Delete.")).toBeTruthy();
    cleanup();
    await open(api({ entries: [row({})] }));
    expect(screen.getByText(/It doesn't undo anything the tools did/)).toBeTruthy();
    expect(screen.queryByText(/A paired Node keeps/)).toBeNull();
    expect(screen.queryByText(/If you unpair the Node/)).toBeNull();
  });

  it("isolates what the Node sent, so a right-to-left override can't reorder our words, and shows a long message whole", async () => {
    const evil = { ...NODE, name: "\u202Efdp.exe", failures: 1, problem: { code: "node_refused", message: "\u202Eboom ".repeat(10) + "y".repeat(10_000) } };
    const copied = row({ id: 5, source: "n1", who: { kind: "addon", id: "d", name: "\u202EDigest", job: "\u202EJob" }, approval: "held", via_device: "\u202EPhone" });
    const list = vi.fn(async () => ({ entries: [copied], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 }));
    const { container } = render(<ActivityLog now={() => NOW} api={withNode(evil, { listActivity: list } as Partial<Api>)} />);
    await screen.findByText(whole(/Node · .*Digest/));
    const bdis = [...container.querySelectorAll("bdi")].map((b) => b.textContent);
    for (const sent of ["\u202Efdp.exe", "\u202EDigest", "\u202EJob", "\u202EPhone"]) expect(bdis).toContain(sent);
    expect(bdis.some((t) => t?.startsWith("\u202Eboom"))).toBe(true);
  });

  it("disables Retry while it runs, so a double click sends one retry", async () => {
    let finish: (s: NodeActivityStatus) => void = () => {};
    const retry = vi.fn(() => new Promise<NodeActivityStatus>((r) => (finish = r)));
    const down = { ...NODE, failures: 1, problem: { code: "node_unreachable", message: "x" } };
    render(<ActivityLog now={() => NOW} api={withNode(down, { retryNodeActivity: retry } as unknown as Partial<Api>)} />);
    const button = await screen.findByRole("button", { name: "Retry" });
    fireEvent.click(button);
    fireEvent.click(button);
    expect(retry).toHaveBeenCalledTimes(1);
    finish(NODE);
    await screen.findByText(whole(/^Home server: copied 12 minutes ago\.$/));
  });

  it("labels a Node's row with a single Node when its name isn't known", async () => {
    const copied = row({ id: 5, source: "n1", who: { kind: "addon", id: "d", name: "Digest", job: null } });
    const list = vi.fn(async () => ({ entries: [copied], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 }));
    render(<ActivityLog now={() => NOW} api={api({}, { listActivity: list } as Partial<Api>)} />);
    expect(await screen.findByText(whole(/Node · Digest · You \(this call\)/))).toBeTruthy();
  });

  it("asks whether a call with an unknown outcome happened, saves the answer, and lets it be changed", async () => {
    const waiting = row({ id: 5, title: "Send mail", outcome: "waiting", settle_key: "k1", arguments: null });
    const answered = row({ id: 5, title: "Send mail", outcome: "done", settle_key: "k1", confirmed: true, answered_at_ms: at(14), arguments: null });
    let current = waiting;
    const resolve = vi.fn(async () => {
      current = answered;
      return null;
    });
    const reopen = vi.fn(async () => {
      current = waiting;
      return null;
    });
    const list = vi.fn(async () => ({ entries: [current], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: current === waiting ? 1 : 0 }));
    render(<ActivityLog api={api({}, { listActivity: list, resolveUnknownOutcome: resolve, reopenUnknownOutcome: reopen } as Partial<Api>)} now={() => NOW} />);
    expect(await screen.findByText(/1 call needs your answer/)).toBeTruthy();
    expect(screen.getByText("Almend won't run it again by itself.")).toBeTruthy();
    expect(screen.queryByText(/Retry|Run again/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Yes, it happened/ }));
    await waitFor(() => expect(resolve).toHaveBeenCalledWith("k1", true));
    expect(await screen.findByText(/You said this happened/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Change answer/ }));
    await waitFor(() => expect(reopen).toHaveBeenCalledWith("k1"));
    expect(await screen.findByRole("group", { name: "Did Send mail happen?" })).toBeTruthy();
  });

  it("says so when the answer didn't save, and keeps the buttons", async () => {
    const waiting = row({ id: 5, title: "Send mail", outcome: "waiting", settle_key: "k1" });
    const resolve = vi.fn(async () => {
      throw new Error("no");
    });
    render(<ActivityLog api={api({ entries: [waiting], waiting: 1 }, { resolveUnknownOutcome: resolve } as Partial<Api>)} now={() => NOW} />);
    fireEvent.click(await screen.findByRole("button", { name: /No, it didn't/ }));
    expect(await screen.findByText("Couldn't save your answer. Try again.")).toBeTruthy();
    expect((screen.getByRole("button", { name: /No, it didn't/ }) as HTMLButtonElement).disabled).toBe(false);
  });
});

describe("ActivityLog, compact rows (#1687)", () => {
  beforeEach(() => localStorage.clear());

  it("is compact by default: one line per call, with the chat in the muted part and the approver kept for the open row", async () => {
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 3 })] })} />);
    expect(await screen.findByText("Create issue", { selector: "b" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Compact" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.queryByText(/You \(this call\)/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /What Create issue was given/ }));
    expect(screen.getByText("Allowed by")).toBeTruthy();
    expect(screen.getByText("You (this call)")).toBeTruthy();
  });

  it("remembers Comfortable, and shows who asked and who allowed it on the row", async () => {
    const { unmount } = render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 3 })] })} />);
    fireEvent.click(await screen.findByRole("button", { name: "Comfortable" }));
    expect(localStorage.getItem("dn.activityDensity")).toBe("comfortable");
    expect(screen.getByText(/You \(this call\)/)).toBeTruthy();
    unmount();
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 3 })] })} />);
    await screen.findByText("Create issue", { selector: "b" });
    expect(screen.getByRole("button", { name: "Comfortable" }).getAttribute("aria-pressed")).toBe("true");
  });

  it("caps a long input with Show all, and copies it", async () => {
    const long = "x".repeat(900);
    const write = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 3, arguments: long })] })} />);
    fireEvent.click(await screen.findByRole("button", { name: /What Create issue was given/ }));
    const pre = screen.getByText(long);
    expect(pre.className).toContain("cut");
    fireEvent.click(screen.getByRole("button", { name: /Show all/ }));
    expect(pre.className).toContain("all");
    expect(screen.queryByRole("button", { name: /Show all/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Copy input/ }));
    expect(write).toHaveBeenCalledWith(long);
  });

  it("keeps a call that needs an answer's question on the row without opening it", async () => {
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 5, title: "Send mail", outcome: "waiting", settle_key: "k", arguments: null })], waiting: 1 })} />);
    expect(await screen.findByRole("button", { name: /Yes, it happened/ })).toBeTruthy();
  });

  it("asks for the next page with Show more", async () => {
    const list = vi.fn(async (f: { before_id: number | null }) => ({ entries: [row({ id: f.before_id === null ? 9 : 4 })], more: f.before_id === null, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 }));
    render(<ActivityLog now={() => NOW} api={api({}, { listActivity: list } as Partial<Api>)} />);
    fireEvent.click(await screen.findByRole("button", { name: "Show more" }));
    await waitFor(() => expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ before_id: 9 })));
    await waitFor(() => expect(screen.getAllByRole("button", { name: /What Create issue was given/ })).toHaveLength(2));
  });

  it("sends the Who asked and Result filters, and resets to the first page", async () => {
    Element.prototype.scrollIntoView = vi.fn();
    const list = vi.fn(async () => ({ entries: [row({ id: 1 })], more: false, summary: NONE, keep_full_text: false, unrecorded: 0, waiting: 0 }));
    render(<ActivityLog now={() => NOW} api={api({}, { listActivity: list } as Partial<Api>)} />);
    await screen.findByText("Create issue", { selector: "b" });
    fireEvent.click(screen.getByRole("combobox", { name: /Who asked/ }));
    fireEvent.click(await screen.findByRole("option", { name: "Add-ons" }));
    await waitFor(() => expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ who_kind: "addon", outcome: null, before_id: null })));
    fireEvent.click(screen.getByRole("combobox", { name: /Result/ }));
    fireEvent.click(await screen.findByRole("option", { name: "Failed" }));
    await waitFor(() => expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ who_kind: "addon", outcome: "failed", before_id: null })));
  });

  it("says when Copy didn't work, and ties the chevron to the panel it opens", async () => {
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async () => Promise.reject(new Error("no")) }, configurable: true });
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 3 })] })} />);
    const chevron = await screen.findByRole("button", { name: /What Create issue was given/ });
    expect(chevron.getAttribute("aria-controls")).toBeNull();
    fireEvent.click(chevron);
    expect(chevron.getAttribute("aria-expanded")).toBe("true");
    expect(document.getElementById(chevron.getAttribute("aria-controls")!)).not.toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Copy input/ }));
    expect(await screen.findByText("Couldn't copy")).toBeTruthy();
  });

  it("makes the expanded full text a labelled region that the keyboard can scroll", async () => {
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 3, arguments: "y".repeat(900) })] })} />);
    fireEvent.click(await screen.findByRole("button", { name: /What Create issue was given/ }));
    fireEvent.click(screen.getByRole("button", { name: /Show all/ }));
    const region = screen.getByRole("region", { name: "Input, full text" });
    expect(region.tabIndex).toBe(0);
  });

  it("labels an incognito chat's call, and doesn't name the chat", async () => {
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 7, incognito: true })] })} />);
    expect(await screen.findByText(/Incognito · removed when you leave the chat/)).toBeTruthy();
    expect(screen.queryByText("Planning")).toBeNull();
  });

  it("shows the kept output beside the input, and says plainly when it isn't kept", async () => {
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 4, output: '{"rows":3}' }), row({ id: 3 })] })} />);
    const [first, second] = await screen.findAllByRole("button", { name: /^What .* was given/ });
    fireEvent.click(first!);
    expect(await screen.findByText('{"rows":3}')).toBeTruthy();
    expect(screen.getByRole("button", { name: "Copy output" })).toBeTruthy();
    fireEvent.click(second!);
    expect(screen.getByText("Output: not kept.")).toBeTruthy();
  });

  it("says a sensitive tool's output wasn't kept and shows its fingerprint", async () => {
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 2, risk: "Sensitive", output_fingerprint: "00ff00ff00ff00ff" })] })} />);
    fireEvent.click(await screen.findByRole("button", { name: /What Create issue was given/ }));
    expect(screen.getByText(/Not kept: the output isn't saved while “Keep full text” is off/)).toBeTruthy();
    expect(screen.getByText("00ff00ff00ff00ff")).toBeTruthy();
  });

  it("labels the compact row of an incognito call too, and keeps the chat's name off it", async () => {
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 8, incognito: true, chat_title: null })] })} />);
    const line = (await screen.findByText("Create issue", { selector: "b" })).closest(".cr-name") as HTMLElement;
    expect(line.textContent).toContain("Incognito · removed when you leave the chat");
    expect(line.textContent).not.toContain("Planning");
  });
});
