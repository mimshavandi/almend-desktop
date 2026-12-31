import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type {
  AddonConsentRequest,
  AddonPermission,
  AddonPermissionView,
  ConnectEntryView,
  McpServerStatus,
  NodeKept,
  NodeShown,
} from "../ipc/types";
import { AddonConsent } from "./AddonConsent";
import { ConnectCard } from "./Connect";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

// Every word of two consent surfaces, pinned as it reads today: what an add-on may do (on this
// computer and on a Node), and what a person is told about a service before connecting it. The
// words must not change when the text moves into a catalogue.

afterEach(cleanup);

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

/** An element's text with runs of white space as one space. */
const text = (el: Element | null | undefined) => (el?.textContent ?? "").replace(/\s+/g, " ").trim();

// ─── What an add-on may do ───────────────────────────────────────────────────────────────────

const ALL: AddonPermission[] = ["models", "jobs", "network", "notify", "tools.call", "knowledge.search", "memory", "chats.read"];
const perm = (permission: AddonPermission): AddonPermissionView => ({
  permission,
  asked: false,
  allowed: false,
  tools: permission === "tools.call" ? ["web_search", "read_file"] : [],
  hosts: permission === "network" ? ["api.northwind.example", "cdn.northwind.example"] : [],
});
const request = (over: Partial<AddonConsentRequest> = {}): AddonConsentRequest => ({
  id: "notes",
  name: "Notes",
  version: "1.2.0",
  first: true,
  permissions: [perm("notify")],
  ...over,
});
const SHOWN: NodeShown = { manifest_sha256: "m", version: "1.2.0", requests: [] };

function consent(
  props: { request?: AddonConsentRequest; node?: string; kept?: NodeKept[] } = {},
  over: Partial<Record<keyof Api, unknown>> = {},
) {
  const api = {
    listProjects: async () => [],
    addonConsent: async () => null,
    nodeAddonConsent: async () => null,
    addonSetOriginGrant: async () => null,
    ...over,
  } as unknown as Api;
  render(
    <TooltipProvider>
      <ToastProvider>
        <AddonConsent
          api={api}
          request={props.request ?? request()}
          onDone={() => {}}
          {...(props.node !== undefined ? { node: props.node, shown: SHOWN } : {})}
          {...(props.kept !== undefined ? { kept: props.kept } : {})}
        />
      </ToastProvider>
    </TooltipProvider>,
  );
  return screen.getByTestId("addon-consent");
}

/** The dialog's two answers, in the order shown. */
const answers = (d: HTMLElement) => [...d.querySelectorAll(".dn-dialog-actions button")].map(text);
/** Each choice as [its label, the help under it], in the order shown. */
const choices = (d: HTMLElement) =>
  [...d.querySelectorAll(".addon-check-item")].map((li) => [text(li.querySelector("label")), text(li.querySelector(".addon-check-more > .dn-help"))]);

describe("What an add-on may do: the words", () => {
  it("on this computer, first time: the question, what choosing means, and the two answers", () => {
    const d = consent();
    expect(within(d).getByRole("heading", { level: 2 }).textContent).toBe("What may Notes do?");
    expect(
      within(d).getByText(
        "Notes is built into this copy of Almend. Choose what it may use. You can change this later in Settings › Add-ons.",
      ),
    ).toBeTruthy();
    expect(answers(d)).toEqual(["Not now", "Allow selected"]);
  });

  it("on this computer, a new version asking for more: what stays, and what is asked", () => {
    const d = consent({ request: request({ first: false }) });
    expect(within(d).getByRole("heading", { level: 2 }).textContent).toBe("Notes 1.2.0 asks for more");
    expect(within(d).getByText("What you allowed before stays as it is. Choose whether it may also use this.")).toBeTruthy();
    expect(answers(d)).toEqual(["Not now", "Allow selected"]);
  });

  it("on a Node: where it runs, that this computer signs the choice and the Node checks it", () => {
    const d = consent({ node: "Home server" });
    expect(within(d).getByRole("heading", { level: 2 }).textContent).toBe("What may Notes do on Home server?");
    expect(
      within(d).getByText(
        "Notes runs on Home server, also while this computer is off. Choose what it may use there. This computer signs your choice, and Home server checks it.",
      ),
    ).toBeTruthy();
    expect(answers(d)).toEqual(["Not now", "Allow on Home server"]);
    cleanup();
    const more = consent({ node: "Home server", request: request({ first: false }) });
    expect(within(more).getByRole("heading", { level: 2 }).textContent).toBe("Notes 1.2.0 on Home server asks for more");
  });

  it("every permission: its name and exactly what it reads or does, in the fixed order, none ticked", () => {
    const d = consent({ request: request({ permissions: ALL.map(perm) }) });
    expect(choices(d)).toEqual([
      ["Read your chats", "Its messages and titles, in the chats you choose."],
      ["Remember things between chats", "You can see and delete everything it remembers in Settings › Add-ons."],
      ["Search your project files", "Only in the projects you choose."],
      ["Use other tools", "These tools, which still ask you before they change anything: web_search, read_file"],
      ["Show notifications", "Through your system's notifications."],
      [
        "Send data to the internet",
        "Only to api.northwind.example, cdn.northwind.example. What it sends there leaves this computer, and Delete all local data can't remove it.",
      ],
      ["Run background jobs", "Each job stays off until you turn it on. Jobs never approve anything on their own."],
      [
        "Use your models",
        "Can use your Chat and Background models. It may send what it reads to them. With “Local models only” on, it uses only models on this computer.",
      ],
    ]);
    expect([...d.querySelectorAll<HTMLInputElement>(".addon-check-item input")].some((i) => i.checked)).toBe(false);
    expect(within(d).queryByText(/Allow all/i)).toBeNull();
  });

  it("on a Node the same help names the Node where it said this computer", () => {
    const d = consent({ node: "Home server", request: request({ permissions: [perm("models")] }) });
    expect(choices(d)).toEqual([
      [
        "Use your models",
        "Can use your Chat and Background models. It may send what it reads to them. With “Local models only” on, it uses only models on Home server.",
      ],
    ]);
  });

  it("reading chats and searching files ask which ones, and say when there are no projects", async () => {
    const d = consent({ request: request({ permissions: [perm("chats.read"), perm("knowledge.search")] }) });
    fireEvent.click(within(d).getByLabelText("Read your chats"));
    fireEvent.click(within(d).getByLabelText("Search your project files"));
    expect(await within(d).findAllByText("You have no projects yet.")).toHaveLength(2);
    expect(within(d).getByRole("combobox").textContent).toBe("Chats in chosen projects");
    cleanup();
    const withProjects = consent(
      { request: request({ permissions: [perm("chats.read"), perm("knowledge.search")] }) },
      { listProjects: async () => [{ id: "p1", name: "Research" }] },
    );
    fireEvent.click(within(withProjects).getByLabelText("Read your chats"));
    fireEvent.click(within(withProjects).getByLabelText("Search your project files"));
    await within(withProjects).findAllByLabelText("Research");
    expect([...withProjects.querySelectorAll("legend")].map(text)).toEqual(["Projects whose chats it may read", "Projects it may search"]);
  });

  it("a service's content: what the add-on can read, what happens to what it keeps, and the note", () => {
    const origins = [{ origin: "mcp:mail", service: "Mail", granted: false, note: "Removed from Home server." }];
    expect(choices(consent({ request: request({ permissions: [], origins }) }))).toEqual([
      [
        "Read what Mail returns",
        "Notes can read what Mail's tools return and what came from Mail in your chats. What it keeps from it follows Google's rules: it's removed after 30 days, and when you disconnect Mail or take this away. It goes to a cloud model only if you've allowed that for Mail. Removed from Home server.",
      ],
    ]);
    cleanup();
    expect(choices(consent({ node: "Home server", request: request({ permissions: [], origins: [{ ...origins[0]!, note: null }] }) }))).toEqual([
      [
        "Read what Mail returns on Home server",
        "Notes can read what Mail's tools return when its jobs on Home server use them. Each call still asks you first. What it keeps from it is removed when you take this away or disconnect Mail from Home server.",
      ],
    ]);
  });

  it("what another computer already allowed on the Node is listed with where it came from", () => {
    const kept: NodeKept[] = [
      { permission: "network", request_sha256: "k1", from: "MacBook Air", scope: "Chats in Research", tools: ["web_search"], hosts: ["api.northwind.example"] },
      { permission: "notify", request_sha256: "k2", from: "MacBook Air", scope: "", tools: [], hosts: [] },
    ];
    const d = consent({ node: "Home server", kept, request: request({ permissions: [] }) });
    expect(choices(d)).toEqual([
      ["Send data to the internet", "Allowed from MacBook Air. Chats in Research. api.northwind.example. web_search"],
      ["Show notifications", "Allowed from MacBook Air"],
    ]);
    expect([...d.querySelectorAll<HTMLInputElement>(".addon-check-item input")].every((i) => i.checked)).toBe(true);
  });

  it("allowing nothing says the add-on runs without extra permissions", async () => {
    fireEvent.click(within(consent()).getByRole("button", { name: "Allow selected" }));
    expect(await screen.findByText("Notes runs without extra permissions.")).toBeTruthy();
    cleanup();
    fireEvent.click(within(consent({ node: "Home server" })).getByRole("button", { name: "Allow on Home server" }));
    expect(await screen.findByText("Notes runs on Home server without extra permissions.")).toBeTruthy();
  });

  it("a choice that can't be saved here says so and that it can be tried again", async () => {
    const d = consent({}, { addonConsent: async () => Promise.reject({ code: "io", message: "The disk is full." }) });
    fireEvent.click(within(d).getByRole("button", { name: "Allow selected" }));
    expect((await within(d).findByRole("alert")).textContent).toBe("Couldn't save your choices. Try again. The disk is full.");
  });

  it.each([
    ["node_unreachable", "Couldn't reach Home server. Nothing was allowed. Your choices are still here."],
    ["node_relay", "The Node's own sentence."],
    ["node_unconfirmed", "The Node's own sentence."],
    ["node_changed", "The Node's own sentence."],
    ["node_refused", "Home server refused it: The Node's own sentence."],
    ["other", "Couldn't send your choices to Home server. Nothing was allowed. The Node's own sentence."],
  ])("a choice the Node didn't take (%s) says what happened and what was allowed", async (code, sentence) => {
    const d = consent(
      { node: "Home server" },
      { nodeAddonConsent: async () => Promise.reject({ code, message: "The Node's own sentence." }) },
    );
    fireEvent.click(within(d).getByRole("button", { name: "Allow on Home server" }));
    expect((await within(d).findByRole("alert")).textContent).toBe(sentence);
  });

  it("projects that can't be loaded say so", async () => {
    const d = consent(
      { request: request({ permissions: [perm("chats.read")] }) },
      { listProjects: async () => Promise.reject({ code: "io", message: "The database is busy." }) },
    );
    expect((await within(d).findByRole("alert")).textContent).toBe("Couldn't load your projects. The database is busy.");
  });
});

// ─── Connecting a service ────────────────────────────────────────────────────────────────────

const entry = (over: Partial<ConnectEntryView> = {}): ConnectEntryView => ({
  id: "northwind",
  service: "Northwind Issues",
  vendor: "Northwind",
  summary: "Read and create issues and comments",
  url: "https://mcp.northwind.example/mcp",
  scopes: ["read", "write"],
  terms_url: "https://northwind.example/terms",
  data: "Goes between Northwind and this app; Almend's servers never see it.",
  review_date: "2026-11-26",
  review_source: "https://northwind.example/docs/mcp",
  reviewed: true,
  offered: true,
  sign_in: "oauth",
  own_app_ready: false,
  server_id: null,
  node_ok: true,
  ...over,
});

const live = (state: McpServerStatus["state"], message: string | null = null): McpServerStatus => ({
  server_id: "northwind",
  name: "Northwind Issues",
  state,
  message,
  tools: 0,
  review: 0,
  revision: 0,
});

function card(e: ConnectEntryView, status: McpServerStatus[] = [], over: Partial<Record<keyof Api, unknown>> = {}) {
  const api = {
    connectCatalogue: async () => ({ entries: [e] }),
    connectService: async () => ({ entries: [{ ...e, server_id: e.id }] }),
    signInMcpServer: () => new Promise<null>(() => {}),
    ...over,
  } as unknown as Api;
  return render(
    <TooltipProvider>
      <ConnectCard api={api} live={status} version={0} onChanged={() => {}} />
    </TooltipProvider>,
  );
}
/** The row's lines under the service's name, and its buttons as [text, accessible name]. */
const rowText = (row: HTMLElement) => ({
  lines: [...row.querySelectorAll(".row-main > *")].map(text),
  buttons: [...row.querySelectorAll("button")].map((b) => [text(b), b.getAttribute("aria-label")]),
});

describe("Connecting a service: the words before sign-in", () => {
  it("the card says what these services are, and each row who runs it, how it signs in and when it was reviewed", async () => {
    card(entry());
    const row = await screen.findByTestId("connect-row");
    const head = screen.getByTestId("connect-card");
    expect(within(head).getByRole("heading", { level: 2 }).textContent).toBe("Connect");
    expect(text(head.querySelector("h2 + p"))).toBe(
      "Services that run their own tool server, reviewed by Almend. Connecting adds it to your tool servers.",
    );
    expect(rowText(row)).toEqual({
      lines: ["Northwind Issues", "Read and create issues and comments", "Run by Northwind · Sign in with Northwind · Reviewed 26 Nov 2026"],
      buttons: [
        ["Details", "Details for Northwind Issues"],
        ["Connect", "Connect Northwind Issues"],
      ],
    });
  });

  it.each([
    ["google", "Google"],
    ["microsoft", "Microsoft"],
  ] as const)("a service that needs the person's own %s app says so in place of the sign-in", async (sign_in, app) => {
    card(entry({ sign_in }));
    const row = await screen.findByTestId("connect-row");
    expect(rowText(row).lines[2]).toBe(`Run by Northwind · Uses your own ${app} app · Reviewed 26 Nov 2026`);
    expect(rowText(row).buttons[1]).toEqual([`Set up ${app} app`, `Set up ${app} app for Northwind Issues`]);
  });

  it("Details: the server, the sign-in, where the data goes, what is asked for, approvals, terms and the review", async () => {
    card(entry());
    fireEvent.click(await screen.findByRole("button", { name: "Details for Northwind Issues" }));
    const dl = document.querySelector("dl.connect-details")!;
    const terms = [...dl.querySelectorAll("dt")].map(text);
    const says = [...dl.querySelectorAll("dd")].map(text);
    expect(terms.map((t, i) => [t, says[i]])).toEqual([
      ["Server", "https://mcp.northwind.example/mcp"],
      ["Sign-in", "In your browser, with Northwind. Almend holds no secret for this server."],
      // The catalogue entry's own sentence, shown whole and unchanged.
      ["Your data", "Goes between Northwind and this app; Almend's servers never see it."],
      ["Asks for", "read · write"],
      [
        "Approvals",
        "Reads ask once per chat; anything that creates, changes or deletes asks every time. You can change each tool after connecting.",
      ],
      ["Terms", "Northwind's terms"],
      ["Reviewed", "26 Nov 2026, from Northwind's page"],
    ]);
  });

  it("Details for a service that lists nothing it asks for says the service asks at sign-in", async () => {
    card(entry({ scopes: [] }));
    fireEvent.click(await screen.findByRole("button", { name: "Details for Northwind Issues" }));
    const dl = document.querySelector("dl.connect-details")!;
    expect(text(dl.querySelectorAll("dd")[3])).toBe("What Northwind asks for when you sign in");
  });

  it("while signing in: where to finish it, and the way out", async () => {
    card(entry());
    fireEvent.click(await screen.findByRole("button", { name: "Connect Northwind Issues" }));
    await screen.findByRole("button", { name: "Cancel connecting Northwind Issues" });
    expect(rowText(screen.getByTestId("connect-row"))).toEqual({
      lines: ["Northwind Issues", "Read and create issues and comments", "Finish signing in to Northwind in your browser."],
      buttons: [
        ["Cancel", "Cancel connecting Northwind Issues"],
        ["Connecting…", "Connecting Northwind Issues"],
      ],
    });
  });

  it("a server that is connecting, needs sign-in, is connected or stopped says so in these words", async () => {
    const added = entry({ server_id: "northwind" });
    const meta = "Run by Northwind · Sign in with Northwind · Reviewed 26 Nov 2026";
    const shown = async () => rowText(await screen.findByTestId("connect-row"));

    card(added, [live("connecting")]);
    expect((await shown()).lines[2]).toBe("Connecting to Northwind…");
    cleanup();

    card(added, [live("needs_auth")]);
    const needs = await screen.findByTestId("connect-row");
    expect(text(needs.querySelector(".dn-badge"))).toBe("Needs sign-in");
    expect(rowText(needs)).toEqual({
      lines: ["Northwind Issues", "Read and create issues and comments", meta],
      buttons: [["Sign in", "Sign in to Northwind Issues"]],
    });
    cleanup();

    card(added, [live("connected")]);
    const on = await screen.findByTestId("connect-row");
    expect(text(on.querySelector(".dn-badge"))).toBe("Connected");
    expect(rowText(on).buttons).toEqual([["Show in Tools", "Show Northwind Issues in tool servers"]]);
    cleanup();

    card(added, [live("failed")]);
    expect(await shown()).toEqual({
      lines: ["Northwind Issues", "Read and create issues and comments", "Northwind Issues stopped."],
      buttons: [["Try again", "Try connecting Northwind Issues again"]],
    });
    cleanup();

    card(added);
    expect(text((await screen.findByTestId("connect-row")).querySelector(".dn-badge"))).toBe("Added");
  });

  it("a server no longer reviewed says it keeps working and can be removed", async () => {
    card(entry({ reviewed: false, server_id: "northwind" }));
    expect(rowText(await screen.findByTestId("connect-row"))).toEqual({
      lines: [
        "Northwind Issues No longer reviewed",
        "Almend no longer reviews this server. It keeps working; remove it if you'd rather not use it.",
      ],
      buttons: [
        ["Show in Tools", "Show Northwind Issues in tool servers"],
        ["Remove", "Remove Northwind Issues"],
      ],
    });
  });

  it("a list that can't be checked says so and that added servers keep working", async () => {
    card(entry(), [], {
      connectCatalogue: async () => Promise.reject({ code: "catalogue_unchecked", message: "The list of services couldn't be checked." }),
    });
    expect((await screen.findByRole("alert")).textContent).toBe(
      "The list of services couldn't be checked. Servers you already added keep working under Tool servers.",
    );
  });
});
