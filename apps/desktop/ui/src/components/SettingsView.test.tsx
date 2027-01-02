import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import { createMockApi } from "../ipc/mock";
import type { AppInfo, LocalDataSummary, LocalModelEvent, ModelCatalog, ModelOption, ThinkingLevel } from "../ipc/types";
import { DATA_FILES_SENT, NODE_TEXT, NODE_TITLE, PROJECT_INSTRUCTIONS_SENT, WEB_SEARCH_SENT } from "./privacyText";
import { TooltipProvider } from "./primitives";
import {
  ACCESSIBILITY_URL,
  KEYCHAIN_SLOW_MS,
  KeychainNotice,
  PRIVACY_URL,
  SettingsView,
  type ModelsTab,
  type SettingsRoute,
  type SettingsSection,
} from "./SettingsView";
import { ToastProvider } from "./toast";

afterEach(cleanup);

Element.prototype.releasePointerCapture ??= () => {};
Element.prototype.scrollIntoView ??= () => {};

const INFO: AppInfo = { version: "1.2.3", dev_fake_model: false, data_dir: null, models_dir: null, updates: "off" };

function Harness({
  api,
  info,
  start,
  tab,
}: {
  api: Api;
  info: AppInfo | null;
  start: SettingsSection;
  tab?: ModelsTab;
}) {
  const [route, setRoute] = useState<SettingsRoute>(tab === undefined ? { section: start } : { section: start, tab });
  return (
    <TooltipProvider>
      <ToastProvider>
        <SettingsView api={api} info={info} route={route} onRoute={setRoute} onCatalog={() => undefined} servers={[]} />
      </ToastProvider>
    </TooltipProvider>
  );
}

function open(start: SettingsSection, over: Partial<Api> = {}, info: AppInfo | null = INFO, tab?: ModelsTab) {
  const api = Object.assign(createMockApi(), over);
  render(<Harness api={api} info={info} start={start} {...(tab !== undefined ? { tab } : {})} />);
  return api;
}

/** Settings › Models with the catalogue the mock gives, changed by `edit`. */
function openModels(tab: ModelsTab, edit: (c: ModelCatalog) => ModelCatalog = (c) => c, over: Partial<Api> = {}, info: AppInfo | null = INFO) {
  const api = createMockApi();
  const real = api.listModels;
  api.listModels = async () => edit(await real());
  Object.assign(api, over);
  render(<Harness api={api} info={info} start="models" tab={tab} />);
  return api;
}

const SUMMARY: LocalDataSummary = {
  conversations: 3,
  projects: 2,
  artifacts: 5,
  data_dir: "/data/almend",
  models_dir: "/data/models",
  models_bytes: 4_200_000_000,
  keychain: { entries: ["OpenAI key", "Hugging Face token"], problem: null },
  encrypted: false,
};

describe("the words of Settings' frame", () => {
  it("names the sections in the list and in the select for narrow windows, and the page after the open one", async () => {
    open("general");
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    await waitFor(() =>
      expect(within(nav).getAllByRole("button").map((b) => b.textContent)).toEqual([
        "General",
        "Models",
        "Voice",
        "Tools",
        "Activity",
        "Performance",
        "Skills",
        "Memory",
        "Devices",
        "Plan",
        "Add-ons",
        "About",
      ]),
    );
    expect(screen.getByLabelText("Settings section")).toBeTruthy();
    const options = [...(screen.getByLabelText("Settings section") as HTMLSelectElement).options].map((o) => o.textContent);
    expect(options).toEqual(["General", "Models", "Voice", "Tools", "Activity", "Performance", "Skills", "Memory", "Devices", "Plan", "Add-ons", "About"]);
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("General");
    for (const name of ["About", "Voice", "Devices", "Plan", "Add-ons"]) {
      fireEvent.click(within(nav).getByRole("button", { name }));
      expect((await screen.findByRole("heading", { level: 1, name })).textContent).toBe(name);
    }
  });

  it("says when it couldn't ask whether the build has add-ons, and then leaves the entry out", async () => {
    open("general", {
      addonsList: async () => {
        throw new Error("the add-on service is down");
      },
    });
    expect(await screen.findByText("Couldn't check for add-ons. the add-on service is down")).toBeTruthy();
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    expect(within(nav).queryByRole("button", { name: "Add-ons" })).toBeNull();
  });
});

describe("the words of Settings › About", () => {
  it("names the build, what answers can be, and the data it keeps", async () => {
    open("about", { listActivity: async (f) => ({ ...(await createMockApi().listActivity(f)), waiting: 0 }) });
    const version = (await screen.findByRole("heading", { level: 2, name: "Version" })).closest("section")!;
    expect(within(version).getByText("Desktop 1.2.3")).toBeTruthy();
    expect(
      within(version).getByText(
        "Answers come from the AI model you choose, on this computer or from a provider you add a key for. Almend doesn't check them: they can be wrong or made up, so verify anything important.",
      ),
    ).toBeTruthy();
    const privacy = screen.getByRole("heading", { level: 2, name: "Privacy" }).closest("section")!;
    expect(within(privacy).getByText("Almend collects no usage data. There is no Almend account and no Almend server.")).toBeTruthy();
    expect(within(privacy).getByRole("heading", { level: 3 }).textContent).toBe("Where your data goes");
  });

  it("says the channel and commit of a build that has them", async () => {
    open("about", {}, { ...INFO, channel: "preview", commit: "abc1234" });
    expect(await screen.findByText("Preview build (unsigned), commit abc1234")).toBeTruthy();
    cleanup();
    open("about", {}, { ...INFO, channel: "beta", commit: "abc1234" });
    expect(await screen.findByText("beta, commit abc1234")).toBeTruthy();
    cleanup();
    open("about", {}, { ...INFO, channel: "beta" });
    expect(await screen.findByText("beta")).toBeTruthy();
  });

  it("counts the calls waiting for an answer, in the singular and the plural", async () => {
    const waiting = (n: number) => async (f: Parameters<Api["listActivity"]>[0]) => ({
      ...(await createMockApi().listActivity(f)),
      waiting: n,
    });
    open("about", { listActivity: waiting(1) });
    expect(await screen.findByText("1 activity row needs your answer")).toBeTruthy();
    cleanup();
    open("about", { listActivity: waiting(4) });
    expect(await screen.findByText("4 activity rows need your answer")).toBeTruthy();
  });

  it("lists where the data goes, each place with what it receives", async () => {
    open("about");
    const list = await screen.findByRole("list", { name: "Where your data goes" });
    const rows = [...list.querySelectorAll("li")].map((li) => [
      li.querySelector(".row-title")?.textContent,
      li.querySelector(".dn-help")?.textContent,
    ]);
    expect(rows).toEqual([
      [
        "On this computer",
        "Chats and settings are stored in the app data folder. Provider keys and sign-ins are kept in your system keychain. Local models answer without sending anything off this computer.",
      ],
      [
        "Model providers you add a key for",
        `Messages in chats that use a provider's models are sent to that provider under your account with them, and their terms apply. ${PROJECT_INSTRUCTIONS_SENT} ${DATA_FILES_SENT} ${WEB_SEARCH_SENT}`,
      ],
      ["Hugging Face", "Downloading a model fetches it from Hugging Face. Your chats are never sent there."],
      [NODE_TITLE, NODE_TEXT],
      [
        "Tool servers (MCP)",
        "A tool server you add receives what its tools are asked to do, which can include text from your chat. Read-only tools run without asking. Tools that change something ask for your approval first, unless you allowed that tool for the chat.",
      ],
    ]);
  });

  it("names the folder the chats are stored in, and the GitHub row only in a build that updates itself", async () => {
    open("about", {}, { ...INFO, data_dir: "/home/me/almend", updates: "self_update" });
    const list = await screen.findByRole("list", { name: "Where your data goes" });
    expect(
      within(list).getByText(
        "Chats and settings are stored in /home/me/almend. Provider keys and sign-ins are kept in your system keychain. Local models answer without sending anything off this computer.",
      ),
    ).toBeTruthy();
    expect(within(list).getByText("GitHub, for updates")).toBeTruthy();
    expect(
      within(list).getByText(
        "When you select Check for updates, once when Almend starts if you turned that on, and the download after you confirm an update. Nothing else is sent.",
      ),
    ).toBeTruthy();
  });

  it("offers the report form, the privacy policy and the accessibility statement, each with what it is", async () => {
    const openLink = vi.fn(async () => false);
    const reportProblem = vi.fn(async () => null);
    open("about", { openLink, reportProblem });
    const help = (await screen.findByRole("heading", { level: 2, name: "Help and legal" })).closest("section")!;
    const items = [...help.querySelectorAll(".link-list li")].filter((li) => li.querySelector("button:not([data-testid])"));
    expect(items.map((li) => [li.querySelector("button")?.textContent, li.querySelector(".dn-help")?.textContent])).toEqual([
      [
        "Report a problem",
        "A form on GitHub with the app version and your operating system filled in. Nothing from your chats is sent. To report an answer, use the flag under it.",
      ],
      [
        "Open log folder",
        "The app's log on this computer: which model calls failed and why, never your chats, files or keys. If a report asks for it, attach the newest file.",
      ],
      ["Privacy policy", "What Almend does with your data, on almend.ai."],
      ["Accessibility", "How accessible Almend is and how to report a barrier, on almend.ai."],
    ]);
    expect(within(help).getByText("Almend asks before it opens a page in your browser.")).toBeTruthy();
    fireEvent.click(within(help).getByRole("button", { name: "Report a problem" }));
    expect(await screen.findByText("Opened the report form in your browser")).toBeTruthy();
    expect(reportProblem).toHaveBeenCalledWith("problem");
    fireEvent.click(within(help).getByRole("button", { name: "Privacy policy" }));
    fireEvent.click(within(help).getByRole("button", { name: "Accessibility" }));
    await waitFor(() => expect(openLink).toHaveBeenCalledTimes(2));
    expect(openLink.mock.calls.map((c) => (c as unknown as [string])[0])).toEqual([PRIVACY_URL, ACCESSIBILITY_URL]);
  });

  it("opens the log folder, and says why when it can't", async () => {
    const openLogFolder = vi.fn(async () => {
      throw new Error("no file manager");
    });
    open("about", { openLogFolder });
    const help = (await screen.findByRole("heading", { level: 2, name: "Help and legal" })).closest("section")!;
    fireEvent.click(within(help).getByRole("button", { name: "Open log folder" }));
    expect(await screen.findByText("Couldn't open the log folder. no file manager")).toBeTruthy();
    expect(openLogFolder).toHaveBeenCalledTimes(1);
  });

  it("says why the report form or a page didn't open", async () => {
    open("about", {
      reportProblem: async () => {
        throw new Error("no browser");
      },
      openLink: async () => {
        throw new Error("blocked by policy");
      },
    });
    const help = (await screen.findByRole("heading", { level: 2, name: "Help and legal" })).closest("section")!;
    fireEvent.click(within(help).getByRole("button", { name: "Report a problem" }));
    expect(await screen.findByText("no browser")).toBeTruthy();
    fireEvent.click(within(help).getByRole("button", { name: "Privacy policy" }));
    expect(await screen.findByText("Couldn't open the page. blocked by policy")).toBeTruthy();
  });
});

describe("the words of Settings › General › Delete local data", () => {
  const dialog = async () => {
    fireEvent.click(await screen.findByRole("button", { name: "Delete all local data" }));
    return screen.findByRole("alertdialog", { name: "Delete all local data?" });
  };
  const list = (d: HTMLElement) => [...d.querySelectorAll("li")].map((li) => li.textContent);

  it("says what it deletes before it is asked", async () => {
    open("general");
    const card = (await screen.findByRole("heading", { level: 2, name: "Delete local data" })).closest("section")!;
    expect(
      within(card).getByText(
        "Chats, projects, settings, tool history, downloaded models, and the keys and sign-ins Almend saved in your keychain, and the key that opens them. You can't undo this.",
      ),
    ).toBeTruthy();
    expect(within(card).getByRole("button", { name: "Delete all local data" })).toBeTruthy();
  });

  it("lists what is stored, counted, in the singular and the plural", async () => {
    open("general", { localDataSummary: async () => SUMMARY });
    const d = await dialog();
    await waitFor(() => expect(d.textContent).toContain("3 chats"));
    expect(within(d).getByText("This deletes from this computer:")).toBeTruthy();
    expect(list(d)).toEqual([
      "The database in /data/almend: 3 chats (and recently deleted ones), 5 artifacts, settings and tool history",
      "2 projects, with their instructions and the copies of their files",
      "Downloaded models in /data/models (4.2 GB), also the ones the dn command-line tool uses",
      "Keys in your system keychain: OpenAI key, Hugging Face token",
      "App storage of this window",
      "The app's log files",
    ]);
    expect(d.querySelector("p strong")?.textContent).toBe("This can't be undone.");
    expect(d.textContent).toContain(
      "This can't be undone. Your accounts with providers are not affected. Skills you wrote yourself stay in your skills folder.",
    );
    expect(within(d).getByRole("button", { name: "Delete all data" })).toBeTruthy();
  });

  it("uses the singular for one of each", async () => {
    open("general", { localDataSummary: async () => ({ ...SUMMARY, conversations: 1, projects: 1, artifacts: 1 }) });
    const d = await dialog();
    await waitFor(() => expect(d.textContent).toContain("1 chat "));
    expect(list(d).slice(0, 2)).toEqual([
      "The database in /data/almend: 1 chat (and recently deleted ones), 1 artifact, settings and tool history",
      "1 project, with their instructions and the copies of their files",
    ]);
  });

  it("names what it will delete in general words until it knows the counts", async () => {
    open("general", { localDataSummary: () => new Promise(() => undefined) });
    const d = await dialog();
    expect(list(d)).toEqual([
      "The database: every chat (and recently deleted ones), their artifacts, settings and tool history",
      "Projects, with their instructions and the copies of their files",
      "Downloaded models, also the ones the dn command-line tool uses",
      "Keys in your system keychain",
      "App storage of this window",
      "The app's log files",
    ]);
  });

  it("says no models, no folder and no keys when there are none", async () => {
    open("general", {
      localDataSummary: async () => ({
        ...SUMMARY,
        data_dir: null,
        models_dir: null,
        models_bytes: 0,
        keychain: { entries: [], problem: null },
      }),
    });
    const d = await dialog();
    await waitFor(() => expect(d.textContent).toContain("3 chats"));
    expect(list(d)).toEqual([
      "The database: 3 chats (and recently deleted ones), 5 artifacts, settings and tool history",
      "2 projects, with their instructions and the copies of their files",
      "Downloaded models (none), also the ones the dn command-line tool uses",
      "Keys in your system keychain: none saved",
      "App storage of this window",
      "The app's log files",
    ]);
  });

  it("says the key that opens the data goes too, and that Almend restarts", async () => {
    open("general", { localDataSummary: async () => ({ ...SUMMARY, encrypted: true }) });
    const d = await dialog();
    await waitFor(() => expect(d.textContent).toContain("3 chats"));
    expect(list(d)).toEqual([
      "The database in /data/almend: 3 chats (and recently deleted ones), 5 artifacts, settings and tool history",
      "2 projects, with their instructions and the copies of their files",
      "Downloaded models in /data/models (4.2 GB), also the ones the dn command-line tool uses",
      "Keys in your system keychain, including the key that opens your data: OpenAI key, Hugging Face token",
      "App storage of this window",
      "The app's log files",
    ]);
    // The whole closing paragraph, word for word: the restart is part of what the person agrees to.
    expect(d.querySelector("p strong")?.parentElement?.textContent).toBe(
      "This can't be undone. Almend restarts to finish deleting. Your accounts with providers are not affected. Skills you wrote yourself stay in your skills folder.",
    );
  });

  it("says nothing about a restart for a database that isn't encrypted, and reads the closing paragraph in full", async () => {
    open("general", { localDataSummary: async () => SUMMARY });
    const d = await dialog();
    await waitFor(() => expect(d.textContent).toContain("3 chats"));
    expect(d.querySelector("p strong")?.parentElement?.textContent).toBe(
      "This can't be undone. Your accounts with providers are not affected. Skills you wrote yourself stay in your skills folder.",
    );
  });

  it("counts none as a plural, and ends the database line the same way", async () => {
    open("general", { localDataSummary: async () => ({ ...SUMMARY, conversations: 0, artifacts: 0, projects: 0 }) });
    const d = await dialog();
    await waitFor(() => expect(d.textContent).toContain("0 chats"));
    expect(list(d).slice(0, 2)).toEqual([
      "The database in /data/almend: 0 chats (and recently deleted ones), 0 artifacts, settings and tool history",
      "0 projects, with their instructions and the copies of their files",
    ]);
  });

  it("says when the keychain couldn't be read completely", async () => {
    open("general", {
      localDataSummary: async () => ({
        ...SUMMARY,
        keychain: { entries: [], problem: "The keychain is locked." },
      }),
    });
    const d = await dialog();
    expect(await within(d).findByText("Couldn't check all of them. The keychain is locked.")).toBeTruthy();
    expect(list(d)[3]).toBe("Keys in your system keychain" + "Couldn't check all of them. The keychain is locked.");
  });

  it("says why it couldn't check what is stored", async () => {
    open("general", {
      localDataSummary: async () => {
        throw new Error("the database is busy");
      },
    });
    const d = await dialog();
    expect(await within(d).findByText("Couldn't check what is stored. the database is busy")).toBeTruthy();
  });

  it("says when everything is deleted", async () => {
    const deleteAllLocalData = vi.fn(async () => null);
    open("general", { localDataSummary: async () => SUMMARY, deleteAllLocalData });
    const d = await dialog();
    const confirm = (await within(d).findByRole("button", { name: "Delete all data" })) as HTMLButtonElement;
    await waitFor(() => expect(confirm.disabled).toBe(false), { timeout: 2000 });
    fireEvent.click(confirm);
    expect(await screen.findByText("All local data deleted")).toBeTruthy();
    expect(deleteAllLocalData).toHaveBeenCalledTimes(1);
  });
});

const LEVELS: ThinkingLevel[] = ["off", "low", "high"];

const byok = (provider: string, model: string): ModelOption => ({
  model_ref: `byok:${provider}:${model}`,
  label: model,
  source: "byok",
  capabilities: ["chat"],
  available: true,
  note: null,
  thinking_levels: [],
  thinking_always_on: false,
});

describe("the words of Settings › Models", () => {
  it("says it is loading the models, and then that it couldn't, with a Retry", async () => {
    let calls = 0;
    const real = createMockApi();
    open("models", {
      listModels: () => {
        calls++;
        return calls === 1 ? Promise.reject(new Error("the engine didn't answer")) : real.listModels();
      },
    });
    expect(screen.getByLabelText("Loading models")).toBeTruthy();
    expect(await screen.findByText("Couldn't load your models. the engine didn't answer")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("tab", { name: "On this device" })).toBeTruthy();
    expect(calls).toBe(2);
  });

  it("names the three places models come from", async () => {
    openModels("device");
    const tabs = await screen.findByRole("tablist", { name: "Where models come from" });
    expect(within(tabs).getAllByRole("tab").map((t) => t.textContent)).toEqual(["On this device", "Model servers", "Providers"]);
  });

  it("says where downloaded models are stored, and shows the development model only in a development build", async () => {
    openModels("device", (c) => c, {}, { ...INFO, models_dir: "/data/models", dev_fake_model: true });
    expect(await screen.findByText("Downloaded models are stored in /data/models")).toBeTruthy();
    const card = screen.getByRole("heading", { level: 2, name: "Development" }).closest("section")!;
    expect(within(card).getByText("Dev fake model")).toBeTruthy();
    expect(within(card).getByText("Streams a canned reply so the app works without a real model. Development builds only.")).toBeTruthy();
    expect(within(card).getByText("Ready")).toBeTruthy();
  });

  it("says when the model list couldn't be refreshed after a download finished", async () => {
    const real = createMockApi();
    let send: ((ev: LocalModelEvent) => void) | null = null;
    let lists = 0;
    openModels("device", (c) => c, {
      listModels: async () => {
        lists++;
        if (lists > 1) throw new Error("the engine is busy");
        return real.listModels();
      },
      watchLocalModels: async (onEvent) => {
        send = onEvent;
        return (await real.listModels()).local_models;
      },
    });
    await screen.findAllByTestId("local-model-row");
    await waitFor(() => expect(send).not.toBeNull());
    const row = (await real.listModels()).local_models.find((r) => r.state.state !== "ready")!;
    act(() => send!({ type: "changed", row: { ...row, state: { state: "ready" } } }));
    expect(await screen.findByText("Couldn't refresh the model list. the engine is busy")).toBeTruthy();
  });

  it("offers the thinking level for new chats, and says it saved or why it didn't", async () => {
    const withLevels = (c: ModelCatalog): ModelCatalog => ({
      ...c,
      settings: { ...c.settings, slots: { ...c.settings.slots, chat: "local:dev-fake" } },
      models: c.models.map((m) => (m.model_ref === "local:dev-fake" ? { ...m, thinking_levels: LEVELS } : m)),
    });
    let fail = false;
    const real = createMockApi();
    const updateSettings: Api["updateSettings"] = async (s) => {
      if (fail) throw new Error("the settings file is read-only");
      return real.updateSettings(s);
    };
    openModels("device", withLevels, { updateSettings });
    const card = (await screen.findByRole("heading", { level: 2, name: "New chats" })).closest("section")!;
    expect(within(card).getByText("Thinking level for new chats")).toBeTruthy();
    expect(
      within(card).getByText(
        "How much the model thinks before it answers. Each chat can change it. A chat on a model without the level uses Auto.",
      ),
    ).toBeTruthy();
    const select = within(card).getByRole("combobox", { name: "Thinking level for new chats" });
    expect(select.textContent).toContain("Auto");
    select.focus();
    fireEvent.keyDown(select, { key: "ArrowDown" });
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Auto", "Off", "Low", "High"]);
    fireEvent.click(screen.getByRole("option", { name: "Low" }));
    expect(await screen.findByText("Thinking level for new chats saved")).toBeTruthy();
    fail = true;
    const again = screen.getByRole("combobox", { name: "Thinking level for new chats" });
    again.focus();
    fireEvent.keyDown(again, { key: "ArrowDown" });
    fireEvent.click(screen.getByRole("option", { name: "High" }));
    expect(
      await screen.findByText("Couldn't save thinking level for new chats. the settings file is read-only"),
    ).toBeTruthy();
  });
});

describe("the words of the keychain notice", () => {
  const notice = (status: React.ComponentProps<typeof KeychainNotice>["status"], api: Partial<Api> = {}) =>
    render(
      <ToastProvider>
        <KeychainNotice api={Object.assign(createMockApi(), api)} status={status} onCatalog={() => undefined} />
      </ToastProvider>,
    );

  it("says nothing while the keychain is fine", () => {
    const { container } = notice({ state: "ok" });
    expect(container.textContent).toBe("");
  });

  it("says it is checking, and after a while that the keychain is locked or not answering", () => {
    vi.useFakeTimers();
    try {
      notice({ state: "checking" });
      expect(screen.getByText("Checking your system keychain for saved keys…")).toBeTruthy();
      act(() => {
        vi.advanceTimersByTime(KEYCHAIN_SLOW_MS + 10);
      });
      expect(
        screen.getByText(
          "Your system keychain is locked or not answering, so Almend can't tell which API keys are saved. If it asked for a password, answer it, then choose Retry.",
        ),
      ).toBeTruthy();
      expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows what the keychain said, and adds why a Retry failed", async () => {
    notice(
      { state: "denied", message: "Almend isn't allowed to use the keychain." },
      {
        checkKeys: async () => {
          throw new Error("still locked");
        },
      },
    );
    expect(screen.getByText("Almend isn't allowed to use the keychain.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Almend isn't allowed to use the keychain. still locked")).toBeTruthy();
  });
});

describe("the words of Settings › Models › Providers", () => {
  const rows = (edit: (c: ModelCatalog) => ModelCatalog = (c) => c) => (c: ModelCatalog) =>
    edit({
      ...c,
      providers: [
        { id: "anthropic", name: "Anthropic", key: "saved", models_error: null, models_listing: false },
        { id: "openai", name: "OpenAI", key: "saved", models_error: "Couldn't list OpenAI's models: timed out.", models_listing: true },
        { id: "gemini", name: "Google Gemini", key: "none", models_error: null, models_listing: false },
        { id: "mistral", name: "Mistral", key: "unknown", models_error: null, models_listing: false },
      ],
      models: [byok("anthropic", "claude"), byok("openai", "gpt-a"), byok("openai", "gpt-b"), byok("openai", "gpt-c")],
    });
  const row = async (name: string) => (await screen.findAllByTestId("provider")).find((r) => r.textContent?.includes(name))!;

  it("explains what a key is and where it is kept, and what the provider sees", async () => {
    openModels("providers", rows());
    const card = await screen.findByTestId("providers");
    expect(within(card).getByRole("heading", { level: 2, name: "Providers" })).toBeTruthy();
    expect(
      within(card).getByText(
        `Bring your own key. Keys are never shown again after you save them. Storage: session only (browser mock). Messages in chats that use a provider's models are sent to that provider under your account with them. ${WEB_SEARCH_SENT}`,
      ),
    ).toBeTruthy();
    expect(within(card).getByRole("button", { name: "Add provider" })).toBeTruthy();
  });

  it("says no provider is set up yet, and offers the free plans", async () => {
    openModels("providers", (c) => ({ ...c, providers: [], models: [] }));
    const card = await screen.findByTestId("providers");
    expect(await within(card).findByText("No providers yet")).toBeTruthy();
    expect(within(card).getByText("Start from a free plan, or add a key for a provider you use.")).toBeTruthy();
    fireEvent.click(within(card).getByRole("button", { name: "Add provider" }));
    const dialog = await screen.findByRole("dialog", { name: "Add provider" });
    expect(
      within(dialog).getByText(
        "Providers with a free plan. You paste your own key; it's saved in your system keychain. Each says what the provider does with what you send, from its own terms.",
      ),
    ).toBeTruthy();
  });

  it("says when the free plans couldn't be loaded", async () => {
    openModels("providers", rows(), {
      freePlanPresets: async () => {
        throw new Error("no connection");
      },
    });
    expect(
      await screen.findByText("Couldn't load the free plans, so what each provider does with your data isn't shown. no connection"),
    ).toBeTruthy();
  });

  it("shows each provider's key, how many models it has, and what is going on with them", async () => {
    openModels("providers", rows());
    const anthropic = await row("Anthropic");
    expect(within(anthropic).getByText("Key saved")).toBeTruthy();
    expect(anthropic.querySelector(".dn-help")?.textContent).toBe("1 model");
    const openai = await row("OpenAI");
    expect(openai.querySelector(".dn-help")?.textContent).toBe("3 models");
    expect(within(openai).getByText("Couldn't list OpenAI's models: timed out.")).toBeTruthy();
    expect(within(openai).getByRole("button", { name: "Retry" })).toBeTruthy();
    expect(within(openai).getByRole("status").textContent).toBe("Listing OpenAI's models…");
    const gemini = await row("Google Gemini");
    expect(within(gemini).getByText("No key")).toBeTruthy();
    await waitFor(() => expect(gemini.querySelector(".dn-help")?.textContent).toBe("Free plan · 0 models"));
    const mistral = await row("Mistral");
    expect(within(mistral).getByText("Can't tell")).toBeTruthy();
    expect(mistral.querySelector("[title]")?.getAttribute("title")).toBe(
      "Can't tell whether a key is saved: see the keychain message above this list.",
    );
  });

  it("names each button for its provider", async () => {
    openModels("providers", rows());
    const names = async (name: string) =>
      [...(await row(name)).querySelectorAll(".compact-icons button")].map((b) => b.getAttribute("aria-label"));
    expect(await names("OpenAI")).toEqual([
      "Replace key for OpenAI",
      "Test OpenAI",
      "Refresh OpenAI's models",
      "Models of OpenAI",
      "Remove key for OpenAI",
    ]);
    await waitFor(async () =>
      expect(await names("Google Gemini")).toEqual(["Set key for Google Gemini", "Data use and terms of Google Gemini"]),
    );
  });

  it("says what a test of the key found, or why it failed", async () => {
    let fail = false;
    openModels("providers", rows(), {
      checkProviderKey: async (id) => {
        if (fail) throw new Error("the key was refused");
        return id === "anthropic" ? 1 : 3;
      },
    });
    fireEvent.click(await within(await row("Anthropic")).findByRole("button", { name: "Test Anthropic" }));
    expect(await screen.findByText("Works: Anthropic lists 1 model.")).toBeTruthy();
    fireEvent.click(within(await row("OpenAI")).getByRole("button", { name: "Test OpenAI" }));
    expect(await screen.findByText("Works: OpenAI lists 3 models.")).toBeTruthy();
    fail = true;
    fireEvent.click(within(await row("OpenAI")).getByRole("button", { name: "Test OpenAI" }));
    expect(await screen.findByText("OpenAI: the key was refused")).toBeTruthy();
  });

  it("says the models are up to date after a refresh, or why they couldn't be refreshed", async () => {
    let fail = false;
    openModels("providers", rows(), {
      refreshProviderModels: async () => {
        if (fail) throw new Error("no answer");
        return rows()(await createMockApi().listModels());
      },
    });
    fireEvent.click(await within(await row("Anthropic")).findByRole("button", { name: "Refresh Anthropic's models" }));
    expect(await screen.findByText("Anthropic's models are up to date.")).toBeTruthy();
    fail = true;
    fireEvent.click(within(await row("Anthropic")).getByRole("button", { name: "Refresh Anthropic's models" }));
    expect(await screen.findByText("Anthropic: no answer")).toBeTruthy();
  });

  it("says a key was removed, with Undo, and that it was restored, or why it wasn't", async () => {
    let failRemove = false;
    let failRestore = false;
    openModels("providers", rows(), {
      deleteProviderKey: async () => {
        if (failRemove) throw new Error("the keychain is locked");
        return rows()(await createMockApi().listModels());
      },
      restoreProviderKey: async () => {
        if (failRestore) throw new Error("nothing to restore");
        return rows()(await createMockApi().listModels());
      },
    });
    fireEvent.click(await within(await row("Anthropic")).findByRole("button", { name: "Remove key for Anthropic" }));
    expect(await screen.findByText("Anthropic key removed")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    expect(await screen.findByText("Anthropic key restored")).toBeTruthy();
    failRemove = true;
    fireEvent.click(await within(await row("OpenAI")).findByRole("button", { name: "Remove key for OpenAI" }));
    expect(await screen.findByText("Couldn't remove the key. the keychain is locked")).toBeTruthy();
    failRemove = false;
    failRestore = true;
    fireEvent.click(await within(await row("OpenAI")).findByRole("button", { name: "Remove key for OpenAI" }));
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    expect(await screen.findByText("nothing to restore")).toBeTruthy();
  });

  it("names each dialog for its provider", async () => {
    openModels("providers", rows());
    const close = async () => {
      fireEvent.click(screen.getByRole("button", { name: "Close" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    };
    fireEvent.click(await within(await row("Anthropic")).findByRole("button", { name: "Replace key for Anthropic" }));
    expect(await screen.findByRole("dialog", { name: "Replace key for Anthropic" })).toBeTruthy();
    await close();
    fireEvent.click(within(await row("Google Gemini")).getByRole("button", { name: "Set key for Google Gemini" }));
    expect(await screen.findByRole("dialog", { name: "Set key for Google Gemini" })).toBeTruthy();
    await close();
    fireEvent.click(within(await row("OpenAI")).getByRole("button", { name: "Models of OpenAI" }));
    expect(await screen.findByRole("dialog", { name: "Models of OpenAI" })).toBeTruthy();
    await close();
    fireEvent.click(await within(await row("Google Gemini")).findByRole("button", { name: "Data use and terms of Google Gemini" }));
    expect(await screen.findByRole("dialog", { name: "Google Gemini: data use and terms" })).toBeTruthy();
  });

  it("says what a provider's terms depend on, and offers them", async () => {
    const openLink = vi.fn(async () => false);
    openModels("providers", rows(), { openLink });
    fireEvent.click(await within(await row("Google Gemini")).findByRole("button", { name: "Data use and terms of Google Gemini" }));
    const dialog = await screen.findByRole("dialog", { name: "Google Gemini: data use and terms" });
    expect(await within(dialog).findByText("Depends on your region")).toBeTruthy();
    expect(
      within(dialog).getByText("Used for training and read by people, unless you're in the EEA, Switzerland or the UK."),
    ).toBeTruthy();
    const terms = within(dialog).getByRole("button", { name: "Google Gemini's terms (opens in your browser)" });
    expect(terms.textContent).toBe("Their terms");
    fireEvent.click(terms);
    expect(openLink).toHaveBeenCalledTimes(1);
  });

  it("says what each key field is for, and what is wrong when the key is empty or the region unsaid", async () => {
    openModels("providers", rows());
    const close = async () => {
      fireEvent.click(screen.getByRole("button", { name: "Close" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    };
    fireEvent.click(await within(await row("Anthropic")).findByRole("button", { name: "Replace key for Anthropic" }));
    let dialog = await screen.findByRole("dialog", { name: "Replace key for Anthropic" });
    const form = within(dialog).getByRole("form", { name: "Anthropic API key" });
    expect((within(form).getByLabelText("Anthropic") as HTMLInputElement).placeholder).toBe("Paste a new key to replace it");
    expect(within(form).getByText("Key saved.")).toBeTruthy();
    fireEvent.click(within(form).getByRole("button", { name: "Save key" }));
    expect(await within(form).findByText("Paste the key first.")).toBeTruthy();
    await close();

    fireEvent.click(within(await row("Google Gemini")).getByRole("button", { name: "Set key for Google Gemini" }));
    dialog = await screen.findByRole("dialog", { name: "Set key for Google Gemini" });
    const gemini = within(dialog).getByRole("form", { name: "Google Gemini API key" });
    expect((within(gemini).getByLabelText("Google Gemini") as HTMLInputElement).placeholder).toBe("Paste API key");
    expect(within(gemini).getByText("No key yet.")).toBeTruthy();
    fireEvent.change(within(gemini).getByLabelText("Google Gemini"), { target: { value: "AIza-test" } });
    fireEvent.click(within(gemini).getByRole("button", { name: "Save key" }));
    expect(await within(gemini).findByText("Say where you are first.")).toBeTruthy();
    await close();

    fireEvent.click(within(await row("Mistral")).getByRole("button", { name: "Set key for Mistral" }));
    dialog = await screen.findByRole("dialog", { name: "Set key for Mistral" });
    expect(
      within(dialog).getByText("Can't tell whether a key is saved: see the keychain message on the Providers page."),
    ).toBeTruthy();
  });

  it("asks once more before saving a Gemini key where the region means people may read the chats", async () => {
    const setProviderKey = vi.fn(async () => rows()(await createMockApi().listModels()));
    openModels("providers", rows(), { setProviderKey });
    fireEvent.click(await within(await row("Google Gemini")).findByRole("button", { name: "Set key for Google Gemini" }));
    const dialog = await screen.findByRole("dialog", { name: "Set key for Google Gemini" });
    const form = within(dialog).getByRole("form", { name: "Google Gemini API key" });
    fireEvent.change(within(form).getByLabelText("Google Gemini"), { target: { value: "AIza-test" } });
    fireEvent.click(await within(form).findByLabelText(/Elsewhere/));
    fireEvent.click(within(form).getByRole("button", { name: "Save key" }));
    expect(await within(form).findByRole("button", { name: "Use it anyway" })).toBeTruthy();
    fireEvent.click(within(form).getByRole("button", { name: "Back" }));
    expect(within(form).getByRole("button", { name: "Save key" })).toBeTruthy();
    fireEvent.click(within(form).getByRole("button", { name: "Save key" }));
    fireEvent.click(await within(form).findByRole("button", { name: "Use it anyway" }));
    expect(await screen.findByText("Google Gemini key saved")).toBeTruthy();
    expect(setProviderKey).toHaveBeenCalledTimes(1);
  });
});
