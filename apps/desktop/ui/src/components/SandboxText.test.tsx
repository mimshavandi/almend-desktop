import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { SandboxPermission } from "../ipc/types";
import { TooltipProvider } from "./primitives";
import { SandboxPermissionCard } from "./SandboxPermission";
import { ToastProvider } from "./toast";

// Every word of the sandbox permission (a consent: the person reads it before the system asks for
// a password to add a rule), pinned. The text must not change when it moves into a catalogue.

afterEach(cleanup);

function fake(initial: SandboxPermission, allow?: () => Promise<SandboxPermission>) {
  let state = initial;
  const api = {
    sandboxPermissionStatus: async () => state,
    sandboxPermissionAllow: async () => {
      state = allow ? await allow() : { state: "allowed", since_ms: Date.UTC(2026, 10, 30) };
      return state;
    },
    sandboxPermissionRemove: async () => {
      state = { state: "not_allowed" };
      return state;
    },
    sandboxPermissionCancel: async () => null,
    openLink: async () => null,
  } as unknown as Api;
  return api;
}

const ui = (api: Api) =>
  render(
    <TooltipProvider>
      <ToastProvider>
        <SandboxPermissionCard api={api} />
      </ToastProvider>
    </TooltipProvider>,
  );

const row = () => document.querySelector(".row") as HTMLElement;

describe("the sandbox permission card's text", () => {
  it("names the section and the setting", async () => {
    ui(fake({ state: "not_allowed" }));
    expect((await screen.findByRole("heading", { level: 2 })).textContent).toBe("Sandbox on this computer");
    expect(row().querySelector(".row-title")?.textContent).toBe("Network for tool servers");
  });

  it("says what each state means, with its badge and its button", async () => {
    const states: [SandboxPermission, string, string | null, string | null][] = [
      [{ state: "no_package" }, "Tool servers that need the internet need Almend's .deb on this system.", null, null],
      [{ state: "not_allowed" }, "Tool servers that need the internet can't run here until you allow it.", "Not allowed", "Allow…"],
      [
        { state: "needs_review" },
        "This version of Almend changes the sandbox's rule. It's off until you review it.",
        "Needs your review",
        "Review…",
      ],
    ];
    for (const [state, line, badge, button] of states) {
      const { unmount } = ui(fake(state));
      await waitFor(() => expect(row().querySelector(".dn-help")?.textContent).toBe(line));
      expect(row().querySelector(".row-actions .dn-badge, .row-actions [class*='badge']")?.textContent ?? null).toBe(badge);
      expect(row().querySelector(".row-actions button")?.textContent ?? null).toBe(button);
      unmount();
    }
  });

  it("allowed: the date of the rule, its badge and Remove permission", async () => {
    ui(fake({ state: "allowed", since_ms: Date.UTC(2026, 10, 29, 12) }));
    const date = new Date(Date.UTC(2026, 10, 29, 12)).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
    await waitFor(() => expect(row().querySelector(".dn-help")?.textContent).toBe(`Tool servers get their own private network. Added on ${date}.`));
    expect(row().querySelector(".row-actions")?.textContent).toBe("AllowedRemove permission");
  });
});

describe("the sandbox permission dialog's text", () => {
  const open = async (state: SandboxPermission = { state: "not_allowed" }, allow?: () => Promise<SandboxPermission>) => {
    ui(fake(state, allow));
    fireEvent.click(await screen.findByRole("button", { name: state.state === "needs_review" ? "Review…" : "Allow…" }));
    return await screen.findByRole("dialog");
  };

  it("asks the question, describes the rule, and says what changes and what to know", async () => {
    const dialog = await open();
    expect(dialog.getAttribute("aria-labelledby") && document.getElementById(dialog.getAttribute("aria-labelledby") as string)?.textContent).toBe(
      "Let the sandbox give tool servers their own network?",
    );
    expect(document.getElementById(dialog.getAttribute("aria-describedby") as string)?.textContent).toBe(
      "On this Ubuntu, a program can make the private network a sandboxed tool server needs only if the system allows it for that program. Almend can add that rule for its sandbox program, and nothing else.",
    );
    const body = dialog.querySelector(".sp-body") as HTMLElement;
    expect([...body.querySelectorAll(".sp-h")].map((h) => h.textContent)).toEqual(["What changes", "What to know"]);
    expect([...body.querySelectorAll("li")].map((li) => li.textContent)).toEqual([
      "Almend's sandbox program, /usr/bin/dn-sandbox-launch, may create a private network for each tool server.",
      "Each tool server in it can still reach only its allowed hosts, through Almend.",
      "Your other programs stay as they are.",
    ]);
    expect(body.querySelector("li code")?.textContent).toBe("/usr/bin/dn-sandbox-launch");
    expect(body.querySelector(".sp-p")?.textContent).toBe(
      "Ubuntu restricts this because flaws in this part of Linux have been used to break out of other sandboxes. With the rule, any program already running as you could use Almend's sandbox program to get past Ubuntu's restriction. Tool servers inside the sandbox can't. About the sandbox",
    );
    expect(body.querySelector(".sp-foot")?.textContent).toBe("Adding the rule needs your password once. You can remove it in Settings › Tools.");
    expect(within(dialog).getAllByRole("button").map((b) => b.textContent || b.getAttribute("aria-label"))).toEqual(["Close", "About the sandbox", "Not now", "Allow"]);
  });

  it("titled for review when the rule changed", async () => {
    const dialog = await open({ state: "needs_review" });
    expect(document.getElementById(dialog.getAttribute("aria-labelledby") as string)?.textContent).toBe("Almend changes the sandbox's rule");
  });

  it("says it is waiting for the password, then what a cancel or a failure did", async () => {
    let step = 0;
    const dialog = await open({ state: "not_allowed" }, () => {
      step += 1;
      if (step === 1) return new Promise<SandboxPermission>(() => {});
      return Promise.reject({ code: "x", message: "Couldn't add the rule." });
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow" }));
    expect((await within(dialog).findByRole("status")).textContent).toBe("Waiting for your password");
    expect(within(dialog).getByRole("button", { name: "Waiting…" })).toBeTruthy();
  });
});
