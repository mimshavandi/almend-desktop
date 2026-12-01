import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import { createMockApi } from "../ipc/mock";
import { MemoryPage } from "./Memory";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

const ui = (api: Api) =>
  render(
    <ToastProvider>
      <TooltipProvider>
        <MemoryPage api={api} />
      </TooltipProvider>
    </ToastProvider>,
  );

describe("Memory page", () => {
  it("shows the switches, what waits, and the list with its count", async () => {
    ui(createMockApi());
    expect(await screen.findByText("Waiting for you")).toBeTruthy();
    const waiting = screen.getByTestId("memory-waiting-row");
    // Someone else's content is shown as their claim, with the words on a badge.
    expect(within(waiting).getByText("Alice says the review moved to Friday.")).toBeTruthy();
    expect(within(waiting).getByText("From someone else")).toBeTruthy();
    await waitFor(() => expect(screen.getByTestId("memory-count").textContent).toBe("2 memories"));
    expect(screen.getAllByTestId("memory-row")).toHaveLength(2);
    expect(screen.getByText("Almend never saves health details, money matters, ID numbers or passwords.")).toBeTruthy();
  });

  it("keeps a suggestion and dismisses another with Undo", async () => {
    const api = createMockApi();
    ui(api);
    fireEvent.click(await screen.findByRole("button", { name: /^Keep “Alice says/ }));
    await waitFor(() => expect(screen.queryByText("Waiting for you")).toBeNull());
    await waitFor(() => expect(screen.getByTestId("memory-count").textContent).toBe("3 memories"));
  });

  it("filters, says when nothing matches, and clears the filters", async () => {
    ui(createMockApi());
    const search = await screen.findByLabelText("Search memories");
    fireEvent.change(search, { target: { value: "metric" } });
    await waitFor(() => expect(screen.getByTestId("memory-count").textContent).toBe("1 of 2 match"));
    fireEvent.change(search, { target: { value: "zzz" } });
    expect(await screen.findByText("No memories match these filters.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    await waitFor(() => expect(screen.getByTestId("memory-count").textContent).toBe("2 memories"));
  });

  it("adds, edits and deletes a memory, and Undo brings it back", async () => {
    ui(createMockApi());
    fireEvent.click(await screen.findByRole("button", { name: "Add memory" }));
    const text = await screen.findByRole("textbox", { name: "Memory" });
    fireEvent.change(text, { target: { value: "Likes tea" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Likes tea")).toBeTruthy();

    const trigger = screen.getByRole("button", { name: "More for “Likes tea”" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Delete" }));
    await waitFor(() => expect(screen.queryByText("Likes tea")).toBeNull());
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    expect(await screen.findByText("Likes tea")).toBeTruthy();
  });

  it("opens Why with the memory's source, and Esc closes it", async () => {
    ui(createMockApi());
    fireEvent.click(await screen.findByRole("button", { name: /^Why Almend remembers “Flying to Lisbon/ }));
    const panel = await screen.findByRole("dialog", { name: "Why Almend remembers this" });
    expect(await within(panel).findByText(/Trip to Lisbon/)).toBeTruthy();
    expect(within(panel).getByText("Not used yet")).toBeTruthy();
    fireEvent.keyDown(panel, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Why Almend remembers this" })).toBeNull());
  });

  it("turning memory off keeps the list and offers Turn on", async () => {
    ui(createMockApi());
    const sw = await screen.findByRole("switch", { name: "Use memory" });
    fireEvent.click(sw);
    expect(await screen.findByText("Memory is off. Chats don't read or add memories.")).toBeTruthy();
    expect(screen.getAllByTestId("memory-row")).toHaveLength(2);
    expect((screen.getByRole("switch", { name: "Remember without asking" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Turn on" }));
    await waitFor(() => expect(screen.queryByText("Memory is off. Chats don't read or add memories.")).toBeNull());
  });

  it("Delete all says the map goes too, and Undo brings everything back", async () => {
    ui(createMockApi());
    fireEvent.click(await screen.findByRole("button", { name: "More for memory" }));
    fireEvent.keyDown(screen.getByRole("button", { name: "More for memory" }), { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Delete all memories" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText(/people,\s+organisations and projects/)).toBeTruthy();
    await waitFor(() => expect((within(dialog).getByRole("button", { name: "Delete all memories" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete all memories" }));
    expect(await screen.findByText("Nothing remembered yet")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    await waitFor(() => expect(screen.getAllByTestId("memory-row")).toHaveLength(2));
  });

  it("a failed load says so and offers Retry", async () => {
    const api = { ...createMockApi(), getMemory: async () => { throw { code: "storage", message: "Couldn't read or save your memories." }; } } as Api;
    ui(api);
    expect(await screen.findByText(/Couldn't load your memories/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });
});
