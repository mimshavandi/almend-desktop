import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { DiskEncryption } from "../ipc/types";
import { DISK_ENCRYPTION_URL, StoredOnThisComputer, diskText } from "./StoredOnThisComputer";
import { ToastProvider } from "./toast";

afterEach(cleanup);

function mount(answer: () => Promise<DiskEncryption>, opened: string[] = []) {
  const api = {
    diskEncryption: answer,
    dataProtection: async () => ({ state: "encrypted" }),
    recoveryKeyStatus: async () => ({ available: false, made_at: null, plain_copy: false }),
    openLink: async (url: string) => {
      opened.push(url);
      return null;
    },
  } as unknown as Api;
  return render(
    <ToastProvider>
      <StoredOnThisComputer api={api} />
    </ToastProvider>,
  );
}

describe("Settings › General › Stored on this computer", () => {
  it("says encrypted, naming how, and offers no page to open", async () => {
    mount(async () => ({ state: "encrypted", method: "file_vault" }));
    expect(await screen.findByText("Encrypted (FileVault)")).toBeTruthy();
    expect(screen.getByText(/doesn't protect a computer that is on and unlocked/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "How to turn on disk encryption" })).toBeNull();
  });

  it("says not encrypted and opens the page only when asked", async () => {
    const opened: string[] = [];
    mount(async () => ({ state: "not_encrypted", method: "file_vault" }), opened);
    expect(await screen.findByText("Not encrypted")).toBeTruthy();
    expect(opened).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "How to turn on disk encryption" }));
    await waitFor(() => expect(opened).toEqual([DISK_ENCRYPTION_URL]));
    expect(DISK_ENCRYPTION_URL.endsWith("/docs/user/disk-encryption.md")).toBe(true);
  });

  it("says can't tell, with the reason, and never calls it unencrypted", async () => {
    mount(async () => ({ state: "unknown", why: "no_luks_found" }));
    expect(await screen.findByText("Can't tell")).toBeTruthy();
    expect(screen.getByText(/found no LUKS disk encryption/)).toBeTruthy();
    expect(screen.queryByText("Not encrypted")).toBeNull();
    expect(screen.getByRole("button", { name: "How to turn on disk encryption" })).toBeTruthy();
  });

  it("every answer has words, and only the system's own answers are called a yes or a no", () => {
    expect(diskText({ state: "encrypted", method: "dm_crypt" }).badge).toBe("Encrypted (LUKS)");
    for (const why of ["windows_needs_admin", "no_luks_found", "no_answer"] as const) {
      const t = diskText({ state: "unknown", why });
      expect(t.badge).toBe("Can't tell");
      expect(t.help.length).toBeGreaterThan(20);
    }
  });

  it("shows a loading state, then a failure with Retry that asks again", async () => {
    let calls = 0;
    let release: (d: DiskEncryption) => void = () => {};
    mount(() => {
      calls += 1;
      if (calls === 1) return Promise.reject(new Error("boom"));
      return new Promise<DiskEncryption>((r) => (release = r));
    });
    expect(await screen.findByText(/Couldn't check how your disk is protected/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(calls).toBe(2));
    expect(screen.getByText(/Your computer's disk/).closest(".row")?.getAttribute("aria-busy")).toBe("true");
    release({ state: "encrypted", method: "dm_crypt" });
    expect(await screen.findByText("Encrypted (LUKS)")).toBeTruthy();
  });
});
