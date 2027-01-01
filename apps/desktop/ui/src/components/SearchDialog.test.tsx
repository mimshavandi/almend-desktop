import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { createRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Conversation, MessageSearchResult, ProjectSummary } from "../ipc/types";
import { SearchDialog } from "./SearchDialog";
import { TooltipProvider } from "./primitives";

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

afterEach(cleanup);

const chat = (id: string, title: string, project_id: string | null = null, incognito = false): Conversation => ({
  id,
  title,
  model: null,
  project_id,
  incognito,
  created_at: 0,
  updated_at: 0,
});
const project = (id: string, name: string, chats = 0): ProjectSummary => ({
  id,
  name,
  instructions: "",
  created_at: 0,
  updated_at: 0,
  chats,
  files: 0,
});

const none: MessageSearchResult = { messages: [], files: [], meanings: false };

function setup(
  conversations: Conversation[],
  projects: ProjectSummary[] = [],
  searchMessages: (q: string) => Promise<MessageSearchResult> = async () => none,
) {
  const opened: string[] = [];
  function Host() {
    const [open, setOpen] = useState(true);
    return (
      <SearchDialog
        open={open}
        onOpenChange={setOpen}
        conversations={conversations}
        projects={projects}
        searchMessages={searchMessages}
        onOpenMessage={(chat, message, q) => opened.push(`message ${message} in ${chat} for ${q}`)}
        onOpenChat={(id) => opened.push(`chat ${id}`)}
        onOpenProject={(id) => opened.push(`project ${id}`)}
        returnFocusTo={createRef<HTMLElement>()}
      />
    );
  }
  render(
    <TooltipProvider>
      <Host />
    </TooltipProvider>,
  );
  const input = screen.getByRole("combobox", { name: "Search chats, messages and projects" }) as HTMLInputElement;
  return { opened, input };
}
const type = (input: HTMLInputElement, value: string) => fireEvent.change(input, { target: { value } });
/** Lets the typing delay pass and the search answer. */
const settle = () => act(async () => void (await new Promise((r) => setTimeout(r, 250))));
const options = () => screen.queryAllByRole("option").map((o) => o.textContent);

describe("SearchDialog", () => {
  it("turns off the system's autocomplete, autocorrect, capitalising and spell check in the field", () => {
    const { input } = setup([chat("c1", "One")]);
    expect(input.getAttribute("autocomplete")).toBe("off");
    expect(input.getAttribute("autocorrect")).toBe("off");
    expect(input.getAttribute("autocapitalize")).toBe("off");
    expect(input.getAttribute("spellcheck")).toBe("false");
  });

  it("starts with the five latest chats, never an incognito one", () => {
    setup([
      chat("c1", "One"),
      chat("c2", "Two", null, true),
      chat("c3", "Three"),
      chat("c4", "Four"),
      chat("c5", "Five"),
      chat("c6", "Six"),
      chat("c7", "Seven"),
    ]);
    expect(screen.getByText("Recent")).toBeTruthy();
    expect(options()).toEqual(["One", "Three", "Four", "Five", "Six"]);
  });

  it("finds chats and projects by title, ignoring case and accents, with the match in bold", () => {
    const { input } = setup(
      [chat("c1", "Thesis chapter 2", "p1"), chat("c2", "Café menu"), chat("c3", "Weekend trip")],
      [project("p1", "Thesis", 8), project("p2", "Garden", 1)],
    );
    type(input, "thes");
    expect(screen.getByText("Chats")).toBeTruthy();
    expect(screen.getByText("Projects")).toBeTruthy();
    expect(options()).toEqual(["Thesis chapter 2in Thesis", "Thesis8 chats"]);
    expect(within(screen.getAllByRole("option")[0]!).getByText("Thes", { selector: "b" })).toBeTruthy();
    type(input, "CAFE");
    expect(options()).toEqual(["Café menu"]);
    type(input, "trip weekend");
    expect(options()).toEqual(["Weekend trip"]);
  });

  it("moves with the arrow keys, opens with Enter and closes", () => {
    const { input, opened } = setup([chat("c1", "Alpha plan"), chat("c2", "Beta plan")], [project("p1", "Plans", 2)]);
    type(input, "plan");
    expect(screen.getAllByRole("option")[0]!.getAttribute("aria-selected")).toBe("true");
    expect(input.getAttribute("aria-activedescendant")).toBe(screen.getAllByRole("option")[0]!.id);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(screen.getAllByRole("option")[2]!.getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(screen.getAllByRole("option")[2]!.getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(opened).toEqual(["project p1"]);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("opens a chat with a click", () => {
    const { input, opened } = setup([chat("c1", "Alpha plan")]);
    type(input, "alpha");
    fireEvent.click(screen.getByRole("option", { name: /Alpha plan/ }));
    expect(opened).toEqual(["chat c1"]);
  });

  it("shows five of a group and the rest behind Show all", () => {
    const many = Array.from({ length: 8 }, (_, i) => chat(`c${i}`, `Note ${i}`));
    const { input } = setup(many);
    type(input, "note");
    expect(options()).toHaveLength(6);
    fireEvent.click(screen.getByRole("option", { name: "Show all 8 chats" }));
    expect(options()).toHaveLength(8);
  });

  it("says when nothing matches, titles and message text both", async () => {
    const { input } = setup([chat("c1", "Alpha")]);
    type(input, "zebra");
    await settle();
    expect(screen.getByText("No results for “zebra”")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("No results");
    expect(screen.getByText("Search covers titles and names, and the text of your chats and project files.")).toBeTruthy();
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("never matches an incognito chat", () => {
    const { input } = setup([chat("c1", "Secret plan", null, true)]);
    type(input, "secret");
    expect(options()).toEqual([]);
  });

  it("closes with Esc", () => {
    setup([chat("c1", "Alpha")]);
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("names each group for screen readers and says how many results there are", async () => {
    const { input } = setup([chat("c1", "Alpha plan"), chat("c2", "Beta plan")], [project("p1", "Plans", 2)]);
    type(input, "plan");
    await settle();
    expect(screen.getByRole("group", { name: "Chats" })).toBeTruthy();
    expect(screen.getByRole("group", { name: "Projects" })).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("3 results");
  });

  it("leaves Enter and the arrows to an input method that is composing", () => {
    const { input, opened } = setup([chat("c1", "Alpha plan"), chat("c2", "Beta plan")]);
    type(input, "plan");
    fireEvent.keyDown(input, { key: "ArrowDown", isComposing: true });
    expect(screen.getAllByRole("option")[0]!.getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(input, { key: "Enter", isComposing: true });
    expect(opened).toEqual([]);
    expect(screen.getByRole("dialog")).toBeTruthy();
  });

  it("treats the Enter that confirms a candidate as the input method's, though the composition has ended", () => {
    // WebKit ends the composition first, so isComposing is already false: the key code says 229.
    const { input, opened } = setup([chat("c1", "Alpha plan"), chat("c2", "Beta plan")]);
    type(input, "plan");
    fireEvent.keyDown(input, { key: "Enter", keyCode: 229, isComposing: false });
    expect(opened).toEqual([]);
    expect(screen.getByRole("dialog")).toBeTruthy();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(opened).toEqual(["chat c1"]);
  });

  it("says how many results exist, not only how many are shown", async () => {
    const many = Array.from({ length: 8 }, (_, i) => chat(`c${i}`, `Note ${i}`));
    const { input } = setup(many, [project("p1", "Note book", 0)]);
    type(input, "note");
    await settle();
    // Five chats and the project are listed; three more chats are behind Show all.
    expect(screen.getByRole("status").textContent).toBe("6 of 9 results shown");
    fireEvent.click(screen.getByRole("option", { name: "Show all 8 chats" }));
    expect(screen.getByRole("status").textContent).toBe("9 results");
  });

  it("ignores the arrows when there is nothing to choose", () => {
    const { input, opened } = setup([]);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(opened).toEqual([]);
    expect(input.getAttribute("aria-activedescendant")).toBeNull();
    expect(screen.getByText("Type to search your chats, messages and projects.")).toBeTruthy();
  });

  it("limits a new query to five a group again after Show all", () => {
    const many = Array.from({ length: 8 }, (_, i) => chat(`c${i}`, `Note ${i}`));
    const { input } = setup(many);
    type(input, "note");
    fireEvent.click(screen.getByRole("option", { name: "Show all 8 chats" }));
    expect(options()).toHaveLength(8);
    type(input, "note ");
    expect(options()).toHaveLength(6);
  });

  describe("message text and files", () => {
    // A message from this year shows "Dec 3", one from another year shows the year too. The
    // hits are dated December 2026, so the date is pinned (only the date: the dialog's timers
    // stay real) and the test reads the same in any year.
    beforeEach(() => {
      vi.useFakeTimers({ toFake: ["Date"] });
      vi.setSystemTime(new Date(2026, 11, 20, 12));
    });
    afterEach(() => vi.useRealTimers());
    const hit =(id: string, snippet: string, fromPerson = true) => ({
      conversation_id: "c1",
      message_id: id,
      chat_title: "Garden plan",
      project: null,
      from_person: fromPerson,
      snippet,
      at: Date.UTC(2026, 11, 3, 12),
    });
    /** A search the test answers itself, in order. */
    function control() {
      const calls: string[] = [];
      const answer: ((r: MessageSearchResult | Error) => void)[] = [];
      const search = (q: string) => {
        calls.push(q);
        return new Promise<MessageSearchResult>((res, rej) => {
          answer.push((r) => (r instanceof Error ? rej(r) : res(r)));
        });
      };
      return { calls, answer, search };
    }
    const reply = (fn: (r: MessageSearchResult | Error) => void, r: MessageSearchResult | Error) => act(async () => fn(r));

    it("shows titles at once, then fills Messages in place with the match marked", async () => {
      const c = control();
      const { input } = setup([chat("c1", "Tomato plan")], [], c.search);
      type(input, "tomato");
      expect(c.calls).toEqual([]);
      expect(options()).toEqual(["Tomato plan"]);
      expect(screen.getByRole("status").textContent).toBe("Searching messages…");
      expect(screen.getByText("Messages")).toBeTruthy();
      expect(screen.getByTestId("search-skeleton")).toBeTruthy();
      await settle();
      expect(c.calls).toEqual(["tomato"]);
      await reply(c.answer[0]!, {
        messages: [hit("m1", "…which tomato varieties grow best on a balcony?…"), hit("m2", "cherry tomato copes with less sun", false)],
        files: [],
        meanings: true,
      });
      expect(screen.queryByTestId("search-skeleton")).toBeNull();
      expect(options()).toHaveLength(3);
      const first = screen.getAllByRole("option")[1]!;
      expect(first.getAttribute("aria-label")).toBe("Message from You in Garden plan, Dec 3: …which tomato varieties grow best on a balcony?…");
      expect(within(first).getByText("tomato", { selector: "mark" })).toBeTruthy();
      expect(within(first).getByText(/You · in Garden plan · Dec 3/)).toBeTruthy();
      expect(within(screen.getAllByRole("option")[2]!).getByText(/Almend · in Garden plan/)).toBeTruthy();
      expect(screen.getByRole("status").textContent).toBe("3 results");
      expect(screen.getByText("Words and close meanings")).toBeTruthy();
    });

    it("waits for two letters", async () => {
      const c = control();
      const { input } = setup([chat("c1", "Tomato plan")], [], c.search);
      type(input, "t");
      await settle();
      expect(c.calls).toEqual([]);
      expect(screen.queryByTestId("search-skeleton")).toBeNull();
    });

    it("drops an answer to an older question and never shows it under a newer one", async () => {
      const c = control();
      const { input } = setup([], [], c.search);
      type(input, "to");
      await settle();
      type(input, "tom");
      await settle();
      expect(c.calls).toEqual(["to", "tom"]);
      await reply(c.answer[0]!, { messages: [hit("old", "an old answer to “to”")], files: [], meanings: false });
      expect(options()).toEqual([]);
      expect(screen.getByRole("status").textContent).toBe("Searching messages…");
      await reply(c.answer[1]!, { messages: [hit("new", "tomatoes")], files: [], meanings: false });
      expect(options()).toHaveLength(1);
      expect(screen.getByText("Words")).toBeTruthy();
    });

    it("keeps the previous answer, marked old, and the selected row while the next one is on its way", async () => {
      const c = control();
      const { input, opened } = setup([], [], c.search);
      type(input, "tom");
      await settle();
      await reply(c.answer[0]!, { messages: [hit("m1", "a tomato"), hit("m2", "tomato again")], files: [], meanings: false });
      type(input, "toma");
      expect(options()).toHaveLength(2);
      expect(screen.getByRole("listbox").className).toContain("is-old");
      expect(screen.getByRole("listbox").getAttribute("aria-busy")).toBe("true");
      expect(screen.getByRole("status").textContent).toBe("Searching messages…");
      // The person moves on the old rows; the new answer doesn't take the selection away.
      fireEvent.keyDown(input, { key: "ArrowDown" });
      expect(screen.getAllByRole("option")[1]!.getAttribute("aria-selected")).toBe("true");
      await settle();
      await reply(c.answer[1]!, { messages: [hit("m1", "a tomato"), hit("m2", "tomato again")], files: [], meanings: false });
      expect(screen.getByRole("listbox").className).not.toContain("is-old");
      expect(screen.getByRole("listbox").getAttribute("aria-busy")).toBe("false");
      expect(screen.getAllByRole("option")[1]!.getAttribute("aria-selected")).toBe("true");
      fireEvent.keyDown(input, { key: "Enter" });
      expect(opened).toEqual(["message m2 in c1 for toma"]);
    });

    it("never shows an older failure under a new question", async () => {
      const c = control();
      const { input } = setup([], [], c.search);
      type(input, "tom");
      await settle();
      await reply(c.answer[0]!, new Error("x"));
      expect(screen.getByTestId("search-failed")).toBeTruthy();
      type(input, "toma");
      expect(screen.queryByTestId("search-failed")).toBeNull();
    });

    it("opens the chat at the message with what was typed", async () => {
      const c = control();
      const { input, opened } = setup([], [], c.search);
      type(input, "tomato");
      await settle();
      await reply(c.answer[0]!, { messages: [hit("m1", "a tomato")], files: [], meanings: false });
      fireEvent.click(screen.getByRole("option", { name: /Message from You/ }));
      expect(opened).toEqual(["message m1 in c1 for tomato"]);
      expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("keeps titles when messages can't be searched, and Try again asks again", async () => {
      const c = control();
      const { input } = setup([chat("c1", "Tomato plan")], [], c.search);
      type(input, "tomato");
      await settle();
      await reply(c.answer[0]!, new Error("model failed"));
      expect(options()).toEqual(["Tomato plan"]);
      expect(screen.getByTestId("search-failed").textContent).toContain("Messages couldn't be searched just now.");
      expect(screen.getByRole("status").textContent).toBe("1 result, messages not searched");
      fireEvent.click(screen.getByRole("button", { name: "Try again" }));
      await settle();
      expect(c.calls).toEqual(["tomato", "tomato"]);
      await reply(c.answer[1]!, { messages: [hit("m1", "a tomato")], files: [], meanings: false });
      expect(options()).toHaveLength(2);
      expect(screen.queryByTestId("search-failed")).toBeNull();
    });

    it("shows that Try again is working, and the notice is not inside the list", async () => {
      const c = control();
      const { input } = setup([chat("c1", "Tomato plan")], [], c.search);
      type(input, "tomato");
      await settle();
      await reply(c.answer[0]!, new Error("x"));
      expect(within(screen.getByRole("listbox")).queryByTestId("search-failed")).toBeNull();
      fireEvent.click(screen.getByRole("button", { name: "Try again" }));
      expect(screen.queryByTestId("search-failed")).toBeNull();
      expect(screen.getByRole("status").textContent).toBe("Searching messages…");
      await settle();
      await reply(c.answer[1]!, new Error("again"));
      expect(screen.getByTestId("search-failed")).toBeTruthy();
    });

    it("keeps the arrows on the same row when an answer adds rows above it", async () => {
      const c = control();
      const { input, opened } = setup([chat("c1", "Tomato plan")], [project("p1", "Tomato trials", 2)], c.search);
      type(input, "tomato");
      await settle();
      fireEvent.keyDown(input, { key: "ArrowDown" });
      expect(screen.getAllByRole("option")[1]!.getAttribute("aria-selected")).toBe("true");
      await reply(c.answer[0]!, { messages: [hit("m1", "a tomato"), hit("m2", "tomato again")], files: [], meanings: false });
      expect(screen.getByRole("option", { name: /Tomato trials/ }).getAttribute("aria-selected")).toBe("true");
      fireEvent.keyDown(input, { key: "Enter" });
      expect(opened).toEqual(["project p1"]);
    });

    it("says so when only the messages failed and no title matched", async () => {
      const c = control();
      const { input } = setup([], [], c.search);
      type(input, "tomato");
      await settle();
      await reply(c.answer[0]!, new Error("x"));
      expect(screen.getByTestId("search-failed")).toBeTruthy();
      expect(screen.queryByText(/No results for/)).toBeNull();
    });

    it("lists five messages and the rest behind Show all, and opens a file's project", async () => {
      const c = control();
      const { input, opened } = setup([], [], c.search);
      type(input, "tomato");
      await settle();
      await reply(c.answer[0]!, {
        messages: Array.from({ length: 8 }, (_, i) => hit(`m${i}`, `tomato ${i}`)),
        files: [{ project_id: "p1", project: "Garden", file_name: "seed-list.md", snippet: "tomato, basil, mint" }],
        meanings: false,
      });
      expect(options()).toHaveLength(7);
      expect(screen.getByRole("group", { name: "Messages" })).toBeTruthy();
      expect(screen.getByRole("group", { name: "Files" })).toBeTruthy();
      expect(screen.getByRole("status").textContent).toBe("6 of 9 results shown");
      fireEvent.click(screen.getByRole("option", { name: "Show all 8 messages" }));
      expect(options()).toHaveLength(9);
      fireEvent.click(screen.getByRole("option", { name: /File seed-list.md in Garden/ }));
      expect(opened).toEqual(["project p1"]);
    });

    it("forgets the answer when it closes", async () => {
      const c = control();
      const { input } = setup([], [], c.search);
      type(input, "tomato");
      await settle();
      await reply(c.answer[0]!, { messages: [hit("m1", "a tomato")], files: [], meanings: false });
      fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(screen.queryByText("a tomato")).toBeNull();
    });
  });
});
