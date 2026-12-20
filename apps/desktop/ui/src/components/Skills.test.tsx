import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { ImportedSkill, PickedSkill, SkillReview, SkillsOverview } from "../ipc/types";
import { TooltipProvider } from "./primitives";
import { SkillsCard } from "./Skills";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const builtin = { name: "summarize", label: "Summarize", description: "Key points.", allowed_tools: [], tools: [], source: "builtin" as const };
const mine = { name: "haiku", label: "Haiku", description: "Answers in haiku.", allowed_tools: ["artifact.*"], tools: [{ id: "artifact.*", label: "Artifacts" }], source: "user" as const };

/** A folder the app checked and found fine: what the review shows. */
function reviewOf(name: string, exists = false, over: Partial<SkillReview> = {}): PickedSkill {
  return {
    status: "review",
    review: {
      name,
      description: "Turns rough notes into decisions.",
      tools: [{ id: "artifact.*", label: "Artifacts" }],
      files: [
        { path: "SKILL.md", bytes: 1200 },
        { path: "notes/extra.md", bytes: 900 },
      ],
      instructions: "List the decisions first.",
      exists,
      ...over,
    },
  };
}

async function addInReview() {
  const dialog = await screen.findByTestId("skill-review");
  fireEvent.click(within(dialog).getByRole("button", { name: "Add skill" }));
}

function fake(first: SkillsOverview, afterReload: SkillsOverview, pick: PickedSkill | null | Error = null, imported?: ImportedSkill | { code: string; message: string }) {
  const calls: string[] = [];
  const api = {
    cancelSkillImport: async () => {
      calls.push("cancel");
      return null;
    },
    pickSkillFolder: async () => {
      calls.push("pick");
      if (pick instanceof Error) throw pick;
      return pick;
    },
    importPickedSkill: async (replace: boolean) => {
      calls.push(`import:${replace}`);
      if (imported === undefined) throw new Error("nothing to import");
      if ("code" in imported) throw imported;
      return imported;
    },
    skillsOverview: async () => first,
    reloadSkills: async () => {
      calls.push("reload");
      return afterReload;
    },
    openSkillsFolder: async () => {
      calls.push("open");
      return null;
    },
  } as unknown as Api;
  return { api, calls };
}

async function choose(name: string) {
  const trigger = await screen.findByRole("button", { name: "Add skill" });
  fireEvent.click(trigger);
  fireEvent.keyDown(trigger, { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name }));
}

function ui(api: Api, onChanged?: () => void) {
  return render(
    <TooltipProvider>
      <ToastProvider>
        <SkillsCard api={api} {...(onChanged !== undefined ? { onChanged } : {})} />
      </ToastProvider>
    </TooltipProvider>,
  );
}

describe("SkillsCard", () => {
  it("lists built-in and own skills and shows each file that didn't load with its error", async () => {
    const { api } = fake(
      {
        skills: [builtin, mine],
        problems: [
          { file: "Draft/SKILL.md", message: "name: `draft` must match its folder name `Draft`", source: "user" },
          { file: "broken/SKILL.md", message: "the instructions are empty", source: "builtin" },
        ],
        folder: "/data/skills",
      },
      { skills: [], problems: [], folder: "/data/skills" },
    );
    ui(api);
    const rows = await screen.findAllByTestId("skill-row");
    expect(rows.map((r) => within(r).getByText(/Summarize|Haiku/).textContent)).toEqual(["Summarize Built in", "Haiku Yours"]);
    // A built-in tool shows by its plain name, with the id as a tooltip for the curious.
    const tool = within(rows[1]!).getByText("Artifacts");
    expect(tool.getAttribute("title")).toBe("artifact.*");
    expect(rows[1]!.textContent).toContain("Tools: Artifacts");
    expect(rows[1]!.textContent).not.toContain("artifact.*");
    expect(within(rows[0]!).getByText("No tools")).toBeTruthy();
    const problems = screen.getByTestId("skill-problems");
    expect(within(problems).getByRole("heading", { name: "2 skills didn't load" })).toBeTruthy();
    expect(problems.textContent).toContain("Built-in skill, please report this problem: broken/SKILL.md");
    expect(problems.textContent).toContain("Draft/SKILL.md: name: `draft` must match its folder name `Draft`");
    expect(screen.getByTestId("skills-card").textContent).toContain("/data/skills");
  });

  it("reloads the folder, clears fixed problems and tells the composer", async () => {
    const { api, calls } = fake(
      { skills: [builtin], problems: [{ file: "haiku/SKILL.md", message: "the instructions are empty", source: "user" }], folder: "/d" },
      { skills: [builtin, mine], problems: [], folder: "/d" },
    );
    let changed = 0;
    ui(api, () => changed++);
    await screen.findByTestId("skill-problems");
    await choose("Reload");
    await waitFor(() => expect(screen.getAllByTestId("skill-row")).toHaveLength(2));
    expect(screen.queryByTestId("skill-problems")).toBeNull();
    expect(calls).toEqual(["reload"]);
    expect(changed).toBe(1);
    expect(await screen.findByText("Skills reloaded")).toBeTruthy();
  });

  it("opens the skills folder through the backend", async () => {
    const { api, calls } = fake({ skills: [], problems: [], folder: "/d" }, { skills: [], problems: [], folder: "/d" });
    ui(api);
    await choose("Open skills folder");
    await waitFor(() => expect(calls).toEqual(["open"]));
  });

  const empty: SkillsOverview = { skills: [builtin, mine], problems: [], folder: "/d" };

  it("has Add skill in the header row, and the folder path and name rule behind a disclosure", async () => {
    const { api } = fake(empty, empty);
    const { container } = ui(api);
    await screen.findAllByTestId("skill-row");
    const head = container.querySelector(".card-head")!;
    expect(within(head as HTMLElement).getByRole("heading", { name: "Skills" })).toBeTruthy();
    expect(within(head as HTMLElement).getByRole("button", { name: "Add skill" })).toBeTruthy();
    const how = container.querySelector("details.skills-how")!;
    expect(how.textContent).toContain("/d");
    expect(how.textContent).toContain("must match");
    expect(how.hasAttribute("open")).toBe(false);
  });

  it("searches name and description, counts, and says when nothing matches", async () => {
    const { api } = fake(empty, empty);
    ui(api);
    await screen.findAllByTestId("skill-row");
    expect(screen.getByTestId("skills-count").textContent).toBe("2 skills");
    const box = screen.getByRole("searchbox", { name: "Search skills" });
    fireEvent.change(box, { target: { value: "HAIKU" } });
    expect(screen.getAllByTestId("skill-row")).toHaveLength(1);
    expect(screen.getByTestId("skills-count").textContent).toBe("1 of 2 match");
    fireEvent.change(box, { target: { value: "key points" } });
    expect(within(screen.getByTestId("skill-row")).getByText("Summarize", { exact: false })).toBeTruthy();
    fireEvent.change(box, { target: { value: "zzz" } });
    expect(screen.queryAllByTestId("skill-row")).toHaveLength(0);
    expect(screen.getByText("No skills match")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Clear search" }));
    expect(screen.getAllByTestId("skill-row")).toHaveLength(2);
  });

  it("imports a picked folder without asking when the name is new", async () => {
    const added = { ...mine, name: "notes", label: "Notes" };
    const after = { skills: [builtin, mine, added], problems: [], folder: "/d" };
    const { api, calls } = fake(empty, empty, reviewOf("notes"), { name: "notes", overview: after });
    let changed = 0;
    ui(api, () => changed++);
    await choose("Import a skill folder…");
    await addInReview();
    expect(await screen.findByText("Imported Notes")).toBeTruthy();
    expect(calls).toEqual(["pick", "import:false"]);
    expect(screen.getAllByTestId("skill-row")).toHaveLength(3);
    expect(changed).toBe(1);
  });

  it("asks before replacing a skill of the same name, and Cancel imports nothing", async () => {
    const { api, calls } = fake(empty, empty, reviewOf("haiku", true), { name: "haiku", overview: empty });
    ui(api);
    await choose("Import a skill folder…");
    await addInReview();
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("Replace “haiku”?")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(calls).toEqual(["pick", "cancel"]);

    await choose("Import a skill folder…");
    await addInReview();
    const again = await screen.findByRole("alertdialog");
    await waitFor(() => expect((within(again).getByRole("button", { name: "Replace" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(within(again).getByRole("button", { name: "Replace" }));
    await waitFor(() => expect(calls).toEqual(["pick", "cancel", "pick", "import:true"]));
    expect(await screen.findByText("Imported Haiku")).toBeTruthy();
  });

  it("says so when an imported skill didn't load, and does nothing when the picker is closed", async () => {
    const bad: SkillsOverview = {
      skills: [builtin],
      problems: [{ file: "sneaky/SKILL.md", message: "The skill scanner stopped it from loading: x.", source: "user" }],
      folder: "/d",
    };
    const { api, calls } = fake(empty, empty, reviewOf("sneaky"), { name: "sneaky", overview: bad });
    ui(api);
    await choose("Import a skill folder…");
    await addInReview();
    expect(await screen.findByText("Imported sneaky, but it didn't load. See below.")).toBeTruthy();
    expect(screen.getByTestId("skill-problems").textContent).toContain("scanner stopped it");
    expect(calls).toEqual(["pick", "import:false"]);

    cleanup();
    const closed = fake(empty, empty, null);
    ui(closed.api);
    await choose("Import a skill folder…");
    await waitFor(() => expect(closed.calls).toEqual(["pick"]));
  });

  it("shows why a folder was refused", async () => {
    const { api } = fake(empty, empty, new Error("That folder has no SKILL.md file, so it isn't a skill."));
    ui(api);
    await choose("Import a skill folder…");
    expect(await screen.findByText(/has no SKILL.md file/)).toBeTruthy();
  });

  it("closes the question and says why when a replace fails", async () => {
    const { api, calls } = fake(empty, empty, reviewOf("haiku", true));
    ui(api);
    await choose("Import a skill folder…");
    await addInReview();
    const dialog = await screen.findByRole("alertdialog");
    await waitFor(() => expect((within(dialog).getByRole("button", { name: "Replace" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(within(dialog).getByRole("button", { name: "Replace" }));
    expect(await screen.findByText(/Couldn't replace the skill. nothing to import/)).toBeTruthy();
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(calls).toEqual(["pick", "import:true"]);
  });

  it("shows the review before anything is saved: the files, the tools, the instructions, and Cancel saves nothing", async () => {
    const { api, calls } = fake(empty, empty, reviewOf("notes"));
    ui(api);
    await choose("Import a skill folder…");
    const dialog = await screen.findByTestId("skill-review");
    expect(within(dialog).getByText("Add “notes”?")).toBeTruthy();
    expect(within(dialog).getByText("Artifacts")).toBeTruthy();
    expect(within(dialog).getByText("notes/extra.md")).toBeTruthy();
    expect(within(dialog).getByText("1.2 KB")).toBeTruthy();
    expect(within(dialog).getByText("Files (2, 2.1 KB)")).toBeTruthy();
    expect(within(dialog).getByText("From a folder on this computer")).toBeTruthy();
    expect(within(dialog).getByText("List the decisions first.")).toBeTruthy();
    expect(calls).toEqual(["pick"]);
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByTestId("skill-review")).toBeNull());
    expect(calls).toEqual(["pick", "cancel"]);
  });

  it("says no tools when the skill names none", async () => {
    const { api } = fake(empty, empty, reviewOf("plain", false, { tools: [] }));
    ui(api);
    await choose("Import a skill folder…");
    expect(within(await screen.findByTestId("skill-review")).getByText("No tools")).toBeTruthy();
  });

  it.each([
    [{ kind: "bad_format", message: "name: `x` must match the folder" }, "This isn't a skill Almend can read", /must match the folder/],
    [{ kind: "programs", files: [{ path: "scripts/run.sh", what: "script" }, { path: "bin/a.exe", what: "program" }] }, "This skill contains programs", /scripts\/run.sh/],
    [{ kind: "not_text", path: "pic.dat" }, "This skill has a file that isn't text", /pic.dat/],
    [{ kind: "too_large", files: 143, bytes: 6500000, max_files: 50, max_bytes: 1048576 }, "This skill is too big", /143 files and 6.2 MB. The most Almend takes is 50 files and 1.0 MB/],
    [{ kind: "builtin_name", name: "code-review" }, "“code-review” is already a built-in skill", /code-review-team/],
  ] as const)("refuses %j in plain words and saves nothing", async (refusal, title, text) => {
    const { api, calls } = fake(empty, empty, { status: "refused", refusal } as PickedSkill);
    ui(api);
    await choose("Import a skill folder…");
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText(title)).toBeTruthy();
    expect(dialog.textContent).toMatch(text);
    expect(calls).toEqual(["pick"]);
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(calls).toEqual(["pick"]);
  });

  it("Choose another opens the picker again after a refusal", async () => {
    const { api, calls } = fake(empty, empty, { status: "refused", refusal: { kind: "not_text", path: "x.dat" } });
    ui(api);
    await choose("Import a skill folder…");
    const another = within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Choose another" });
    await waitFor(() => expect((another as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(another);
    await waitFor(() => expect(calls).toEqual(["pick", "pick"]));
  });

  it("opens the replace question when the app says a skill of that name appeared, and Cancel releases the pick", async () => {
    const { api, calls } = fake(empty, empty, reviewOf("haiku"), { code: "exists", message: "You already have a skill called \"haiku\"." });
    ui(api);
    await choose("Import a skill folder…");
    await addInReview();
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("Replace “haiku”?")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(calls).toEqual(["pick", "import:false", "cancel"]));
  });

  it("imports a .zip the same way: review first, source says it is a zip, Add skill saves", async () => {
    const added = { ...mine, name: "notes", label: "Notes" };
    const after = { skills: [builtin, mine, added], problems: [], folder: "/d" };
    const { api, calls } = fake(empty, empty, reviewOf("notes"), { name: "notes", overview: after });
    (api as unknown as { pickSkillZip: () => Promise<PickedSkill> }).pickSkillZip = async () => {
      calls.push("pick-zip");
      return reviewOf("notes");
    };
    ui(api);
    await choose("Import a skill .zip file…");
    const dialog = await screen.findByTestId("skill-review");
    expect(within(dialog).getByText("From a .zip file on this computer")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Add skill" }));
    expect(await screen.findByText("Imported Notes")).toBeTruthy();
    expect(calls).toEqual(["pick-zip", "import:false"]);
  });
});
