import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockApi } from "../ipc/mock";
import type { Api } from "../ipc/commands";
import type { RecoveryStatus } from "../ipc/types";
import { CLIPBOARD_MS, RecoveryKeyDialog, keyLines, keySpoken } from "./RecoveryKeyDialog";
import { StoredOnThisComputer, madeOn } from "./StoredOnThisComputer";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const made = (generation = 1) => ({ key: KEY, generation });
const KEY = "K7QM-2XD9-HTR4-WB6N-3FPA-Y8CE-V5ZJ-4GLU-H2SD-9XTQ-MN7R-KB3W-E6PA-C8YF";

function Host({ api, onMade }: { api: Api; onMade?: (s: RecoveryStatus) => void }) {
  const [open, setOpen] = useState(true);
  return (
    <TooltipProvider>
      <RecoveryKeyDialog api={api} open={open} onOpenChange={setOpen} onMade={onMade ?? (() => {})} />
      <p>{open ? "dialog open" : "dialog closed"}</p>
    </TooltipProvider>
  );
}

function apiWith(over: Partial<Api> = {}): Api {
  return { ...createMockApi(), recoveryKeyMake: async () => made(), ...over };
}

describe("The text of the key", () => {
  it("is two lines of seven groups, read group by group", () => {
    expect(keyLines(KEY)).toEqual([
      "K7QM-2XD9-HTR4-WB6N-3FPA-Y8CE-V5ZJ",
      "4GLU-H2SD-9XTQ-MN7R-KB3W-E6PA-C8YF",
    ]);
    expect(keySpoken(KEY).startsWith("K 7 Q M, 2 X D 9, H T R 4")).toBe(true);
  });
});

describe("Save your recovery key", () => {
  it("shows the key once, as text, with what the person can do with it", async () => {
    const make = vi.fn(async () => made());
    render(<Host api={apiWith({ recoveryKeyMake: make })} />);
    const key = await screen.findByTestId("recovery-key");
    await waitFor(() => expect(key.textContent).toContain("K7QM-2XD9"));
    expect(key.textContent).toContain("4GLU-H2SD-9XTQ");
    expect(key.getAttribute("aria-label")).toContain("K 7 Q M, 2 X D 9");
    expect(screen.getByText("Save your recovery key")).toBeTruthy();
    expect(screen.getByText(/Almend doesn't keep it and can't show it again/)).toBeTruthy();
    for (const name of ["Copy", "Save as a file…", "Print…", "Not now", "I saved it"]) {
      expect(screen.getByRole("button", { name })).toBeTruthy();
    }
    // One key for one opening.
    expect(make).toHaveBeenCalledOnce();
  });

  it("copies the key and says so for three seconds", async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<Host api={apiWith()} />);
    await waitFor(() => expect((screen.getByRole("button", { name: "Copy" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(KEY));
    expect(await screen.findByRole("button", { name: "Copied" })).toBeTruthy();
    expect(within(screen.getByRole("dialog")).getAllByRole("status").some((s) => s.textContent === "Copied")).toBe(true);
  });

  it("clears the clipboard after a minute and when the dialog closes, only while it still holds the key", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      let clip = "";
      const writeText = vi.fn(async (t: string) => {
        clip = t;
      });
      Object.defineProperty(navigator, "clipboard", {
        value: { writeText, readText: async () => clip },
        configurable: true,
      });
      render(<Host api={apiWith()} />);
      await waitFor(() => expect((screen.getByRole("button", { name: "Copy" }) as HTMLButtonElement).disabled).toBe(false));
      fireEvent.click(screen.getByRole("button", { name: "Copy" }));
      await waitFor(() => expect(clip).toBe(KEY));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(CLIPBOARD_MS - 1000);
      });
      expect(clip).toBe(KEY);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1500);
      });
      await waitFor(() => expect(clip).toBe(""));

      // Copied again, then something else was copied: closing leaves it alone.
      fireEvent.click(screen.getByRole("button", { name: /Copied|Copy/ }));
      await waitFor(() => expect(clip).toBe(KEY));
      clip = "something else";
      fireEvent.click(screen.getByRole("button", { name: "Not now" }));
      await waitFor(() => expect(screen.getByText("dialog closed")).toBeTruthy());
      expect(clip).toBe("something else");
      cleanup();

      // Copied and closed with the key still there: cleared at once.
      clip = "";
      render(<Host api={apiWith()} />);
      await waitFor(() => expect((screen.getByRole("button", { name: "Copy" }) as HTMLButtonElement).disabled).toBe(false));
      fireEvent.click(screen.getByRole("button", { name: "Copy" }));
      await waitFor(() => expect(clip).toBe(KEY));
      fireEvent.click(screen.getByRole("button", { name: "Not now" }));
      await waitFor(() => expect(clip).toBe(""));
    } finally {
      vi.useRealTimers();
    }
  });

  it("clears at once a copy that finished after the dialog closed, with no timer left", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      let clip = "";
      let finish: () => void = () => {};
      const writeText = vi.fn((t: string) => {
        if (t === "") {
          clip = "";
          return Promise.resolve();
        }
        // The copy is still on its way when the dialog closes.
        return new Promise<void>((resolve) => {
          finish = () => {
            clip = t;
            resolve();
          };
        });
      });
      Object.defineProperty(navigator, "clipboard", {
        value: { writeText, readText: async () => clip },
        configurable: true,
      });
      render(<Host api={apiWith()} />);
      await waitFor(() => expect((screen.getByRole("button", { name: "Copy" }) as HTMLButtonElement).disabled).toBe(false));
      fireEvent.click(screen.getByRole("button", { name: "Copy" }));
      fireEvent.click(screen.getByRole("button", { name: "Not now" }));
      await waitFor(() => expect(screen.getByText("dialog closed")).toBeTruthy());
      await act(async () => finish());
      await waitFor(() => expect(clip).toBe(""));
      // No timer is left to clear something copied later.
      clip = "copied later";
      await act(async () => {
        await vi.advanceTimersByTimeAsync(CLIPBOARD_MS + 1000);
      });
      expect(clip).toBe("copied later");
    } finally {
      vi.useRealTimers();
    }
  });

  it("forgets a key that arrives after the dialog was closed, and when the page goes away", async () => {
    let release: (m: { key: string; generation: number }) => void = () => {};
    const discard = vi.fn(async () => null);
    const slow = apiWith({
      recoveryKeyMake: () => new Promise((r) => (release = r)),
      recoveryKeyDiscard: discard,
    });
    render(<Host api={slow} />);
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    // Nothing was made yet, so there is nothing to forget.
    expect(discard).not.toHaveBeenCalled();
    release(made(7));
    // The late key is forgotten by its own number, and never shown.
    await waitFor(() => expect(discard).toHaveBeenCalledWith(7));
    expect(screen.queryByTestId("recovery-key")).toBeNull();
    cleanup();

    const d2 = vi.fn(async () => null);
    render(<Host api={apiWith({ recoveryKeyDiscard: d2 })} />);
    await screen.findByTestId("recovery-key");
    cleanup();
    expect(d2).toHaveBeenCalledWith(1);
  });

  it("says what failed and keeps the key on screen when saving or printing fails", async () => {
    const api = apiWith({
      recoveryKeySave: async () => {
        throw { code: "io", message: "disk full" };
      },
      recoveryKeyPrint: async () => {
        throw { code: "io", message: "no printer" };
      },
    });
    render(<Host api={api} />);
    await waitFor(() => expect((screen.getByRole("button", { name: "Print…" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "Save as a file…" }));
    expect(await screen.findByText("Couldn't save the file. Try Copy instead.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Print…" }));
    expect(await screen.findByText("Couldn't print. Try Copy instead.")).toBeTruthy();
    expect(screen.getByTestId("recovery-key").textContent).toContain("K7QM");
  });

  it("stores the key only when the person says they saved it", async () => {
    const confirm = vi.fn(async () => ({ available: true, made_at: 1_766_200_000, plain_copy: false }));
    const discard = vi.fn(async () => null);
    const onMade = vi.fn();
    render(<Host api={apiWith({ recoveryKeyConfirm: confirm, recoveryKeyDiscard: discard })} onMade={onMade} />);
    await waitFor(() => expect((screen.getByRole("button", { name: "I saved it" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "I saved it" }));
    await waitFor(() => expect(screen.getByText("dialog closed")).toBeTruthy());
    expect(confirm).toHaveBeenCalledOnce();
    expect(onMade).toHaveBeenCalledWith({ available: true, made_at: 1_766_200_000, plain_copy: false });
    // What is stored is the key that was on the screen.
    expect(confirm).toHaveBeenCalledWith(1);
  });

  it("forgets the key on Not now and on Esc, and stores nothing", async () => {
    for (const how of ["button", "escape"] as const) {
      const confirm = vi.fn(async () => ({ available: true, made_at: 1, plain_copy: false }));
      const discard = vi.fn(async () => null);
      render(<Host api={apiWith({ recoveryKeyConfirm: confirm, recoveryKeyDiscard: discard })} />);
      await screen.findByTestId("recovery-key");
      if (how === "button") fireEvent.click(screen.getByRole("button", { name: "Not now" }));
      else {
        // Focus starts on the Close button, whose tooltip is open: the first Esc closes that.
        fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
        if (screen.queryByRole("dialog") !== null) {
          fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
        }
      }
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(screen.getByText("dialog closed")).toBeTruthy();
      expect(discard).toHaveBeenCalledOnce();
      expect(discard).toHaveBeenCalledWith(1);
      expect(confirm).not.toHaveBeenCalled();
      cleanup();
    }
  });

  it("stays open with the reason when the key can't be stored, and can try again", async () => {
    let fail = true;
    const confirm = vi.fn(async () => {
      if (fail) throw { code: "recovery_key", message: "the password store can't be reached" };
      return { available: true, made_at: 2, plain_copy: false };
    });
    render(<Host api={apiWith({ recoveryKeyConfirm: confirm })} />);
    await waitFor(() => expect((screen.getByRole("button", { name: "I saved it" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "I saved it" }));
    expect(await screen.findByText(/Couldn't store the recovery key. the password store can't be reached/)).toBeTruthy();
    expect(screen.getByText("dialog open")).toBeTruthy();
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "I saved it" }));
    await waitFor(() => expect(screen.getByText("dialog closed")).toBeTruthy());
  });

  it("says when a key couldn't be made, and tries again", async () => {
    let fail = true;
    const make = vi.fn(async () => {
      if (fail) throw { code: "internal", message: "no randomness" };
      return made();
    });
    render(<Host api={apiWith({ recoveryKeyMake: make })} />);
    expect(await screen.findByText(/Couldn't make a recovery key. no randomness/)).toBeTruthy();
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect((await screen.findByTestId("recovery-key")).textContent).toBeTruthy();
    await waitFor(() => expect(screen.getByTestId("recovery-key").textContent).toContain("K7QM"));
  });
});

describe("Settings › Stored on this computer › Recovery key", () => {
  function card(api: Api) {
    return render(
      <TooltipProvider>
        <ToastProvider>
          <StoredOnThisComputer api={api} />
        </ToastProvider>
      </TooltipProvider>,
    );
  }

  it("says Not made until a key is made, then when, and offers a new one", async () => {
    let made: number | null = null;
    const api = apiWith({
      recoveryKeyStatus: async () => ({ available: true, made_at: made, plain_copy: false }),
      recoveryKeyConfirm: async () => {
        made = 1_766_200_000;
        return { available: true, made_at: made, plain_copy: false };
      },
    });
    card(api);
    const row = await screen.findByTestId("recovery-row");
    expect(within(row).getByText("Not made")).toBeTruthy();
    expect(within(row).getByText(/A recovery key opens your data again if this computer's password store loses/)).toBeTruthy();
    fireEvent.click(within(row).getByRole("button", { name: "Make a recovery key" }));
    await waitFor(() => expect((screen.getByRole("button", { name: "I saved it" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "I saved it" }));
    await waitFor(() => expect(within(row).queryByText("Not made")).toBeNull());
    expect(within(row).getByText(new RegExp(`Made on ${madeOn(1_766_200_000)}. Making a new one stops the old one working. Backups made before then still open with the old key.`))).toBeTruthy();
    expect(within(row).getByRole("button", { name: "Make a new recovery key" })).toBeTruthy();
    expect(madeOn(1_766_200_000)).toMatch(/^\d{1,2} \w{3} 2025$/);
  });

  it("says how Your chats and settings are stored, and Try again when they aren't encrypted", async () => {
    const restart = vi.fn(async () => null);
    card(apiWith({ dataProtection: async () => ({ state: "encrypted" }) }));
    const row = await screen.findByTestId("data-row");
    await waitFor(() => expect(within(row).getByText("Encrypted")).toBeTruthy());
    expect(within(row).getByText(/It doesn't protect against a program running as you/)).toBeTruthy();
    expect(within(row).queryByRole("button", { name: "Try again" })).toBeNull();
    cleanup();
    for (const [reason, line] of [
      ["no_password_store", "Almend couldn't use your system's password store to keep a key."],
      ["encryption_failed", "Encrypting your data didn't finish. Nothing was lost."],
    ] as const) {
      card(apiWith({ dataProtection: async () => ({ state: "not_encrypted", reason }), restartApp: restart }));
      const r = await screen.findByTestId("data-row");
      await waitFor(() => expect(within(r).getByText("Not encrypted")).toBeTruthy());
      expect(within(r).getByText(line)).toBeTruthy();
      cleanup();
    }
    card(apiWith({ dataProtection: async () => ({ state: "not_encrypted", reason: "encryption_failed" }), restartApp: restart }));
    fireEvent.click(await screen.findByRole("button", { name: "Try again" }));
    expect(restart).toHaveBeenCalledOnce();
  });

  it("says a copy from before encryption is still in the data folder, until it isn't", async () => {
    let plain = true;
    card(apiWith({ recoveryKeyStatus: async () => ({ available: true, made_at: null, plain_copy: plain }) }));
    expect(await screen.findByText(/A copy from before encryption is still in your data folder\. Almend deletes it once you've saved a recovery key, or after 7 days\./)).toBeTruthy();
    cleanup();
    plain = false;
    card(apiWith({ recoveryKeyStatus: async () => ({ available: true, made_at: null, plain_copy: plain }) }));
    await screen.findByTestId("recovery-row");
    expect(screen.queryByTestId("plain-copy")).toBeNull();
  });

  it("is not there when the data isn't encrypted, and has its own error with Retry", async () => {
    card(apiWith({ recoveryKeyStatus: async () => ({ available: false, made_at: null, plain_copy: false }) }));
    await waitFor(() => expect(screen.queryByText("Recovery key")).toBeNull());
    cleanup();
    let fail = true;
    card(
      apiWith({
        recoveryKeyStatus: async () => {
          if (fail) throw { code: "internal", message: "nope" };
          return { available: true, made_at: null, plain_copy: false };
        },
      }),
    );
    expect(await screen.findByText(/Couldn't check the recovery key. nope/)).toBeTruthy();
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByTestId("recovery-row")).toBeTruthy();
  });
});

describe("The start offers the dialog once", () => {
  it("opens by itself when the start says so, and not otherwise", async () => {
    const { App } = await import("./App");
    render(<App api={apiWith()} offerRecovery startNotice={{ kind: "encrypted" }} />);
    expect(await screen.findByRole("dialog", { name: "Save your recovery key" })).toBeTruthy();
    cleanup();
    render(<App api={apiWith()} />);
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Save your recovery key" })).toBeNull());
  });
});
