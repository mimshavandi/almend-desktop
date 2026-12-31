// The bin on a Hugging Face cache model (#1965): stop using it, or delete its files.
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { HiddenLocalModel, LocalModelEvent, LocalModelRow } from "../ipc/types";
import { LocalModelsCard } from "./LocalModels";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const cacheRow: LocalModelRow = {
  id: "hfcache/org/Tiny/Tiny-Q8_0",
  origin: "hf_cache",
  on_list: false,
  location: "/cache/models--org--Tiny/snapshots/abc/Tiny-Q8_0.gguf",
  model_ref: "local:hfcache/org/Tiny/Tiny-Q8_0",
  name: "Tiny-Q8_0",
  repo: "org/Tiny",
  quant: "Q8_0",
  size: 2_000_000_000,
  params_b: 1,
  capabilities: ["chat"],
  license: "mit",
  license_warning: false,
  card_url: "https://huggingface.co/org/Tiny",
  notes: "",
  state: { state: "ready" },
  fit: { status: "ready", estimated: false, reason: "Fits.", suggested_quant: null, need_bytes: 0, n_ctx: 0, split: false },
  traits: null,
  // The plain Remove path still refuses; the dialog is the way for a cache model.
  remove_blocked: "This model is in your Hugging Face cache. Use its bin to stop using it in Almend or to delete it from the cache.",
};

function fake(over: { tasks?: string[]; loaded?: boolean; deleteError?: string; row?: LocalModelRow } = {}) {
  let sink: ((e: LocalModelEvent) => void) | null = null;
  let rows = [over.row ?? cacheRow];
  let hidden: HiddenLocalModel[] = [];
  const calls: string[] = [];
  const api = {
    modelCheckResult: async () => null,
    denylistStatus: async () => ({ state: "active", issued: "2026-12-20", stale: false, message: null }),
    watchLocalModels: async (on: (e: LocalModelEvent) => void) => ((sink = on), rows),
    listHiddenLocalModels: async () => hidden,
    localModelUse: async () => ({ loaded: over.loaded ?? false, tasks: over.tasks ?? [] }),
    previewCacheRemoval: async () => ({ token: "t1", files: ["Tiny-Q8_0.gguf"], folder: "/cache/models--org--Tiny", freed: 2_000_000_000, shared_kept: 1 }),
    removeLocalModel: async () => {
      calls.push("remove");
      return null;
    },
    stopUsingLocalModel: async (id: string) => {
      calls.push(`stop ${id}`);
      rows = [];
      hidden = [{ key: "org/tiny|tiny-q8_0.gguf", name: "Tiny-Q8_0", repo: "org/Tiny", size: cacheRow.size }];
      act(() => sink?.({ type: "removed", id }));
      return "org/tiny|tiny-q8_0.gguf";
    },
    useLocalModelAgain: async (key: string) => {
      calls.push(`again ${key}`);
      hidden = [];
      rows = [cacheRow];
      act(() => sink?.({ type: "changed", row: cacheRow }));
      return null;
    },
    deleteCacheLocalModel: async (id: string, token: string) => {
      calls.push(`delete ${id} ${token}`);
      if (over.deleteError !== undefined) throw { code: "model_unavailable", message: over.deleteError };
      rows = [];
      act(() => sink?.({ type: "removed", id }));
      return { freed: 2_000_000_000, removed: 1 };
    },
  } as unknown as Api;
  return { api, calls };
}

const ui = (api: Api, row: LocalModelRow = cacheRow) =>
  render(
    <TooltipProvider>
      <ToastProvider>
        <LocalModelsCard api={api} initial={[row]} onReady={() => undefined} />
      </ToastProvider>
    </TooltipProvider>,
  );

const openDialog = async () => {
  fireEvent.click(await screen.findByRole("button", { name: /^Stop using or delete Tiny-Q8_0/ }));
  return screen.findByRole("dialog");
};

describe("Hugging Face cache model: the bin (#1965)", () => {
  it("is enabled and opens a dialog; the plain Remove is never called", async () => {
    const { api, calls } = fake();
    ui(api);
    const bin = await screen.findByRole("button", { name: /^Stop using or delete Tiny-Q8_0/ });
    expect((bin as HTMLButtonElement).disabled).toBe(false);
    await openDialog();
    expect(screen.getByRole("button", { name: "Stop using in Almend" })).toBeTruthy();
    expect(calls).toEqual([]);
  });

  it("Stop using hides the model, says Use again, and Use again lists it", async () => {
    const { api, calls } = fake();
    ui(api);
    await openDialog();
    fireEvent.click(screen.getByRole("button", { name: "Stop using in Almend" }));
    await screen.findByText("Tiny-Q8_0 is no longer used in Almend");
    expect(calls).toEqual(["stop hfcache/org/Tiny/Tiny-Q8_0"]);
    // Listed under "Stopped using", with the file still in the cache.
    expect(await screen.findByText("Stopped using")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "Use Tiny-Q8_0 again" }));
    await waitFor(() => expect(calls).toContain("again org/tiny|tiny-q8_0.gguf"));
    expect(await screen.findByRole("button", { name: /^Stop using or delete Tiny-Q8_0/ })).toBeTruthy();
  });

  it("says what uses the model, and that no other model is switched to", async () => {
    const { api } = fake({ tasks: ["New chats"], loaded: true });
    ui(api);
    await openDialog();
    expect(await screen.findByText(/loaded now and will be unloaded/)).toBeTruthy();
    expect(screen.getByText(/New chats uses it, and will ask you to choose a model/)).toBeTruthy();
    expect(screen.getByText(/Nothing switches to another model on its own/)).toBeTruthy();
  });

  it("Delete needs a second confirmation that names the folder, the size and other programs", async () => {
    const { api, calls } = fake();
    ui(api);
    await openDialog();
    await waitFor(() => expect((screen.getByRole("button", { name: "Delete the file too…" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "Delete the file too…" }));
    const alert = await screen.findByRole("alertdialog");
    expect(alert.textContent).toContain("/cache/models--org--Tiny");
    expect(alert.textContent).toContain("Tiny-Q8_0.gguf");
    expect(alert.textContent).toContain("2.0 GB");
    expect(alert.textContent).toContain("Other programs that use this cache lose the model too");
    expect(alert.textContent).toContain("One file is kept because another model in the cache uses it");
    expect(calls).toEqual([]); // nothing is deleted before the confirmation
    // Cancel keeps everything.
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(calls).toEqual([]);
  });

  it("Delete says what was freed", async () => {
    const { api, calls } = fake();
    ui(api);
    await openDialog();
    await waitFor(() => expect((screen.getByRole("button", { name: "Delete the file too…" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "Delete the file too…" }));
    await screen.findByRole("alertdialog");
    await waitFor(() => expect((screen.getByRole("button", { name: "Delete from the cache" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "Delete from the cache" }));
    await screen.findByText("Tiny-Q8_0 deleted from the cache (2.0 GB freed)");
    // The deletion carries the token of the plan that was shown.
    expect(calls).toEqual(["delete hfcache/org/Tiny/Tiny-Q8_0 t1"]);
  });

  it("a failed delete says exactly what failed and stays open", async () => {
    const { api } = fake({ deleteError: "Deleting Tiny-Q8_0 stopped: Permission denied (/cache/blobs/x). Already deleted: 0 files, 0 bytes freed. The rest is still in the cache." });
    ui(api);
    await openDialog();
    await waitFor(() => expect((screen.getByRole("button", { name: "Delete the file too…" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "Delete the file too…" }));
    await screen.findByRole("alertdialog");
    await waitFor(() => expect((screen.getByRole("button", { name: "Delete from the cache" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "Delete from the cache" }));
    expect(await screen.findByText(/Permission denied \(\/cache\/blobs\/x\)/)).toBeTruthy();
    expect(screen.getByRole("alertdialog")).toBeTruthy();
  });

  // The search model found in the cache is both built in and a cache model (#1995).
  const searchInCache: LocalModelRow = { ...cacheRow, id: "nomic-embed", built_in: true, name: "Nomic Embed" };

  it("the search model in the cache opens the cache dialog, which says what stops working", async () => {
    const { api, calls } = fake({ row: searchInCache });
    ui(api, searchInCache);
    fireEvent.click(await screen.findByRole("button", { name: /^Stop using or delete Nomic Embed/ }));
    const dialog = await screen.findByRole("dialog");
    // The cache dialog, not the plain "Remove the search model?" one.
    expect(dialog.textContent).toContain("Stop using in Almend");
    expect(screen.queryByText("Remove the search model?")).toBeNull();
    expect(dialog.textContent).toContain("Without the search model:");
    expect(dialog.textContent).toContain("Project files are no longer searched");
    expect(dialog.textContent).toContain("Search in the sidebar finds only the words you type");
    expect(dialog.textContent).toContain("Add-ons that embed text stop working");
    // The delete confirmation says it too.
    await waitFor(() => expect((screen.getByRole("button", { name: "Delete the file too…" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByRole("button", { name: "Delete the file too…" }));
    const alert = await screen.findByRole("alertdialog");
    expect(alert.textContent).toContain("Project files are no longer searched");
    expect(calls).toEqual([]);
  });

  it("another cache model's dialog doesn't mention the search model", async () => {
    const { api } = fake();
    ui(api);
    const dialog = await openDialog();
    expect(dialog.textContent).not.toContain("Without the search model");
  });
});
