import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { SandboxPermission } from "../ipc/types";
import { TooltipProvider } from "./primitives";
import { SandboxPermissionCard } from "./SandboxPermission";
import { ToastProvider } from "./toast";

// What the sandbox permission says at each step of asking, failing, cancelling, waiting and
// removing, and the exact attributes it sets while it waits. Pinned on the code before the words
// moved into a catalogue.

afterEach(cleanup);

type Step = () => Promise<SandboxPermission>;

function fake(initial: SandboxPermission, steps: { allow?: Step; remove?: Step } = {}) {
  const calls: string[] = [];
  let state = initial;
  const api = {
    sandboxPermissionStatus: async () => state,
    sandboxPermissionAllow: async () => {
      calls.push("allow");
      state = steps.allow ? await steps.allow() : { state: "allowed", since_ms: Date.UTC(2026, 10, 30) };
      return state;
    },
    sandboxPermissionRemove: async () => {
      calls.push("remove");
      state = steps.remove ? await steps.remove() : { state: "not_allowed" };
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

const ui = (api: Api) =>
  render(
    <TooltipProvider>
      <ToastProvider>
        <SandboxPermissionCard api={api} />
      </ToastProvider>
    </TooltipProvider>,
  );

const open = async (initial: SandboxPermission, steps: { allow?: Step; remove?: Step } = {}) => {
  const f = fake(initial, steps);
  ui(f.api);
  fireEvent.click(await screen.findByRole("button", { name: initial.state === "needs_review" ? "Review…" : "Allow…" }));
  return { ...f, dialog: await screen.findByRole("dialog") };
};

describe("the dialog's sentence with the program's path", () => {
  it("sets the path in code type, in the middle of its sentence, and nowhere else", async () => {
    const { dialog } = await open({ state: "not_allowed" });
    const item = dialog.querySelector("li") as HTMLElement;
    expect(item.innerHTML).toBe(
      'Almend\'s sandbox program, <code class="sp-mono">/usr/bin/dn-sandbox-launch</code>, may create a private network for each tool server.',
    );
    expect(dialog.querySelectorAll("code").length).toBe(1);
  });
});

describe("asking", () => {
  it("opens on Not now, with nothing busy and Allow ready", async () => {
    const { dialog } = await open({ state: "not_allowed" });
    expect(document.activeElement?.textContent).toBe("Not now");
    const body = dialog.querySelector(".sp-body") as HTMLElement;
    expect(body.getAttribute("aria-busy")).toBeNull();
    const allow = within(dialog).getByRole("button", { name: "Allow" });
    expect(allow.getAttribute("aria-disabled")).toBeNull();
    expect(allow.getAttribute("aria-busy")).toBeNull();
    expect(within(dialog).queryByRole("status")).toBeNull();
  });

  it("while it waits for the password: says so, marks the dialog and the button busy, and a second click does nothing", async () => {
    let finish: (s: SandboxPermission) => void = () => {};
    const { dialog, calls } = await open({ state: "not_allowed" }, { allow: () => new Promise((r) => (finish = r)) });
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow" }));
    const wait = await within(dialog).findByRole("button", { name: "Waiting…" });
    expect((dialog.querySelector(".sp-body") as HTMLElement).getAttribute("aria-busy")).toBe("true");
    expect(wait.getAttribute("aria-disabled")).toBe("true");
    expect(wait.getAttribute("aria-busy")).toBe("true");
    expect(within(dialog).getByRole("status").textContent).toBe("Waiting for your password");
    fireEvent.click(wait);
    expect(calls).toEqual(["allow"]);
    finish({ state: "allowed", since_ms: Date.UTC(2026, 10, 30) });
  });

  it("allowed: closes and says so in a notice", async () => {
    const { dialog } = await open({ state: "not_allowed" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow" }));
    await screen.findByText("The sandbox can now give tool servers their own network.");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("a cancelled password changes nothing and the button stays Allow", async () => {
    const { dialog } = await open({ state: "not_allowed" }, { allow: () => Promise.reject({ code: "sandbox_permission_cancelled", message: "cancelled" }) });
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow" }));
    await within(dialog).findByText("Password cancelled. Nothing was changed.");
    expect(within(dialog).getByRole("button", { name: "Allow" })).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: "Try again" })).toBeNull();
    expect(dialog.querySelector(".sp-body")?.getAttribute("aria-busy")).toBeNull();
  });

  it("a failure shows its own message, offers Try again, and Try again asks once more", async () => {
    let n = 0;
    const { dialog, calls } = await open(
      { state: "not_allowed" },
      {
        allow: () => {
          n += 1;
          return n === 1 ? Promise.reject({ code: "x", message: "Couldn't add the rule: AppArmor didn't load it. Nothing was changed." }) : Promise.resolve({ state: "allowed", since_ms: 0 });
        },
      },
    );
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow" }));
    await within(dialog).findByText("Couldn't add the rule: AppArmor didn't load it. Nothing was changed.");
    expect(within(dialog).queryByText("Password cancelled. Nothing was changed.")).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Try again" }));
    await screen.findByText("The sandbox can now give tool servers their own network.");
    expect(calls).toEqual(["allow", "allow"]);
  });

  it("Not now while it waits stops the prompt; Not now otherwise just closes", async () => {
    const { dialog, calls } = await open({ state: "not_allowed" }, { allow: () => new Promise(() => {}) });
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow" }));
    await within(dialog).findByRole("button", { name: "Waiting…" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(calls).toEqual(["allow", "cancel"]));
    cleanup();
    const idle = await open({ state: "not_allowed" });
    fireEvent.click(within(idle.dialog).getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(idle.calls).toEqual([]);
  });

  it("About the sandbox opens the page of the user guide", async () => {
    const { dialog, calls } = await open({ state: "not_allowed" });
    fireEvent.click(within(dialog).getByRole("button", { name: "About the sandbox" }));
    expect(calls).toEqual([
      "open https://github.com/mimshavandi/almend-desktop/blob/main/docs/user/tools-and-approvals.md#tool-servers-that-need-the-internet-on-ubuntu",
    ]);
  });
});

describe("removing", () => {
  const allowed: SandboxPermission = { state: "allowed", since_ms: Date.UTC(2026, 10, 29, 12) };

  it("asks nothing of its own, marks the button busy while it works, and says what stops", async () => {
    let finish: (s: SandboxPermission) => void = () => {};
    const f = fake(allowed, { remove: () => new Promise((r) => (finish = r)) });
    ui(f.api);
    const remove = await screen.findByRole("button", { name: "Remove permission" });
    expect(remove.getAttribute("aria-busy")).toBeNull();
    fireEvent.click(remove);
    await waitFor(() => expect(remove.getAttribute("aria-busy")).toBe("true"));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    finish({ state: "not_allowed" });
    await screen.findByText("Removed. Tool servers that need the internet stop and can't start until you allow it again.");
    expect(f.calls).toEqual(["remove"]);
    await screen.findByText("Not allowed");
    expect(screen.getByText("Tool servers that need the internet can't run here until you allow it.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Allow…" })).toBeTruthy();
  });

  it("a cancelled password says nothing and keeps the permission; another failure is shown in a notice", async () => {
    const f = fake(allowed, { remove: () => Promise.reject({ code: "sandbox_permission_cancelled", message: "cancelled" }) });
    ui(f.api);
    fireEvent.click(await screen.findByRole("button", { name: "Remove permission" }));
    await waitFor(() => expect(f.calls).toEqual(["remove"]));
    await screen.findByRole("button", { name: "Remove permission" });
    expect(screen.queryByText("cancelled")).toBeNull();
    expect(screen.queryByText(/^Removed\./)).toBeNull();
    cleanup();
    const g = fake(allowed, { remove: () => Promise.reject({ code: "x", message: "Couldn't remove the rule." }) });
    ui(g.api);
    fireEvent.click(await screen.findByRole("button", { name: "Remove permission" }));
    await screen.findByText("Couldn't remove the rule.");
  });
});
