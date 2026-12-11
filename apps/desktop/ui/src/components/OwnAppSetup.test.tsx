import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { ConnectEntryView, ConnectView, OwnAppInput } from "../ipc/types";
import { ConnectCard } from "./Connect";
import { clientIdProblem, stepFor } from "./OwnAppSetup";
import { TooltipProvider } from "./primitives";

afterEach(cleanup);

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;
Element.prototype.scrollIntoView ??= () => {};

const gmail = (over: Partial<ConnectEntryView> = {}): ConnectEntryView => ({
  id: "gmail",
  service: "Gmail",
  vendor: "Google",
  summary: "Search and read your mail (read only)",
  url: "https://gmailmcp.googleapis.com/mcp/v1",
  scopes: ["https://www.googleapis.com/auth/gmail.readonly"],
  terms_url: "https://developers.google.com/terms",
  data: "Goes between Google and this app",
  review_date: "2026-11-29",
  review_source: "https://developers.google.com/workspace/guides/configure-mcp-servers",
  reviewed: true,
  offered: true,
  sign_in: "google",
  own_app_ready: false,
  server_id: null,
  node_ok: false,
  ...over,
});

const GOOD = "1234567890-abc123.apps.googleusercontent.com";

function fake(entry: ConnectEntryView, signInError: string | null = null) {
  let current: ConnectView = { entries: [entry] };
  const calls: [string, unknown][] = [];
  const api = {
    connectCatalogue: async () => current,
    connectOwnApp: async (id: string, app: OwnAppInput | null) => {
      calls.push(["own", { id, app }]);
      current = { entries: current.entries.map((e) => (e.id === id ? { ...e, server_id: id } : e)) };
      return current;
    },
    signInMcpServer: async (id: string) => {
      calls.push(["signin", id]);
      if (signInError !== null) throw { code: "sign_in", message: signInError };
      return null;
    },
    openLink: async (url: string) => (calls.push(["open", url]), true),
  } as unknown as Api;
  return { api, calls };
}

const ui = (api: Api) =>
  render(
    <TooltipProvider>
      <ConnectCard api={api} live={[]} version={0} onChanged={() => {}} />
    </TooltipProvider>,
  );

async function openSetup() {
  fireEvent.click(await screen.findByRole("button", { name: "Use your own Google app for Gmail" }));
  return screen.findByTestId("own-app-setup");
}

describe("OwnAppSetup (#478)", () => {
  it("shows the row's own-app action and the steps, with In production and the one warning", async () => {
    const { api, calls } = fake(gmail());
    ui(api);
    const row = await screen.findByTestId("connect-row");
    expect(within(row).getByText(/Uses your own Google app/)).toBeTruthy();
    const dialog = await openSetup();
    expect(within(dialog).getByText("Connect Gmail with your own Google app")).toBeTruthy();
    expect(within(dialog).getByText("In production")).toBeTruthy();
    expect(within(dialog).queryByText(/Personal/)).toBeNull();
    expect(within(dialog).getByText(/Google hasn't verified this app/)).toBeTruthy();
    expect(within(dialog).getByText("https://www.googleapis.com/auth/gmail.readonly")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Open the Google Cloud console (opens in your browser)" }));
    await waitFor(() => expect(calls).toContainEqual(["open", "https://console.cloud.google.com/projectcreate"]));
  });

  it("checks the client ID and needs the secret before signing in", async () => {
    const { api, calls } = fake(gmail());
    ui(api);
    const dialog = await openSetup();
    const signIn = within(dialog).getByRole("button", { name: "Sign in with Google" }) as HTMLButtonElement;
    expect(signIn.disabled).toBe(true);
    expect(within(dialog).getByText("Paste the client ID first.")).toBeTruthy();

    fireEvent.change(within(dialog).getByLabelText("Client ID"), { target: { value: "1234.example.com" } });
    expect(within(dialog).getByText(/doesn't look like a Google client ID/)).toBeTruthy();
    expect(signIn.disabled).toBe(true);

    fireEvent.change(within(dialog).getByLabelText("Client ID"), { target: { value: ` ${GOOD} ` } });
    expect(within(dialog).getByText("Paste the client secret too.")).toBeTruthy();
    const secret = within(dialog).getByLabelText("Google client secret, hidden") as HTMLInputElement;
    expect(secret.type).toBe("password");
    fireEvent.change(secret, { target: { value: "GOCSPX-x" } });
    expect(signIn.disabled).toBe(false);

    fireEvent.click(signIn);
    await waitFor(() =>
      expect(calls).toEqual([
        ["own", { id: "gmail", app: { client_id: GOOD, client_secret: "GOCSPX-x" } }],
        ["signin", "gmail"],
      ]),
    );
    await waitFor(() => expect(screen.queryByTestId("own-app-setup")).toBeNull());
  });

  it("says what failed and goes to the step that fixes it", async () => {
    const { api } = fake(
      gmail(),
      "The service didn't accept the app's client id or secret. Check both, and that the client is a Desktop app (for Google, marked for an AI-powered agent).",
    );
    ui(api);
    const dialog = await openSetup();
    fireEvent.change(within(dialog).getByLabelText("Client ID"), { target: { value: GOOD } });
    fireEvent.change(within(dialog).getByLabelText("Google client secret, hidden"), { target: { value: "s" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Sign in with Google" }));
    const go = await within(dialog).findByRole("button", { name: "Go to step 4" });
    fireEvent.click(go);
    expect(document.activeElement?.textContent).toBe("Create a client");
    expect(screen.getByTestId("own-app-setup")).toBeTruthy();
  });

  it("uses the app already set up for another Google service", async () => {
    const { api, calls } = fake(gmail({ id: "google-calendar", service: "Google Calendar", own_app_ready: true }));
    ui(api);
    fireEvent.click(await screen.findByRole("button", { name: "Use your own Google app for Google Calendar" }));
    const dialog = await screen.findByTestId("own-app-setup");
    expect(within(dialog).queryByLabelText("Client ID")).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Use the Google app you set up" }));
    await waitFor(() => expect(calls[0]).toEqual(["own", { id: "google-calendar", app: null }]));
  });

  it("checks client IDs like the app and maps failures to steps", () => {
    expect(clientIdProblem("google", GOOD)).toBeNull();
    expect(clientIdProblem("google", "1-A.apps.googleusercontent.com")).not.toBeNull();
    expect(clientIdProblem("microsoft", "0123abcd-0000-4000-8000-00000000abcd")).toBeNull();
    expect(clientIdProblem("microsoft", "nope")).not.toBeNull();
    expect(stepFor("google", "The service didn't accept the permissions asked for.")).toBe(5);
    expect(stepFor("microsoft", "The app's redirect address isn't allowed")).toBe(2);
    expect(stepFor("google", "Your organisation's admin doesn't allow this app.")).toBeNull();
  });
});
