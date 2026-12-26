import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { DownloadState, KnowledgeStatus } from "../ipc/types";
import { SearchModelNeeded, downloadText, progressText } from "./BetterSearch";

afterEach(cleanup);

const status = (state: DownloadState, extra: Partial<KnowledgeStatus> = {}): KnowledgeStatus => ({
  setup: false,
  model: { id: "nomic-embed-text-v2-moe-q5_k_m", name: "Nomic Embed Text v2 MoE", size: 370_828_256, state },
  embedding: null,
  ...extra,
});

function fakeApi(initial: KnowledgeStatus) {
  let current = initial;
  const download = vi.fn(async () => {
    current = status({ state: "downloading", done: 10_000_000, total: 370_828_256, bytes_per_sec: 0 });
    return null;
  });
  const api = { knowledgeStatus: async () => current, knowledgeDownload: download } as unknown as Api;
  return { api, download };
}

const missing = status({ state: "not_downloaded" });

describe("the search model line in a project's Files card", () => {
  it("says what project search needs, with the size and Download, when the project has files", async () => {
    const { api } = fakeApi(missing);
    render(<SearchModelNeeded api={api} hasFiles />);
    await waitFor(() =>
      expect(screen.getByTestId("better-search-offer").textContent).toContain("Project search needs its search model (371 MB).")
    );
    expect(screen.getByTestId("better-search-download").textContent).toBe("Download");
  });

  it("is not shown for a project without files", async () => {
    const { api } = fakeApi(missing);
    const { container } = render(<SearchModelNeeded api={api} hasFiles={false} />);
    await new Promise((r) => setTimeout(r, 20));
    expect(container.textContent).toBe("");
  });

  it("is not shown when the model is there", async () => {
    const { api } = fakeApi(status({ state: "ready" }));
    const { container } = render(<SearchModelNeeded api={api} hasFiles />);
    await new Promise((r) => setTimeout(r, 20));
    expect(container.textContent).toBe("");
  });

  it("Download starts it and shows the bar with its progress", async () => {
    const { api, download } = fakeApi(missing);
    render(<SearchModelNeeded api={api} hasFiles />);
    fireEvent.click(await screen.findByTestId("better-search-download"));
    const bar = await screen.findByRole("progressbar", { name: "Search model" });
    expect(bar.getAttribute("aria-valuetext")).toBe("Downloading 10 MB of 371 MB");
    expect(download).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("better-search-offer")).toBeNull();
  });

  it("a download that stopped says why and offers Retry, which starts it again", async () => {
    const { api, download } = fakeApi(
      status({ state: "failed", message: "no connection.", done: 0, total: 370_828_256 })
    );
    render(<SearchModelNeeded api={api} hasFiles />);
    const offer = await screen.findByTestId("better-search-offer");
    expect(offer.textContent).toContain("The download stopped: no connection.");
    expect(screen.getByTestId("better-search-download").textContent).toBe("Retry");
    fireEvent.click(screen.getByTestId("better-search-download"));
    await waitFor(() => expect(download).toHaveBeenCalled());
  });

  it("a download that was left half done (paused) is offered again, with how far it got", async () => {
    const { api, download } = fakeApi(status({ state: "paused", done: 120_000_000, total: 370_828_256 }));
    render(<SearchModelNeeded api={api} hasFiles />);
    const offer = await screen.findByTestId("better-search-offer");
    expect(offer.textContent).toContain("The search model's download stopped at 120 MB of 371 MB.");
    fireEvent.click(screen.getByTestId("better-search-download"));
    await waitFor(() => expect(download).toHaveBeenCalledTimes(1));
  });

  it("says the passages are being improved once the model is there", async () => {
    const { api } = fakeApi(status({ state: "ready" }, { embedding: { done: 120, total: 480 } }));
    render(<SearchModelNeeded api={api} hasFiles />);
    await waitFor(() =>
      expect(screen.getByTestId("better-search-progress").textContent).toBe("Improving search: 120 of 480 passages.")
    );
  });
});

describe("download and progress text", () => {
  it("words each state of a download", () => {
    expect(downloadText({ state: "not_downloaded" })).toBeNull();
    expect(downloadText({ state: "ready" })).toBeNull();
    expect(downloadText({ state: "queued", resuming: false })).toBe("Starting…");
    expect(downloadText({ state: "verifying", total: 1 })).toBe("Checking the file…");
    expect(downloadText({ state: "paused", done: 120_000_000, total: 371_000_000 })).toBe("Paused at 120 MB of 371 MB");
    expect(downloadText({ state: "downloading", done: 120_000_000, total: 371_000_000, bytes_per_sec: 4_000_000 })).toBe(
      "Downloading 120 MB of 371 MB · 1 min left"
    );
  });

  it("covers downloading and improving search", () => {
    expect(progressText(null)).toBeNull();
    expect(progressText(status({ state: "ready" }, { embedding: { done: 120, total: 480 } }))).toBe(
      "Improving search: 120 of 480 passages."
    );
    expect(progressText(status({ state: "verifying", total: 1 }))).toBe("Downloading the search model…");
    expect(progressText(status({ state: "ready" }))).toBeNull();
  });
});
