import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { Conversation, Project, ProjectFile, ProjectSummary } from "../ipc/types";
import { TooltipProvider } from "./primitives";
import { ProjectHome } from "./ProjectHome";
import { ProjectsPage } from "./ProjectsPage";
import { NewProjectView, ProjectSettings } from "./ProjectView";
import { ToastProvider } from "./toast";

// Every word of the project screens (the list, a new project, a project's home and its settings),
// pinned on the code before the words moved into a catalogue.

vi.mock("./DataDefinitions", () => ({ DataDefinitions: () => null }));
vi.mock("./BetterSearch", () => ({ SearchModelNeeded: () => null }));

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(2026, 11, 31, 12).getTime());
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const DAY = 86_400_000;
const NOW = new Date(2026, 11, 31, 12).getTime();
const shell = (ui: ReactElement) =>
  render(
    <TooltipProvider>
      <ToastProvider>{ui}</ToastProvider>
    </TooltipProvider>,
  );

const summary = (over: Partial<ProjectSummary> = {}): ProjectSummary => ({
  id: "p1",
  name: "Atlas",
  instructions: "Answer briefly.",
  created_at: NOW - 30 * DAY,
  updated_at: NOW,
  chats: 3,
  files: 1,
  ...over,
});

const noop = () => {};
const pageProps = (over: Partial<Parameters<typeof ProjectsPage>[0]> = {}) => ({
  projects: [summary()],
  state: { kind: "ready" } as const,
  chats: [] as Conversation[],
  pinned: [] as string[],
  onOpen: noop,
  onOpenSettings: noop,
  onNew: noop,
  onTogglePin: async () => true,
  onDelete: noop,
  onRetry: noop,
  ...over,
});

describe("the list of projects", () => {
  it("names the page, offers a new project and says how many there are", () => {
    shell(<ProjectsPage {...pageProps({ projects: [summary(), summary({ id: "p2", name: "Borealis", chats: 1, files: 2 })] })} />);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Projects");
    expect(screen.getAllByRole("button", { name: "New project" }).length).toBe(1);
    expect(document.querySelector("p.dn-help[role='status']")?.textContent).toBe("2 projects");
    expect(screen.getByLabelText("Search projects")).toBeTruthy();
    expect((screen.getByLabelText("Search projects") as HTMLInputElement).placeholder).toBe("Name or instructions");
    expect([...document.querySelectorAll("select option")].map((o) => o.textContent)).toEqual(["Recent activity", "Name", "Date created"]);
    expect(screen.getByText("Sort by")).toBeTruthy();
  });

  it("one project is '1 project'; a row counts its chats and files and says when it was used", () => {
    shell(<ProjectsPage {...pageProps({ projects: [summary({ chats: 1, files: 1 })] })} />);
    expect(document.querySelector("p.dn-help[role='status']")?.textContent).toBe("1 project");
    expect(document.querySelector("[data-testid='project-row'] .dn-help")?.textContent).toBe("1 chat · 1 file · Active today");
  });

  it("says when a project was used: yesterday, days ago, or the date", () => {
    const cases: [number, string][] = [
      [NOW - DAY, "Active yesterday"],
      [NOW - 3 * DAY, "Active 3 days ago"],
    ];
    for (const [at, text] of cases) {
      const { unmount } = shell(<ProjectsPage {...pageProps({ projects: [summary({ updated_at: at })] })} />);
      expect(document.querySelector("[data-testid='project-row'] .dn-help")?.textContent).toBe(`3 chats · 1 file · ${text}`);
      unmount();
    }
    const old = NOW - 30 * DAY;
    shell(<ProjectsPage {...pageProps({ projects: [summary({ updated_at: old })] })} />);
    expect(document.querySelector("[data-testid='project-row'] .dn-help")?.textContent).toBe(
      `3 chats · 1 file · Active ${new Date(old).toLocaleDateString(undefined, { day: "numeric", month: "short" })}`,
    );
  });

  it("groups pinned and other projects, names the pin and the menu, and says what is pinned", () => {
    shell(<ProjectsPage {...pageProps({ projects: [summary(), summary({ id: "p2", name: "Borealis" })], pinned: ["p2"] })} />);
    expect([...document.querySelectorAll("h2")].map((h) => h.textContent)).toEqual(["Pinned", "Other projects"]);
    expect(screen.getByRole("button", { name: "Pin Atlas" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "More actions for “Atlas”" })).toBeTruthy();
    cleanup();
    shell(<ProjectsPage {...pageProps()} />);
    expect(screen.getByText("Nothing pinned. Pin a project to keep it in the sidebar.")).toBeTruthy();
  });

  it("says a project was pinned or unpinned, out of sight", async () => {
    const { rerender } = shell(<ProjectsPage {...pageProps()} />);
    const wrap = (props: ReturnType<typeof pageProps>) => (
      <TooltipProvider>
        <ToastProvider>
          <ProjectsPage {...props} />
        </ToastProvider>
      </TooltipProvider>
    );
    fireEvent.click(screen.getByRole("button", { name: "Pin Atlas" }));
    await act(async () => {});
    rerender(wrap(pageProps({ pinned: ["p1"] })));
    expect(document.querySelector(".dn-visually-hidden[role='status']")?.textContent).toBe("Pinned Atlas");
    fireEvent.click(screen.getByRole("button", { name: "Pin Atlas" }));
    await act(async () => {});
    rerender(wrap(pageProps({ pinned: [] })));
    expect(document.querySelector(".dn-visually-hidden[role='status']")?.textContent).toBe("Unpinned Atlas");
  });

  it("a search says how many match, and what to do when none do", () => {
    shell(<ProjectsPage {...pageProps({ projects: [summary(), summary({ id: "p2", name: "Borealis", instructions: "" })] })} />);
    fireEvent.change(screen.getByLabelText("Search projects"), { target: { value: "bore" } });
    expect(document.querySelector("p.dn-help[role='status']")?.textContent).toBe("1 of 2 projects");
    expect(screen.getByRole("list", { name: "Matching projects" })).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Search projects"), { target: { value: "  zzz " } });
    expect(screen.getByText("No projects match “zzz”")).toBeTruthy();
    expect(screen.getByText("Try part of a name, or a word from the instructions.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear search" }));
    expect((screen.getByLabelText("Search projects") as HTMLInputElement).value).toBe("");
  });

  it("loading, failed and empty", () => {
    const { unmount } = shell(<ProjectsPage {...pageProps({ state: { kind: "loading" } })} />);
    expect(screen.getByLabelText("Loading projects")).toBeTruthy();
    unmount();
    let retried = 0;
    const failed = shell(<ProjectsPage {...pageProps({ state: { kind: "error", message: "Disk error." }, onRetry: () => retried++ })} />);
    expect(screen.getByText("Couldn't load projects. Disk error.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(retried).toBe(1);
    failed.unmount();
    shell(<ProjectsPage {...pageProps({ projects: [] })} />);
    expect(screen.getByText("No projects yet")).toBeTruthy();
    expect(screen.getByText("A project keeps related chats together, with files and instructions that apply to every chat in it.")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "New project" }).length).toBe(2);
  });

  it("a row's menu: Project settings and Delete project, and what is said when one fails", async () => {
    shell(
      <ProjectsPage
        {...pageProps({
          onOpenSettings: () => {
            throw new Error("boom");
          },
          onDelete: () => {
            throw new Error("bang");
          },
        })}
      />,
    );
    const open = async () => {
      const trigger = screen.getByRole("button", { name: "More actions for “Atlas”" });
      trigger.focus();
      fireEvent.keyDown(trigger, { key: "Enter" });
      return screen.findByRole("menu");
    };
    const menu = await open();
    expect(within(menu).getAllByRole("menuitem").map((i) => i.textContent)).toEqual(["Project settings", "Delete project"]);
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Project settings" }));
    await screen.findByText("Couldn't open the project. boom");
    await open();
    fireEvent.click(screen.getByRole("menuitem", { name: "Delete project" }));
    await screen.findByText("Couldn't delete the project. bang");
  });
});

describe("a new project", () => {
  it("explains a project, asks for a name, and refuses an empty one", async () => {
    const api = { createProject: vi.fn(async () => ({}) as Project) } as unknown as Api;
    shell(<NewProjectView api={api} onCreated={noop} />);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("New project");
    expect(screen.getByText("A project keeps related chats together, with files and instructions that apply to every chat in it.")).toBeTruthy();
    expect(screen.getByLabelText("Name")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Create project" }));
    expect(await screen.findByText("Enter a name for the project.")).toBeTruthy();
  });
});

const project = (over: Partial<Project> = {}): Project => ({ id: "p1", name: "Atlas", instructions: "", created_at: 0, updated_at: 0, ...over });
const file = (n: number, over: Partial<ProjectFile> = {}): ProjectFile => ({
  id: `f${n}`,
  project_id: "p1",
  name: `notes${n}.txt`,
  media_type: "text/plain",
  size: 2048,
  sha256: "x",
  source_path: null,
  created_at: 0,
  updated_at: 0,
  ...over,
});

function settingsApi(over: Record<string, unknown> = {}) {
  return {
    listProjectFiles: vi.fn(async () => [file(1)]),
    listUnsearchableFiles: vi.fn(async () => []),
    addProjectFiles: vi.fn(async () => ({ cancelled: false, added: [file(2)], skipped: [] })),
    removeProjectFile: vi.fn(async () => null),
    restoreProjectFile: vi.fn(async () => null),
    updateProject: vi.fn(async (_id: string, name: string, instructions: string) => project({ name, instructions })),
    ...over,
  } as unknown as Api;
}

const settings = (api: Api, over: Partial<Parameters<typeof ProjectSettings>[0]> = {}) =>
  shell(
    <ProjectSettings
      api={api}
      project={project()}
      draft={null}
      onDraft={noop}
      onSaved={noop}
      onBack={noop}
      onDelete={noop}
      onFilesChanged={noop}
      {...over}
    />,
  );

describe("a project's settings", () => {
  it("names the page and the project, the details, and what the instructions are for", async () => {
    settings(settingsApi());
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Project settings");
    expect(screen.getByRole("heading", { name: "Details" })).toBeTruthy();
    expect((screen.getByLabelText("Instructions") as HTMLTextAreaElement).placeholder).toBe(
      "For example: Answer in British English and cite the files you use.",
    );
    expect(document.querySelector(".dn-field-help")?.textContent).toBe("Sent with every chat in this project. 0 of 8,000 characters.");
    expect(screen.getByRole("button", { name: "Save changes" })).toBeTruthy();
    expect(screen.getByText("Deleting the project also deletes its chats and files. You can undo it until Almend restarts.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Delete project" })).toBeTruthy();
    expect(screen.queryByText("Unsaved changes")).toBeNull();
  });

  it("says there are unsaved changes, and asks before leaving with them", async () => {
    let backed = 0;
    settings(settingsApi(), { draft: { name: "Atlas 2", instructions: "" }, onBack: () => backed++ });
    expect(screen.getByRole("status").textContent).toBe("Unsaved changes");
    fireEvent.click(screen.getByRole("button", { name: "Atlas" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Leave without saving?" });
    expect(within(dialog).getByText("Your changes to the name and instructions aren't saved yet.")).toBeTruthy();
    expect(within(dialog).getAllByRole("button").map((b) => b.textContent)).toEqual(["Keep editing", "Discard changes"]);
    await waitFor(() => expect((within(dialog).getByRole("button", { name: "Discard changes" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(within(dialog).getByRole("button", { name: "Discard changes" }));
    await waitFor(() => expect(backed).toBe(1));
  });

  it("refuses an empty name", async () => {
    settings(settingsApi(), { draft: { name: "  ", instructions: "" } });
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("Enter a name for the project.")).toBeTruthy();
  });

  it("refuses instructions that are too long, and counts them", async () => {
    settings(settingsApi(), { draft: { name: "Atlas", instructions: "x".repeat(8_001) } });
    expect(document.querySelector(".dn-field-error")?.textContent).toBe("Sent with every chat in this project. 8,001 of 8,000 characters.");
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("Couldn't save the project. Instructions can be at most 8,000 characters.")).toBeTruthy();
  });

  it("says it saved, and why it couldn't", async () => {
    settings(settingsApi(), { draft: { name: "Atlas 2", instructions: "Be brief." } });
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("Project saved")).toBeTruthy();
    cleanup();
    settings(settingsApi({ updateProject: vi.fn(async () => Promise.reject(new Error("Disk full."))) }), { draft: { name: "Atlas 2", instructions: "" } });
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("Couldn't save the project. Disk full.")).toBeTruthy();
  });
});

describe("a project's files", () => {
  it("names the card, explains the copy, lists each file with its size, and offers Add files", async () => {
    settings(settingsApi());
    const card = await screen.findByTestId("project-files");
    expect(within(card).getByRole("heading", { name: "Files" })).toBeTruthy();
    expect(within(card).getByText("Almend keeps a copy on this computer, so moving or changing the original doesn't affect it. Up to 50 MB per file.")).toBeTruthy();
    await within(card).findByTestId("project-file");
    expect(within(card).getByRole("button", { name: "Remove “notes1.txt”" })).toBeTruthy();
    expect(within(card).getByRole("button", { name: "Add files" })).toBeTruthy();
  });

  it("empty, loading and failed", async () => {
    settings(settingsApi({ listProjectFiles: vi.fn(async () => []) }));
    expect(screen.getByLabelText("Loading files")).toBeTruthy();
    expect(await screen.findByText("No files yet.")).toBeTruthy();
    cleanup();
    settings(settingsApi({ listProjectFiles: vi.fn(async () => Promise.reject(new Error("Unreadable."))) }));
    expect(await screen.findByText("Couldn't load the files. Unreadable.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });

  it("says what was added, what was not, and why adding failed", async () => {
    settings(settingsApi());
    await screen.findByTestId("project-file");
    fireEvent.click(screen.getByRole("button", { name: "Add files" }));
    expect(await screen.findByText("Added “notes2.txt”")).toBeTruthy();
    cleanup();
    settings(settingsApi({ addProjectFiles: vi.fn(async () => ({ cancelled: false, added: [file(3), file(4)], skipped: [{ name: "big.bin", reason: "It is larger than 50 MB." }] })) }));
    await screen.findByTestId("project-file");
    fireEvent.click(screen.getByRole("button", { name: "Add files" }));
    expect(await screen.findByText("Added 2 files")).toBeTruthy();
    const skipped = document.querySelector(".project-skipped") as HTMLElement;
    expect(skipped.parentElement?.textContent).toBe("1 file wasn't added:big.bin: It is larger than 50 MB.");
    cleanup();
    settings(
      settingsApi({
        addProjectFiles: vi.fn(async () => ({
          cancelled: false,
          added: [],
          skipped: [
            { name: "a", reason: "r1" },
            { name: "b", reason: "r2" },
          ],
        })),
      }),
    );
    await screen.findByTestId("project-file");
    fireEvent.click(screen.getByRole("button", { name: "Add files" }));
    await waitFor(() => expect(screen.getByText(/2 files weren't added:/)).toBeTruthy());
    cleanup();
    settings(settingsApi({ addProjectFiles: vi.fn(async () => Promise.reject(new Error("No access."))) }));
    await screen.findByTestId("project-file");
    fireEvent.click(screen.getByRole("button", { name: "Add files" }));
    expect(await screen.findByText("Couldn't add files. No access.")).toBeTruthy();
  });

  it("removing says so with Undo, and says why it couldn't remove or restore", async () => {
    const api = settingsApi();
    settings(api);
    await screen.findByTestId("project-file");
    fireEvent.click(screen.getByRole("button", { name: "Remove “notes1.txt”" }));
    expect(await screen.findByText("Removed “notes1.txt”")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();
    cleanup();
    settings(settingsApi({ removeProjectFile: vi.fn(async () => Promise.reject(new Error("Locked."))) }));
    await screen.findByTestId("project-file");
    fireEvent.click(screen.getByRole("button", { name: "Remove “notes1.txt”" }));
    expect(await screen.findByText("Couldn't remove the file. Locked.")).toBeTruthy();
    cleanup();
    settings(settingsApi({ restoreProjectFile: vi.fn(async () => Promise.reject(new Error("Gone."))) }));
    await screen.findByTestId("project-file");
    fireEvent.click(screen.getByRole("button", { name: "Remove “notes1.txt”" }));
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    expect(await screen.findByText("Couldn't restore the file. Gone.")).toBeTruthy();
  });
});

const chat = (n: number, over: Partial<Conversation> = {}): Conversation => ({
  id: `c${n}`,
  title: `Chat ${n}`,
  model: null,
  project_id: "p1",
  incognito: false,
  created_at: NOW,
  updated_at: NOW - n * DAY,
  ...over,
});

const homeApi = (files: ProjectFile[] = [], definitions: { kind: string; status?: string }[] = []) =>
  ({
    listProjectFiles: async () => files,
    listDefinitions: async () => ({ definitions }),
  }) as unknown as Api;

const home = (over: Partial<Parameters<typeof ProjectHome>[0]> = {}, api: Api = homeApi()) =>
  shell(
    <ProjectHome
      api={api}
      project={summary()}
      chats={[]}
      pinnedChats={[]}
      projectPinned={false}
      ready
      onConnect={noop}
      onStart={async () => true}
      onOpenChat={noop}
      onTogglePinProject={noop}
      onTogglePinChat={async () => true}
      onSettings={noop}
      onRename={async () => {}}
      onRemoveFromProject={noop}
      onDeleteChat={noop}
      {...over}
    />,
  );

describe("a project's home", () => {
  it("names the project, pins it and opens its settings; an empty project says how to start", () => {
    home();
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Atlas");
    expect(screen.getByRole("button", { name: "Pin to sidebar" })).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Project settings" }).length).toBe(1);
    expect(screen.getByText("No chats yet. Type above to start the first one. It gets this project's instructions and files, and it shows up here.")).toBeTruthy();
  });

  it("the box: its label, its placeholder with and without a model, its hint and its buttons", () => {
    home();
    const box = screen.getByTestId("project-composer-input") as HTMLTextAreaElement;
    expect(box.placeholder).toBe("Start a chat in Atlas");
    expect(screen.getByText("Message").className).toContain("dn-visually-hidden");
    expect(screen.getByText("A chat started here gets this project's instructions and files.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Send message" })).toBeTruthy();
    cleanup();
    home({ ready: false });
    expect((screen.getByTestId("project-composer-input") as HTMLTextAreaElement).placeholder).toBe("Connect a model to start chatting");
    expect(screen.getByRole("button", { name: "Connect a model" })).toBeTruthy();
  });

  it("lists chats under Chats, or Pinned and Recent, with when each was used; Show all and Show fewer", () => {
    const chats = Array.from({ length: 8 }, (_, i) => chat(i + 1));
    home({ chats });
    expect([...document.querySelectorAll(".project-chats-region h2")].map((h) => h.textContent)).toEqual(["Chats"]);
    expect([...document.querySelectorAll("[data-testid='project-chat'] .dn-help")].slice(0, 3).map((s) => s.textContent)).toEqual(["yesterday", "2 days ago", "3 days ago"]);
    fireEvent.click(screen.getByRole("button", { name: "Show all 8 chats" }));
    expect(screen.getByRole("button", { name: "Show fewer chats" })).toBeTruthy();
    cleanup();
    home({ chats, pinnedChats: ["c1"] });
    expect([...document.querySelectorAll(".project-chats-region h2")].map((h) => h.textContent)).toEqual(["Pinned", "Recent"]);
  });

  it("a chat's menu and the words around it", async () => {
    home({
      chats: [chat(1)],
      onTogglePinChat: async () => {
        throw new Error("pinned?");
      },
    });
    expect(screen.getByRole("button", { name: "More actions for “Chat 1”" })).toBeTruthy();
    const trigger = screen.getByRole("button", { name: "More actions for “Chat 1”" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    const menu = await screen.findByRole("menu");
    expect(within(menu).getAllByRole("menuitem").map((i) => i.textContent)).toEqual(["Pin chat", "Rename", "Remove from project", "Delete"]);
  });

  it("the menu of a pinned chat says Unpin chat", async () => {
    home({ chats: [chat(1)], pinnedChats: ["c1"] });
    const trigger = screen.getByRole("button", { name: "More actions for “Chat 1”" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    const menu = await screen.findByRole("menu");
    expect(within(menu).getAllByRole("menuitem")[0]?.textContent).toBe("Unpin chat");
  });

  it("renaming: the field's name, a refused name, a failed rename", async () => {
    home({
      chats: [chat(1)],
      onRename: async () => {
        throw new Error("Not now.");
      },
    });
    const trigger = screen.getByRole("button", { name: "More actions for “Chat 1”" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Rename" }));
    const field = await screen.findByRole("textbox", { name: "Chat name" });
    fireEvent.change(field, { target: { value: "  " } });
    fireEvent.submit(field.closest("form") as HTMLFormElement);
    expect((await screen.findByRole("alert")).textContent).toBe("A chat name is 1–200 characters.");
    fireEvent.change(field, { target: { value: "Better" } });
    fireEvent.submit(field.closest("form") as HTMLFormElement);
    await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Couldn't rename the chat. Not now."));
  });

  it("a chat's menu says what failed when pinning, removing or deleting fails", async () => {
    const boom = () => {
      throw new Error("no");
    };
    home({ chats: [chat(1)], onTogglePinChat: boom as never, onRemoveFromProject: boom, onDeleteChat: boom });
    const open = async () => {
      const t = screen.getByRole("button", { name: "More actions for “Chat 1”" });
      t.focus();
      fireEvent.keyDown(t, { key: "Enter" });
      await screen.findByRole("menu");
    };
    await open();
    fireEvent.click(screen.getByRole("menuitem", { name: "Pin chat" }));
    await screen.findByText("Couldn't pin the chat. no");
    await open();
    fireEvent.click(screen.getByRole("menuitem", { name: "Remove from project" }));
    await screen.findByText("Couldn't move the chat. no");
    await open();
    fireEvent.click(screen.getByRole("menuitem", { name: "Delete" }));
    await screen.findByText("Couldn't delete the chat. no");
  });

  it("the summary: instructions, files and definitions, each with its button", async () => {
    home({ project: summary({ instructions: "" }) });
    const box = document.querySelector(".project-summary") as HTMLElement;
    expect(within(box).getByRole("heading", { level: 2 }).textContent).toBe("Project");
    expect([...box.querySelectorAll("h3")].map((h) => h.textContent)).toEqual(["Instructions", "Files", "Definitions"]);
    expect(within(box).getByText("Not set")).toBeTruthy();
    expect(within(box).getAllByText("Loading…").length).toBe(2);
    await waitFor(() => expect(within(box).getAllByText("No files yet").length + within(box).getAllByText("None yet").length).toBe(2));
    expect([...box.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Add instructions", "Add files", "Add definitions"]);
  });

  it("the summary with content: an excerpt, the files and their size, the definitions by kind", async () => {
    const long = "word ".repeat(60);
    home(
      { project: summary({ instructions: long }) },
      homeApi([file(1), file(2, { size: 1024 })], [{ kind: "term" }, { kind: "term", status: "draft" }, { kind: "metric" }, { kind: "join" }]),
    );
    const box = document.querySelector(".project-summary") as HTMLElement;
    await waitFor(() => expect(within(box).getByText(/2 files · /)).toBeTruthy());
    expect(within(box).getByText(/^word word/).textContent?.endsWith("…")).toBe(true);
    expect(within(box).getByText("2 terms · 1 metric · 1 join · 1 draft")).toBeTruthy();
    expect([...box.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Edit instructions", "Manage files", "Manage definitions"]);
  });

  it("the summary when it can't be read", async () => {
    home({}, { listProjectFiles: async () => Promise.reject(new Error("x")), listDefinitions: async () => ({ definitions: [] }) } as unknown as Api);
    const box = document.querySelector(".project-summary") as HTMLElement;
    await waitFor(() => expect(within(box).getAllByText("Couldn't load").length).toBe(2));
  });

  it("says a chat was pinned or unpinned, out of sight", async () => {
    const chats = [chat(1)];
    const props = (pinnedChats: string[]) => (
      <TooltipProvider>
        <ToastProvider>
          <ProjectHome
            api={homeApi()}
            project={summary()}
            chats={chats}
            pinnedChats={pinnedChats}
            projectPinned={false}
            ready
            onConnect={noop}
            onStart={async () => true}
            onOpenChat={noop}
            onTogglePinProject={noop}
            onTogglePinChat={async () => true}
            onSettings={noop}
            onRename={async () => {}}
            onRemoveFromProject={noop}
            onDeleteChat={noop}
          />
        </ToastProvider>
      </TooltipProvider>
    );
    const { rerender } = render(props([]));
    const trigger = screen.getByRole("button", { name: "More actions for “Chat 1”" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Pin chat" }));
    await act(async () => {});
    rerender(props(["c1"]));
    expect(document.querySelector(".project-chats-region .dn-visually-hidden[role='status']")?.textContent).toBe("Pinned Chat 1");
  });
});
