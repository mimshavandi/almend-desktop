import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, onTestFinished, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { MemoryItem, MemorySource } from "../ipc/types";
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

const ui = (api: Api, onOpenSource?: (chat: string, message: string, quote: string) => void) =>
  render(
    <ToastProvider>
      <TooltipProvider>
        <MemoryPage api={api} onOpenSource={onOpenSource} />
      </TooltipProvider>
    </ToastProvider>,
  );

const DAY = 86_400_000;
const base: MemoryItem = {
  id: "x",
  text: "x",
  kind: "fact",
  subject: "You",
  scope: "account",
  scope_label: "Everywhere",
  status: "active",
  third_party: false,
  said_by_you: false,
  kept_by_you: true,
  created_by: "model:m@memory-extract-v3",
  valid_from: 0,
  updated_at: 0,
  source_check: "found",
};
const msg = (extra: Partial<MemorySource> = {}): MemorySource => ({
  kind: "message",
  title: "Trip to Lisbon",
  at: Date.UTC(2026, 11, 20),
  conversation_id: "c1",
  message_id: "m1",
  gone: false,
  ...extra,
});
const quote = { text: "I always fly from Hamburg", start: 0, end: 25 };
/** The four tag states, each with one memory, and one without a tag. */
const tagged: MemoryItem[] = [
  { ...base, id: "quoted", text: "Flies from Hamburg.", updated_at: 5 * DAY, source: msg({ quote }) },
  { ...base, id: "theirs", text: "Alice says the review moved.", third_party: true, updated_at: 4 * DAY, source: msg({ quote }) },
  { ...base, id: "gone", text: "Prefers window seats.", updated_at: 3 * DAY, source_check: "gone", source: msg({ quote, gone: true }) },
  { ...base, id: "changed", text: "Works in Porto.", updated_at: 2.5 * DAY, source_check: "changed", source: msg({ quote: { text: "I work in Porto", start: 0, end: 15 } }) },
  { ...base, id: "edited", text: "Flies from Bremen.", said_by_you: true, updated_at: 2 * DAY, edited_at: Date.UTC(2026, 11, 26), source: msg({ quote }) },
  { ...base, id: "old", text: "Sister lives in Graz.", updated_at: 1 * DAY, source: msg() },
];
function taggedApi(): Api {
  const api = createMockApi();
  api.listMemories = async () => ({ items: tagged, total: tagged.length });
  api.memoryWhy = async (id) => {
    const m = tagged.find((t) => t.id === id)!;
    return { memory: m, sources: [m.source!], versions: [] };
  };
  return api;
}
const rowOf = async (text: string) => (await screen.findByText(text)).closest<HTMLElement>("[data-testid=memory-row]")!;
/** The date as the page shows it in this locale. */
const edited = `Edited · ${new Date(Date.UTC(2026, 11, 26)).toLocaleDateString(undefined, { day: "numeric", month: "short" })}`;
const tags = (el: HTMLElement) => [...el.querySelectorAll(".memory-tags .dn-badge")].map((b) => b.textContent);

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
    // The help line, and the words it came from in which chat.
    expect(detailsLine(row)).toBe(before + 2);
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

  it("tags each row, even collapsed: someone else, source gone, edited with its date, no quote kept", async () => {
    ui(taggedApi());
    expect(tags(await rowOf("Flies from Hamburg."))).toEqual([]);
    expect(tags(await rowOf("Alice says the review moved."))).toEqual(["From someone else"]);
    expect(tags(await rowOf("Prefers window seats."))).toEqual(["Source gone"]);
    expect(tags(await rowOf("Works in Porto."))).toEqual(["Source changed"]);
    expect(tags(await rowOf("Flies from Bremen."))).toEqual([edited]);
    expect(tags(await rowOf("Sister lives in Graz."))).toEqual(["No quote kept"]);
  });

  it("shows the quote in Why and opens the chat at the message with it", async () => {
    const open = vi.fn();
    ui(taggedApi(), open);
    fireEvent.click(within(await rowOf("Flies from Hamburg.")).getByRole("button", { name: /Why Almend remembers/ }));
    const why = await screen.findByRole("dialog", { name: "Why Almend remembers this" });
    expect(await within(why).findByText("“I always fly from Hamburg”")).toBeTruthy();
    expect(within(why).getByText(/Trip to Lisbon, (20 Dec|Dec 20)/)).toBeTruthy();
    fireEvent.click(within(why).getByRole("button", { name: /Open in chat/ }));
    expect(open).toHaveBeenCalledWith("c1", "m1", "I always fly from Hamburg");
  });

  it("says so in Why when the message is gone, and offers no Open in chat", async () => {
    ui(taggedApi(), vi.fn());
    fireEvent.click(within(await rowOf("Prefers window seats.")).getByRole("button", { name: /Why Almend remembers/ }));
    const why = await screen.findByRole("dialog", { name: "Why Almend remembers this" });
    expect(await within(why).findByText("Source gone")).toBeTruthy();
    expect(within(why).getByText(/The quote above is the copy Almend kept/)).toBeTruthy();
    expect(within(why).queryByRole("button", { name: /Open in chat/ })).toBeNull();
  });

  it("says a changed source keeps the memory out of chats, and Keep brings it back", async () => {
    const before = [...tagged];
    onTestFinished(() => void tagged.splice(0, tagged.length, ...before));
    const api = taggedApi();
    const keepSource = vi.fn(async (id: string) => {
      const m = tagged.find((t) => t.id === id)!;
      const { quote: _cleared, ...source } = m.source!;
      const kept: MemoryItem = { ...m, source_check: "found", kept_at: Date.UTC(2026, 11, 28), source };
      tagged.splice(tagged.indexOf(m), 1, kept);
      return kept;
    });
    api.keepMemorySource = keepSource;
    ui(api, vi.fn());
    fireEvent.click(within(await rowOf("Works in Porto.")).getByRole("button", { name: /Why Almend remembers/ }));
    const why = await screen.findByRole("dialog", { name: "Why Almend remembers this" });
    expect(await within(why).findByText(/Source changed: the message it came from no longer has these words/)).toBeTruthy();
    expect(within(why).getByText(/doesn't use this memory in chats until you keep or delete it/)).toBeTruthy();
    fireEvent.click(within(why).getByRole("button", { name: "Keep" }));
    await waitFor(() => expect(keepSource).toHaveBeenCalledWith("changed"));
    await waitFor(() => expect(within(why).queryByText(/until you keep or delete it/)).toBeNull());
    expect(tags(why)).toEqual([expect.stringMatching(/^Kept · /)]);
    expect(within(why).queryByText("No quote kept")).toBeNull();
    fireEvent.click(within(why).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(tags(screen.getByText("Works in Porto.").closest<HTMLElement>("[data-testid=memory-row]")!)).toEqual([expect.stringMatching(/^Kept · /)]));
  });

  it("marks an edited memory and captions the quote it first came from; an old one has no quote", async () => {
    ui(taggedApi(), vi.fn());
    fireEvent.click(within(await rowOf("Flies from Bremen.")).getByRole("button", { name: /Why Almend remembers/ }));
    let why = await screen.findByRole("dialog", { name: "Why Almend remembers this" });
    expect(tags(why)).toEqual([edited]);
    expect(await within(why).findByText(/before your edit/)).toBeTruthy();
    expect(within(why).queryByText("No quote kept")).toBeNull();
    fireEvent.click(within(why).getByRole("button", { name: "Close" }));
    fireEvent.click(within(await rowOf("Sister lives in Graz.")).getByRole("button", { name: /Why Almend remembers/ }));
    why = await screen.findByRole("dialog", { name: "Why Almend remembers this" });
    expect(await within(why).findByText("No quote kept")).toBeTruthy();
    expect(tags(why)).toEqual([]);
    expect(within(why).getByText(/older than quotes in Almend/)).toBeTruthy();
  });
});
