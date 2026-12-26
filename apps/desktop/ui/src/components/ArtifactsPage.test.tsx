import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LibraryPage, LibraryQuery, LibraryRow, ProjectSummary } from "../ipc/types";
import { ArtifactsPage, type ArtifactsApi } from "./ArtifactsPage";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

beforeEach(() => vi.useFakeTimers({ shouldAdvanceTime: true }));
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  localStorage.clear();
});

const row = (id: string, title: string, extra: Partial<LibraryRow> = {}): LibraryRow => ({
  id,
  conversation_id: `chat-${id}`,
  chat_title: `Chat ${id}`,
  project_id: null,
  project_name: null,
  artifact_type: { kind: "html" },
  title,
  latest_n: 2,
  file_count: 0,
  created_at: "2026-12-01T10:00:00Z",
  updated_at: "2026-12-02T10:00:00Z",
  excerpt: null,
  ...extra,
});
const page = (items: LibraryRow[], over: Partial<LibraryPage> = {}): LibraryPage => ({
  items,
  next_cursor: null,
  total: items.length,
  total_unfiltered: items.length,
  ...over,
});
const project = (id: string, name: string): ProjectSummary => ({ id, name, instructions: "", created_at: 0, updated_at: 0, chats: 0, files: 0 });

function setup(first: LibraryPage | Error, over: Partial<ArtifactsApi> = {}) {
  const listAll = vi.fn(async (_q: LibraryQuery | null = null): Promise<LibraryPage> => {
    if (first instanceof Error) throw { code: "internal", message: first.message };
    return first;
  });
  const api = {
    listAllArtifacts: listAll,
    getArtifact: vi.fn(),
    renameArtifact: vi.fn(),
    deleteArtifact: vi.fn(async () => null),
    restoreArtifact: vi.fn(async () => null),
    exportArtifact: vi.fn(async () => ({ status: "saved" as const, made_safe: false })),
    ...over,
  } as unknown as ArtifactsApi;
  const onOpen = vi.fn();
  const onGoToChat = vi.fn();
  const onNewChat = vi.fn();
  const onChanged = vi.fn();
  render(
    <TooltipProvider>
      <ToastProvider>
        <ArtifactsPage api={api} projects={[project("p1", "Thesis")]} onOpen={onOpen} onGoToChat={onGoToChat} onNewChat={onNewChat} onChanged={onChanged} />
      </ToastProvider>
    </TooltipProvider>,
  );
  const calls = () => listAll.mock.calls.map((c) => c[0] ?? null);
  return { api, listAll, calls, onOpen, onGoToChat, onNewChat, onChanged };
}

const items = () => screen.getAllByTestId("library-item");
async function menuOf(title: string) {
  fireEvent.keyDown(await screen.findByRole("button", { name: `More actions for “${title}”` }), { key: "Enter" });
}
const choose = async (name: string) => fireEvent.click(await screen.findByRole("menuitem", { name }));

describe("Artifacts page", () => {
  it("lists every artifact with its type, where it came from and when it changed", async () => {
    setup(
      page([
        row("a", "Pricing page", { project_id: "p1", project_name: "Thesis", chat_title: "Literature review" }),
        row("b", "Outline", { artifact_type: { kind: "markdown" }, excerpt: "# Outline\n- one" }),
      ]),
    );
    expect(await screen.findByRole("heading", { level: 1, name: "Artifacts" })).toBeTruthy();
    expect(items()).toHaveLength(2);
    expect(screen.getByText("Thesis · Literature review")).toBeTruthy();
    expect(screen.getByText("Chat b")).toBeTruthy();
    const cards = within(screen.getByRole("list", { name: "Artifacts" }));
    expect(cards.getByText("HTML")).toBeTruthy();
    expect(cards.getByText("Document")).toBeTruthy();
    expect(screen.getByText(/# Outline/)).toBeTruthy();
    expect(screen.getByText("2 artifacts")).toBeTruthy();
    expect(screen.getAllByText(/^Updated .* · v2$/)).toHaveLength(2);
  });

  it("shows placeholders while loading, and an error with Retry that asks again", async () => {
    const first = setup(new Error("the library is locked"));
    expect(await screen.findByText(/Couldn't load artifacts\. the library is locked/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(first.listAll).toHaveBeenCalledTimes(2));
  });

  it("says there are none yet, and offers a new chat", async () => {
    const { onNewChat } = setup(page([]));
    expect(await screen.findByText("No artifacts yet")).toBeTruthy();
    expect(screen.queryByLabelText("Search artifacts")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "New chat" }));
    expect(onNewChat).toHaveBeenCalled();
  });

  it("searches titles after a pause, counts what matched, and clears filters", async () => {
    const { listAll, calls } = setup(page([row("a", "Pricing page"), row("b", "Outline")]));
    await screen.findByText("2 artifacts");
    listAll.mockResolvedValueOnce(page([row("a", "Pricing page")], { total: 1, total_unfiltered: 2 }));
    fireEvent.change(screen.getByLabelText("Search artifacts"), { target: { value: "pric" } });
    expect(calls()).toHaveLength(1);
    await act(async () => void vi.advanceTimersByTime(300));
    expect(await screen.findByText("1 of 2 artifacts")).toBeTruthy();
    expect(calls().at(-1)).toMatchObject({ search: "pric", sort: "recent" });

    listAll.mockResolvedValueOnce(page([], { total: 0, total_unfiltered: 2 }));
    fireEvent.change(screen.getByLabelText("Search artifacts"), { target: { value: "zzz" } });
    await act(async () => void vi.advanceTimersByTime(300));
    expect(await screen.findByText("No artifacts match")).toBeTruthy();
    listAll.mockResolvedValueOnce(page([row("a", "Pricing page"), row("b", "Outline")]));
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    await screen.findByText("2 artifacts");
    expect((screen.getByLabelText("Search artifacts") as HTMLInputElement).value).toBe("");
  });

  it("filters by type, project and sort through the page's query", async () => {
    const { calls } = setup(page([row("a", "Pricing page")]));
    await screen.findByText("1 artifact");
    fireEvent.change(screen.getByLabelText("Type"), { target: { value: "document" } });
    await waitFor(() => expect(calls().at(-1)).toMatchObject({ kinds: ["markdown", "doc"] }));
    fireEvent.change(screen.getByLabelText("Project"), { target: { value: "none" } });
    await waitFor(() => expect(calls().at(-1)).toMatchObject({ project_id: "none" }));
    fireEvent.change(screen.getByLabelText("Sort by"), { target: { value: "name" } });
    await waitFor(() => expect(calls().at(-1)).toMatchObject({ sort: "name", kinds: ["markdown", "doc"], project_id: "none" }));
  });

  it("shows more when the page has a next page, without repeating a card", async () => {
    const { listAll } = setup(page([row("a", "One"), row("b", "Two")], { next_cursor: "2", total: 3, total_unfiltered: 3 }));
    await screen.findByText("3 artifacts");
    listAll.mockResolvedValueOnce(page([row("b", "Two"), row("c", "Three")], { total: 3, total_unfiltered: 3 }));
    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    await waitFor(() => expect(items()).toHaveLength(3));
    expect(listAll).toHaveBeenLastCalledWith(expect.objectContaining({ cursor: "2" }));
    expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
  });

  it("remembers grid or list", async () => {
    setup(page([row("a", "One")]));
    await screen.findByText("1 artifact");
    const list = screen.getByRole("button", { name: "List" });
    fireEvent.click(list);
    expect(list.getAttribute("aria-pressed")).toBe("true");
    expect(localStorage.getItem("dn.artifacts.library.view")).toBe("list");
    expect(screen.getByRole("list", { name: "Artifacts" }).className).toBe("lib-list");
  });

  it("opens an artifact from its card, and the chat from the menu", async () => {
    const { onOpen, onGoToChat } = setup(page([row("a", "Pricing page")]));
    fireEvent.click(await screen.findByRole("button", { name: "Pricing page" }));
    expect(onOpen).toHaveBeenCalledWith(expect.objectContaining({ id: "a", conversation_id: "chat-a" }));
    await menuOf("Pricing page");
    await choose("Go to chat");
    expect(onGoToChat).toHaveBeenCalledWith(expect.objectContaining({ conversation_id: "chat-a" }));
  });

  it("copies the newest version's text", async () => {
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const getArtifact = vi.fn(async () => ({ versions: [{ n: 1, content: "old" }, { n: 2, content: "newest text" }] }));
    setup(page([row("a", "Notes", { artifact_type: { kind: "markdown" } })]), { getArtifact } as never);
    await menuOf("Notes");
    await choose("Copy");
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("newest text"));
    expect(await screen.findByText("Copied “Notes”")).toBeTruthy();
  });

  it("turns Copy off for an artifact of several files, with the reason", async () => {
    setup(page([row("a", "Site", { file_count: 3 })]));
    await menuOf("Site");
    const copy = await screen.findByRole("menuitem", { name: /^Copy/ });
    expect(copy.getAttribute("aria-disabled")).toBe("true");
    expect(within(copy).getByText("Use Save as… for this one")).toBeTruthy();
  });

  it("saves through the native dialog, and says nothing when it was closed", async () => {
    const exportArtifact = vi.fn().mockResolvedValueOnce({ status: "saved", made_safe: true }).mockResolvedValueOnce({ status: "cancelled", made_safe: false });
    const { api } = setup(page([row("a", "Script", { artifact_type: { kind: "code", language: "sh" } })]), { exportArtifact } as never);
    await menuOf("Script");
    await choose("Save as…");
    expect(await screen.findByText(/Saved “Script” as plain text/)).toBeTruthy();
    expect(api.exportArtifact).toHaveBeenCalledWith("chat-a", "a", null);
    await menuOf("Script");
    await choose("Save as…");
    await waitFor(() => expect(api.exportArtifact).toHaveBeenCalledTimes(2));
    expect(screen.queryByText(/^Saved “Script”$/)).toBeNull();
  });

  it("renames in a dialog, refusing an empty name and keeping it open when saving fails", async () => {
    const renameArtifact = vi.fn().mockRejectedValueOnce({ code: "internal", message: "disk full" }).mockResolvedValueOnce({ id: "a", title: "Price list" });
    setup(page([row("a", "Pricing page")]), { renameArtifact } as never);
    await menuOf("Pricing page");
    await choose("Rename");
    const field = await screen.findByLabelText("Name");
    expect(document.activeElement).toBe(field);
    fireEvent.change(field, { target: { value: "  " } });
    fireEvent.click(screen.getByRole("button", { name: "Save name" }));
    expect(await screen.findByText("A name is 1–200 characters.")).toBeTruthy();
    fireEvent.change(field, { target: { value: "Price list" } });
    fireEvent.click(screen.getByRole("button", { name: "Save name" }));
    expect(await screen.findByText(/Couldn't rename it\. disk full/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Save name" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByRole("button", { name: "Price list" })).toBeTruthy();
    expect(renameArtifact).toHaveBeenLastCalledWith("chat-a", "a", "Price list");
  });

  it("deletes at once with Undo, which brings it back", async () => {
    const { api, listAll, onChanged } = setup(page([row("a", "Pricing page"), row("b", "Outline")]));
    await menuOf("Pricing page");
    listAll.mockResolvedValueOnce(page([row("b", "Outline")]));
    await choose("Delete");
    await waitFor(() => expect(items()).toHaveLength(1));
    expect(api.deleteArtifact).toHaveBeenCalledWith("chat-a", "a");
    listAll.mockResolvedValueOnce(page([row("a", "Pricing page"), row("b", "Outline")]));
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    await waitFor(() => expect(api.restoreArtifact).toHaveBeenCalledWith("chat-a", "a"));
    await waitFor(() => expect(items()).toHaveLength(2));
    // The chat showing it is told both times.
    expect(onChanged).toHaveBeenCalledTimes(2);
    expect(onChanged).toHaveBeenCalledWith("chat-a");
  });

  it("shows placeholders while the first page loads", async () => {
    setup(new Promise<LibraryPage>(() => {}) as never);
    expect(await screen.findByRole("list", { name: "Loading artifacts" })).toBeTruthy();
    expect(screen.getByRole("list", { name: "Loading artifacts" }).getAttribute("aria-busy")).toBe("true");
  });

  it("starts in the layout it was left in", async () => {
    localStorage.setItem("dn.artifacts.library.view", "list");
    setup(page([row("a", "One")]));
    await screen.findByText("1 artifact");
    expect(screen.getByRole("list", { name: "Artifacts" }).className).toBe("lib-list");
    expect(screen.getByRole("button", { name: "List" }).getAttribute("aria-pressed")).toBe("true");
  });

  it("asks once for typing that goes on inside the pause", async () => {
    const { calls } = setup(page([row("a", "One")]));
    await screen.findByText("1 artifact");
    const field = screen.getByLabelText("Search artifacts");
    fireEvent.change(field, { target: { value: "p" } });
    await act(async () => void vi.advanceTimersByTime(100));
    fireEvent.change(field, { target: { value: "pr" } });
    await act(async () => void vi.advanceTimersByTime(300));
    await waitFor(() => expect(calls()).toHaveLength(2));
    expect(calls().at(-1)).toMatchObject({ search: "pr" });
  });

  it("keeps the filters when a refresh fails, and says so with Retry", async () => {
    const { listAll } = setup(page([row("a", "One")]));
    await screen.findByText("1 artifact");
    listAll.mockRejectedValueOnce({ code: "internal", message: "busy" });
    fireEvent.change(screen.getByLabelText("Type"), { target: { value: "code" } });
    expect(await screen.findByText(/Couldn't refresh the list\. busy/)).toBeTruthy();
    expect(screen.getByLabelText("Search artifacts")).toBeTruthy();
    expect(screen.getByLabelText("Type")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.queryByText(/Couldn't refresh the list/)).toBeNull());
  });

  it("reloads a delete with the filters of now, and puts focus on the card that took its place", async () => {
    const { listAll, calls } = setup(page([row("a", "One"), row("b", "Two"), row("c", "Three")]));
    await screen.findByText("3 artifacts");
    await menuOf("One");
    fireEvent.change(screen.getByLabelText("Type"), { target: { value: "html" } });
    await waitFor(() => expect(calls().at(-1)).toMatchObject({ kinds: ["html"] }));
    listAll.mockResolvedValueOnce(page([row("b", "Two"), row("c", "Three")]));
    await choose("Delete");
    await waitFor(() => expect(items()).toHaveLength(2));
    expect(calls().at(-1)).toMatchObject({ kinds: ["html"], limit: 50 });
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Two" })));
  });

  it("starts one request for a double click on Show more", async () => {
    const { listAll } = setup(page([row("a", "One")], { next_cursor: "1", total: 2, total_unfiltered: 2 }));
    await screen.findByText("2 artifacts");
    let release: (p: LibraryPage) => void = () => {};
    listAll.mockImplementationOnce(() => new Promise<LibraryPage>((r) => (release = r)));
    const button = screen.getByRole("button", { name: "Show more" });
    fireEvent.click(button);
    fireEvent.click(button);
    expect(listAll).toHaveBeenCalledTimes(2);
    await act(async () => release(page([row("b", "Two")], { total: 2, total_unfiltered: 2 })));
    await waitFor(() => expect(items()).toHaveLength(2));
  });

  it("sends a rename once however often Enter is pressed, and returns focus to the card's menu", async () => {
    let finish: (v: unknown) => void = () => {};
    const renameArtifact = vi.fn(() => new Promise((r) => (finish = r)));
    setup(page([row("a", "Pricing page")]), { renameArtifact } as never);
    await menuOf("Pricing page");
    await choose("Rename");
    const field = await screen.findByLabelText("Name");
    fireEvent.change(field, { target: { value: "Price list" } });
    const form = field.closest("form") as HTMLFormElement;
    fireEvent.submit(form);
    fireEvent.submit(form);
    expect(renameArtifact).toHaveBeenCalledTimes(1);
    await act(async () => finish({ id: "a", title: "Price list" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "More actions for “Price list”" })));
  });

  it("shows no date when the store's isn't one", async () => {
    setup(page([row("a", "One", { updated_at: "not a date" })]));
    await screen.findByText("1 artifact");
    expect(screen.getByText("v2")).toBeTruthy();
    expect(screen.queryByText(/Invalid Date/)).toBeNull();
  });
});
