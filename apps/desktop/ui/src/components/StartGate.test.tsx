import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { StartNotice, StartPhase } from "../ipc/types";
import { createMockApi } from "../ipc/mock";
import { App } from "./App";
import { LOST_COMPUTER_URL } from "./NodeSettings";
import { StartGate } from "./StartGate";

afterEach(cleanup);

/** An api whose start the test moves along. */
function starting() {
  let push: (p: StartPhase) => void = () => {};
  const restartApp = vi.fn(async () => null);
  const recoverWithKey = vi.fn(async (_text: string) => null);
  const startEmpty = vi.fn(async () => null);
  const openLink = vi.fn(async (_url: string) => true);
  const api = {
    watchStart: async (on: (p: StartPhase) => void) => {
      push = on;
      return null;
    },
    restartApp,
    recoverWithKey,
    startEmpty,
    openLink,
  };
  return { api, restartApp, recoverWithKey, startEmpty, openLink, send: (p: StartPhase) => act(() => push(p)) };
}

describe("The start (ADR-0038)", () => {
  it("draws nothing while it opens, says what the wait is for, then lets the app in", async () => {
    const s = starting();
    render(<StartGate api={s.api}>{() => <p>the app</p>}</StartGate>);
    expect(screen.queryByText("the app")).toBeNull();
    expect(screen.queryByRole("heading")).toBeNull();

    await s.send({ kind: "encrypting" });
    expect(screen.getByRole("heading", { name: "Encrypting your data" })).toBeTruthy();
    expect(screen.getByText("This takes a moment and doesn't change anything you see.")).toBeTruthy();
    // No Cancel: the work is a copy, not a change.
    expect(screen.queryByRole("button")).toBeNull();

    await s.send({ kind: "ready", notice: null, offer_recovery: false });
    expect(screen.getByText("the app")).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Encrypting your data" })).toBeNull();
  });

  it("says why the data can't be opened, offers Try again and copies the details", async () => {
    const s = starting();
    const copied = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { value: { writeText: copied }, configurable: true });
    render(<StartGate api={s.api}>{() => <p>the app</p>}</StartGate>);
    await s.send({ kind: "failed", details: "could not open the local database: disk gone", opened: false });

    expect(screen.getByRole("heading", { name: "Almend can't open your data" })).toBeTruthy();
    expect(screen.getByText(/Your data is still in its folder\./)).toBeTruthy();
    expect(screen.queryByText("the app")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Copy details" }));
    await waitFor(() => expect(copied).toHaveBeenCalledWith("could not open the local database: disk gone"));
    expect(await screen.findByRole("button", { name: "Copied" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(s.restartApp).toHaveBeenCalledOnce();
  });

  it("says it by case: the data opened and a later step failed", async () => {
    const s = starting();
    render(<StartGate api={s.api}>{() => <p>the app</p>}</StartGate>);
    await s.send({ kind: "failed", details: "could not finish starting: no menu", opened: true });
    expect(screen.getByRole("heading", { name: "Almend couldn't finish starting" })).toBeTruthy();
    expect(screen.getByText(/Almend opened your data but couldn't finish starting\./)).toBeTruthy();
    expect(screen.queryByText(/still in its folder/)).toBeNull();
  });

  it("says Couldn't copy when the clipboard refuses", async () => {
    const s = starting();
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async () => Promise.reject(new Error("no")) },
      configurable: true,
    });
    render(<StartGate api={s.api}>{() => <p>the app</p>}</StartGate>);
    await s.send({ kind: "failed", details: "x", opened: false });
    fireEvent.click(screen.getByRole("button", { name: "Copy details" }));
    expect(await screen.findByRole("button", { name: "Couldn't copy" })).toBeTruthy();
  });

  it("fails clearly when the start can't be followed at all", async () => {
    const api = {
      watchStart: async () => {
        throw { code: "internal", message: "no channel" };
      },
      restartApp: async () => null,
      recoverWithKey: async () => null,
      startEmpty: async () => null,
      openLink: async () => true,
    };
    render(<StartGate api={api}>{() => <p>the app</p>}</StartGate>);
    expect(await screen.findByRole("heading", { name: "Almend can't open your data" })).toBeTruthy();
  });
});

describe("When the key is missing (design \"Encrypted data\" §3)", () => {
  async function missing() {
    const s = starting();
    render(<StartGate api={s.api}>{() => <p>the app</p>}</StartGate>);
    await s.send({ kind: "key_missing", details: "the password store has no key for it" });
    return s;
  }

  it("says what happened, starts in the key field, and never shows the app", async () => {
    await missing();
    expect(screen.getByRole("heading", { name: "Almend can't open your data" })).toBeTruthy();
    expect(screen.getByText(/Your data is encrypted, and this computer's password store doesn't have the key\./)).toBeTruthy();
    expect(screen.getByText(/This happens after a reinstall, a new user account or a restored backup\./)).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByLabelText("Recovery key"));
    expect(screen.getByText("Your data is also on your paired Node, if you have one.")).toBeTruthy();
    expect(screen.getByText("Your encrypted data stays in the data folder until you delete it.")).toBeTruthy();
    expect(screen.queryByText("the app")).toBeNull();
    expect((screen.getByRole("button", { name: "Open my data" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("opens the data with the key; the app starts again from the backend and the key isn't kept", async () => {
    const s = await missing();
    let finish: () => void = () => {};
    s.recoverWithKey.mockImplementationOnce(() => new Promise<null>((r) => (finish = () => r(null))));
    fireEvent.change(screen.getByLabelText("Recovery key"), { target: { value: "k7qm 2xd9" } });
    fireEvent.click(screen.getByRole("button", { name: "Open my data" }));
    await waitFor(() => expect(s.recoverWithKey).toHaveBeenCalledWith("k7qm 2xd9"));
    // While it runs nothing else can be pressed.
    for (const name of ["Open my data", "Restore from a paired Node", "Start with an empty Almend"]) {
      expect((screen.getByRole("button", { name }) as HTMLButtonElement).disabled).toBe(true);
    }
    expect((screen.getByLabelText("Recovery key") as HTMLInputElement).disabled).toBe(true);
    await act(async () => finish());
    expect((screen.getByLabelText("Recovery key") as HTMLInputElement).value).toBe("");
    // The backend restarts the app: the page doesn't, and stays shut until it does.
    expect(s.restartApp).not.toHaveBeenCalled();
    expect((screen.getByRole("button", { name: "Start with an empty Almend" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("says what is wrong under the field and lets the person try again", async () => {
    const s = await missing();
    for (const [code, message] of [
      ["recovery_shape", "That isn't a recovery key. It has 14 groups of four letters and digits."],
      ["recovery_wrong", "That recovery key doesn't open this data. Check it for a typo."],
    ] as const) {
      s.recoverWithKey.mockRejectedValueOnce({ code, message });
      fireEvent.change(screen.getByLabelText("Recovery key"), { target: { value: "ABCD" } });
      fireEvent.click(screen.getByRole("button", { name: "Open my data" }));
      expect(await screen.findByText(message)).toBeTruthy();
      expect(screen.getByLabelText("Recovery key").getAttribute("aria-invalid")).toBe("true");
    }
    // A mistyped key stays so the typo can be found; the buttons work again.
    expect((screen.getByLabelText("Recovery key") as HTMLInputElement).value).toBe("ABCD");
    expect((screen.getByRole("button", { name: "Open my data" }) as HTMLButtonElement).disabled).toBe(false);
    s.recoverWithKey.mockRejectedValueOnce({ code: "recovery_key", message: "the password store can't be reached" });
    fireEvent.click(screen.getByRole("button", { name: "Open my data" }));
    expect(await screen.findByText("Couldn't open your data. the password store can't be reached")).toBeTruthy();
    // Any other failure leaves no copy of the key on the page.
    expect((screen.getByLabelText("Recovery key") as HTMLInputElement).value).toBe("");
    expect(s.restartApp).not.toHaveBeenCalled();
  });

  it("says an unfinished move of the old data is in the way", async () => {
    const s = await missing();
    const message = "Almend is part-way through setting your old data aside. Choose Start with an empty Almend to finish, or close and open Almend again.";
    s.recoverWithKey.mockRejectedValueOnce({ code: "recovery_pending", message });
    fireEvent.change(screen.getByLabelText("Recovery key"), { target: { value: "ABCD" } });
    fireEvent.click(screen.getByRole("button", { name: "Open my data" }));
    expect(await screen.findByText(`Couldn't open your data. ${message}`)).toBeTruthy();
    expect(s.restartApp).not.toHaveBeenCalled();
  });

  it("opens the Node's help and starts empty only by choice, deleting nothing itself", async () => {
    const s = await missing();
    fireEvent.click(screen.getByRole("button", { name: "Restore from a paired Node" }));
    await waitFor(() => expect(s.openLink).toHaveBeenCalledWith(LOST_COMPUTER_URL));
    expect(s.startEmpty).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Start with an empty Almend" }));
    await waitFor(() => expect(s.startEmpty).toHaveBeenCalledOnce());
    // The backend starts the app again; the page doesn't.
    expect(s.restartApp).not.toHaveBeenCalled();
  });

  it("says when the data couldn't be moved aside and doesn't start again", async () => {
    const s = await missing();
    s.startEmpty.mockRejectedValueOnce({ code: "io", message: "Couldn't move the data aside. permission denied" });
    fireEvent.click(screen.getByRole("button", { name: "Start with an empty Almend" }));
    expect(await screen.findByText("Couldn't move the data aside. permission denied")).toBeTruthy();
    expect(s.restartApp).not.toHaveBeenCalled();
  });

  it("shows the file in the way, and the leftover marker, whole and with the file's path", async () => {
    const taken =
      "Couldn't move your data aside: a file named /data/almend.sqlite3.set-aside-8 is already in the data folder. Move it somewhere else, then open Almend again.";
    const left =
      "Couldn't move your data aside. Your data is back where it was, but a leftover file (/data/almend.sqlite3.set-aside-pending) would move it aside the next time Almend opens. Close Almend and delete that file first.";
    const s = await missing();
    for (const message of [taken, left]) {
      s.startEmpty.mockRejectedValueOnce({ code: "io", message });
      fireEvent.click(screen.getByRole("button", { name: "Start with an empty Almend" }));
      expect(await screen.findByText(message)).toBeTruthy();
    }
    expect(s.restartApp).not.toHaveBeenCalled();
  });

  it("says a data folder that can't be read, with Try again", async () => {
    const s = starting();
    render(<StartGate api={s.api}>{() => <p>the app</p>}</StartGate>);
    await s.send({ kind: "unreadable", details: "Almend can't read its data folder: no such device" });
    expect(screen.getByText("Almend can't read its data folder. Check that the disk is connected and you may open it.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(s.restartApp).toHaveBeenCalledOnce();
  });
});

function open(notice: StartNotice | null, api: Api = createMockApi()) {
  return render(<App api={api} startNotice={notice} />);
}

describe("What the start says over the app", () => {
  it("thanks no one when nothing happened", async () => {
    open(null);
    await waitFor(() => expect(screen.queryByTestId("start-notice")).toBeNull());
    expect(screen.queryByText("Your data is encrypted.")).toBeNull();
  });

  it("says in a toast that the data is encrypted now", async () => {
    open({ kind: "encrypted" });
    expect(await screen.findByText("Your data is encrypted.")).toBeTruthy();
    expect(screen.queryByTestId("start-notice")).toBeNull();
  });

  it("says what was brought over from the earlier version, and that the earlier copies are untouched", async () => {
    open({ kind: "brought_over", data_files: 12, model_files: 0, keys: 2, skipped: ["provider/anthropic"] });
    expect(
      await screen.findByText(/Brought over your chats and settings, 2 saved keys from the earlier version\./),
    ).toBeTruthy();
    expect(screen.getByText(/The earlier copies are untouched/)).toBeTruthy();
    expect(screen.getByText(/weren't brought over: provider\/anthropic\. Add them again in Settings/)).toBeTruthy();
  });

  it("says a failed encryption left everything as it was, with Try again and Copy details", async () => {
    const api = createMockApi();
    const restart = vi.fn(async () => null);
    api.restartApp = restart;
    open({ kind: "not_encrypted", reason: "encryption_failed", details: "disk full" }, api);
    const notice = await screen.findByTestId("start-notice");
    expect(notice.textContent).toContain(
      "Almend couldn't encrypt your data, so it is still stored as before. Nothing was lost.",
    );
    fireEvent.click(within(notice).getByText("Try again"));
    expect(restart).toHaveBeenCalledOnce();
    expect(within(notice).getByText("Copy details")).toBeTruthy();
    fireEvent.click(within(notice).getByText("Dismiss"));
    expect(screen.queryByTestId("start-notice")).toBeNull();
  });

  it("says when there is no password store to keep a key in", async () => {
    open({ kind: "not_encrypted", reason: "no_password_store", details: "no secret service" });
    const notice = await screen.findByTestId("start-notice");
    expect(notice.textContent).toContain("couldn't use your system's password store to keep a key");
  });
});
