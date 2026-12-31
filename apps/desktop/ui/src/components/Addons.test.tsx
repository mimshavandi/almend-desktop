import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import { mockAddons } from "../ipc/mockAddons";
import type { AddonConsentRequest, NodeShown } from "../ipc/types";
import { AddonConsent } from "./AddonConsent";
import { AddonsPage, cloudQuestionBody } from "./Addons";
import { allowedFromText } from "./NodeAddons";
import { textOf } from "../messages/useT";
import { scheduleText, runText, tokensText } from "./addonText";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

const td = textOf("devices", "en");

afterEach(cleanup);

const t = textOf("addons", "en");

function api(over: Partial<Api> = {}): Api {
  return { ...mockAddons(), listProjects: async () => [], ...over } as unknown as Api;
}

const wrap = (ui: React.ReactElement) =>
  render(
    <TooltipProvider>
      <ToastProvider>{ui}</ToastProvider>
    </TooltipProvider>,
  );

describe("AddonConsent", () => {
  const request: AddonConsentRequest = {
    id: "brief",
    name: "Daily brief",
    version: "1.2.0",
    first: true,
    permissions: [
      { permission: "network", asked: false, allowed: false, tools: [], hosts: ["api.weather.example"] },
      { permission: "memory", asked: false, allowed: false, tools: [], hosts: [] },
    ],
  };

  it("preselects nothing, names where data goes, and sends only what was ticked", async () => {
    const addonConsent = vi.fn(async () => null);
    const onDone = vi.fn();
    wrap(<AddonConsent api={api({ addonConsent })} request={request} onDone={onDone} />);
    const dialog = screen.getByTestId("addon-consent");
    expect(within(dialog).getByText("What may Daily brief do?")).toBeTruthy();
    const boxes = within(dialog).getAllByRole("checkbox") as HTMLInputElement[];
    expect(boxes.every((b) => !b.checked)).toBe(true);
    expect(within(dialog).queryByText(/allow all/i)).toBeNull();
    // Shown in the consent order: memory before network.
    expect(boxes[0]?.labels?.[0]?.textContent).toBe("Remember things between chats");
    expect(within(dialog).getByText(/api\.weather\.example.*Delete all local data can't remove it/)).toBeTruthy();
    fireEvent.click(within(dialog).getByLabelText("Send data to the internet"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow selected" }));
    await waitFor(() => expect(onDone).toHaveBeenCalledWith(true));
    expect(addonConsent).toHaveBeenCalledWith("brief", ["memory", "network"], {
      allowed: ["network"],
      chats_all: false,
      chats_projects: [],
      knowledge_projects: [],
    });
  });

  it("a Node's dialog asks to read what a service returns there, unticked, and sends only ticked ones with the answer", async () => {
    const nodeAddonConsent = vi.fn(async () => null);
    const addonSetOriginGrant = vi.fn(async () => null);
    const withGmail: AddonConsentRequest = {
      ...request,
      permissions: [{ permission: "tools.call", asked: false, allowed: false, tools: ["mcp.gmail.*"], hosts: [] }],
      origins: [
        { origin: "mcp:gmail", service: "Gmail", granted: false },
        { origin: "mcp:linear", service: "Linear", granted: true },
      ],
    };
    wrap(
      <AddonConsent
        api={api({ nodeAddonConsent, addonSetOriginGrant })}
        request={withGmail}
        node="Home server"
        shown={{ manifest_sha256: "00", version: "1", requests: [] }}
        onDone={() => {}}
      />,
    );
    const gmail = screen.getByLabelText("Read what Gmail returns on Home server") as HTMLInputElement;
    const linear = screen.getByLabelText("Read what Linear returns on Home server") as HTMLInputElement;
    // Not preselected, but what it reads already is listed ticked.
    expect(gmail.checked).toBe(false);
    expect(linear.checked).toBe(true);
    expect(screen.getByText(/can read what Gmail's tools return when its jobs on Home server use them/)).toBeTruthy();
    fireEvent.click(gmail);
    fireEvent.click(linear);
    fireEvent.click(screen.getByRole("button", { name: "Allow on Home server" }));
    await waitFor(() => expect(nodeAddonConsent).toHaveBeenCalled());
    const sent = (nodeAddonConsent.mock.calls[0] as unknown as [string, unknown, { origins: string[] }])[2];
    expect(sent.origins).toEqual(["mcp:gmail"]);
    // The grant travels in the Node's signed consent, not as this computer's own.
    expect(addonSetOriginGrant).not.toHaveBeenCalled();
  });

  it("a grant in force that nothing asks for any more is shown, labelled, and can't be kept", () => {
    const gone: AddonConsentRequest = {
      ...request,
      permissions: [{ permission: "tools.call", asked: false, allowed: false, tools: ["mcp.gmail.*"], hosts: [] }],
      origins: [
        { origin: "mcp:old", service: "old", granted: true, keepable: false, note: "No longer used by this add-on. It is removed when you save." },
      ],
    };
    wrap(
      <AddonConsent
        api={api({})}
        request={gone}
        node="Home server"
        shown={{ manifest_sha256: "00", version: "1", requests: [] }}
        onDone={() => {}}
      />,
    );
    const box = screen.getByLabelText("Read what old returns on Home server") as HTMLInputElement;
    expect(box.checked).toBe(false);
    expect(box.disabled).toBe(true);
    expect(screen.getByText(/No longer used by this add-on/)).toBeTruthy();
  });

  it("keeps the choices and says so when saving fails", async () => {
    const addonConsent = vi.fn(async () => {
      throw { code: "storage", message: "Disk full." };
    });
    const onDone = vi.fn();
    wrap(<AddonConsent api={api({ addonConsent })} request={request} onDone={onDone} />);
    fireEvent.click(screen.getByLabelText("Remember things between chats"));
    fireEvent.click(screen.getByRole("button", { name: "Allow selected" }));
    expect(await screen.findByText(/Couldn't save your choices/)).toBeTruthy();
    expect((screen.getByLabelText("Remember things between chats") as HTMLInputElement).checked).toBe(true);
    expect(onDone).not.toHaveBeenCalled();
  });

  it("asks to read what Gmail returns, unticked, and grants it only after the permissions are saved", async () => {
    const order: string[] = [];
    const addonConsent = vi.fn(async () => (order.push("consent"), null));
    const addonSetOriginGrant = vi.fn(async () => (order.push("grant"), null));
    const withGmail: AddonConsentRequest = {
      ...request,
      permissions: [{ permission: "tools.call", asked: false, allowed: false, tools: ["mcp.gmail.*"], hosts: [] }],
      origins: [{ origin: "mcp:gmail", service: "Gmail", granted: false }],
    };
    wrap(<AddonConsent api={api({ addonConsent, addonSetOriginGrant })} request={withGmail} onDone={() => {}} />);
    const box = screen.getByLabelText("Read what Gmail returns") as HTMLInputElement;
    expect(box.checked).toBe(false);
    expect(screen.getByText(/removed after 30 days, and when you disconnect Gmail or take this away/)).toBeTruthy();
    expect(screen.getByText(/only if you've allowed that for Gmail/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Allow selected" }));
    await waitFor(() => expect(addonConsent).toHaveBeenCalled());
    expect(addonSetOriginGrant).not.toHaveBeenCalled();

    cleanup();
    wrap(<AddonConsent api={api({ addonConsent, addonSetOriginGrant })} request={withGmail} onDone={() => {}} />);
    fireEvent.click(screen.getByLabelText("Read what Gmail returns"));
    fireEvent.click(screen.getByRole("button", { name: "Allow selected" }));
    await waitFor(() => expect(addonSetOriginGrant).toHaveBeenCalledWith("brief", "mcp:gmail", true));
    expect(order.slice(-2)).toEqual(["consent", "grant"]);
  });

  it("Not now allows nothing", () => {
    const addonConsent = vi.fn(async () => null);
    const onDone = vi.fn();
    wrap(<AddonConsent api={api({ addonConsent })} request={request} onDone={onDone} />);
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(onDone).toHaveBeenCalledWith(false);
    expect(addonConsent).not.toHaveBeenCalled();
  });
});

describe("Settings › Add-ons", () => {
  it("lists add-ons with their state and opens one", async () => {
    wrap(<AddonsPage api={api()} />);
    const row = await screen.findByTestId("addon-row-brief");
    expect(within(row).getByText("Waiting for you · 1")).toBeTruthy();
    fireEvent.click(within(row).getByRole("button", { name: "Open Daily brief" }));
    const page = await screen.findByTestId("addon-page-brief");
    expect(within(page).getByRole("heading", { name: "Daily brief" })).toBeTruthy();
    expect(within(page).getByText("Read your chats")).toBeTruthy();
    expect(within(page).getByText(/hasn't been allowed anything yet/)).toBeTruthy();
    const job = within(page).getByTestId("addon-job-morning");
    expect(within(job).getByText("Every day at 07:00")).toBeTruthy();
    expect(within(job).getByText(/Missed at .* · Ran late at /)).toBeTruthy();
  });

  it("the page has a switch to read what Gmail returns, and turning it off says what was removed", async () => {
    const base = mockAddons();
    const addonSetOriginGrant = vi.fn(async () => null);
    const addonDetail = async (id: string) => ({
      ...(await base.addonDetail!(id)),
      permissions: [{ permission: "tools.call" as const, asked: true, allowed: true, tools: ["mcp.gmail.*"], hosts: [] }],
      origins: [{ origin: "mcp:gmail", service: "Gmail", granted: true }],
    });
    wrap(<AddonsPage api={api({ addonDetail, addonSetOriginGrant })} />);
    fireEvent.click(await screen.findByRole("button", { name: "Open Daily brief" }));
    const page = await screen.findByTestId("addon-page-brief");
    const sw = within(page).getByRole("switch", { name: "Read what Gmail returns" });
    expect(sw.getAttribute("aria-checked")).toBe("true");
    expect(within(page).getByText(/Turning this off removes what it kept from Gmail/)).toBeTruthy();
    fireEvent.click(sw);
    await waitFor(() => expect(addonSetOriginGrant).toHaveBeenCalledWith("brief", "mcp:gmail", false));
    expect(await screen.findAllByText("Daily brief no longer reads Gmail. What it kept from Gmail was removed.")).not.toHaveLength(0);
  });

  it("draws the views an add-on placed in its page, and no one else's", async () => {
    const view = (addon: string, id: string) => ({
      addon,
      addon_name: "Daily brief",
      view: id,
      title: id,
      placement: "settings" as const,
    });
    wrap(
      <AddonsPage
        api={api()}
        open="brief"
        settingsViews={[view("brief", "digest"), view("other", "not-mine")]}
        renderView={(v) => <p>drawn {v.view}</p>}
      />,
    );
    const page = await screen.findByTestId("addon-page-brief");
    expect(within(page).getByText("drawn digest")).toBeTruthy();
    expect(within(page).queryByText("drawn not-mine")).toBeNull();
  });

  it("a held call shows the add-on, the job and the exact arguments, and Allow once sends their hash", async () => {
    const addonAnswerHeld = vi.fn(async () => null);
    wrap(<AddonsPage api={api({ addonAnswerHeld })} />);
    fireEvent.click(await screen.findByRole("button", { name: "Open Daily brief" }));
    const job = await screen.findByTestId("addon-job-morning");
    expect(within(job).getByText("Daily brief · Morning summary wants to")).toBeTruthy();
    expect(within(job).getByText(/"title": "Review the summary"/)).toBeTruthy();
    fireEvent.click(within(job).getByRole("button", { name: "Allow once" }));
    await waitFor(() =>
      expect(addonAnswerHeld).toHaveBeenCalledWith("00000000-0000-7000-8000-000000000002", true, "mock"),
    );
  });

  it("a job can't be turned on without a daily token budget, and Set budget leads to the field", async () => {
    const addonsSetBudget = vi.fn(async () => null);
    const m = mockAddons();
    wrap(<AddonsPage api={api({ ...m, addonsSetBudget: (t) => (addonsSetBudget(), m.addonsSetBudget(t)) })} />);
    fireEvent.click(await screen.findByRole("button", { name: "Open Daily brief" }));
    const job = await screen.findByTestId("addon-job-morning");
    const jobSwitch = () => within(job).getByRole("switch", { name: "Run Morning summary" });
    // The mock job starts on; turn it off (no budget needed), then try to turn it on.
    if (jobSwitch().getAttribute("aria-checked") === "true") {
      fireEvent.click(jobSwitch());
      await waitFor(() => expect(jobSwitch().getAttribute("aria-checked")).toBe("false"));
    }
    fireEvent.click(jobSwitch());
    const message = await within(job).findByText(/Set a daily token budget before turning on a job/);
    expect(message).toBeTruthy();
    expect(jobSwitch().getAttribute("aria-checked")).toBe("false");
    fireEvent.click(within(job).getByRole("button", { name: "Set budget" }));
    const card = await screen.findByTestId("addon-budget");
    const field = within(card).getByLabelText("Tokens a day") as HTMLInputElement;
    await waitFor(() => expect(document.activeElement).toBe(field));
    // Nothing was saved behind the person's back.
    expect(addonsSetBudget).not.toHaveBeenCalled();
    fireEvent.change(field, { target: { value: "50000" } });
    fireEvent.blur(field);
    await waitFor(() => expect(addonsSetBudget).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(field.value).toBe((50000).toLocaleString()));
  });

  it("the budget field starts empty with the most the jobs used shown, and refuses a number under 1,000", async () => {
    const addonsSetBudget = vi.fn(async () => null);
    wrap(<AddonsPage api={api({ addonsSetBudget })} />);
    const card = await screen.findByTestId("addon-budget");
    fireEvent.click(await within(card).findByRole("switch", { name: "Limit tokens a day" }));
    const field = within(card).getByLabelText("Tokens a day") as HTMLInputElement;
    expect(field.value).toBe("");
    expect(await within(card).findByText(/used at most 12,400 tokens on one day in the last 7 days/)).toBeTruthy();
    fireEvent.change(field, { target: { value: "999" } });
    fireEvent.blur(field);
    expect(await within(card).findByText("Enter a whole number of 1,000 or more.")).toBeTruthy();
    expect(addonsSetBudget).not.toHaveBeenCalled();
    // A decimal is refused, not read as 15005.
    fireEvent.change(field, { target: { value: "1500.5" } });
    fireEvent.blur(field);
    expect(await within(card).findByText("Enter a whole number of 1,000 or more.")).toBeTruthy();
    expect(addonsSetBudget).not.toHaveBeenCalled();
    // A dot as a thousands separator is still a whole number.
    fireEvent.change(field, { target: { value: "1.500" } });
    fireEvent.blur(field);
    await waitFor(() => expect(addonsSetBudget).toHaveBeenCalledWith(1500));
  });

  /** The mock add-on with "Use your models" allowed. */
  function withModels(over: Partial<Api> = {}): Api {
    const m = mockAddons();
    return api({
      ...m,
      addonDetail: async (id: string) => {
        const d = await m.addonDetail(id);
        return {
          ...d,
          permissions: d.permissions.map((p) =>
            p.permission === "models" ? { ...p, asked: true, allowed: true } : p,
          ),
        };
      },
      ...over,
    } as Partial<Api>);
  }

  it("Use your models shows the app's consent text, and Local models only waits for it", async () => {
    wrap(<AddonsPage api={api()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Open Daily brief" }));
    const page = await screen.findByTestId("addon-page-brief");
    expect(within(page).getByText("Use your models")).toBeTruthy();
    expect(within(page).getByText(/It may send what it reads to them/)).toBeTruthy();
    const local = within(page).getByRole("switch", { name: "Local models only for Daily brief" });
    expect(local.getAttribute("aria-checked")).toBe("true");
    expect((local as HTMLButtonElement).disabled).toBe(true);
    expect(within(page).getByText("Allow \u201cUse your models\u201d first.")).toBeTruthy();
  });

  it("turning Local models only off asks once, defaults to Keep local only, and sends the consent", async () => {
    const addonSetModelsLocalOnly = vi.fn(async () => null);
    const addonCloudConsentBegin = vi.fn(async () => ({
      token: "token-1",
      chat_provider: "OpenAI",
      background_provider: "Google Gemini",
    }));
    wrap(<AddonsPage api={withModels({ addonSetModelsLocalOnly, addonCloudConsentBegin })} />);
    fireEvent.click(await screen.findByRole("button", { name: "Open Daily brief" }));
    const local = await screen.findByRole("switch", { name: "Local models only for Daily brief" });
    fireEvent.click(local);
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("Let Daily brief use cloud models?")).toBeTruthy();
    expect(
      within(dialog).getByText(
        "Daily brief reads your mail and other content. If you allow this, what it reads may be sent to your Chat model’s provider (OpenAI) and your Background model’s provider (Google Gemini). Each provider’s terms apply.",
      ),
    ).toBeTruthy();
    const keep = within(dialog).getByRole("button", { name: "Keep local only" });
    await waitFor(() => expect(document.activeElement).toBe(keep));
    expect(addonSetModelsLocalOnly).not.toHaveBeenCalled();
    const allow = within(dialog).getByRole("button", { name: "Allow cloud models" }) as HTMLButtonElement;
    await waitFor(() => expect(allow.disabled).toBe(false));
    fireEvent.click(allow);
    await waitFor(() => expect(addonSetModelsLocalOnly).toHaveBeenCalledWith("brief", false, "token-1"));
    expect(addonCloudConsentBegin).toHaveBeenCalledWith("brief");
  });

  it("the question names only the cloud providers there are", () => {
    const body = (chat: string | null, background: string | null) =>
      cloudQuestionBody(t, "Daily brief", { token: "t", chat_provider: chat, background_provider: background });
    expect(body(null, "Google Gemini")).toBe(
      "Daily brief reads your mail and other content. If you allow this, what it reads may be sent to your Background model’s provider (Google Gemini). Each provider’s terms apply.",
    );
    // A local or unset Background model keeps the dialog that shipped before.
    expect(body("OpenAI", null)).toBe(
      "What Daily brief reads (your chats, files or tool results) may then be sent to your Chat model’s provider.",
    );
    expect(body("OpenAI", "Google Gemini")).toContain(
      "your Chat model’s provider (OpenAI) and your Background model’s provider (Google Gemini)",
    );
  });

  it("a Background run refused for the old answer offers Review…, which opens the question", async () => {
    const text =
      "Daily brief didn\u2019t run: your Background model is now at Google Gemini, which you haven\u2019t allowed for Daily brief.";
    const m = mockAddons();
    const addonCloudConsentBegin = vi.fn(async () => ({
      token: "token-2",
      chat_provider: "OpenAI",
      background_provider: "Google Gemini",
    }));
    const refused = withModels({
      addonCloudConsentBegin,
      addonDetail: async (id: string) => {
        const d = await m.addonDetail(id);
        return { ...d, summary: { ...d.summary, cloud_refused: text, cloud_review: true } };
      },
    });
    wrap(<AddonsPage api={refused} />);
    fireEvent.click(await screen.findByRole("button", { name: "Open Daily brief" }));
    const page = await screen.findByTestId("addon-page-brief");
    expect(within(page).getByText(text)).toBeTruthy();
    fireEvent.click(within(page).getByRole("button", { name: "Review…" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("Let Daily brief use cloud models?")).toBeTruthy();
    expect(addonCloudConsentBegin).toHaveBeenCalledWith("brief");
  });

  it("the help under Local models only says what the old answer covers, and what the new one does", async () => {
    for (const [covers, help] of [
      [
        false,
        "Uses your Chat model wherever it runs. Background jobs use only models on this computer until you allow more.",
      ],
      [true, "Uses your Chat and Background models wherever they run."],
    ] as const) {
      const base = withModels();
      const off = api({
        ...base,
        addonDetail: async (id: string) => ({
          ...(await base.addonDetail(id)),
          models_local_only: false,
          cloud_covers_background: covers,
        }),
      } as Partial<Api>);
      const { unmount } = wrap(<AddonsPage api={off} />);
      fireEvent.click(await screen.findByRole("button", { name: "Open Daily brief" }));
      expect(await screen.findByText(help)).toBeTruthy();
      unmount();
    }
  });

  it("a run refused by Local models only says so on the page and on the row", async () => {
    const text =
      "Daily brief didn\u2019t run: your Chat model is in the cloud and \u201cLocal models only\u201d is on. Choose a local Chat model, or turn off \u201cLocal models only\u201d for Daily brief.";
    const m = mockAddons();
    const refused = api({
      addonsList: async () => (await m.addonsList()).map((a) => ({ ...a, cloud_refused: text })),
      addonDetail: async (id: string) => {
        const d = await m.addonDetail(id);
        return { ...d, summary: { ...d.summary, cloud_refused: text } };
      },
    });
    wrap(<AddonsPage api={refused} />);
    const row = await screen.findByTestId("addon-row-brief");
    expect(
      within(row).getByText(
        "Daily brief didn\u2019t run: your Chat model is in the cloud and \u201cLocal models only\u201d is on.",
      ),
    ).toBeTruthy();
    fireEvent.click(within(row).getByRole("button", { name: "Open Daily brief" }));
    const page = await screen.findByTestId("addon-page-brief");
    expect(within(page).getByText(text)).toBeTruthy();
  });

  it("shows token use per job, a day table, and the budget reached on the row and the page", async () => {
    const m = mockAddons();
    const at = 1_800_000_000;
    const over = {
      id: "00000000-0000-7000-8000-000000000009",
      job: { plugin: "brief", job: "morning" },
      scheduled_for: at,
      started_at: at,
      finished_at: null,
      late: false,
      covers_runs: 1,
      outcome: "skipped" as const,
      not_fresh: false,
      error: "The daily token budget is used up (9000 of 9000 tokens).",
    };
    const reached = api({
      addonsList: async () => (await m.addonsList()).map((a) => ({ ...a, waiting: 0, needs_consent: false, budget_reached: at })),
      addonDetail: async (id: string) => {
        const d = await m.addonDetail(id);
        return {
          ...d,
          summary: { ...d.summary, budget_reached: at },
          jobs: d.jobs.map((j) => ({ ...j, history: [over, ...j.history] })),
        };
      },
    });
    wrap(<AddonsPage api={reached} />);
    const row = await screen.findByTestId("addon-row-brief");
    fireEvent.click(within(row).getByRole("button", { name: "Open Daily brief" }));
    const page = await screen.findByTestId("addon-page-brief");
    expect(within(page).getByText(/Daily budget reached at .* Its jobs run again tomorrow/)).toBeTruthy();
    expect(within(page).getByRole("button", { name: "Change budget" })).toBeTruthy();
    const job = within(page).getByTestId("addon-job-morning");
    expect(within(job).getByText("Tokens: 3,100 today · 18,400 in the last 7 days")).toBeTruthy();
    expect(within(job).getAllByText("Over budget").length).toBe(1);
    fireEvent.click(within(job).getByRole("button", { name: "History of Morning summary" }));
    const table = within(job).getByRole("table", { name: "Token use by day for Morning summary" });
    expect(within(table).getByText("Today")).toBeTruthy();
    expect(within(table).getByText("Yesterday")).toBeTruthy();
    expect(within(table).getAllByText("No runs").length).toBe(4);
    expect(within(job).getAllByText("Over budget").length).toBe(2);
    fireEvent.click(within(page).getByRole("button", { name: "Add-ons" }));
    expect(await screen.findByText(/Budget reached/)).toBeTruthy();
  });

  it("says plainly when a job used no tokens all week", () => {
    expect(tokensText(t, [{ day: 5, runs: 0, tokens: 0 }])).toBe("No tokens used in the last 7 days");
    expect(tokensText(t, [])).toBeNull();
  });

  it("a list that can't be read says so with Retry, and shows no stale list", async () => {
    const addonsList = vi.fn(async () => {
      throw { code: "storage", message: "Database locked." };
    });
    wrap(<AddonsPage api={api({ addonsList })} />);
    expect(await screen.findByText(/Couldn't load your add-ons/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
    expect(screen.queryByTestId("addon-row-brief")).toBeNull();
  });
});

describe("Settings › Add-ons › On ‹Node›", () => {
  const openReview = async (over: Partial<Api> = {}) => {
    wrap(<AddonsPage api={api(over)} />);
    const row = await screen.findByTestId("node-addon-row-triage");
    expect(within(row).getByText("Needs your OK")).toBeTruthy();
    fireEvent.click(within(row).getByRole("button", { name: "Review Inbox triage on Home server" }));
    return await screen.findByTestId("addon-consent");
  };

  it("lists what the Node reports, and its consent is signed here and sent to the Node, not decided locally", async () => {
    const m = mockAddons();
    const nodeAddonConsent = vi.fn(async (id: string, shown: NodeShown, answer: Parameters<Api["nodeAddonConsent"]>[2]) =>
      m.nodeAddonConsent(id, shown, answer),
    );
    const addonConsent = vi.fn(async () => null);
    const dialog = await openReview({ ...m, nodeAddonConsent, addonConsent });
    expect(within(dialog).getByText("What may Inbox triage do on Home server?")).toBeTruthy();
    expect(within(dialog).getByText(/runs on Home server, also while this computer is off/)).toBeTruthy();
    const boxes = within(dialog).getAllByRole("checkbox") as HTMLInputElement[];
    expect(boxes.every((b) => !b.checked)).toBe(true);
    fireEvent.click(within(dialog).getByLabelText("Remember things between chats"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow on Home server" }));
    await waitFor(() => expect(nodeAddonConsent).toHaveBeenCalledTimes(1));
    expect(nodeAddonConsent).toHaveBeenCalledWith(
      "triage",
      {
        manifest_sha256: "a".repeat(64),
        version: "1.0.0",
        requests: [
          { permission: "memory", request_sha256: "b".repeat(64) },
          { permission: "jobs", request_sha256: "c".repeat(64) },
        ],
      },
      {
        allowed: ["memory"],
        chats_all: false,
        chats_projects: [],
        knowledge_projects: [],
      },
    );
    expect(addonConsent).not.toHaveBeenCalled();
    // The row then says where it was allowed from.
    expect(await screen.findByText(/Allowed from Work laptop on /)).toBeTruthy();
  });

  it("says plainly when the Node can't be reached, and keeps the choices", async () => {
    const nodeAddonConsent = vi.fn(async () => {
      throw { code: "node_unreachable", message: "no route" };
    });
    const dialog = await openReview({ nodeAddonConsent });
    fireEvent.click(within(dialog).getByLabelText("Remember things between chats"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow on Home server" }));
    expect(await within(dialog).findByText(/Couldn't reach Home server\. Nothing was allowed\./)).toBeTruthy();
    expect((within(dialog).getByLabelText("Remember things between chats") as HTMLInputElement).checked).toBe(true);
  });

  it("shows the Node's own reason when it refuses, and allows nothing", async () => {
    const nodeAddonConsent = vi.fn(async () => {
      throw { code: "node_refused", message: "Inbox triage was updated to 1.3.0 meanwhile. Review it again." };
    });
    const dialog = await openReview({ nodeAddonConsent });
    fireEvent.click(within(dialog).getByLabelText("Remember things between chats"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow on Home server" }));
    expect(
      await within(dialog).findByText(
        "Home server refused it: Inbox triage was updated to 1.3.0 meanwhile. Review it again.",
      ),
    ).toBeTruthy();
    expect((within(dialog).getByLabelText("Remember things between chats") as HTMLInputElement).checked).toBe(false);
  });

  it("says when the Node changed meanwhile, hasn't confirmed, or is behind a Relay", async () => {
    for (const [code, message, expected] of [
      ["node_changed", "The Node's add-on changed since you opened this. Review it again.", /changed since you opened this/],
      ["node_unconfirmed", "Home server hasn't confirmed. It applies the change only if it arrives within 10 minutes.", /hasn't confirmed\. It applies the change only if it arrives/],
      ["node_relay", "This Node is reached through a Relay. Not in this version yet.", /reached through a Relay/],
    ] as const) {
      const nodeAddonConsent = vi.fn(async () => {
        throw { code, message };
      });
      const dialog = await openReview({ nodeAddonConsent });
      fireEvent.click(within(dialog).getByLabelText("Remember things between chats"));
      fireEvent.click(within(dialog).getByRole("button", { name: "Allow on Home server" }));
      expect(await within(dialog).findByText(expected)).toBeTruthy();
      // None of them says "Nothing was allowed" after the message may have been applied.
      if (code === "node_unconfirmed") expect(within(dialog).queryByText(/Nothing was allowed/)).toBeNull();
      cleanup();
    }
  });

  it("an unreachable Node shows a warning with Retry and no stale list", async () => {
    let up = false;
    const m = mockAddons();
    wrap(
      <AddonsPage
        api={api({
          nodeAddons: async () => {
            if (!up) throw { code: "node_unreachable", message: "no route" };
            return m.nodeAddons();
          },
        })}
      />,
    );
    expect(await screen.findByText(/isn't reachable right now, so its add-ons can't be shown or changed/)).toBeTruthy();
    expect(screen.queryByTestId("node-addon-row-triage")).toBeNull();
    up = true;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByTestId("node-addon-row-triage")).toBeTruthy();
  });

  it("moves the pause switch only once the Node has answered, and keeps it put when it hasn't", async () => {
    const answers: ((v: boolean) => void)[] = [];
    const set = vi.fn(() => new Promise<boolean>((r) => answers.push(r)));
    wrap(<AddonsPage api={api({ nodeAddonsSetPaused: set })} />);
    const sw = await screen.findByRole("switch", { name: "Pause all background jobs on Home server" });
    expect(sw.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(sw);
    expect(set).toHaveBeenCalledWith(true);
    expect(sw.getAttribute("aria-checked")).toBe("false");
    expect((sw as HTMLButtonElement).disabled).toBe(true);
    answers[0]?.(true);
    await waitFor(() => expect(sw.getAttribute("aria-checked")).toBe("true"));
  });

  it("says why when the Node didn't take the pause, and shows what it holds", async () => {
    wrap(
      <AddonsPage
        api={api({
          nodeAddonsSetPaused: async () => {
            throw { code: "node_unconfirmed", message: "Home server hasn't confirmed." };
          },
        })}
      />,
    );
    const sw = await screen.findByRole("switch", { name: "Pause all background jobs on Home server" });
    fireEvent.click(sw);
    expect(await screen.findByText(/hasn't confirmed/)).toBeTruthy();
    expect(sw.getAttribute("aria-checked")).toBe("false");
  });

  it("says when the Node's services couldn't be read", async () => {
    const m = mockAddons();
    wrap(
      <AddonsPage
        api={api({
          nodeAddons: async () => ({
            ...(await m.nodeAddons()),
            services_unavailable: "Couldn't read Home server's services; only the ones in use are listed.",
          }),
        })}
      />,
    );
    expect(await screen.findByText(/Couldn't read Home server's services/)).toBeTruthy();
  });

  it("still offers Resume on a paused Node when no add-on has jobs", async () => {
    const m = mockAddons();
    wrap(
      <AddonsPage
        api={api({
          nodeAddons: async () => {
            const v = await m.nodeAddons();
            return { ...v, jobs_paused: true, addons: v.addons.map((a) => ({ ...a, has_jobs: false })) };
          },
        })}
      />,
    );
    const sw = await screen.findByRole("switch", { name: "Pause all background jobs on Home server" });
    expect(sw.getAttribute("aria-checked")).toBe("true");
  });

  it("is not shown when this version can't ask a Node yet, or the Node reports no add-ons", async () => {
    wrap(
      <AddonsPage
        api={api({
          nodeAddons: async () => {
            throw { code: "node_addons_unavailable", message: "not yet" };
          },
        })}
      />,
    );
    await screen.findByTestId("addon-row-brief");
    expect(screen.queryByTestId("node-addons")).toBeNull();
    cleanup();
    wrap(<AddonsPage api={api({ nodeAddons: async () => ({ node: "Home server", jobs_paused: false, addons: [] }) })} />);
    await screen.findByTestId("addon-row-brief");
    expect(screen.queryByTestId("node-addons")).toBeNull();
  });

  it("is not shown in a build without the paid features", async () => {
    wrap(
      <AddonsPage
        api={api({
          nodeAddons: async () => {
            throw { code: "not_in_this_build", message: "This copy of Almend was built without the paid features." };
          },
        })}
      />,
    );
    await screen.findByTestId("addon-row-brief");
    expect(screen.queryByTestId("node-addons")).toBeNull();
    expect(screen.queryByText(/paid features/)).toBeNull();
  });

  it("names who allowed it, and says when that device was removed", () => {
    const base = { device: "Work laptop", removed: false, at: 1_796_000_000 };
    const row = (from: typeof base | null) => ({ allowed_from: from }) as Parameters<typeof allowedFromText>[0];
    expect(allowedFromText(row(base), td)).toMatch(/^Allowed from Work laptop on /);
    expect(allowedFromText(row({ ...base, removed: true }), td)).toBe(
      "Allowed from Work laptop, which was removed. This no longer counts.",
    );
    expect(allowedFromText(row(null), td)).toBeNull();
  });
});

describe("words", () => {
  it("say schedules and runs plainly", () => {
    expect(scheduleText(t, { kind: "every", secs: 7200 })).toBe("Every 2 hours");
    expect(scheduleText(t, { kind: "daily_at", hour: 18, minute: 5 })).toBe("Every day at 18:05");
    const base = {
      id: "x",
      job: { plugin: "a", job: "b" },
      scheduled_for: 0,
      started_at: 0,
      finished_at: 0,
      late: false,
      covers_runs: 1,
      not_fresh: true,
      error: null,
    };
    expect(runText(t, { ...base, outcome: "skipped" })).toMatch(/no longer useful/);
    expect(runText(t, { ...base, outcome: "failed", error: "no answer" })).toMatch(/failed at .*: no answer/);
  });
});
