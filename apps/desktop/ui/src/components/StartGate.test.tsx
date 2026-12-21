import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { StartNotice, StartPhase } from "../ipc/types";
import { createMockApi } from "../ipc/mock";
import { App } from "./App";
import { StartGate } from "./StartGate";

afterEach(cleanup);

/** An api whose start the test moves along. */
function starting() {
  let push: (p: StartPhase) => void = () => {};
  const restartApp = vi.fn(async () => null);
  const api = {
    watchStart: async (on: (p: StartPhase) => void) => {
      push = on;
      return null;
    },
    restartApp,
  };
  return { api, restartApp, send: (p: StartPhase) => act(() => push(p)) };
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
    };
    render(<StartGate api={api}>{() => <p>the app</p>}</StartGate>);
    expect(await screen.findByRole("heading", { name: "Almend can't open your data" })).toBeTruthy();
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
