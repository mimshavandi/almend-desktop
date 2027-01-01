import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { NodeLicence, NodeOverview, PlanView } from "../ipc/types";
import { PlanSettings, resetPlanAutoCheck, usePlanReminder } from "./PlanSettings";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);
// Each test opens Plan afresh: the once-a-minute limit on automatic checks starts over.
beforeEach(resetPlanAutoCheck);

// Purchases are closed for now (#2006). These tests keep them open, except the block that says.
const buy = vi.hoisted(() => ({ open: true }));
vi.mock("../plan", async (actual) => ({
  ...(await actual<typeof import("../plan")>()),
  get BUY_OPEN() {
    return buy.open;
  },
}));

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

const DAY = 86_400;
const now = () => Math.floor(Date.now() / 1000);
/** "12 March 2027", as the renewal row writes it. */
const longDate = (s: number) => new Date(s * 1000).toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric" });

const free: PlanView = { node: { role: "not_active" }, subscription: null, from_service: false, waiting_for_payment: false, reminders_shown: [] };
const noNode: NodeOverview = {
  paired: null,
  this_computer: "Desk",
  online: false,
  status: null,
  devices: [],
  problem: null,
  sync: { state: "off", last_synced_at: null, failures: 0, error: null, applied: 0 },
};

function active(licence: NodeLicence, over: Partial<PlanView> = {}): PlanView {
  return { ...free, node: { role: "active", licence, network: false }, ...over };
}

function fakeApi(view: PlanView, over: Partial<Api> = {}) {
  const calls: unknown[][] = [];
  const api = {
    planView: async () => view,
    nodeOverview: async () => noNode,
    openTrustedLink: async (url: string) => {
      calls.push(["open", url]);
      return true;
    },
    planSendCode: async (email: string, restore: boolean) => {
      calls.push(["code", email, restore]);
      return null;
    },
    planStartTrial: async (email: string, code: string) => {
      calls.push(["trial", email, code]);
      view = active({ state: "valid", kind: "trial", licensee: email, expires_at: now() + 14 * DAY });
      return view;
    },
    planBuy: async () => {
      calls.push(["buy"]);
      view = { ...view, waiting_for_payment: true };
      return "https://almend.ai/buy?claim=c1";
    },
    planCheckPayment: async () => false,
    planCancelPayment: async () => {
      calls.push(["cancel"]);
      view = { ...view, waiting_for_payment: false };
      return false;
    },
    planOpenSubscriptionPage: async () => {
      calls.push(["portal"]);
      return null;
    },
    planRefresh: async () => {
      calls.push(["refresh"]);
      return view;
    },
    planReminderShown: async (key: string) => {
      calls.push(["shown", key]);
      return null;
    },
    ...over,
  } as unknown as Api;
  return { api, calls };
}

function show(api: Api) {
  return render(
    <TooltipProvider>
      <ToastProvider>
        <PlanSettings api={api} />
      </ToastProvider>
    </TooltipProvider>,
  );
}

describe("Settings › Plan (#1486)", () => {
  it("Free: what Pro includes, and the trial as the one primary action", async () => {
    const { api } = fakeApi(free);
    show(api);
    expect(await screen.findByText("Pro includes")).toBeTruthy();
    expect(screen.getByText("Free")).toBeTruthy();
    const trial = screen.getByRole("button", { name: "Start 14-day trial" });
    expect(trial.className).toContain("dn-btn-primary");
    expect(screen.getByRole("button", { name: "Upgrade to Pro, opens your browser" }).className).toContain("dn-btn-secondary");
    expect(screen.getByRole("button", { name: "Enter a licence" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Restore a purchase" })).toBeTruthy();
  });

  it("starts the trial with an emailed code", async () => {
    const { api, calls } = fakeApi(free);
    show(api);
    fireEvent.click(await screen.findByRole("button", { name: "Start 14-day trial" }));
    fireEvent.change(screen.getByLabelText("Email"), { target: { value: "not an email" } });
    fireEvent.click(screen.getByRole("button", { name: "Send code" }));
    expect(await screen.findByText("Enter an email address, like jo@example.com.")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Email"), { target: { value: " jo@example.com " } });
    fireEvent.click(screen.getByRole("button", { name: "Send code" }));
    expect(await screen.findByRole("heading", { name: "Check your email" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /Send again in \d+ s/ })).toHaveProperty("disabled", true);
    fireEvent.change(screen.getByLabelText("Code"), { target: { value: "12a345678" } });
    expect((screen.getByLabelText("Code") as HTMLInputElement).value).toBe("12345678");
    fireEvent.click(screen.getByRole("button", { name: "Start trial" }));
    expect(await screen.findByText("Pro trial, 14 days left.")).toBeTruthy();
    expect(calls).toContainEqual(["code", "jo@example.com", false]);
    expect(calls).toContainEqual(["trial", "jo@example.com", "12345678"]);
  });

  it("an email that had a trial is offered Restore a purchase", async () => {
    const { api } = fakeApi(free, {
      planStartTrial: async () => {
        throw { code: "plan_already_had_trial", message: "This email has already had a trial." };
      },
    } as Partial<Api>);
    show(api);
    fireEvent.click(await screen.findByRole("button", { name: "Start 14-day trial" }));
    fireEvent.change(screen.getByLabelText("Email"), { target: { value: "jo@example.com" } });
    fireEvent.click(screen.getByRole("button", { name: "Send code" }));
    fireEvent.change(await screen.findByLabelText("Code"), { target: { value: "12345678" } });
    fireEvent.click(screen.getByRole("button", { name: "Start trial" }));
    expect(await screen.findByText(/This email has already had a trial. To keep using Almend Pro/)).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Restore a purchase" }).at(-1)!);
    expect(await screen.findByRole("heading", { name: "Restore a purchase" })).toBeTruthy();
  });

  it("a trial in its last days warns in the badge", async () => {
    const { api } = fakeApi(active({ state: "valid", kind: "trial", licensee: "jo@example.com", expires_at: now() + 2 * DAY - 60 }));
    show(api);
    expect(await screen.findByText("Trial ends in 2 days")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Upgrade to Pro, opens your browser" }).className).toContain("dn-btn-primary");
  });

  it("after the trial: Free, paused, nothing deleted, and no second trial", async () => {
    const { api } = fakeApi(active({ state: "ended", kind: "trial", licensee: "jo@example.com", ended_at: now() - DAY }));
    show(api);
    expect(await screen.findByText(/Your Node and sync are paused. Nothing was deleted/)).toBeTruthy();
    expect(screen.getAllByText("Paused")).toHaveLength(2);
    expect(screen.queryByRole("button", { name: "Start 14-day trial" })).toBeNull();
  });

  it("a paid licence ended offers Renew", async () => {
    const { api } = fakeApi(active({ state: "ended", kind: "pro", licensee: "jo@example.com", ended_at: now() - DAY }));
    show(api);
    expect(await screen.findByRole("button", { name: "Renew Pro, opens your browser" })).toBeTruthy();
  });

  it("buying opens the checkout in the browser and waits; Cancel stops waiting", async () => {
    const { api, calls } = fakeApi(free);
    show(api);
    fireEvent.click(await screen.findByRole("button", { name: "Upgrade to Pro, opens your browser" }));
    expect(await screen.findByText("Finish in your browser. This page updates by itself when the payment is done.")).toBeTruthy();
    expect(calls).toContainEqual(["open", "https://almend.ai/buy?claim=c1"]);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(calls).toContainEqual(["cancel"]));
    await waitFor(() => expect(screen.queryByText(/Finish in your browser/)).toBeNull());
  });

  it("a purchase still waiting from before is asked about with Check now", async () => {
    const { api } = fakeApi({ ...free, waiting_for_payment: true });
    show(api);
    expect(await screen.findByText(/Still waiting for the payment/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Check now" })).toBeTruthy();
  });

  it("while a purchase waits, Get is off and Check now says when it isn't there yet", async () => {
    let asked = 0;
    const { api } = fakeApi({ ...free, waiting_for_payment: true }, {
      planCheckPayment: async () => {
        asked += 1;
        return false;
      },
    } as Partial<Api>);
    show(api);
    expect(await screen.findByText(/Still waiting for the payment/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Upgrade to Pro, opens your browser" })).toHaveProperty("disabled", true);
    fireEvent.click(screen.getByRole("button", { name: "Check now" }));
    expect(await screen.findByText(/Not there yet/)).toBeTruthy();
    // Once when the screen opened, once for Check now.
    expect(asked).toBe(2);
  });

  it("an expired checkout says so and stops waiting, as soon as the screen opens", async () => {
    let view: PlanView = { ...free, waiting_for_payment: true };
    const { api } = fakeApi(view, {
      planView: async () => view,
      planCheckPayment: async () => {
        view = { ...view, waiting_for_payment: false };
        throw { code: "plan_claim_expired", message: "That checkout expired, and nothing was bought with it." };
      },
    } as Partial<Api>);
    show(api);
    expect(await screen.findByText(/That checkout expired/)).toBeTruthy();
    await waitFor(() => expect(screen.queryByText(/Still waiting for the payment/)).toBeNull());
  });

  it("a subscription that renews: facts and Manage subscription", async () => {
    const end = now() + 300 * DAY;
    const { api, calls } = fakeApi(
      active(
        { state: "valid", kind: "pro", licensee: "jo@example.com", expires_at: end },
        { from_service: true, subscription: { state: "active", renews_at: end - 14 * DAY, checked_at: now() } },
      ),
    );
    show(api);
    expect(await screen.findByText(`Renews on ${longDate(end - 14 * DAY)}`)).toBeTruthy();
    expect(screen.getByText("Almend Pro")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Manage subscription, opens your browser" }));
    await waitFor(() => expect(calls).toContainEqual(["portal"]));
  });

  it("Manage subscription opens the page from the backend, with no confirmation and no address on the page (#2033)", async () => {
    const end = now() + 300 * DAY;
    const opened: string[] = [];
    const { api, calls } = fakeApi(
      active(
        { state: "valid", kind: "pro", licensee: "jo@example.com", expires_at: end },
        { from_service: true, subscription: { state: "active", renews_at: end - 14 * DAY, checked_at: now() } },
      ),
      {
        openLink: async (url: string) => {
          opened.push(url);
          return true;
        },
        openTrustedLink: async (url: string) => {
          opened.push(url);
          return true;
        },
      },
    );
    show(api);
    fireEvent.click(await screen.findByRole("button", { name: "Manage subscription, opens your browser" }));
    expect(await screen.findByText("Opened in your browser")).toBeTruthy();
    expect(calls).toContainEqual(["portal"]);
    expect(opened).toEqual([]);
  });

  it("a subscription page that can't be opened says why, with no address", async () => {
    const end = now() + 300 * DAY;
    const { api } = fakeApi(
      active(
        { state: "valid", kind: "pro", licensee: "jo@example.com", expires_at: end },
        { from_service: true, subscription: { state: "active", renews_at: end - 14 * DAY, checked_at: now() } },
      ),
      { planOpenSubscriptionPage: async () => Promise.reject({ code: "unavailable", message: "Couldn't open your browser." }) },
    );
    show(api);
    fireEvent.click(await screen.findByRole("button", { name: "Manage subscription, opens your browser" }));
    expect(await screen.findByText(/Couldn't open your browser\./)).toBeTruthy();
    expect(screen.queryByText("Opened in your browser")).toBeNull();
    expect(document.body.textContent).not.toMatch(/https?:/);
  });

  it("in the grace days a renewal not yet seen asks to Check now", async () => {
    const { api, calls } = fakeApi(
      active(
        { state: "valid", kind: "pro", licensee: "jo@example.com", expires_at: now() + 5 * DAY },
        { from_service: true, subscription: { state: "active", checked_at: now() - 20 * DAY } },
      ),
    );
    show(api);
    expect(await screen.findByText(/Couldn't check your renewal/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Check now" }));
    await waitFor(() => expect(calls).toContainEqual(["refresh"]));
  });

  it("a failed payment says until when it keeps working", async () => {
    const { api } = fakeApi(
      active(
        { state: "valid", kind: "pro", licensee: "jo@example.com", expires_at: now() + 10 * DAY },
        { from_service: true, subscription: { state: "past_due", grace_until: now() + 10 * DAY, checked_at: now() } },
      ),
    );
    show(api);
    expect(await screen.findByText(/Your last payment didn't go through/)).toBeTruthy();
  });

  it("a licence that can't be used gives the reason and Restore", async () => {
    const { api } = fakeApi(active({ state: "unusable", reason: "it was withdrawn" }));
    show(api);
    expect(await screen.findByText(/The licence can't be used: it was withdrawn/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Restore a purchase" })).toBeTruthy();
  });

  it("a paired device shows its Node's plan and no actions", async () => {
    const { api } = fakeApi(free, {
      nodeOverview: async () => ({
        ...noNode,
        online: true,
        paired: { name: "Home server", address: "x", paired_at: 0, last_reached_at: 0 },
        status: {
          name: "Home server",
          version: "1",
          secret_store: "k",
          secret_store_label: "k",
          protected_at_rest: true,
          devices: 2,
          licence: { state: "valid", kind: "pro", licensee: "jo@example.com", expires_at: 1_830_297_600 },
        },
      }),
    } as Partial<Api>);
    show(api);
    expect(await screen.findByText(/Through your Node, Home server, until/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Start 14-day trial" })).toBeNull();
  });

  it("a plan that can't be read says so, with Retry", async () => {
    const { api } = fakeApi(free, {
      planView: async () => {
        throw { code: "plan", message: "the keychain is locked." };
      },
    } as Partial<Api>);
    show(api);
    expect(await screen.findByText(/Couldn't read your plan: the keychain is locked/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });

  it("Enter a licence shows the Node's refusal and keeps nothing", async () => {
    const { api } = fakeApi(free, {
      planEnterLicence: async () => {
        throw { code: "node_licence", message: "That licence can't be used: it ended on 1 Dec 2026. Nothing was changed." };
      },
    } as Partial<Api>);
    show(api);
    fireEvent.click(await screen.findByRole("button", { name: "Enter a licence" }));
    fireEvent.change(screen.getByLabelText("Licence"), { target: { value: "{}" } });
    fireEvent.click(screen.getByRole("button", { name: "Add licence" }));
    expect(await screen.findByText(/it ended on 1 Dec 2026. Nothing was changed/)).toBeTruthy();
  });
});

function Reminder({ api, answering = false }: { api: Api; answering?: boolean }) {
  usePlanReminder(api, () => {}, answering);
  return null;
}

describe("The end-of-trial reminder", () => {
  function remind(api: Api, answering = false) {
    return render(
      <ToastProvider>
        <Reminder api={api} answering={answering} />
      </ToastProvider>,
    );
  }

  it("shows once in the trial's last 3 days and is recorded", async () => {
    const end = now() + 2 * DAY;
    const { api, calls } = fakeApi(active({ state: "valid", kind: "trial", licensee: "jo@example.com", expires_at: end }));
    remind(api);
    expect(await screen.findByText(/Your trial ends on .*Upgrade to Pro to keep your Node and sync running/)).toBeTruthy();
    expect(calls).toContainEqual(["shown", `${end}:ending`]);
  });

  it("never shows again once shown, and not before the last 3 days", async () => {
    const end = now() + 2 * DAY;
    const shown = fakeApi(active({ state: "valid", kind: "trial", licensee: "j", expires_at: end }, { reminders_shown: [`${end}:ending`] }));
    remind(shown.api);
    const early = fakeApi(active({ state: "valid", kind: "trial", licensee: "j", expires_at: now() + 9 * DAY }));
    remind(early.api);
    await new Promise((r) => setTimeout(r, 50));
    expect(screen.queryByText(/Your trial ends on/)).toBeNull();
    expect(shown.calls).toEqual([]);
    expect(early.calls).toEqual([]);
  });

  it("waits while an answer is being written", async () => {
    const end = now() + 2 * DAY;
    const { api, calls } = fakeApi(active({ state: "valid", kind: "trial", licensee: "j", expires_at: end }));
    const r = remind(api, true);
    await new Promise((res) => setTimeout(res, 50));
    expect(calls).toEqual([]);
    r.rerender(
      <ToastProvider>
        <Reminder api={api} answering={false} />
      </ToastProvider>,
    );
    expect(await screen.findByText(/Your trial ends on/)).toBeTruthy();
  });

  it("after the trial ended: once, with what is paused", async () => {
    const ended = now() - DAY;
    const { api, calls } = fakeApi(active({ state: "ended", kind: "trial", licensee: "j", ended_at: ended }));
    remind(api);
    expect(await screen.findByText("Your trial has ended. Your Node and sync are paused. Nothing was deleted.")).toBeTruthy();
    expect(calls).toContainEqual(["shown", `${ended}:ended`]);
  });
});

describe("Settings › Plan: one purchase at a time (#1981)", () => {
  const UPGRADE = /^Upgrade to .+, opens your browser$/;
  const paid = () =>
    active(
      { state: "valid", kind: "pro", licensee: "jo@example.com", expires_at: now() + 379 * DAY },
      { from_service: true, subscription: { state: "active", renews_at: now() + 365 * DAY, checked_at: now() } },
    );

  it("a purchase waiting from before is collected when the screen opens, without a click (#1975)", async () => {
    let view: PlanView = { ...free, waiting_for_payment: true };
    const { api } = fakeApi(view, {
      planView: async () => view,
      planCheckPayment: async () => {
        view = paid();
        return true;
      },
    } as Partial<Api>);
    show(api);
    expect(await screen.findByText(/ is on/)).toBeTruthy();
  });

  it("Stop waiting on a purchase that was paid collects its licence", async () => {
    let view: PlanView = { ...free, waiting_for_payment: true };
    const { api } = fakeApi(view, {
      planView: async () => view,
      planCancelPayment: async () => {
        view = paid();
        return true;
      },
    } as Partial<Api>);
    show(api);
    fireEvent.click(await screen.findByRole("button", { name: "Stop waiting" }));
    expect(await screen.findByText(/ is on/)).toBeTruthy();
    expect(screen.queryByText(/Still waiting for the payment/)).toBeNull();
  });

  it("offline, a kept purchase says there's nothing more to pay and offers no checkout", async () => {
    const view: PlanView = { ...free, waiting_for_payment: true };
    const unreachable = { code: "plan_unreachable", message: "Can't reach almend.ai." };
    let online = true;
    const { api, calls } = fakeApi(view, {
      planView: async () => view,
      planCheckPayment: async () => {
        if (online) return false;
        throw unreachable;
      },
      planCancelPayment: async () => {
        calls.push(["cancel"]);
        throw unreachable;
      },
    } as Partial<Api>);
    show(api);
    // Reachable when the screen opens: still waiting. Then almend.ai goes away.
    expect(await screen.findByText(/Still waiting for the payment/)).toBeTruthy();
    expect(screen.queryByText(/there's nothing more to pay/)).toBeNull();
    online = false;
    fireEvent.click(screen.getByRole("button", { name: "Stop waiting" }));
    await waitFor(() => expect(calls).toContainEqual(["cancel"]));
    expect(await screen.findByText(/there's nothing more to pay/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Stop waiting" })).toBeTruthy();
    // Check now says the same, without retrying quietly.
    fireEvent.click(screen.getByRole("button", { name: "Check now" }));
    expect(await screen.findByText(/there's nothing more to pay/)).toBeTruthy();
    expect(screen.getByRole("button", { name: UPGRADE })).toHaveProperty("disabled", true);
    expect(calls).not.toContainEqual(["buy"]);
  });

  it("a Node that already has the plan: the service's words, with Check now and Restore a purchase", async () => {
    const words = "This Node already has the plan, so a new purchase would be refunded.";
    const { api, calls } = fakeApi(free, {
      planBuy: async () => {
        throw { code: "plan_already_paid", message: words };
      },
    } as Partial<Api>);
    show(api);
    fireEvent.click(await screen.findByRole("button", { name: UPGRADE }));
    expect(await screen.findByText(words)).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Check now" })[0]!);
    await waitFor(() => expect(calls).toContainEqual(["refresh"]));
    expect(screen.getAllByRole("button", { name: "Restore a purchase" }).length).toBeGreaterThan(0);
  });
});

describe("Purchases closed for now (#2006)", () => {
  beforeEach(() => {
    buy.open = false;
  });
  afterEach(() => {
    buy.open = true;
  });
  const purchase = { name: /^(Upgrade|Renew) .*opens your browser$/ };

  it("the next build offers no purchase", async () => {
    expect((await vi.importActual<typeof import("../plan")>("../plan")).BUY_OPEN).toBe(false);
  });

  it("no Upgrade or Renew on any state, and the rest of the Plan screen stays", async () => {
    const states: PlanView[] = [
      free,
      active({ state: "valid", kind: "trial", licensee: "jo@example.com", expires_at: now() + 9 * DAY }),
      active({ state: "ended", kind: "trial", licensee: "jo@example.com", ended_at: now() - DAY }),
      active({ state: "ended", kind: "pro", licensee: "jo@example.com", ended_at: now() - DAY }),
    ];
    for (const view of states) {
      const { api } = fakeApi(view);
      const r = show(api);
      expect(await screen.findByRole("button", { name: "Restore a purchase" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Enter a licence" })).toBeTruthy();
      expect(screen.queryByRole("button", purchase)).toBeNull();
      r.unmount();
    }
    const { api } = fakeApi(free);
    show(api);
    expect(await screen.findByRole("button", { name: "Start 14-day trial" })).toBeTruthy();
  });

  it("an ended licence points to entering or restoring one", async () => {
    const { api } = fakeApi(active({ state: "ended", kind: "trial", licensee: "j", ended_at: now() - DAY }));
    show(api);
    expect(await screen.findByText(/picks up where it stopped when you enter a licence or restore a purchase\./)).toBeTruthy();
  });

  it("a purchase already made is still checked and collected", async () => {
    const { api } = fakeApi({ ...free, waiting_for_payment: true });
    show(api);
    expect(await screen.findByRole("button", { name: "Check now" })).toBeTruthy();
    expect(screen.queryByRole("button", purchase)).toBeNull();
  });

  it("the end-of-trial reminder says what pauses and offers no purchase", async () => {
    const end = now() + 2 * DAY;
    const { api, calls } = fakeApi(active({ state: "valid", kind: "trial", licensee: "j", expires_at: end }));
    render(
      <ToastProvider>
        <Reminder api={api} />
      </ToastProvider>,
    );
    expect(await screen.findByText(/^Your trial ends on .*\. Your Node and sync pause then\. Nothing is deleted\.$/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Upgrade/ })).toBeNull();
    expect(calls).toContainEqual(["shown", `${end}:ending`]);
  });
});

describe("Plan keeps itself current (#2034)", () => {
  const end = now() + 300 * DAY;
  const pro = (sub: Partial<PlanView["subscription"]> = {}) =>
    active(
      { state: "valid", kind: "pro", licensee: "jo@example.com", expires_at: end },
      {
        from_service: true,
        subscription: { state: "active", renews_at: end - 14 * DAY, checked_at: now() - 3600, ...sub },
      },
    );
  const refreshes = (calls: unknown[][]) => calls.filter((c) => c[0] === "refresh").length;

  it("a refund seen on open drops the paid plan to Free without restarting the app", async () => {
    const withdrawn = active(
      { state: "unusable", reason: "it was withdrawn (a refund or a replacement)" } as NodeLicence,
      { from_service: true, subscription: { state: "ended", checked_at: now() } },
    );
    const { api, calls } = fakeApi(pro(), { planRefresh: async () => (calls.push(["refresh"]), withdrawn) } as Partial<Api>);
    show(api);
    expect(await screen.findByText(/The licence can't be used: it was withdrawn/)).toBeTruthy();
    expect(screen.getByText("Your plan changed.")).toBeTruthy();
    expect(screen.getByText("Free")).toBeTruthy();
    expect(refreshes(calls)).toBe(1);
  });

  it("checks on open at most once a minute, and once when back from the subscription page", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const { api, calls } = fakeApi(pro());
      const first = show(api);
      await waitFor(() => expect(refreshes(calls)).toBe(1));
      first.unmount();
      // Opened again within the minute: no second automatic check.
      show(api);
      await screen.findByText(/Renews on/);
      expect(refreshes(calls)).toBe(1);
      // Focus without Manage subscription: nothing.
      window.dispatchEvent(new Event("focus"));
      expect(refreshes(calls)).toBe(1);
      fireEvent.click(screen.getByRole("button", { name: "Manage subscription, opens your browser" }));
      await waitFor(() => expect(calls).toContainEqual(["portal"]));
      // Back inside the minute: the check waits for the minute to pass, then runs once.
      window.dispatchEvent(new Event("focus"));
      expect(refreshes(calls)).toBe(1);
      await vi.advanceTimersByTimeAsync(61_000);
      await waitFor(() => expect(refreshes(calls)).toBe(2));
      window.dispatchEvent(new Event("focus"));
      await vi.advanceTimersByTimeAsync(61_000);
      expect(refreshes(calls)).toBe(2);
    } finally {
      vi.useRealTimers();
    }
  });

  it("Check now in Free reads the plan again and says it's up to date", async () => {
    let reads = 0;
    const { api, calls } = fakeApi(free, { planView: async () => (reads++, free) } as Partial<Api>);
    show(api);
    expect(await screen.findByText("Checked on this computer just now")).toBeTruthy();
    const before = reads;
    fireEvent.click(screen.getByRole("button", { name: "Check now" }));
    expect(await screen.findByText("Up to date.")).toBeTruthy();
    expect(screen.getByText(/Checked just now\./)).toBeTruthy();
    expect(reads).toBe(before + 1);
    expect(refreshes(calls)).toBe(0);
  });

  it("a check that can't reach almend.ai keeps the plan and says so", async () => {
    const { api } = fakeApi(pro(), {
      planRefresh: async () => Promise.reject({ code: "plan_unreachable", message: "Can't reach almend.ai." }),
    } as Partial<Api>);
    show(api);
    expect(await screen.findByText(/Couldn't reach almend.ai, so your plan stays as it was\. Checked (today|\d+ \w+) at /)).toBeTruthy();
    expect(screen.getByText(/Renews on/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Check now" }));
    expect(await screen.findByText(/Couldn't reach almend.ai/)).toBeTruthy();
  });

  it("an automatic check that gets through clears an earlier couldn't-reach line", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      let reach = false;
      const { api, calls } = fakeApi(pro(), {
        planRefresh: async () => {
          calls.push(["refresh"]);
          if (!reach) return Promise.reject({ code: "plan_unreachable", message: "Can't reach almend.ai." });
          return pro();
        },
      } as Partial<Api>);
      show(api);
      expect(await screen.findByText(/Couldn't reach almend.ai/)).toBeTruthy();
      reach = true;
      fireEvent.click(screen.getByRole("button", { name: "Manage subscription, opens your browser" }));
      await waitFor(() => expect(calls).toContainEqual(["portal"]));
      window.dispatchEvent(new Event("focus"));
      await vi.advanceTimersByTimeAsync(61_000);
      await waitFor(() => expect(refreshes(calls)).toBe(2));
      await waitFor(() => expect(screen.queryByText(/Couldn't reach almend.ai/)).toBeNull());
      expect(screen.getByText(/^Checked (today|\d+ \w+) at /)).toBeTruthy();
      expect(screen.queryByText("Up to date.")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("on a paired device with its Node away, Check now says nothing was checked", async () => {
    const away: NodeOverview = { ...noNode, paired: { name: "Studio" } as NodeOverview["paired"], online: false };
    const { api } = fakeApi(free, { nodeOverview: async () => away } as Partial<Api>);
    show(api);
    expect(await screen.findByText("Your plan shows when your Node answers.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Check now" }));
    expect(await screen.findByText("Couldn't check: your Node didn't answer. Your plan stays as it was.")).toBeTruthy();
    expect(screen.queryByText("Up to date.")).toBeNull();
  });

  it("only the result is announced; the time of the last check isn't", async () => {
    const { api } = fakeApi(pro());
    show(api);
    const line = await screen.findByText(/^Checked (today|\d+ \w+) at /);
    expect(line.closest("[role=status]")).toBeNull();
    await waitFor(() => expect(screen.getByRole("button", { name: "Check now" })).toBeTruthy());
    fireEvent.click(screen.getByRole("button", { name: "Check now" }));
    const result = await screen.findByText("Up to date.");
    expect(result.closest("[role=status]")).not.toBeNull();
  });

  it("Check now while the opening check runs: the latest answer wins, once", async () => {
    let release: (v: PlanView) => void = () => {};
    const withdrawn = active(
      { state: "unusable", reason: "it was withdrawn (a refund or a replacement)" } as NodeLicence,
      { from_service: true, subscription: { state: "ended", checked_at: now() } },
    );
    let calls = 0;
    const { api } = fakeApi(pro(), {
      planRefresh: () =>
        ++calls === 1 ? new Promise<PlanView>((r) => (release = r)) : Promise.resolve(withdrawn),
    } as Partial<Api>);
    show(api);
    const button = await screen.findByRole("button", { name: "Check now" });
    // Check now only once the opening check is waiting for its answer.
    await waitFor(() => expect(calls).toBe(1));
    fireEvent.click(button);
    expect(await screen.findByText("Your plan changed.")).toBeTruthy();
    // The opening check answers late, with the old plan: it's dropped.
    release(pro());
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.getByText(/The licence can't be used: it was withdrawn/)).toBeTruthy();
    expect(screen.getAllByText("Your plan changed.")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Check now" }).getAttribute("aria-busy")).not.toBe("true");
  });

  it("an ended subscription ends on its date, without the renewal help", async () => {
    const { api } = fakeApi({ ...pro(), subscription: { state: "ended", ends_at: end - 14 * DAY, checked_at: now() } });
    show(api);
    expect(await screen.findByText(`Ends on ${longDate(end - 14 * DAY)}`)).toBeTruthy();
    expect(screen.queryByText(/turn renewal back on/)).toBeNull();
  });

  it("a cancelled subscription ends on its date and won't renew", async () => {
    const { api } = fakeApi({ ...pro(), subscription: { state: "cancelled", ends_at: end - 14 * DAY, checked_at: now() } });
    show(api);
    expect(await screen.findByText(`Ends on ${longDate(end - 14 * DAY)}, won't renew`)).toBeTruthy();
    expect(screen.getByText(/turn renewal back on in Manage subscription/)).toBeTruthy();
  });

  it("with the renewal warning, its Check now is the only one", async () => {
    const soon = now() + 5 * DAY;
    const { api } = fakeApi(
      active(
        { state: "valid", kind: "pro", licensee: "jo@example.com", expires_at: soon },
        { from_service: true, subscription: { state: "active", renews_at: soon - 14 * DAY, checked_at: now() - 20 * DAY } },
      ),
    );
    show(api);
    expect(await screen.findByText(/Couldn't check your renewal/)).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Check now" })).toHaveLength(1);
  });
});
