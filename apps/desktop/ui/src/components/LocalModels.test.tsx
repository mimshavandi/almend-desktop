// Remove with Undo and Cancel download on the On this device rows (#176).
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { DownloadState, LocalModelEvent, LocalModelRow } from "../ipc/types";
import { LocalModelsCard, bestFitFirst } from "./LocalModels";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

function row(state: DownloadState, over: Partial<LocalModelRow> = {}): LocalModelRow {
  return {
    id: "qwen3-8b",
    origin: "catalog",
    on_list: true,
    location: null,
    model_ref: "local:qwen3-8b",
    name: "Qwen3 8B",
    repo: "Qwen/Qwen3-8B-GGUF",
    quant: "Q4_K_M",
    size: 5_027_783_488,
    params_b: 8.2,
    capabilities: ["chat"],
    license: "apache-2.0",
    license_warning: false,
    card_url: "https://huggingface.co/Qwen/Qwen3-8B-GGUF",
    notes: "",
    state,
    fit: { status: "ready", estimated: false, reason: "Fits.", suggested_quant: null, need_bytes: 0, n_ctx: 0, split: false },
    traits: null,
    remove_blocked: null,
    ...over,
  };
}

/** A backend for one row: records calls and sends row updates like the app does. */
function fake(initial: LocalModelRow) {
  let sink: ((e: LocalModelEvent) => void) | null = null;
  let current = initial;
  const calls: string[] = [];
  const send = (r: LocalModelRow) => {
    current = r;
    act(() => sink?.({ type: "changed", row: r }));
  };
  const api = {
    modelCheckResult: async () => null,
    listHiddenLocalModels: async () => [],
    denylistStatus: async () => ({ state: "active", issued: "2026-12-20", stale: false, message: null }),
    watchLocalModels: async (on: (e: LocalModelEvent) => void) => ((sink = on), [current]),
    removeLocalModel: async (id: string) => {
      calls.push(`remove ${id}`);
      send({ ...current, removing: true });
      return null;
    },
    undoRemoveLocalModel: async (id: string) => {
      calls.push(`undo ${id}`);
      send({ ...current, removing: false });
      return null;
    },
    pauseDownload: async (id: string) => {
      calls.push(`pause ${id}`);
      return null;
    },
    downloadModel: async (id: string) => {
      calls.push(`download ${id}`);
      return null;
    },
    cancelDownload: async (id: string) => {
      calls.push(`cancel ${id}`);
      send({ ...current, state: { state: "not_downloaded" } });
      return null;
    },
  } as unknown as Api;
  return { api, calls, send };
}

let changed = 0;
const ui = (api: Api, r: LocalModelRow) =>
  render(
    <TooltipProvider>
      <ToastProvider>
        <LocalModelsCard api={api} initial={[r]} onReady={() => (changed += 1)} />
      </ToastProvider>
    </TooltipProvider>,
  );

describe("On this device: Remove and Cancel download (#176)", () => {
  it("removes at once with Undo on the toast and on the row; Undo brings it back", async () => {
    const r = row({ state: "ready" });
    const { api, calls } = fake(r);
    ui(api, r);
    changed = 0;
    fireEvent.click(await screen.findByRole("button", { name: "Remove Qwen3 8B (5.0 GB)" }));
    await screen.findByText("Qwen3 8B removed (5.0 GB)");
    expect(calls).toEqual(["remove qwen3-8b"]);
    expect(changed).toBe(1);
    // The row says so and offers Undo too; Remove is gone meanwhile.
    expect(await screen.findByText("Removed. The file is deleted in a few seconds.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Remove Qwen3 8B/ })).toBeNull();
    // The toast's Undo (the row's is "Undo removing Qwen3 8B").
    expect(screen.getByRole("button", { name: "Undo removing Qwen3 8B" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await screen.findByText("Qwen3 8B restored");
    expect(calls).toEqual(["remove qwen3-8b", "undo qwen3-8b"]);
    expect(changed).toBe(2);
    expect(await screen.findByRole("button", { name: "Remove Qwen3 8B (5.0 GB)" })).toBeTruthy();
  });

  it("Undo on the row works without the toast", async () => {
    const r = row({ state: "ready" }, { removing: true });
    const { api, calls } = fake(r);
    ui(api, r);
    fireEvent.click(await screen.findByRole("button", { name: "Undo removing Qwen3 8B" }));
    await screen.findByText("Qwen3 8B restored");
    expect(calls).toEqual(["undo qwen3-8b"]);
  });

  it("after the undo window the row is not downloaded, and a failed removal says why", async () => {
    const r = row({ state: "ready" }, { removing: true });
    const { api, send } = fake(r);
    ui(api, r);
    await screen.findByText("Removed. The file is deleted in a few seconds.");
    send({ ...r, removing: false, state: { state: "not_downloaded" } });
    expect(await screen.findByRole("button", { name: "Download model" })).toBeTruthy();
    send({ ...r, removing: false, remove_error: "Qwen3 8B is answering. Try again when it finishes." });
    expect(await screen.findByText(/Couldn't remove Qwen3 8B\. Qwen3 8B is answering/)).toBeTruthy();
  });

  it("a model Almend may not delete shows Remove disabled with the reason", async () => {
    const reason = "This model is in a folder you chose (/models). Almend doesn't delete files there; remove it in your file manager.";
    const r = row({ state: "ready" }, { remove_blocked: reason });
    const { api } = fake(r);
    ui(api, r);
    const btn = (await screen.findByRole("button", { name: "Remove Qwen3 8B (5.0 GB)" })) as HTMLButtonElement;
    expect(btn.disabled).toBe(true);
    expect(document.getElementById(btn.getAttribute("aria-describedby") ?? "")?.textContent).toBe(reason);
  });

  it.each([
    ["downloading", { state: "downloading", done: 1e9, total: 5e9, bytes_per_sec: 1e7 }],
    ["paused", { state: "paused", done: 1e9, total: 5e9 }],
  ] as const)("cancels a %s download", async (_, state) => {
    const r = row(state as DownloadState);
    const { api, calls } = fake(r);
    ui(api, r);
    fireEvent.click(await screen.findByRole("button", { name: "Cancel download of Qwen3 8B" }));
    await screen.findByText("Download of Qwen3 8B cancelled");
    expect(calls).toEqual(["cancel qwen3-8b"]);
    await waitFor(() => expect(screen.getByRole("button", { name: "Download model" })).toBeTruthy());
  });
});

describe("On this device: the download controls are icon buttons on the progress line", () => {
  const downloading = { state: "downloading", done: 1e9, total: 5e9, bytes_per_sec: 1e7 } as const;
  const paused = { state: "paused", done: 1e9, total: 5e9 } as const;

  it("Pause and Cancel are icon-only, named, and on one line with the bar and the size", async () => {
    const r = row(downloading as DownloadState);
    const { api, calls } = fake(r);
    ui(api, r);
    const pause = await screen.findByRole("button", { name: "Pause download of Qwen3 8B" });
    const cancel = screen.getByRole("button", { name: "Cancel download of Qwen3 8B" });
    // No text on either button; no stacked text buttons left in the action column.
    expect(pause.textContent).toBe("");
    expect(cancel.textContent).toBe("");
    expect(screen.queryByRole("button", { name: "Pause" })).toBeNull();
    // Same line: the bar, the size and time, then Pause, then Cancel, in this order.
    const strip = pause.closest("[data-testid=dl-strip]") as HTMLElement;
    expect(strip).toBe(cancel.closest("[data-testid=dl-strip]"));
    expect(strip.contains(screen.getByRole("progressbar"))).toBe(true);
    expect(strip.textContent).toContain("1.0 GB of 5.0 GB");
    const order = [...strip.querySelectorAll("[role=progressbar], .dl-text, button")].map((e) => e.getAttribute("role") ?? e.tagName);
    expect(order).toEqual(["progressbar", "SPAN", "BUTTON", "BUTTON"]);
    // The target is the 28 px small icon button, above WCAG 2.2's 24 px minimum.
    expect(pause.className).toContain("dn-iconbtn-sm");
    fireEvent.click(pause);
    await waitFor(() => expect(calls).toEqual(["pause qwen3-8b"]));
  });

  it("a paused row shows Resume in place of Pause, and Resume continues the download", async () => {
    const r = row(paused as DownloadState);
    const { api, calls } = fake(r);
    ui(api, r);
    const resume = await screen.findByRole("button", { name: "Resume download of Qwen3 8B" });
    expect(resume.textContent).toBe("");
    expect(screen.queryByRole("button", { name: /^Pause download/ })).toBeNull();
    expect(resume.closest("[data-testid=dl-strip]")?.textContent).toContain("Paused at 1.0 GB of 5.0 GB");
    fireEvent.click(resume);
    await waitFor(() => expect(calls).toEqual(["download qwen3-8b"]));
  });

  it("a queued row has Pause and Cancel on its line too", async () => {
    const r = row({ state: "queued", resuming: false });
    const { api } = fake(r);
    ui(api, r);
    const pause = await screen.findByRole("button", { name: "Pause download of Qwen3 8B" });
    expect(pause.closest("[data-testid=dl-strip]")?.textContent).toContain("Starting…");
    expect(screen.getByRole("button", { name: "Cancel download of Qwen3 8B" })).toBeTruthy();
  });

  it.each([
    ["Pause download of Qwen3 8B", "Pause download", downloading],
    ["Cancel download of Qwen3 8B", "Cancel download", downloading],
    ["Resume download of Qwen3 8B", "Resume download", paused],
  ] as const)("%s shows its tooltip on keyboard focus and Esc closes it", async (name, tip, state) => {
    const r = row(state as DownloadState);
    const { api } = fake(r);
    ui(api, r);
    const btn = await screen.findByRole("button", { name });
    expect(btn.tagName).toBe("BUTTON");
    expect(btn.getAttribute("tabindex")).not.toBe("-1");
    expect(screen.queryByRole("tooltip")).toBeNull();
    act(() => btn.focus());
    expect(document.activeElement).toBe(btn);
    const t = await screen.findByRole("tooltip");
    expect(t.textContent).toContain(tip);
    fireEvent.keyDown(btn, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
  });

  it("the tooltip also opens on hover", async () => {
    const r = row(downloading as DownloadState);
    const { api } = fake(r);
    ui(api, r);
    const btn = await screen.findByRole("button", { name: "Pause download of Qwen3 8B" });
    fireEvent.pointerMove(btn, { pointerType: "mouse" });
    expect((await screen.findByRole("tooltip")).textContent).toContain("Pause download");
  });

  it("Download model stays the one text button of an idle row", async () => {
    const r = row({ state: "not_downloaded" });
    const { api } = fake(r);
    ui(api, r);
    const dl = await screen.findByRole("button", { name: "Download model" });
    expect(dl.textContent).toContain("Download model");
    expect(screen.queryByTestId("dl-strip")).toBeNull();
  });

  it("the built-in search model is a plain row: what it is for, no Recommended chip, Download only while it is missing", async () => {
    const r = row({ state: "not_downloaded" }, { built_in: true, recommended: false });
    const { api } = fake(r);
    ui(api, r);
    expect(await screen.findByText("Built in · used for project search")).toBeTruthy();
    expect(screen.queryByText("Recommended")).toBeNull();
    // Download on the row (the notice at the top has its own).
    const inRow = within(screen.getByTestId("local-model-row"));
    expect(inRow.getByRole("button", { name: "Download" }).textContent).toBe("Download");
    expect(inRow.queryByRole("button", { name: "Download model" })).toBeNull();
  });

  it("the built-in search model after the download has no Download or Retry", async () => {
    const r = row({ state: "ready" }, { built_in: true });
    const { api } = fake(r);
    ui(api, r);
    expect(await screen.findByText("Built in · used for project search")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^(Download|Retry)/ })).toBeNull();
  });

  it("the search model is named by its job, with the model's name second", async () => {
    const r = row({ state: "ready" }, { built_in: true, name: "Nomic Embed Text v2 MoE", size: 370_828_256 });
    const { api } = fake(r);
    ui(api, r);
    expect(await screen.findByText("Search model")).toBeTruthy();
    expect(screen.getByText("Nomic Embed Text v2 MoE · 371 MB")).toBeTruthy();
  });

  it("removing the search model asks first, lists what stops working and how to get it back", async () => {
    const r = row({ state: "ready" }, { built_in: true, name: "Nomic Embed Text v2 MoE", size: 370_828_256 });
    const { api, calls } = fake(r);
    ui(api, r);
    fireEvent.click(await screen.findByRole("button", { name: "Remove Search model (371 MB)" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(dialog.textContent).toContain("Project files are no longer searched");
    expect(dialog.textContent).toContain("only the words you type");
    expect(dialog.textContent).toContain("Add-ons that embed text stop working");
    expect(dialog.textContent).toContain("doesn't download it again by itself");
    expect(dialog.textContent).toContain("use Download on the Search model");
    expect(calls).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(calls).toEqual([]);
  });

  it("confirming removes the search model", async () => {
    const r = row({ state: "ready" }, { built_in: true, name: "Nomic Embed Text v2 MoE", size: 370_828_256 });
    const { api, calls } = fake(r);
    ui(api, r);
    fireEvent.click(await screen.findByRole("button", { name: "Remove Search model (371 MB)" }));
    await screen.findByRole("alertdialog");
    await waitFor(() => expect((screen.getByRole("button", { name: "Remove search model" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "Remove search model" }));
    await waitFor(() => expect(calls).toEqual(["remove qwen3-8b"]));
  });

  it("a missing search model is shown at the top with Download and what it is for", async () => {
    const r = row({ state: "not_downloaded" }, { built_in: true, name: "Nomic Embed Text v2 MoE", size: 370_828_256 });
    const { api, calls } = fake(r);
    ui(api, r);
    const top = await screen.findByTestId("search-model-missing");
    expect(top.textContent).toContain("search project files and chats by meaning");
    fireEvent.click(within(top).getByRole("button", { name: "Download" }));
    await waitFor(() => expect(calls).toEqual(["download qwen3-8b"]));
  });

  it("a failed download shows the reason and a retry, and the retry downloads again", async () => {
    const r = row(
      { state: "failed", message: "The download didn't match its checksum.", done: 10, total: 370_828_256 },
      { built_in: true, name: "Nomic Embed Text v2 MoE", size: 370_828_256 },
    );
    const { api, calls } = fake(r);
    ui(api, r);
    const top = await screen.findByTestId("search-model-missing");
    expect(top.textContent).toContain("couldn't be downloaded");
    expect(top.textContent).toContain("The download didn't match its checksum.");
    expect(within(top).queryByRole("button", { name: "Download" })).toBeNull();
    fireEvent.click(within(top).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(calls).toEqual(["download qwen3-8b"]));
  });

  it("the notice says existing search data stays and nothing is rebuilt", async () => {
    const r = row({ state: "not_downloaded" }, { built_in: true });
    const { api } = fake(r);
    ui(api, r);
    const top = await screen.findByTestId("search-model-missing");
    expect(top.textContent).toContain("keep their search data");
    expect(top.textContent).toContain("nothing is rebuilt");
  });

  it("a second Download click while the first is starting does nothing", async () => {
    const r = row({ state: "not_downloaded" }, { built_in: true });
    const { api, calls } = fake(r);
    let release: () => void = () => {};
    (api as unknown as { downloadModel: (id: string) => Promise<null> }).downloadModel = (id) => {
      calls.push(`download ${id}`);
      return new Promise((res) => (release = () => res(null)));
    };
    ui(api, r);
    const top = await screen.findByTestId("search-model-missing");
    const btn = within(top).getByRole("button", { name: "Download" });
    fireEvent.click(btn);
    fireEvent.click(btn);
    expect(calls).toEqual(["download qwen3-8b"]);
    await act(async () => release());
  });

  it("the notice is hidden while the model is being removed, and gone once it is back", async () => {
    const r = row({ state: "not_downloaded" }, { built_in: true });
    const { api, send } = fake(r);
    ui(api, r);
    await screen.findByTestId("search-model-missing");
    send({ ...r, removing: true });
    await waitFor(() => expect(screen.queryByTestId("search-model-missing")).toBeNull());
    send({ ...r, removing: false });
    await screen.findByTestId("search-model-missing");
    send({ ...r, state: { state: "ready" } });
    await waitFor(() => expect(screen.queryByTestId("search-model-missing")).toBeNull());
  });

  it("the Remove button on the search model row is named Search model too", async () => {
    const r = row({ state: "ready" }, { built_in: true, name: "Nomic Embed Text v2 MoE", size: 370_828_256 });
    const { api } = fake(r);
    ui(api, r);
    expect(await screen.findByRole("button", { name: "Remove Search model (371 MB)" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Nomic Embed Text v2 MoE/ })).toBeNull();
  });

  it("no notice about the search model while it is there", async () => {
    const r = row({ state: "ready" }, { built_in: true });
    const { api } = fake(r);
    ui(api, r);
    await screen.findByText("Search model");
    expect(screen.queryByTestId("search-model-missing")).toBeNull();
  });

  it("the model card address keeps the copy button after it, with the full address as its tooltip", async () => {
    const r = row({ state: "not_downloaded" });
    const { api } = fake(r);
    ui(api, r);
    const copy = await screen.findByRole("button", { name: "Copy model card link" });
    const line = copy.closest(".local-license") as HTMLElement;
    const code = line.querySelector("code") as HTMLElement;
    expect(code.getAttribute("title")).toBe("https://huggingface.co/Qwen/Qwen3-8B-GGUF");
    expect(code.nextElementSibling).toBe(copy);
  });

  it("an installed row: Remove is an icon button with a tooltip, and the actions share one line", async () => {
    const r = row({ state: "ready" });
    const { api, calls } = fake(r);
    ui(api, r);
    const rm = await screen.findByRole("button", { name: "Remove Qwen3 8B (5.0 GB)" });
    expect(rm.textContent).toBe("");
    expect(rm.className).toContain("dn-iconbtn-sm");
    act(() => rm.focus());
    expect((await screen.findByRole("tooltip")).textContent).toContain("Remove model");
    fireEvent.keyDown(rm, { key: "Escape" });
    // Its place is the action column, on one line with the default control (a row, not a stack).
    expect(rm.closest(".local-actions")).toBeTruthy();
    expect(screen.getByText("On this device", { selector: ".dn-badge" }).closest(".local-meta")).toBeTruthy();
    fireEvent.click(rm);
    await waitFor(() => expect(calls).toEqual(["remove qwen3-8b"]));
  });
});


describe("On this device: files found on this computer (#1049)", () => {
  it("falls back to the row's name when the repository id has no name part", async () => {
    const r = row({ state: "ready" }, { id: "hfcache/owner/x", origin: "hf_cache", on_list: false, repo: "owner/", name: "owner", location: "/Users/me/.cache/x.gguf" });
    const { api } = fake(r);
    ui(api, r);
    expect(await screen.findByRole("heading", { name: "Found on this computer" })).toBeTruthy();
    expect(screen.getByText("owner")).toBeTruthy();
    expect(screen.getByText("x.gguf")).toBeTruthy();
    expect(screen.queryByText("/Users/me/.cache/x.gguf")).toBeNull();
  });

  it("labels a model that isn't in Almend's list, and only that one (#1248)", async () => {
    const found = row({ state: "ready" }, { id: "hfcache/owner/x", origin: "hf_cache", on_list: false, repo: "owner/x-GGUF", name: "x", location: "/m/x.gguf" });
    ui(fake(found).api, found);
    expect(await screen.findByText("Not on Almend's list")).toBeTruthy();
    expect(screen.getByText("Almend hasn't tested this model. It comes from Hugging Face (owner/x-GGUF).")).toBeTruthy();
    cleanup();
    const hub = row({ state: "ready" }, { id: "hub/org/y", origin: "hub", on_list: false, repo: "org/y-GGUF", name: "y" });
    ui(fake(hub).api, hub);
    expect(await screen.findByText("Not on Almend's list")).toBeTruthy();
    cleanup();
    const listed = row({ state: "ready" }, { id: "qwen3-8b", origin: "catalog", name: "Qwen3 8B" });
    ui(fake(listed).api, listed);
    await screen.findByText("Qwen3 8B");
    expect(screen.queryByText("Not on Almend's list")).toBeNull();
  });

  it("shows a catalogue file found on this computer as that model, with its location and no label (#1641)", async () => {
    const found = row({ state: "ready" }, { origin: "hf_cache", on_list: true, location: "/Users/me/.cache/huggingface/hub/models--Qwen--Qwen3-8B-GGUF/snapshots/x/Qwen3-8B-Q4_K_M.gguf" });
    ui(fake(found).api, found);
    await screen.findByText("Qwen3 8B");
    expect(screen.queryByText("Not on Almend's list")).toBeNull();
    expect(screen.queryByText("Found on this computer")).toBeNull();
    expect(screen.getByText("Qwen3-8B-Q4_K_M.gguf")).toBeTruthy();
  });
});

describe("On this device: Almend's list of blocked models (#1248)", () => {
  const blockedBy = { reason: "Known to ignore its safety rules.", listed: "2026-12-01" };

  it("a blocked model that is on disk can't be set as default but can be removed", async () => {
    const r = row({ state: "ready" }, { blocked: blockedBy });
    ui(fake(r).api, r);
    expect(await screen.findByText("Blocked by Almend")).toBeTruthy();
    expect(screen.getByTestId("blocked-note").textContent).toBe(
      "Almend blocked this model on 1 Dec 2026: Known to ignore its safety rules. It can't be used or downloaded.",
    );
    expect(screen.queryByText("Use as default")).toBeNull();
    expect(screen.queryByRole("button", { name: /Set .* as default|Use/ })).toBeNull();
    expect((screen.getByRole("button", { name: /^Remove / }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("a blocked model that isn't downloaded has no Download button", async () => {
    const r = row({ state: "not_downloaded" }, { blocked: blockedBy });
    ui(fake(r).api, r);
    await screen.findByText("Blocked by Almend");
    expect(screen.queryByText("Download model")).toBeNull();
  });

  it("says when this build has no list yet, can't read it, or has an old one; nothing when it is fresh", async () => {
    const r = row({ state: "ready" });
    const withList = (status: object) => {
      const f = fake(r).api as unknown as { denylistStatus: () => Promise<object> };
      f.denylistStatus = async () => status;
      return f as unknown as Api;
    };
    ui(withList({ state: "no_key", issued: null, stale: false, message: null }), r);
    expect(await screen.findByText("This version of Almend doesn't block any models yet.")).toBeTruthy();
    cleanup();
    ui(withList({ state: "invalid", issued: null, stale: false, message: "bad signature." }), r);
    expect((await screen.findByText(/can't be read, so no model is blocked\. bad signature\./)).textContent).toBeTruthy();
    cleanup();
    ui(withList({ state: "active", issued: "2026-12-03", stale: true, message: null }), r);
    expect(
      await screen.findByText("This version of Almend has a list of blocked models from 3 Dec 2026. Update Almend to get the latest."),
    ).toBeTruthy();
    cleanup();
    ui(withList({ state: "active", issued: "2026-12-20", stale: false, message: null }), r);
    await screen.findByText(r.name);
    expect(screen.queryByText(/list of blocked models/)).toBeNull();
  });
});

describe("On this device: best fit first (#1049)", () => {
  const m = (id: string, size: number, status: "ready" | "caution" | "memory_pressure" | "memory_blocked", over: Partial<LocalModelRow> = {}) =>
    row({ state: "ready" }, { id, size, fit: { status, estimated: false, reason: "", suggested_quant: null, need_bytes: 0, n_ctx: 0, split: false }, ...over });
  const ids = (rows: LocalModelRow[]) => bestFitFirst(rows).map((r) => r.id);

  it("puts the small model after the larger ones that fit, and what won't fit last", () => {
    const list = [m("tiny", 491, "ready"), m("huge", 90_000, "memory_blocked"), m("big", 20_000, "ready"), m("mid", 5_000, "ready")];
    expect(ids(list)).toEqual(["big", "mid", "tiny", "huge"]);
  });

  it("ranks recommended first, then fits, then limits, then won't fit; largest first in each step", () => {
    const list = [
      m("blocked", 40_000, "memory_blocked"),
      m("tight", 30_000, "caution"),
      m("pressure", 35_000, "memory_pressure"),
      m("fits-small", 2_000, "ready"),
      m("fits-big", 10_000, "ready"),
      m("rec-small", 4_000, "ready", { recommended: true }),
      m("rec-big", 8_000, "ready", { recommended: true }),
    ];
    expect(ids(list)).toEqual(["rec-big", "rec-small", "fits-big", "fits-small", "pressure", "tight", "blocked"]);
  });

  it("never puts a recommended model that won't fit first", () => {
    const list = [m("rec-blocked", 40_000, "memory_blocked", { recommended: true }), m("fits", 2_000, "ready"), m("other-blocked", 50_000, "memory_blocked")];
    expect(ids(list)).toEqual(["fits", "other-blocked", "rec-blocked"]);
  });

  it("keeps the order of equal sizes", () => {
    const list = [m("b", 4_000, "ready"), m("a", 4_000, "ready"), m("c", 4_000, "ready")];
    expect(ids(list)).toEqual(["b", "a", "c"]);
  });

  it("ranks an estimated fit like a measured one", () => {
    const est = (id: string, size: number) => m(id, size, "ready", { fit: { status: "ready", estimated: true, reason: "", suggested_quant: null, need_bytes: 0, n_ctx: 0, split: false } });
    expect(ids([m("measured-small", 1_000, "ready"), est("estimated-big", 9_000)])).toEqual(["estimated-big", "measured-small"]);
  });

  it("leaves Hugging Face cache files last and in their own order", () => {
    const list = [
      m("c2", 9_000, "ready", { origin: "hf_cache", on_list: false }),
      m("c1", 1_000, "ready", { origin: "hf_cache", on_list: false }),
      m("cat", 500, "ready"),
    ];
    expect(ids(list)).toEqual(["cat", "c2", "c1"]);
  });
});

describe("On this device: the fit sentence (#1049)", () => {
  const sentence = "Fits this computer with room to spare.";
  const fit = (status: "ready" | "caution", reason: string) => ({ status, estimated: false, reason, suggested_quant: null, need_bytes: 0, n_ctx: 0, split: false });

  it("shows a Fits badge and keeps the sentence for screen readers only", async () => {
    const r = row({ state: "ready", path: "/m" } as DownloadState, { fit: fit("ready", sentence) });
    const { api } = fake(r);
    ui(api, r);
    expect(await screen.findByText("Fits")).toBeTruthy();
    expect(screen.getByText(sentence).className).toBe("dn-visually-hidden");
  });

  it("shows the sentence as visible help when the status is not Fits", async () => {
    const reason = "Tight: it leaves little memory for other apps.";
    const r = row({ state: "ready", path: "/m" } as DownloadState, { fit: fit("caution", reason) });
    const { api } = fake(r);
    ui(api, r);
    expect(await screen.findByText("Tight fit")).toBeTruthy();
    expect(screen.getByText(reason).className).toBe("dn-help");
  });
});

describe("On this device: how a file differs from the other copies of its model (#1726)", () => {
  const copy = (id: string, quant: string, size: number) =>
    row({ state: "ready" }, { id, name: "Qwen3 30B A3B", quant, size, params_b: 30.5, fit: { status: "ready", estimated: false, reason: "", suggested_quant: null, need_bytes: 21e9, n_ctx: 4096, split: false } });

  it("says Best quality for the larger copy and what the smaller one saves, with the details behind an ⓘ button", async () => {
    const rows = [copy("q4", "Q4_K_M", 18.6e9), copy("iq4", "IQ4_XS", 16.5e9), row({ state: "ready" }, { id: "solo", name: "Gemma 3 4B", quant: "Q4_K_M", size: 3e9, params_b: 4 })];
    const { api } = fake(rows[0]!);
    (api as unknown as { watchLocalModels: () => Promise<LocalModelRow[]> }).watchLocalModels = async () => rows;
    render(
      <TooltipProvider>
        <ToastProvider>
          <LocalModelsCard api={api} initial={rows} onReady={() => {}} />
        </ToastProvider>
      </TooltipProvider>,
    );
    expect(await screen.findByText("Best quality · 18.6 GB")).toBeTruthy();
    expect(screen.getByText("Smaller · uses about 2 GB less memory · 16.5 GB")).toBeTruthy();
    // A model with one copy has nothing to compare: its size only.
    expect(screen.getByText("3.0 GB")).toBeTruthy();
    expect(screen.getByRole("button", { name: "About this file: Qwen3 30B A3B, Best quality" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "About this file: Qwen3 30B A3B, Smaller" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "About this file: Gemma 3 4B" })).toBeTruthy();
    // The format is in the details, not in the name.
    fireEvent.click(screen.getByRole("button", { name: "About this file: Qwen3 30B A3B, Smaller" }));
    expect((await screen.findByRole("tooltip")).textContent).toContain("GGUF · IQ4_XS (4-bit, extra small)");
  });
  it("compares only the copies that are on this computer: a model still to download or being removed is not one of them", async () => {
    const rows = [
      copy("q4", "Q4_K_M", 18.6e9),
      copy("iq4", "IQ4_XS", 16.5e9),
      { ...copy("q8", "Q8_0", 32e9), state: { state: "not_downloaded" } as DownloadState },
    ];
    const { api } = fake(rows[0]!);
    (api as unknown as { watchLocalModels: () => Promise<LocalModelRow[]> }).watchLocalModels = async () => rows;
    render(
      <TooltipProvider>
        <ToastProvider>
          <LocalModelsCard api={api} initial={rows} onReady={() => {}} />
        </ToastProvider>
      </TooltipProvider>,
    );
    await screen.findByText("Best quality · 18.6 GB");
    const buttons = screen.getAllByRole("button", { name: /^About this file: Qwen3 30B A3B/ });
    // The Q8_0 (not downloaded) is not compared: no label, and nothing claims it is about the same size as a copy here.
    const q8 = buttons.find((b) => b.getAttribute("aria-label") === "About this file: Qwen3 30B A3B")!;
    fireEvent.click(q8);
    expect((await screen.findByRole("tooltip")).textContent).not.toContain("copy of this model here");
    expect((await screen.findByRole("tooltip")).textContent).not.toContain("copy of the same model");
  });
});
