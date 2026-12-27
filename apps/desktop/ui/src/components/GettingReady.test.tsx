import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { DownloadState, KnowledgeStatus } from "../ipc/types";
import { SetupGate } from "./GettingReady";

afterEach(cleanup);

const SIZE = 370_828_256;
const status = (state: DownloadState, setup = true): KnowledgeStatus => ({
  setup,
  model: { id: "nomic-embed-text-v2-moe-q5_k_m", name: "Nomic Embed Text v2 MoE", size: SIZE, state },
  embedding: null,
});

function fakeApi(initial: KnowledgeStatus) {
  let current = initial;
  const set = (s: KnowledgeStatus) => {
    current = s;
  };
  const download = vi.fn(async () => {
    set(status({ state: "downloading", done: 120_000_000, total: SIZE, bytes_per_sec: 6_000_000 }));
    return null;
  });
  const skip = vi.fn(async () => {
    set({ ...current, setup: false });
    return null;
  });
  const api = { knowledgeStatus: async () => current, knowledgeDownload: download, knowledgeSkipSetup: skip } as unknown as Api;
  return { api, download, skip, set };
}

const app = <p data-testid="app">The chat window</p>;

describe("Getting ready", () => {
  it("downloads the model before the chat window opens, with the size and a progress bar", async () => {
    const { api, download } = fakeApi(status({ state: "not_downloaded" }));
    render(<SetupGate api={api}>{app}</SetupGate>);
    expect(await screen.findByRole("heading", { name: "Getting ready" })).toBeTruthy();
    expect(screen.getByTestId("getting-ready").textContent).toContain("About 371 MB, once.");
    const bar = await screen.findByRole("progressbar", { name: "Search model" });
    expect(bar.getAttribute("aria-valuetext")).toBe("Downloading 120 MB of 371 MB · less than a minute left");
    expect(download).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("app")).toBeNull();
  });

  it("opens the app by itself once the model is checked and ready", async () => {
    const { api, set } = fakeApi(status({ state: "verifying", total: SIZE }));
    render(<SetupGate api={api}>{app}</SetupGate>);
    expect(await screen.findByText("Checking the file…")).toBeTruthy();
    set(status({ state: "ready" }, false));
    await waitFor(() => expect(screen.getByTestId("app")).toBeTruthy(), { timeout: 4000 });
  });

  it("Skip for now opens the app without the model", async () => {
    const { api, skip } = fakeApi(status({ state: "downloading", done: 1, total: SIZE, bytes_per_sec: 1 }));
    render(<SetupGate api={api}>{app}</SetupGate>);
    fireEvent.click(await screen.findByTestId("getting-ready-skip"));
    await waitFor(() => expect(screen.getByTestId("app")).toBeTruthy());
    expect(skip).toHaveBeenCalledTimes(1);
  });

  it("a failed download says why, offers Retry and Skip for now, and doesn't start by itself", async () => {
    const { api, download } = fakeApi(status({ state: "failed", message: "no connection.", done: 0, total: SIZE }));
    render(<SetupGate api={api}>{app}</SetupGate>);
    expect((await screen.findByTestId("getting-ready")).textContent).toContain("The download stopped: no connection.");
    expect(screen.getByTestId("getting-ready-skip")).toBeTruthy();
    expect(download).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("getting-ready-retry"));
    await waitFor(() => expect(download).toHaveBeenCalledTimes(1));
  });

  it("Retry moves focus to the progress once it is shown, not to the page", async () => {
    const { api, download } = fakeApi(status({ state: "failed", message: "no connection.", done: 0, total: SIZE }));
    render(<SetupGate api={api}>{app}</SetupGate>);
    const retry = await screen.findByTestId("getting-ready-retry");
    retry.focus();
    fireEvent.click(retry);
    await waitFor(() => expect(download).toHaveBeenCalledTimes(1));
    const progress = await screen.findByRole("status");
    await waitFor(() => expect(document.activeElement).toBe(progress));
  });

  it("a download left half done by a quit continues by itself", async () => {
    const { api, download } = fakeApi(status({ state: "paused", done: 100_000_000, total: SIZE }));
    render(<SetupGate api={api}>{app}</SetupGate>);
    await screen.findByTestId("getting-ready");
    await waitFor(() => expect(download).toHaveBeenCalledTimes(1));
  });

  it("is not shown when it isn't due, or when the status can't be read", async () => {
    const due = fakeApi(status({ state: "ready" }, false));
    render(<SetupGate api={due.api}>{app}</SetupGate>);
    expect(await screen.findByTestId("app")).toBeTruthy();
    cleanup();
    const broken = { knowledgeStatus: async () => Promise.reject(new Error("no")) } as unknown as Api;
    render(<SetupGate api={broken}>{app}</SetupGate>);
    expect(await screen.findByTestId("app")).toBeTruthy();
  });
});
