import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { createRef, useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import type { Conversation, ProjectSummary } from "../ipc/types";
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

function setup(conversations: Conversation[], projects: ProjectSummary[] = []) {
  const opened: string[] = [];
  function Host() {
    const [open, setOpen] = useState(true);
    return (
      <SearchDialog
        open={open}
        onOpenChange={setOpen}
        conversations={conversations}
        projects={projects}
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
  const input = screen.getByRole("combobox", { name: "Search chats and projects" }) as HTMLInputElement;
  return { opened, input };
}
const type = (input: HTMLInputElement, value: string) => fireEvent.change(input, { target: { value } });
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

  it("says when nothing matches, and that message text isn't searched", () => {
    const { input } = setup([chat("c1", "Alpha")]);
    type(input, "zebra");
    expect(screen.getByText("No results for “zebra”")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("No results");
    expect(screen.getByText("Search covers titles and names, not message text.")).toBeTruthy();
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

  it("names each group for screen readers and says how many results there are", () => {
    const { input } = setup([chat("c1", "Alpha plan"), chat("c2", "Beta plan")], [project("p1", "Plans", 2)]);
    type(input, "plan");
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

  it("says how many results exist, not only how many are shown", () => {
    const many = Array.from({ length: 8 }, (_, i) => chat(`c${i}`, `Note ${i}`));
    const { input } = setup(many, [project("p1", "Note book", 0)]);
    type(input, "note");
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
    expect(screen.getByText("Type to search your chats and projects.")).toBeTruthy();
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
});
