// The words of the add-on screens, pinned as they are written today (consent dialog, Settings › Add-ons,
// the daily token budget, an add-on's page, its tools and background jobs, and the views an add-on
// draws). Moving the words to a catalogue must not change a letter of what these screens say.

import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import { mockAddons } from "../ipc/mockAddons";
import type {
  AddonBudget,
  AddonConsentRequest,
  AddonDetail,
  AddonJob,
  AddonPermission,
  AddonPermissionView,
  AddonSummary,
  AddonToolView,
  Drawn,
  JobRun,
} from "../ipc/types";
import { AddonConsent } from "./AddonConsent";
import { AddonTools } from "./AddonTools";
import { AddonView, LOADING_LONG_MS } from "./AddonView";
import { AddonsPage } from "./Addons";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

// jsdom has no scrollIntoView, which the open list of choices asks for.
Element.prototype.scrollIntoView = () => {};

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

/** Today is 31 December 2026, noon, so a time written "09:00" is today's. */
const freeze = () => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(2026, 11, 31, 12, 0, 0));
};
const at = (h: number, m = 0, day = 31) => new Date(2026, 11, day, h, m, 0).getTime() / 1000;
const today = () => Math.floor(Date.UTC(2026, 11, 31) / 86_400_000);

function api(over: Partial<Api> = {}): Api {
  return { ...mockAddons(), listProjects: async () => [], ...over } as unknown as Api;
}
const wrap = (ui: React.ReactElement) =>
  render(
    <TooltipProvider>
      <ToastProvider>{ui}</ToastProvider>
    </TooltipProvider>,
  );

const summary = (over: Partial<AddonSummary> = {}): AddonSummary => ({
  id: "brief",
  name: "Daily brief",
  version: "1.2.0",
  state: "running",
  reason: null,
  needs_consent: false,
  waiting: 0,
  has_jobs: true,
  cloud_refused: null,
  cloud_review: false,
  budget_reached: null,
  ...over,
});
const view = (permission: AddonPermission, over: Partial<AddonPermissionView> = {}): AddonPermissionView => ({
  permission,
  asked: true,
  allowed: false,
  tools: [],
  hosts: [],
  ...over,
});
const detail = (over: Partial<AddonDetail> = {}): AddonDetail => ({
  summary: summary(),
  permissions: [],
  chats_all: true,
  chats_projects: [],
  knowledge_projects: [],
  tools: [],
  jobs: [],
  held: [],
  models_local_only: true,
  cloud_covers_background: false,
  ...over,
});
const job = (over: Partial<AddonJob> = {}): AddonJob => ({
  id: "morning",
  name: "Morning summary",
  schedule: { kind: "daily_at", hour: 7, minute: 5 },
  enabled: true,
  missed_rule: { rule: "catch_up_once", fresh_for_secs: 21_600 },
  missed_rule_is_default: true,
  proposed_rule: { rule: "catch_up_once", fresh_for_secs: 21_600 },
  last_success: null,
  history: [],
  question: null,
  running: false,
  usage: [],
  ...over,
});
let runs = 0;
const run = (over: Partial<JobRun> = {}): JobRun => ({
  id: `00000000-0000-7000-8000-${String(++runs).padStart(12, "0")}`,
  job: { plugin: "brief", job: "morning" },
  scheduled_for: at(6),
  started_at: at(9),
  finished_at: at(9, 1),
  late: false,
  covers_runs: 1,
  outcome: "succeeded",
  not_fresh: false,
  error: null,
  ...over,
});

/** The add-on's page, opened, with this detail. */
function page(d: AddonDetail, over: Partial<Api> = {}) {
  wrap(<AddonsPage api={api({ addonDetail: async () => d, ...over } as Partial<Api>)} open="brief" />);
  return screen.findByTestId("addon-page-brief");
}

describe("an add-on's permissions on its page", () => {
  it("says what each permission is and what it reaches", async () => {
    const p = await page(
      detail({
        permissions: [
          view("chats.read"),
          view("memory"),
          view("knowledge.search"),
          view("tools.call", { tools: ["mcp.calendar.create_event", "mcp.mail.send"] }),
          view("notify"),
          view("network", { hosts: ["api.one.example", "api.two.example"] }),
          view("jobs"),
          view("models"),
        ],
      }),
    );
    for (const [label, help] of [
      ["Read your chats", "Its messages and titles, in the chats you choose."],
      ["Remember things between chats", "You can see and delete everything it remembers in Settings › Add-ons."],
      ["Search your project files", "Only in the projects you choose."],
      [
        "Use other tools",
        "These tools, which still ask you before they change anything: mcp.calendar.create_event, mcp.mail.send",
      ],
      ["Show notifications", "Through your system's notifications."],
      [
        "Send data to the internet",
        "Only to api.one.example, api.two.example. What it sends there leaves this computer, and Delete all local data can't remove it.",
      ],
      ["Run background jobs", "Each job stays off until you turn it on. Jobs never approve anything on their own."],
      [
        "Use your models",
        "Can use your Chat and Background models. It may send what it reads to them. With “Local models only” on, it uses only models on this computer.",
      ],
    ] as const) {
      expect(within(p).getByRole("switch", { name: label }), label).toBeTruthy();
      expect(within(p).getByText(help), label).toBeTruthy();
    }
    expect(within(p).getByRole("heading", { name: "What it may do" })).toBeTruthy();
    expect(within(p).getByText("Allow “Use your models” first.")).toBeTruthy();
  });

  it("counts the chosen projects once chats and project files are allowed", async () => {
    const one = await page(
      detail({
        permissions: [view("chats.read", { allowed: true }), view("knowledge.search", { allowed: true })],
        chats_all: false,
        chats_projects: ["p1"],
        knowledge_projects: ["p1"],
      }),
    );
    expect(within(one).getByText("Its messages and titles, in the chats of 1 chosen project.")).toBeTruthy();
    expect(within(one).getByText("In 1 chosen project.")).toBeTruthy();
    cleanup();
    const two = await page(
      detail({
        permissions: [view("chats.read", { allowed: true }), view("knowledge.search", { allowed: true })],
        chats_all: false,
        chats_projects: ["p1", "p2"],
        knowledge_projects: ["p1", "p2", "p3"],
      }),
    );
    expect(within(two).getByText("Its messages and titles, in the chats of 2 chosen projects.")).toBeTruthy();
    expect(within(two).getByText("In 3 chosen projects.")).toBeTruthy();
    cleanup();
    const all = await page(detail({ permissions: [view("chats.read", { allowed: true })], chats_all: true }));
    expect(within(all).getByText("Its messages and titles, in all chats.")).toBeTruthy();
  });

  it("says what is waiting for the person's OK, and reads out each change", async () => {
    const addonSetPermission = vi.fn(async () => null);
    const p = await page(
      detail({
        summary: summary({ needs_consent: true }),
        permissions: [view("chats.read", { asked: false }), view("memory", { allowed: true }), view("notify")],
      }),
      { addonSetPermission },
    );
    expect(within(p).getByText("Version 1.2.0 asks for 1 more permission.")).toBeTruthy();
    expect(within(p).getByRole("button", { name: "Review" })).toBeTruthy();
    fireEvent.click(within(p).getByRole("switch", { name: "Show notifications" }));
    expect(await screen.findByText("Show notifications turned on")).toBeTruthy();
    fireEvent.click(within(p).getByRole("switch", { name: "Remember things between chats" }));
    expect(await screen.findByText("Remember things between chats turned off")).toBeTruthy();
    cleanup();
    const two = await page(
      detail({
        summary: summary({ needs_consent: true }),
        permissions: [view("chats.read", { asked: false }), view("memory", { asked: false }), view("notify")],
      }),
    );
    expect(within(two).getByText("Version 1.2.0 asks for 2 more permissions.")).toBeTruthy();
    cleanup();
    const none = await page(
      detail({
        summary: summary({ needs_consent: true }),
        permissions: [view("chats.read", { asked: false }), view("memory", { asked: false })],
      }),
    );
    expect(within(none).getByText("Daily brief hasn't been allowed anything yet.")).toBeTruthy();
  });

  it("reads what a connected service returns: the help, and what turning it on or off says", async () => {
    const addonSetOriginGrant = vi.fn(async () => null);
    const origins = (granted: boolean) => [{ origin: "mcp:gmail", service: "Gmail", granted }];
    const base = [view("tools.call", { allowed: true, tools: ["mcp.gmail.*"] })];
    const off = await page(detail({ permissions: base, origins: origins(false) }), { addonSetOriginGrant });
    expect(
      within(off).getByText(
        "Daily brief can read what Gmail's tools return and what came from Gmail in your chats. What it keeps from it follows Google's rules: it's removed after 30 days, and when you disconnect Gmail or take this away. It goes to a cloud model only if you've allowed that for Gmail.",
      ),
    ).toBeTruthy();
    fireEvent.click(within(off).getByRole("switch", { name: "Read what Gmail returns" }));
    expect(await screen.findByText("Daily brief can read what Gmail returns")).toBeTruthy();
    cleanup();
    const on = await page(detail({ permissions: base, origins: origins(true) }), { addonSetOriginGrant });
    expect(
      within(on).getByText(
        "Daily brief can read what Gmail's tools return and what came from Gmail in your chats. What it keeps from it follows Google's rules: it's removed after 30 days, and when you disconnect Gmail or take this away. It goes to a cloud model only if you've allowed that for Gmail. Turning this off removes what it kept from Gmail.",
      ),
    ).toBeTruthy();
  });
});

describe("Local models only and the question about cloud models", () => {
  const models = (over: Partial<AddonDetail> = {}) => detail({ permissions: [view("models", { allowed: true })], ...over });

  it("words the help under the switch for each state", async () => {
    const on = await page(models({ models_local_only: true }));
    expect(within(on).getByRole("switch", { name: "Local models only for Daily brief" })).toBeTruthy();
    expect(within(on).getByText("Local models only")).toBeTruthy();
    expect(within(on).getByText("Daily brief uses your Chat model only when it runs on this computer.")).toBeTruthy();
    cleanup();
    const chat = await page(models({ models_local_only: false, cloud_covers_background: false }));
    expect(
      within(chat).getByText(
        "Uses your Chat model wherever it runs. Background jobs use only models on this computer until you allow more.",
      ),
    ).toBeTruthy();
    cleanup();
    const both = await page(models({ models_local_only: false, cloud_covers_background: true }));
    expect(within(both).getByText("Uses your Chat and Background models wherever they run.")).toBeTruthy();
  });

  it("reads out that the switch is on", async () => {
    const addonSetModelsLocalOnly = vi.fn(async () => null);
    const p = await page(models({ models_local_only: false }), { addonSetModelsLocalOnly });
    fireEvent.click(within(p).getByRole("switch", { name: "Local models only for Daily brief" }));
    expect(await screen.findByText("Local models only is on for Daily brief")).toBeTruthy();
    expect(addonSetModelsLocalOnly).toHaveBeenCalledWith("brief", true);
  });

  it("asks about one cloud model, naming the Chat model's provider, and reads out the answer", async () => {
    const addonCloudConsentBegin = vi.fn(async () => ({ token: "t1", chat_provider: "OpenAI", background_provider: null }));
    const addonSetModelsLocalOnly = vi.fn(async () => null);
    const p = await page(models(), { addonCloudConsentBegin, addonSetModelsLocalOnly });
    fireEvent.click(within(p).getByRole("switch", { name: "Local models only for Daily brief" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("Let Daily brief use a cloud model?")).toBeTruthy();
    expect(
      within(dialog).getByText(
        "What Daily brief reads (your chats, files or tool results) may then be sent to your Chat model’s provider.",
      ),
    ).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Keep local only" })).toBeTruthy();
    const allow = within(dialog).getByRole("button", { name: "Allow cloud" }) as HTMLButtonElement;
    await waitFor(() => expect(allow.disabled).toBe(false));
    fireEvent.click(allow);
    expect(await screen.findByText("Daily brief may use cloud models")).toBeTruthy();
    expect(addonSetModelsLocalOnly).toHaveBeenCalledWith("brief", false, "t1");
  });

  it("asks about the Background model's provider alone when the Chat model is local", async () => {
    const addonCloudConsentBegin = vi.fn(async () => ({ token: "t2", chat_provider: null, background_provider: "Google Gemini" }));
    const p = await page(models(), { addonCloudConsentBegin });
    fireEvent.click(within(p).getByRole("switch", { name: "Local models only for Daily brief" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("Let Daily brief use cloud models?")).toBeTruthy();
    expect(
      within(dialog).getByText(
        "Daily brief reads your mail and other content. If you allow this, what it reads may be sent to your Background model’s provider (Google Gemini). Each provider’s terms apply.",
      ),
    ).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Allow cloud models" })).toBeTruthy();
  });

  it("shows why the question could not open", async () => {
    const addonCloudConsentBegin = vi.fn(async () => Promise.reject({ code: "io", message: "No answer." }));
    const p = await page(models(), { addonCloudConsentBegin });
    fireEvent.click(within(p).getByRole("switch", { name: "Local models only for Daily brief" }));
    expect(await screen.findByText("No answer.")).toBeTruthy();
  });
});

describe("an add-on's page", () => {
  it("names the version and has the switch that turns it on or off, read out after a change", async () => {
    const addonSetEnabled = vi.fn(async () => null);
    const p = await page(detail(), { addonSetEnabled });
    expect(within(p).getByText("Version 1.2.0")).toBeTruthy();
    expect(within(p).getByRole("button", { name: "Add-ons" })).toBeTruthy();
    fireEvent.click(within(p).getByRole("switch", { name: "Use Daily brief" }));
    expect(await screen.findByText("Daily brief is off")).toBeTruthy();
    cleanup();
    const off = await page(detail({ summary: summary({ state: "off" }) }), { addonSetEnabled });
    fireEvent.click(within(off).getByRole("switch", { name: "Use Daily brief" }));
    expect(await screen.findByText("Daily brief is on")).toBeTruthy();
  });

  it("says why an add-on is not running, and has no switch", async () => {
    const p = await page(detail({ summary: summary({ state: "not_running", reason: "It needs a newer Almend." }) }));
    expect(within(p).getByText("It needs a newer Almend.")).toBeTruthy();
    expect(within(p).queryByRole("switch", { name: "Use Daily brief" })).toBeNull();
  });

  it("warns that the daily budget is used up, with a way to change it", async () => {
    freeze();
    const p = await page(detail({ summary: summary({ budget_reached: at(9) }) }));
    expect(within(p).getByText("Daily budget reached at 09:00. Its jobs run again tomorrow, or raise the budget.")).toBeTruthy();
    expect(within(p).getByRole("button", { name: "Change budget" })).toBeTruthy();
  });

  it("says when the page could not be read, with Retry", async () => {
    wrap(
      <AddonsPage
        api={api({ addonDetail: async () => Promise.reject({ code: "io", message: "Disk gone." }) } as Partial<Api>)}
        open="brief"
      />,
    );
    expect(await screen.findByText("Couldn't load this add-on. Disk gone.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add-ons" })).toBeTruthy();
  });
});

describe("the list of add-ons", () => {
  const rows = (): AddonSummary[] => [
    summary({ id: "a", name: "Alpha", state: "not_running", reason: "It needs a newer Almend." }),
    summary({ id: "b", name: "Beta", state: "off" }),
    summary({ id: "c", name: "Gamma", waiting: 2 }),
    summary({ id: "d", name: "Delta", needs_consent: true }),
    summary({ id: "e", name: "Epsilon", budget_reached: at(9) }),
    summary({ id: "f", name: "Zeta" }),
    summary({ id: "g", name: "Eta", cloud_refused: "Eta didn’t run: it asked for a cloud model. Choose a local one." }),
  ];

  it("marks each add-on's state and what it says under its name", async () => {
    freeze();
    wrap(<AddonsPage api={api({ addonsList: async () => rows(), addonsPaused: async () => true } as Partial<Api>)} />);
    const row = async (id: string) => within(await screen.findByTestId(`addon-row-${id}`));
    const a = await row("a");
    expect(a.getByText("Not running")).toBeTruthy();
    expect(a.getByText("It needs a newer Almend.")).toBeTruthy();
    expect((await row("b")).getByText("Off")).toBeTruthy();
    expect((await row("c")).getByText("Waiting for you · 2")).toBeTruthy();
    expect((await row("d")).getByText("Needs your OK")).toBeTruthy();
    expect((await row("e")).getByText("Budget reached · 09:00")).toBeTruthy();
    const f = await row("f");
    expect(f.getByText("Paused")).toBeTruthy();
    expect(f.getByText("Version 1.2.0")).toBeTruthy();
    expect(f.getByRole("button", { name: "Open Zeta" })).toBeTruthy();
    expect(f.getByText("Open")).toBeTruthy();
    expect((await row("g")).getByText("Eta didn’t run: it asked for a cloud model.")).toBeTruthy();
    expect(screen.getByRole("region", { name: "Add-ons in this copy of Almend" })).toBeTruthy();
    expect(
      screen.getByText(
        "Built into this copy of Almend. They follow the same rules as everything else: tools ask before they change things, and Delete all local data removes their data too.",
      ),
    ).toBeTruthy();
  });

  it("pauses every job, and says when that failed", async () => {
    const addonsSetPaused = vi.fn(async () => Promise.reject({ code: "io", message: "Nope." }));
    wrap(<AddonsPage api={api({ addonsSetPaused } as Partial<Api>)} />);
    const sw = await screen.findByRole("switch", { name: "Pause all background jobs" });
    expect(
      screen.getByText("Stops every job, catch-up run and pending “Run now?” question until you turn it back on."),
    ).toBeTruthy();
    fireEvent.click(sw);
    expect(await screen.findByText("Couldn't change that. Nope.")).toBeTruthy();
  });

  it("says when the list could not be read, with Retry", async () => {
    wrap(<AddonsPage api={api({ addonsList: async () => Promise.reject({ code: "io", message: "Disk gone." }) } as Partial<Api>)} />);
    expect(await screen.findByText("Couldn't load your add-ons. Disk gone.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });
});

describe("the daily token budget", () => {
  const budget = (over: Partial<AddonBudget> = {}): AddonBudget => ({ tokens: null, used_today: 1_200, suggested: null, reached_at: null, ...over });
  const show = async (b: AddonBudget | (() => Promise<AddonBudget>), over: Partial<Api> = {}) => {
    wrap(
      <AddonsPage
        api={api({
          addonsBudget: typeof b === "function" ? b : async () => b,
          addonsSetBudget: async () => null,
          // The card reads the budget when the jobs report a change; the app sends no first one.
          addonsWatch: async (f: () => void) => {
            setTimeout(f, 0);
            return null;
          },
          ...over,
        } as Partial<Api>)}
      />,
    );
    return within(await screen.findByTestId("addon-budget"));
  };

  it("explains the budget and shows today's use against the limit", async () => {
    const card = await show(budget({ tokens: 5_000 }));
    expect(card.getByRole("heading", { name: "Daily token budget" })).toBeTruthy();
    expect(
      card.getByText(
        "Counts the tokens background jobs send to your models and get back, all add-ons together. A run that wouldn't fit doesn't start. A run that has started always finishes.",
      ),
    ).toBeTruthy();
    expect(card.getByRole("switch", { name: "Limit tokens a day" })).toBeTruthy();
    expect(await card.findByText("1,200 of 5,000 tokens used today")).toBeTruthy();
    const meter = card.getByRole("meter", { name: "Tokens used today" });
    expect(meter.getAttribute("aria-valuetext")).toBe("1,200 of 5,000 tokens used today");
    expect(await card.findByRole("textbox", { name: "Tokens a day" })).toBeTruthy();
  });

  it("shows use without a limit, and suggests one from the last week", async () => {
    const quiet = await show(budget());
    expect(await quiet.findByText("1,200 tokens used today")).toBeTruthy();
    fireEvent.click(quiet.getByRole("switch", { name: "Limit tokens a day" }));
    expect(await quiet.findByText("Your jobs haven't used any tokens in the last 7 days.")).toBeTruthy();
    cleanup();
    const busy = await show(budget({ suggested: 12_400 }));
    fireEvent.click(busy.getByRole("switch", { name: "Limit tokens a day" }));
    expect(await busy.findByText("Your jobs used at most 12,400 tokens on one day in the last 7 days.")).toBeTruthy();
  });

  it("warns when the budget is reached", async () => {
    freeze();
    const card = await show(budget({ tokens: 1_000, used_today: 1_000, reached_at: at(9) }));
    expect(await card.findByText("Daily budget reached at 09:00. Background jobs run again tomorrow, or raise the budget.")).toBeTruthy();
  });

  it("refuses a number that is too small, saves a good one, and reads out each", async () => {
    const addonsSetBudget = vi.fn(async () => null);
    const card = await show(budget({ tokens: 5_000 }), { addonsSetBudget });
    const field = await card.findByRole("textbox", { name: "Tokens a day" });
    fireEvent.change(field, { target: { value: "500" } });
    fireEvent.blur(field);
    expect(await card.findByText("Enter a whole number of 1,000 or more.")).toBeTruthy();
    fireEvent.change(field, { target: { value: "8000" } });
    fireEvent.blur(field);
    await waitFor(() => expect(addonsSetBudget).toHaveBeenCalledWith(8_000));
    expect(await card.findByText("Budget saved")).toBeTruthy();
    fireEvent.click(card.getByRole("switch", { name: "Limit tokens a day" }));
    expect(await card.findByText("Limit removed")).toBeTruthy();
  });

  it("says when saving or changing the budget failed, and when today's use could not be read", async () => {
    const addonsSetBudget = vi.fn(async () => Promise.reject({ code: "io", message: "Nope." }));
    const card = await show(budget({ tokens: 5_000 }), { addonsSetBudget });
    const field = await card.findByRole("textbox", { name: "Tokens a day" });
    fireEvent.change(field, { target: { value: "9000" } });
    fireEvent.blur(field);
    expect(await screen.findByText("Couldn't save the budget. Nope.")).toBeTruthy();
    fireEvent.click(card.getByRole("switch", { name: "Limit tokens a day" }));
    expect(await screen.findByText("Couldn't change that. Nope.")).toBeTruthy();
    cleanup();
    const broken = await show(async () => Promise.reject({ code: "io", message: "Disk gone." }));
    expect(await broken.findByText("Couldn't read today's token use. Disk gone.")).toBeTruthy();
    expect(broken.getByRole("button", { name: "Retry" })).toBeTruthy();
  });
});

describe("background jobs", () => {
  const jobsOf = (jobs: AddonJob[], over: Partial<AddonDetail> = {}) => detail({ jobs, ...over });

  it("words each schedule, and a job that has not run yet", async () => {
    const p = await page(
      jobsOf([
        job({ id: "j1", name: "Job 1" }),
        job({ id: "j2", name: "Job 2", schedule: { kind: "every", secs: 3_600 }, enabled: false }),
        job({ id: "j3", name: "Job 3", schedule: { kind: "every", secs: 7_200 } }),
        job({ id: "j4", name: "Job 4", schedule: { kind: "every", secs: 60 } }),
        job({ id: "j5", name: "Job 5", schedule: { kind: "every", secs: 900 } }),
      ]),
    );
    expect(within(p).getByRole("heading", { name: "Background jobs" })).toBeTruthy();
    expect(within(p).getByText("Jobs run while Almend is open. They never approve anything on their own.")).toBeTruthy();
    const row = (id: string) => within(within(p).getByTestId(`addon-job-${id}`));
    expect(row("j1").getByText("Every day at 07:05")).toBeTruthy();
    expect(row("j1").getByText("Hasn't run yet")).toBeTruthy();
    expect(row("j2").getByText("Every hour")).toBeTruthy();
    expect(row("j2").getByText("Off")).toBeTruthy();
    expect(row("j3").getByText("Every 2 hours")).toBeTruthy();
    expect(row("j4").getByText("Every minute")).toBeTruthy();
    expect(row("j5").getByText("Every 15 minutes")).toBeTruthy();
    expect(row("j1").getByRole("switch", { name: "Run Job 1" })).toBeTruthy();
  });

  it("words the choice of what to do with a missed run, and how long a run stays useful", async () => {
    const catchUp = (secs: number) => job({ proposed_rule: { rule: "catch_up_once", fresh_for_secs: secs } });
    const p = await page(
      jobsOf([
        { ...catchUp(3_600), id: "a", name: "A" },
        { ...catchUp(21_600), id: "b", name: "B" },
        { ...catchUp(600), id: "c", name: "C" },
        { ...catchUp(60), id: "d", name: "D" },
        job({ id: "e", name: "E", missed_rule: { rule: "ask" } }),
        job({ id: "f", name: "F", missed_rule: { rule: "skip" } }),
      ]),
    );
    const shown = (id: string) => within(p).getByTestId(`addon-job-${id}`).querySelector("[role=combobox]")?.getAttribute("title");
    expect(shown("a")).toBe("Run once, if still useful (within 1 hour)");
    expect(shown("b")).toBe("Run once, if still useful (within 6 hours)");
    expect(shown("c")).toBe("Run once, if still useful (within 10 minutes)");
    expect(shown("d")).toBe("Run once, if still useful (within 1 minutes)");
    expect(shown("e")).toBe("Ask me");
    expect(shown("f")).toBe("Skip");
    expect(within(within(p).getByTestId("addon-job-a")).getByRole("combobox", { name: "If missed" })).toBeTruthy();
  });

  it("lists the choices with the add-on's own choice first", async () => {
    const p = await page(jobsOf([job({ proposed_rule: { rule: "ask" } })]));
    fireEvent.click(within(p).getByRole("combobox", { name: "If missed" }));
    const options = (await screen.findAllByRole("option")).map((o) => o.textContent);
    expect(options).toEqual([
      "The add-on's choice: Ask me",
      "Run once, if still useful (within 6 hours)",
      "Ask me",
      "Skip",
    ]);
  });

  it("says how each run went, and marks one that did not fit the budget", async () => {
    freeze();
    const p = await page(
      jobsOf([
        job({
          history: [
            run({ outcome: "failed", error: "Out of memory." }),
            run({ outcome: "failed" }),
            run({ outcome: "timed_out" }),
            run({ outcome: "cancelled" }),
            run({ outcome: "interrupted" }),
            run({ outcome: "running", late: true }),
            run({ outcome: "running" }),
            run({ outcome: "succeeded", late: true }),
            run({ outcome: "succeeded" }),
            run({ outcome: "skipped", error: "Over the daily budget." }),
            run({ outcome: "skipped", not_fresh: true }),
            run({ outcome: "skipped" }),
            run({ outcome: "succeeded", started_at: at(22, 30, 30) }),
          ],
        }),
      ]),
    );
    const row = within(within(p).getByTestId("addon-job-morning"));
    expect(row.getByText("Last run failed at 09:00: Out of memory.")).toBeTruthy();
    expect(row.getByText("Failed")).toBeTruthy();
    fireEvent.click(row.getByRole("button", { name: "History of Morning summary" }));
    const lines = [...p.querySelectorAll(".addon-history li")].map((li) => li.textContent);
    expect(lines.slice(0, 12)).toEqual([
      "Last run failed at 09:00: Out of memory.",
      "Last run failed at 09:00",
      "Last run at 09:00 took too long and was stopped",
      "Last run at 09:00 was stopped",
      "Last run at 09:00 was interrupted when Almend closed",
      "Missed at 06:00 · Running late now",
      "Running now",
      "Missed at 06:00 · Ran late at 09:00",
      "Last ran 09:00",
      "Skipped 06:00: Over the daily budget. Over budget",
      "Skipped 06:00: it was no longer useful by the time Almend was open",
      "Skipped 06:00",
    ]);
    expect(lines[12]).toMatch(/^Last ran (30 Dec|Dec 30) 22:30$/);
    expect(row.getByText("History")).toBeTruthy();
  });

  it("shows the tokens a job used, by day, in a table", async () => {
    const day = today();
    const p = await page(
      jobsOf([
        job({
          id: "used",
          name: "Used",
          history: [run()],
          usage: [
            { day, runs: 1, tokens: 3_100 },
            { day: day - 1, runs: 0, tokens: 0 },
            { day: day - 2, runs: 2, tokens: 15_300 },
          ],
        }),
        job({ id: "quiet", name: "Quiet", usage: [{ day, runs: 0, tokens: 0 }] }),
      ]),
    );
    const used = within(within(p).getByTestId("addon-job-used"));
    expect(used.getByText("Tokens: 3,100 today · 18,400 in the last 7 days")).toBeTruthy();
    expect(within(within(p).getByTestId("addon-job-quiet")).getByText("No tokens used in the last 7 days")).toBeTruthy();
    fireEvent.click(used.getByRole("button", { name: "History of Used" }));
    const table = used.getByRole("table", { name: "Token use by day for Used" });
    expect(within(table).getByText("Token use by day")).toBeTruthy();
    expect([...table.querySelectorAll("th[scope=col]")].map((th) => th.textContent)).toEqual(["Day", "Runs", "Tokens"]);
    const body = [...table.querySelectorAll("tbody tr")].map((tr) => [...tr.children].map((c) => c.textContent));
    expect(body[0]).toEqual(["Today", "1", "3,100"]);
    expect(body[1]).toEqual(["Yesterday", "No runs", "0"]);
    expect(body[2]?.[0]).toMatch(/^(29 Dec|Dec 29)$/);
    expect(body[2]?.slice(1)).toEqual(["2", "15,300"]);
  });

  it("asks whether to run a job it missed, and reads out the answer", async () => {
    const addonAnswerQuestion = vi.fn(async () => null);
    const p = await page(
      jobsOf([
        job({ id: "one", name: "One", question: { scheduled_for: at(6), missed: 1 } }),
        job({ id: "three", name: "Three", question: { scheduled_for: at(6), missed: 3 } }),
      ]),
      { addonAnswerQuestion },
    );
    const one = within(within(p).getByTestId("addon-job-one"));
    expect(one.getByText("One missed 1 run while Almend was closed. Run it now?")).toBeTruthy();
    expect(one.getByText("Waiting for you")).toBeTruthy();
    const three = within(within(p).getByTestId("addon-job-three"));
    expect(three.getByText("Three missed 3 runs while Almend was closed. Run it now?")).toBeTruthy();
    fireEvent.click(one.getByRole("button", { name: "Run now" }));
    expect(await screen.findByText("One runs now")).toBeTruthy();
    fireEvent.click(three.getByRole("button", { name: "Skip" }));
    expect(await screen.findByText("Three skipped")).toBeTruthy();
  });

  it("shows a held call with what it would send, and reads out the answer", async () => {
    freeze();
    const addonAnswerHeld = vi.fn(async () => null);
    const held = (id: string) => ({
      id,
      job_id: "morning",
      tool: "mcp.calendar.create_event",
      summary: "Add a reminder to your calendar",
      arguments: JSON.stringify({ title: "Review the summary" }),
      arguments_sha256: "abc",
      created_at: at(11, 50),
    });
    const p = await page(jobsOf([job()], { held: [held("h1")] }), { addonAnswerHeld });
    const row = within(within(p).getByTestId("addon-job-morning"));
    expect(row.getByText("Daily brief · Morning summary wants to")).toBeTruthy();
    expect(row.getByRole("heading", { name: "Add a reminder to your calendar" })).toBeTruthy();
    expect(row.getByText("Held since 11:50")).toBeTruthy();
    expect(row.getByText("mcp.calendar.create_event will receive")).toBeTruthy();
    expect(row.getByText("Waiting for you")).toBeTruthy();
    fireEvent.click(row.getByRole("button", { name: "Allow once" }));
    expect(await screen.findByText("Allowed once")).toBeTruthy();
    fireEvent.click(row.getByRole("button", { name: "Dismiss" }));
    expect(await screen.findByText("Dismissed")).toBeTruthy();
  });

  it("reads out a job turned on or off, and asks for a budget first when there is none", async () => {
    const addonSetJobEnabled = vi.fn(async () => null);
    const p = await page(jobsOf([job()]), { addonSetJobEnabled });
    fireEvent.click(within(p).getByRole("switch", { name: "Run Morning summary" }));
    expect(await screen.findByText("Morning summary off")).toBeTruthy();
    cleanup();
    const needs = vi.fn(async () => Promise.reject({ code: "budget_required", message: "A budget is needed." }));
    const q = await page(jobsOf([job({ enabled: false })]), { addonSetJobEnabled: needs });
    fireEvent.click(within(q).getByRole("switch", { name: "Run Morning summary" }));
    expect(
      await within(q).findByText("Set a daily token budget before turning on a job, so background jobs can't use more than you planned."),
    ).toBeTruthy();
    expect(within(q).getByRole("button", { name: "Set budget" })).toBeTruthy();
    cleanup();
    const on = await page(jobsOf([job({ enabled: false })]), { addonSetJobEnabled });
    fireEvent.click(within(on).getByRole("switch", { name: "Run Morning summary" }));
    expect(await screen.findByText("Morning summary on")).toBeTruthy();
  });
});

describe("the consent dialog", () => {
  const request = (over: Partial<AddonConsentRequest> = {}): AddonConsentRequest => ({
    id: "brief",
    name: "Daily brief",
    version: "1.2.0",
    first: true,
    permissions: [view("memory", { asked: false })],
    ...over,
  });
  const shown = { manifest_sha256: "00", version: "1", requests: [] };
  const open = (r: AddonConsentRequest, over: Partial<Api> = {}, node?: string) => {
    wrap(
      <AddonConsent
        api={api(over)}
        request={r}
        onDone={() => {}}
        {...(node === undefined ? {} : { node, shown })}
      />,
    );
    return within(screen.getByTestId("addon-consent"));
  };

  it("titles and describes the question for the first start, a new version, and a paired computer", () => {
    const first = open(request());
    expect(first.getByText("What may Daily brief do?")).toBeTruthy();
    expect(
      first.getByText(
        "Daily brief is built into this copy of Almend. Choose what it may use. You can change this later in Settings › Add-ons.",
      ),
    ).toBeTruthy();
    expect(first.getByRole("button", { name: "Not now" })).toBeTruthy();
    expect(first.getByRole("button", { name: "Allow selected" })).toBeTruthy();
    cleanup();
    const more = open(request({ first: false }));
    expect(more.getByText("Daily brief 1.2.0 asks for more")).toBeTruthy();
    expect(more.getByText("What you allowed before stays as it is. Choose whether it may also use this.")).toBeTruthy();
    cleanup();
    const node = open(request(), {}, "Home server");
    expect(node.getByText("What may Daily brief do on Home server?")).toBeTruthy();
    expect(
      node.getByText(
        "Daily brief runs on Home server, also while this computer is off. Choose what it may use there. This computer signs your choice, and Home server checks it.",
      ),
    ).toBeTruthy();
    expect(node.getByRole("button", { name: "Allow on Home server" })).toBeTruthy();
    cleanup();
    const nodeMore = open(request({ first: false }), {}, "Home server");
    expect(nodeMore.getByText("Daily brief 1.2.0 on Home server asks for more")).toBeTruthy();
  });

  it("words every permission as the page does, and the models help for a paired computer", () => {
    const all = request({
      permissions: [
        view("chats.read", { asked: false }),
        view("memory", { asked: false }),
        view("knowledge.search", { asked: false }),
        view("tools.call", { asked: false, tools: ["mcp.mail.send", "mcp.mail.read"] }),
        view("notify", { asked: false }),
        view("network", { asked: false, hosts: ["api.one.example"] }),
        view("jobs", { asked: false }),
        view("models", { asked: false }),
      ],
    });
    const d = open(all);
    const items = [...document.querySelectorAll(".addon-check-item")].map((li) => [
      li.querySelector("label")?.textContent,
      li.querySelector(".addon-check-more > .dn-help")?.textContent,
    ]);
    expect(items).toEqual([
      ["Read your chats", "Its messages and titles, in the chats you choose."],
      ["Remember things between chats", "You can see and delete everything it remembers in Settings › Add-ons."],
      ["Search your project files", "Only in the projects you choose."],
      ["Use other tools", "These tools, which still ask you before they change anything: mcp.mail.send, mcp.mail.read"],
      ["Show notifications", "Through your system's notifications."],
      [
        "Send data to the internet",
        "Only to api.one.example. What it sends there leaves this computer, and Delete all local data can't remove it.",
      ],
      ["Run background jobs", "Each job stays off until you turn it on. Jobs never approve anything on their own."],
      [
        "Use your models",
        "Can use your Chat and Background models. It may send what it reads to them. With “Local models only” on, it uses only models on this computer.",
      ],
    ]);
    expect(d.getAllByRole("checkbox")).toHaveLength(8);
    cleanup();
    open(request({ permissions: [view("models", { asked: false })] }), {}, "Home server");
    expect(
      screen.getByText(
        "Can use your Chat and Background models. It may send what it reads to them. With “Local models only” on, it uses only models on Home server.",
      ),
    ).toBeTruthy();
  });

  it("asks which chats and which projects, and says when there are none", async () => {
    const d = open(request({ permissions: [view("chats.read", { asked: false }), view("knowledge.search", { asked: false })] }));
    fireEvent.click(d.getByLabelText("Read your chats"));
    fireEvent.click(d.getByLabelText("Search your project files"));
    expect((await d.findAllByText("You have no projects yet.")).length).toBe(2);
    fireEvent.click(d.getByRole("combobox"));
    const options = (await screen.findAllByRole("option")).map((o) => o.textContent);
    expect(options).toEqual(["Which chats", "All chats", "Chats in chosen projects"]);
  });

  it("names the lists of projects it may read and search", async () => {
    const projects = [{ id: "p1", name: "Work" }] as never;
    const d = open(
      request({ permissions: [view("chats.read", { asked: false }), view("knowledge.search", { asked: false })] }),
      { listProjects: async () => projects },
    );
    fireEvent.click(d.getByLabelText("Read your chats"));
    fireEvent.click(d.getByLabelText("Search your project files"));
    expect(await d.findByRole("group", { name: "Projects whose chats it may read" })).toBeTruthy();
    expect(d.getByRole("group", { name: "Projects it may search" })).toBeTruthy();
  });

  it("says when the projects could not be listed", async () => {
    const d = open(request({ permissions: [view("chats.read", { asked: false })] }), {
      listProjects: async () => Promise.reject({ code: "io", message: "Disk gone." }),
    });
    expect(await d.findByText("Couldn't load your projects. Disk gone.")).toBeTruthy();
  });

  it("says that the add-on runs without extra permissions when nothing is allowed", async () => {
    const d = open(request(), { addonConsent: vi.fn(async () => null) });
    fireEvent.click(d.getByRole("button", { name: "Allow selected" }));
    expect(await screen.findByText("Daily brief runs without extra permissions.")).toBeTruthy();
    cleanup();
    const n = open(request(), { nodeAddonConsent: vi.fn(async () => null) }, "Home server");
    fireEvent.click(n.getByRole("button", { name: "Allow on Home server" }));
    expect(await screen.findByText("Daily brief runs on Home server without extra permissions.")).toBeTruthy();
  });

  it("says what went wrong when a paired computer is not reached, refuses, or fails", async () => {
    const fail = async (code: string, message: string) => {
      const d = open(request(), { nodeAddonConsent: vi.fn(async () => Promise.reject({ code, message })) }, "Home server");
      fireEvent.click(d.getByRole("button", { name: "Allow on Home server" }));
    };
    await fail("node_unreachable", "No route.");
    expect(await screen.findByText("Couldn't reach Home server. Nothing was allowed. Your choices are still here.")).toBeTruthy();
    cleanup();
    await fail("node_refused", "Its list changed.");
    expect(await screen.findByText("Home server refused it: Its list changed.")).toBeTruthy();
    cleanup();
    await fail("io", "Disk gone.");
    expect(await screen.findByText("Couldn't send your choices to Home server. Nothing was allowed. Disk gone.")).toBeTruthy();
  });

  it("lists what a permission already allowed from another computer says", () => {
    const kept = (over: Record<string, unknown>) => ({
      permission: "network" as const,
      request_sha256: "aa",
      from: "Work laptop",
      scope: "",
      tools: [] as string[],
      hosts: [] as string[],
      ...over,
    });
    const text = (k: ReturnType<typeof kept>) => {
      const w = wrap(
        <AddonConsent
          api={api()}
          request={request({ permissions: [] })}
          node="Home server"
          shown={shown}
          kept={[k as never]}
          onDone={() => {}}
        />,
      );
      const t = document.querySelector(".addon-check-item .dn-help")?.textContent;
      w.unmount();
      return t;
    };
    expect(text(kept({}))).toBe("Allowed from Work laptop");
    expect(
      text(kept({ scope: "Chats in Work", hosts: ["api.a.example", "api.b.example"], tools: ["mcp.x", "mcp.y"] })),
    ).toBe("Allowed from Work laptop. Chats in Work. api.a.example, api.b.example. mcp.x, mcp.y");
  });

  it("asks to read what a service returns, on this computer and on a paired one", () => {
    const withGmail = request({
      permissions: [view("tools.call", { asked: false, tools: ["mcp.gmail.*"] })],
      origins: [{ origin: "mcp:gmail", service: "Gmail", granted: false }],
    });
    open(withGmail);
    expect(screen.getByLabelText("Read what Gmail returns")).toBeTruthy();
    expect(
      screen.getByText(
        "Daily brief can read what Gmail's tools return and what came from Gmail in your chats. What it keeps from it follows Google's rules: it's removed after 30 days, and when you disconnect Gmail or take this away. It goes to a cloud model only if you've allowed that for Gmail.",
      ),
    ).toBeTruthy();
    cleanup();
    open(withGmail, {}, "Home server");
    expect(screen.getByLabelText("Read what Gmail returns on Home server")).toBeTruthy();
    expect(
      screen.getByText(
        "Daily brief can read what Gmail's tools return when its jobs on Home server use them. Each call still asks you first. What it keeps from it is removed when you take this away or disconnect Gmail from Home server.",
      ),
    ).toBeTruthy();
  });
});

describe("Tools it adds", () => {
  const tools: AddonToolView[] = [
    { name: "send", description: "Sends it.", tier: "external_write", approval_required: false, approval_required_by: null },
    { name: "reply", description: "Replies.", tier: "external_write", approval_required: true, approval_required_by: "you" },
  ];
  const show = (over: Partial<Api> = {}, off = false) =>
    render(
      <ToastProvider>
        <AddonTools api={{ addonSetToolAlwaysAsk: async () => null, ...over } as unknown as Api} id="brief" name="Daily brief" tools={tools} off={off} onChanged={() => {}} />
      </ToastProvider>,
    );

  it("says what the tools are, what the mark does, and what the add-on being off means", () => {
    show({}, true);
    expect(screen.getByRole("heading", { name: "Tools it adds" })).toBeTruthy();
    expect(screen.getByText("What Daily brief gives your models to call. Each use follows the rules in Settings › Tools.")).toBeTruthy();
    expect(screen.getByText("Daily brief is off, so its tools aren't offered to models. Your marks stay.")).toBeTruthy();
    expect(screen.getAllByText("Always ask first")).toHaveLength(2);
    expect(screen.getAllByText("For tools that send, answer or pay. Every use asks you and is recorded.")).toHaveLength(2);
  });

  it("says Saving… while a mark is saved, and why when it could not be", async () => {
    show({ addonSetToolAlwaysAsk: () => new Promise(() => {}) });
    fireEvent.click(screen.getByRole("switch", { name: "Always ask first for send" }));
    expect(await screen.findByText("Saving…")).toBeTruthy();
    cleanup();
    show({ addonSetToolAlwaysAsk: async () => Promise.reject({ code: "io", message: "Disk gone." }) });
    fireEvent.click(screen.getByRole("switch", { name: "Always ask first for send" }));
    expect(await screen.findByText("Couldn't save. Try again. Disk gone.")).toBeTruthy();
  });

  it("asks before turning the person's own mark off, and says what that means", async () => {
    show();
    fireEvent.click(screen.getByRole("switch", { name: "Always ask first for reply" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("Stop always asking for reply?")).toBeTruthy();
    expect(
      within(dialog).getByText(
        "After this it can ask once per chat or run without asking, and a job can use it without you. Each use is still recorded.",
      ),
    ).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Stop always asking" })).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Keep asking" })).toBeTruthy();
  });
});

describe("a view an add-on draws", () => {
  const show = (blocks: Drawn[], over: Record<string, unknown> = {}) =>
    wrap(
      <AddonView
        api={{ addonViewRender: async () => ({ title: "Morning brief", blocks }), addonViewPress: async () => ({ open: "link", url: "x" }), ...over } as unknown as Api}
        addon="brief"
        addonName="Brief"
        view="today"
        title="Morning brief"
        changed={0}
        describe={() => null}
        onSettings={() => {}}
        onOpenView={() => {}}
        onOpenLink={() => {}}
      />,
    );

  it("says it is loading while the view is drawn", () => {
    show([], { addonViewRender: () => new Promise(() => {}) });
    expect(screen.getByRole("status", { name: "Loading Morning brief" })).toBeTruthy();
    expect(screen.getByText("From Brief")).toBeTruthy();
    expect(screen.getByRole("region", { name: "Morning brief, from Brief" })).toBeTruthy();
  });

  it("names an item and its first mark together", async () => {
    show([
      {
        kind: "items",
        items: [{ title: "Ruben Osei", subtitle: null, reason: null, badges: ["Organiser", "Guest"], actions: [] }],
      },
    ]);
    expect(await screen.findByRole("listitem", { name: "Ruben Osei, Organiser" })).toBeTruthy();
  });

  it("says when a part has been loading for a long time", async () => {
    show([{ kind: "loading", label: "Loading the digest", lines: null }]);
    expect(await screen.findByRole("status", { name: "Loading the digest" })).toBeTruthy();
    expect(screen.queryByText("This is taking longer than usual.")).toBeNull();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    cleanup();
    show([{ kind: "loading", label: "Loading the digest", lines: null }]);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await act(async () => {
      vi.advanceTimersByTime(LOADING_LONG_MS + 1);
    });
    expect(screen.getByText("This is taking longer than usual.")).toBeTruthy();
  });

  it("shows what changed between two versions of a draft", async () => {
    show([{ kind: "draft", fields: [], body: "a\nx\nc", previous_body: "a\nb\nc" }]);
    expect(await screen.findByText("Changes since the earlier version")).toBeTruthy();
    expect(screen.getByText("Added:")).toBeTruthy();
    expect(screen.getByText("Removed:")).toBeTruthy();
  });
});
