import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { ActivityRow, ActivityView } from "../ipc/types";
import { ActivityLog } from "./ActivityLog";

afterEach(cleanup);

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
    chat_title: "Planning",
    ...over,
  };
}

function api(view: Partial<ActivityView>, extra: Partial<Api> = {}): Api {
  return {
    listActivity: vi.fn(async () => ({ entries: [], more: false, keep_full_text: false, unrecorded: 0, ...view })),
    deleteActivity: vi.fn(async () => null),
    setActivityFullText: vi.fn(async () => null),
    ...extra,
  } as unknown as Api;
}

describe("ActivityLog", () => {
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
    expect(screen.getByText(/Add-on · Digest · Morning · A held answer/)).toBeTruthy();
    expect(screen.getByText("Refused")).toBeTruthy();
    expect(screen.getByText("Not approved")).toBeTruthy();
  });

  it("shows arguments behind Show, and says a sensitive row keeps only a fingerprint", async () => {
    render(<ActivityLog now={() => NOW} api={api({ entries: [row({ id: 2, arguments: null, fingerprint: "7f3a9c21d4e5b6a7", risk: "Sensitive" }), row({ id: 1 })] })} />);
    const [first, second] = await screen.findAllByRole("button", { name: /^Show/ });
    fireEvent.click(second!);
    expect(screen.getByText('{"title":"Bug"}')).toBeTruthy();
    fireEvent.click(first!);
    expect(screen.getByText(/Sensitive · fingerprint 7f3a9c21d4e5b6a7/)).toBeTruthy();
  });

  it("waits for a pause in typing before it searches", async () => {
    const list = vi.fn(async () => ({ entries: [], more: false, keep_full_text: false, unrecorded: 0 }));
    render(<ActivityLog api={api({}, { listActivity: list } as Partial<Api>)} />);
    await screen.findByText("When a tool runs, it shows up here.");
    const box = screen.getByLabelText("Search tools and chats");
    fireEvent.change(box, { target: { value: "z" } });
    fireEvent.change(box, { target: { value: "zz" } });
    expect(list).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
    expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ text: "zz" }));
  });

  it("drops a late answer to an older filter", async () => {
    const view = (title: string) => ({ entries: [row({ id: 1, title })], more: false, keep_full_text: false, unrecorded: 0 });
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

  it("says when nothing was recorded, and when a filter matches nothing", async () => {
    const list = vi.fn(async () => ({ entries: [], more: false, keep_full_text: false, unrecorded: 0 }));
    render(<ActivityLog api={api({}, { listActivity: list } as Partial<Api>)} />);
    expect(await screen.findByText("When a tool runs, it shows up here.")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Search tools and chats"), { target: { value: "zzz" } });
    expect(await screen.findByText("No activity matches.")).toBeTruthy();
    // The filter is sent after a short delay; the empty text can show before it is.
    await waitFor(() => expect(list).toHaveBeenLastCalledWith(expect.objectContaining({ text: "zzz" })));
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    await waitFor(() => expect(screen.queryByText("No activity matches.")).toBeNull());
  });

  it("warns when calls couldn't be recorded, with the count, and hides it at zero", async () => {
    const { unmount } = render(<ActivityLog api={api({ unrecorded: 3 })} />);
    expect(
      await screen.findByText(/Some activity couldn't be recorded \(3 calls since Almend started or the list was last deleted\)\. The tools still ran, but these calls aren't listed here\./),
    ).toBeTruthy();
    unmount();
    render(<ActivityLog api={api({ unrecorded: 0 })} />);
    await screen.findByText("When a tool runs, it shows up here.");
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
    const list = vi.fn().mockRejectedValueOnce({ code: "x", message: "Couldn't read activity." }).mockResolvedValue({ entries: [], more: false, keep_full_text: false, unrecorded: 0 });
    render(<ActivityLog api={api({}, { listActivity: list } as Partial<Api>)} />);
    expect(await screen.findByText("Couldn't read activity.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("When a tool runs, it shows up here.")).toBeTruthy();
  });
});
