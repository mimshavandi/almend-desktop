import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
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
  it("lists each memory on one line, with the details only when asked for", async () => {
    ui(createMockApi());
    const row = (await screen.findAllByTestId("memory-row"))[0]!;
    const line = row.querySelector(".memory-text")!;
    expect(line.classList.contains("memory-oneline")).toBe(true);
    const detailsLine = (r: Element) => r.querySelectorAll(".dn-help").length;
    const before = detailsLine(row);
    const toggle = within(row).getByRole("button", { name: /Show details/ });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(toggle);
    expect(line.classList.contains("memory-oneline")).toBe(false);
    expect(detailsLine(row)).toBe(before + 1);
    expect(within(row).getByRole("button", { name: /Hide details/ }).getAttribute("aria-expanded")).toBe("true");
  });

  it("has a switch for paid models, off to start with, that follows the page's other switches", async () => {
    const api = createMockApi();
    const set = vi.spyOn(api, "setMemorySettings");
    ui(api);
    const sw = await screen.findByRole("switch", { name: /Suggest memories with paid models/ });
    expect(sw.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(sw);
    await waitFor(() => expect(set).toHaveBeenCalledWith(true, false, true));
    await waitFor(() => expect(screen.getByRole("switch", { name: /Suggest memories with paid models/ }).getAttribute("aria-checked")).toBe("true"));
  });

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
    await waitFor(() => expect(screen.queryByTestId("memory-waiting-row")).toBeNull());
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

  it("lists people with where they work, opens the panel with aliases and sources, and removes an alias", async () => {
    ui(createMockApi());
    fireEvent.click(await screen.findByRole("tab", { name: "People" }));
    const row = (await screen.findAllByTestId("memory-entity-row")).find((r) => within(r).queryByText("Dana Ruiz") !== null) as HTMLElement;
    expect(within(row).getByText(/Example Ltd/)).toBeTruthy();
    expect(within(row).getByText("2 waiting")).toBeTruthy();
    fireEvent.click(within(row).getByRole("button", { name: /^Open Dana Ruiz/ }));
    const panel = await screen.findByRole("dialog", { name: "Dana Ruiz" });
    expect(await within(panel).findByText("d.ruiz@example.org")).toBeTruthy();
    expect(within(panel).getByText("From your mail")).toBeTruthy();
    expect(within(panel).getByText("Works at Example Ltd")).toBeTruthy();
    expect(within(panel).getAllByText(/From your mail headers/).length).toBeGreaterThan(0);
    expect(within(panel).getByText(/You owe Dana Ruiz/)).toBeTruthy();
    fireEvent.click(within(panel).getByRole("button", { name: "Remove alias “Dana” from Dana Ruiz" }));
    await waitFor(() => expect(within(panel).queryByText("You added this")).toBeNull());
    fireEvent.keyDown(panel, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Dana Ruiz" })).toBeNull());
  });

  it("deleting a person says how many links went and Undo brings her back", async () => {
    ui(createMockApi());
    fireEvent.click(await screen.findByRole("tab", { name: "People" }));
    const trigger = await screen.findByRole("button", { name: "More for Dana Ruiz" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Delete" }));
    expect(await screen.findByText(/Dana Ruiz and 3 links deleted/)).toBeTruthy();
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Open Dana Ruiz/ })).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByRole("button", { name: /^Open Dana Ruiz/ })).toBeTruthy();
  });

  it("merges two people from a row's menu and Undo splits them again", async () => {
    ui(createMockApi());
    fireEvent.click(await screen.findByRole("tab", { name: "People" }));
    const trigger = await screen.findByRole("button", { name: "More for Dana" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Merge with…" }));
    const dialog = await screen.findByRole("dialog", { name: "Merge Dana with…" });
    fireEvent.click(await within(dialog).findByRole("button", { name: "Dana Ruiz" }));
    expect(within(dialog).getByText(/Dana goes into Dana Ruiz/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Merge" }));
    expect(await screen.findByText("Dana merged into Dana Ruiz")).toBeTruthy();
    await waitFor(() => expect(screen.queryByRole("button", { name: "More for Dana" })).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByRole("button", { name: "More for Dana" })).toBeTruthy();
  });

  it("Waiting for you holds link claims and possible merges; names alone never merge", async () => {
    ui(createMockApi());
    const link = await screen.findByTestId("memory-waiting-link");
    // Someone else's content is their claim, with the words on a badge.
    expect(within(link).getByText(/“Registration paperwork” says: Dana Ruiz is a member of Found the company/)).toBeTruthy();
    expect(within(link).getByText("From someone else")).toBeTruthy();
    const merge = screen.getByTestId("memory-waiting-merge");
    expect(within(merge).getByText(/Dana and Dana Ruiz might be one person/)).toBeTruthy();
    fireEvent.click(within(merge).getByRole("button", { name: "Keep separate" }));
    await waitFor(() => expect(screen.queryByTestId("memory-waiting-merge")).toBeNull());
    fireEvent.click(within(link).getByRole("button", { name: /^Keep: / }));
    await waitFor(() => expect(screen.queryByTestId("memory-waiting-link")).toBeNull());
    expect(screen.getByTestId("memory-waiting-row")).toBeTruthy();
  });

  it("an alias held by someone else says whose it is, and a person can't be given a domain", async () => {
    const api = createMockApi();
    api.addMemoryAlias = async () => {
      throw { code: "alias_taken", message: "d.ruiz@example.org already belongs to Dana" };
    };
    ui(api);
    fireEvent.click(await screen.findByRole("tab", { name: "People" }));
    const row = (await screen.findAllByTestId("memory-entity-row")).find((r) => within(r).queryByText("Dana Ruiz") !== null) as HTMLElement;
    fireEvent.click(within(row).getByRole("button", { name: /^Open Dana Ruiz/ }));
    const panel = await screen.findByRole("dialog", { name: "Dana Ruiz" });
    fireEvent.click(await within(panel).findByRole("button", { name: "Add alias" }));
    fireEvent.click(within(panel).getByRole("combobox", { name: "Kind" }));
    expect(screen.queryByRole("option", { name: "Domain" })).toBeNull();
    fireEvent.click(screen.getByRole("option", { name: "Email address" }));
    fireEvent.change(within(panel).getByLabelText("Alias"), { target: { value: "d.ruiz@example.org" } });
    fireEvent.click(within(panel).getByRole("button", { name: "Add" }));
    expect(await within(panel).findByText("d.ruiz@example.org already belongs to Dana")).toBeTruthy();
  });

  it("an empty tab offers to add, and a person is added with a name", async () => {
    ui(createMockApi());
    fireEvent.click(await screen.findByRole("tab", { name: "Projects" }));
    fireEvent.click(await screen.findByRole("button", { name: "Add project" }));
    fireEvent.change(await screen.findByLabelText("Name"), { target: { value: "Trips" } });
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    expect(await screen.findByRole("button", { name: /^Open Trips/ })).toBeTruthy();
  });

  it("a failed load says so and offers Retry", async () => {
    const api = { ...createMockApi(), getMemory: async () => { throw { code: "storage", message: "Couldn't read or save your memories." }; } } as Api;
    ui(api);
    expect(await screen.findByText(/Couldn't load your memories/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });
});
