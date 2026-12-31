import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BehindDevice, ChatVersions, MessageVersions, StoredMessage } from "../ipc/types";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";
import { textOf } from "../messages/useT";
import { UserMessage, behindText, forkText, fullTime } from "./UserMessage";

afterEach(cleanup);

const t = textOf("chat", "en");

const AT = Date.UTC(2026, 11, 19, 13, 2);

function msg(versions?: MessageVersions): StoredMessage {
  return {
    id: "u2",
    conversation_id: "c1",
    role: "user",
    content: [{ type: "text", text: "Give me a checklist" }],
    tool_calls: [],
    tool_call_id: null,
    model: null,
    status: "complete",
    finish_reason: null,
    error: null,
    created_at: AT,
    updated_at: AT,
    ...(versions === undefined ? {} : { versions }),
  };
}

const laptop: BehindDevice = { id: "d1", name: "Work laptop", removable: true };
const on: ChatVersions = { on: true, max: 20, behind: [], forks: [] };

function show(
  props: Partial<Parameters<typeof UserMessage>[0]> & { m?: StoredMessage } = {},
) {
  const calls = {
    onEdit: vi.fn(async (_t: string): Promise<string | null> => null),
    onChoose: vi.fn(),
    onRemoveDevice: vi.fn(),
    onManageDevices: vi.fn(),
  };
  render(
    <ToastProvider>
      <TooltipProvider>
        <UserMessage
          m={props.m ?? msg()}
          text="Give me a checklist"
          pinned={false}
          busy={false}
          versions={on}
          {...calls}
          {...props}
        />
      </TooltipProvider>
    </ToastProvider>,
  );
  return calls;
}

describe("UserMessage (design UserMessageActions)", () => {
  it("shows the time with the full date, Copy and Edit", () => {
    show();
    const time = document.querySelector("time");
    expect(time?.textContent).toMatch(/^\d\d:\d\d$/);
    expect(fullTime(AT)).toMatch(/^19 December 2026, \d\d:02$/);
    expect(screen.getByRole("button", { name: "Copy message" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Edit message" })).toBeTruthy();
  });

  it("copies the message and says so", async () => {
    const writeText = vi.fn(async () => undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    show();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Copy message" }));
    });
    expect(writeText).toHaveBeenCalledWith("Give me a checklist");
    expect(await screen.findByText("Message copied")).toBeTruthy();
  });

  it("edits in place: Enter sends a new version, the hint names the version kept", async () => {
    const calls = show({ m: msg({ index: 1, count: 1, previous: null, next: null }) });
    fireEvent.click(screen.getByRole("button", { name: "Edit message" }));
    const field = screen.getByRole("textbox", { name: "Edit message" });
    expect(screen.getByText("The answers after this message stay in version 1.")).toBeTruthy();
    fireEvent.change(field, { target: { value: "Give me a short checklist" } });
    await act(async () => {
      fireEvent.keyDown(field, { key: "Enter" });
    });
    expect(calls.onEdit).toHaveBeenCalledWith("Give me a short checklist");
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("Esc and Cancel leave the message as it was, and focus goes back to Edit", () => {
    const calls = show();
    fireEvent.click(screen.getByRole("button", { name: "Edit message" }));
    expect(document.activeElement).toBe(screen.getByRole("textbox"));
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "changed" } });
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Escape" });
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Edit message" }));
    fireEvent.click(screen.getByRole("button", { name: "Edit message" }));
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe("Give me a checklist");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Edit message" }));
    expect(calls.onEdit).not.toHaveBeenCalled();
  });

  it("an edit that changes nothing sends nothing", async () => {
    const calls = show();
    fireEvent.click(screen.getByRole("button", { name: "Edit message" }));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
    });
    expect(calls.onEdit).not.toHaveBeenCalled();
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("Enter while an input method is composing doesn't send", () => {
    const calls = show();
    fireEvent.click(screen.getByRole("button", { name: "Edit message" }));
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "変更" } });
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter", keyCode: 229 });
    expect(calls.onEdit).not.toHaveBeenCalled();
  });

  it("keeps the text and says why when the edit can't be saved", async () => {
    const calls = show();
    calls.onEdit.mockResolvedValueOnce("The model isn't available.");
    fireEvent.click(screen.getByRole("button", { name: "Edit message" }));
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "kept" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
    });
    expect(screen.getByText("Couldn't save the edit. The model isn't available.")).toBeTruthy();
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe("kept");
  });

  it("with versions off, the edit replaces, and names the device to update", () => {
    const calls = show({ versions: { ...on, on: false, behind: [laptop] } });
    fireEvent.click(screen.getByRole("button", { name: "Edit message" }));
    expect(screen.getByText("Everything after this message will be replaced.")).toBeTruthy();
    expect(screen.getByText(/Versions turn on once Work laptop is updated\./)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove Work laptop…" }));
    expect(calls.onRemoveDevice).toHaveBeenCalledWith(laptop);
  });

  it("with several devices out of date, offers the device list", () => {
    const behind = [laptop, { id: "d2", name: "Phone", removable: true }, { id: "d3", name: "Tablet", removable: true }];
    const calls = show({ versions: { ...on, on: false, behind } });
    fireEvent.click(screen.getByRole("button", { name: "Edit message" }));
    expect(screen.getByText(/Versions turn on once Work laptop and 2 other devices are updated\./)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Manage devices…" }));
    expect(calls.onManageDevices).toHaveBeenCalled();
  });

  it("Edit waits for the answer to finish, and says so; Copy still works", () => {
    const calls = show({ busy: true });
    const edit = screen.getByRole("button", { name: "Edit message" });
    expect(edit.getAttribute("aria-disabled")).toBe("true");
    expect(edit.getAttribute("aria-description")).toBe("Wait for the answer to finish");
    fireEvent.click(edit);
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(calls.onEdit).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Copy message" }).hasAttribute("disabled")).toBe(false);
  });

  it("a message with the most versions can't be edited, and says why", () => {
    show({ m: msg({ index: 20, count: 20, previous: "u1", next: null }) });
    expect(screen.getByRole("button", { name: "Edit message" }).getAttribute("aria-description")).toBe(
      "This message has 20 versions, the most it can keep. Edit an earlier one, or start a new chat.",
    );
  });

  it("switches between versions with the arrows; the last one stays focusable", () => {
    const calls = show({ m: msg({ index: 2, count: 2, previous: "u1", next: null }) });
    expect(screen.getByText("2 of 2")).toBeTruthy();
    const next = screen.getByRole("button", { name: "Next version" });
    expect(next.getAttribute("aria-disabled")).toBe("true");
    expect(next.hasAttribute("disabled")).toBe(false);
    fireEvent.click(next);
    expect(calls.onChoose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Previous version" }));
    expect(calls.onChoose).toHaveBeenCalledWith("u1", "previous");
  });

  it("the arrows wait for the answer to finish, and say so", () => {
    show({ m: msg({ index: 2, count: 2, previous: "u1", next: null }), busy: true });
    expect(screen.getByRole("button", { name: "Previous version" }).getAttribute("aria-description")).toBe(
      "Available when the answer finishes",
    );
  });

  it("once shown after a switch, focus is on the arrow used", () => {
    const onFocused = vi.fn();
    show({ m: msg({ index: 1, count: 2, previous: null, next: "u3" }), focus: "next", onFocused });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Next version" }));
    expect(onFocused).toHaveBeenCalled();
  });

  it("after Send, focus can go to the new message's Edit", () => {
    show({ focus: "edit" });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Edit message" }));
  });

  it("shows no arrows with versions off", () => {
    show({ m: msg({ index: 2, count: 2, previous: "u1", next: null }), versions: { ...on, on: false } });
    expect(screen.queryByRole("button", { name: "Previous version" })).toBeNull();
  });

  it("marks a fork made on two devices at the same time", () => {
    show({ m: msg({ index: 2, count: 2, previous: "u1", next: null }), fork: ["Phone", "Work laptop"] });
    const marker = screen.getByText("Continued on two devices");
    expect(marker.getAttribute("aria-description")).toBe(
      "This chat was continued on Phone and Work laptop at the same time. Both are kept.",
    );
  });

  it("words its lists", () => {
    expect(t.list(["A", "B", "C"])).toBe("A, B and C");
    expect(t.list(["A", "B"])).toBe("A and B");
    expect(behindText([laptop, { id: "d2", name: "Phone", removable: true }], t)).toBe(
      "Versions turn on once Work laptop and 1 other device are updated.",
    );
    expect(forkText(["A", "B", "C"], t)).toBe("This chat was continued on A, B and C at the same time. All are kept.");
    expect(forkText(["A", "B", "C", "D", "E"], t)).toBe(
      "This chat was continued on A, B, C and 2 more at the same time. All are kept.",
    );
  });
});
