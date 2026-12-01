import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { SandboxPermission } from "../ipc/types";
import { TooltipProvider } from "./primitives";
import { SANDBOX_DOCS_URL, SandboxPermissionCard } from "./SandboxPermission";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const ipcError = (code: string, message: string) => ({ code, message });

function fake(initial: SandboxPermission, allow?: () => Promise<SandboxPermission>) {
  const calls: string[] = [];
  let state = initial;
  const api = {
    sandboxPermissionStatus: async () => state,
    sandboxPermissionAllow: async () => {
      calls.push("allow");
      state = allow ? await allow() : { state: "allowed", since_ms: Date.UTC(2026, 10, 30) };
      return state;
    },
    sandboxPermissionRemove: async () => {
      calls.push("remove");
      state = { state: "not_allowed" };
      return state;
    },
    sandboxPermissionCancel: async () => {
      calls.push("cancel");
      return null;
    },
    openLink: async (url: string) => {
      calls.push(`open ${url}`);
      return null;
    },
  } as unknown as Api;
  return { api, calls };
}

const ui = (api: Api, onChanged?: () => void) =>
  render(
    <TooltipProvider>
      <ToastProvider>
        <SandboxPermissionCard api={api} onChanged={onChanged} />
      </ToastProvider>
    </TooltipProvider>,
  );

describe("SandboxPermission (ADR-0021 Amendment B, with consent)", () => {
  it("shows nothing where the system doesn't restrict user namespaces", async () => {
    const { api } = fake({ state: "not_needed" });
    const { container } = ui(api);
    await waitFor(() => expect(container.textContent).toBe(""));
  });

  it("without the .deb it says so, with nothing to click", async () => {
    const { api } = fake({ state: "no_package" });
    ui(api);
    await screen.findByText("Tool servers that need the internet need Almend's .deb on this system.");
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("asks only from Allow…, says what changes and what to know, and adds the rule", async () => {
    const { api, calls } = fake({ state: "not_allowed" });
    let changed = 0;
    ui(api, () => changed++);
    await screen.findByText("Tool servers that need the internet can't run here until you allow it.");
    expect(screen.queryByTestId("sandbox-permission")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Allow…" }));
    const dialog = await screen.findByRole("dialog", { name: "Let the sandbox give tool servers their own network?" });
    const d = within(dialog);
    expect(d.getByText("What changes")).toBeTruthy();
    expect(d.getByText("/usr/bin/dn-sandbox-launch")).toBeTruthy();
    expect(d.getByText(/any program already running as you could use Almend's sandbox program/)).toBeTruthy();
    // Focus starts on Not now: the dialog asks, it doesn't push.
    expect(document.activeElement?.textContent).toBe("Not now");
    fireEvent.click(d.getByRole("button", { name: "How the sandbox works" }));
    fireEvent.click(d.getByRole("button", { name: "Allow (needs your password)" }));
    await screen.findByText("The sandbox can now give tool servers their own network.");
    expect(calls).toEqual([`open ${SANDBOX_DOCS_URL}`, "allow"]);
    expect(changed).toBe(1);
    expect(screen.queryByTestId("sandbox-permission")).toBeNull();
    await screen.findByText(/Tool servers get their own private network\. Added on /);
  });

  it("a cancelled password changes nothing, and a failure names its cause and offers Try again", async () => {
    let attempt = 0;
    const { api } = fake({ state: "not_allowed" }, async () => {
      attempt++;
      if (attempt === 1) throw ipcError("sandbox_permission_cancelled", "Nothing was changed.");
      throw ipcError(
        "sandbox_permission_failed",
        "Couldn't add the rule: AppArmor didn't load it. Nothing was changed.",
      );
    });
    ui(api);
    fireEvent.click(await screen.findByRole("button", { name: "Allow…" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow (needs your password)" }));
    await within(dialog).findByText("Password cancelled. Nothing was changed.");
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow (needs your password)" }));
    await within(dialog).findByText("Couldn't add the rule: AppArmor didn't load it. Nothing was changed.");
    expect(within(dialog).getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("Not now while waiting for the password stops the prompt", async () => {
    const { api, calls } = fake({ state: "not_allowed" }, () => new Promise<SandboxPermission>(() => {}));
    ui(api);
    fireEvent.click(await screen.findByRole("button", { name: "Allow…" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow (needs your password)" }));
    await within(dialog).findByRole("button", { name: "Waiting for your password…" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(calls).toContain("cancel"));
  });

  it("allowed: the date, and Remove with no confirmation of its own", async () => {
    const { api, calls } = fake({ state: "allowed", since_ms: Date.UTC(2026, 10, 29, 12) });
    ui(api);
    await screen.findByText(/Added on .*2026\./);
    fireEvent.click(screen.getByRole("button", { name: "Remove permission" }));
    await screen.findByText("Removed. Tool servers that need the internet stop and can't start until you allow it again.");
    expect(calls).toEqual(["remove"]);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    await screen.findByRole("button", { name: "Allow…" });
  });

  it("a changed rule needs review, and the dialog says the rule changed", async () => {
    const { api } = fake({ state: "needs_review" });
    ui(api);
    await screen.findByText("Needs your review");
    fireEvent.click(screen.getByRole("button", { name: "Review…" }));
    await screen.findByRole("dialog", { name: "Almend changes the sandbox's rule" });
  });
});
