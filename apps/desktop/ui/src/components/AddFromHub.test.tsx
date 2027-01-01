import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { HubPullEvent, HubRepoView, LocalModelEvent, LocalModelRow } from "../ipc/types";
import { AddFromHub, forgetHubSearch } from "./AddFromHub";
import { resetHubDownloads, type HubDownload } from "../hubDownloads";
import { LocalModelsCard } from "./LocalModels";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(() => {
  cleanup();
  resetHubDownloads();
  forgetHubSearch();
});

/** AddFromHub on its own, recording what it asks to download. */
const hubUi = (api: Api, wanted: HubDownload[] = [], downloading: string[] = []) =>
  ui(
    <AddFromHub
      api={api}
      onClose={() => {}}
      onDownload={(d) => wanted.push(d)}
      isDownloading={(k) => downloading.includes(k)}
    />,
  );

const fit = (status: "ready" | "memory_blocked", estimated: boolean) => ({
  status,
  estimated,
  reason: status === "ready" ? "Fits." : "Won't fit.",
  suggested_quant: null, need_bytes: 0, n_ctx: 0, split: false,
});

const repoView = (over: Partial<HubRepoView> = {}): HubRepoView => ({
  id: "org/Tiny-GGUF",
  sha: "c".repeat(40),
  gated: false,
  license: { id: "apache-2.0", name: null, link: null, warning: null },
  card_url: "https://huggingface.co/org/Tiny-GGUF",
  selected: null,
  fit_unknown: false,
  params_b: null,
  traits: null,
  variants: [
    { name: "Tiny-Q4_K_M", quant: "Q4_K_M", total_size: 1e9, parts: 1, verifiable: true, fit: fit("ready", false), downloaded: null, progress: null },
    { name: "Tiny-F16", quant: "F16", total_size: 4e9, parts: 2, verifiable: false, fit: fit("memory_blocked", true), downloaded: null, progress: null },
  ],
  ...over,
});

function fake(view = repoView()) {
  const calls: unknown[][] = [];
  let pullEvents: ((e: HubPullEvent) => void) | null = null;
  let finishPull: ((ref: string) => void) | null = null;
  let failPull: ((e: unknown) => void) | null = null;
  let searchFails = true;
  let status: Record<string, { part: number; parts: number; done_bytes: number; total_bytes: number }> = {};
  const api = {
    modelCheckResult: async () => null,
    listHiddenLocalModels: async () => [],
    denylistStatus: async () => ({ state: "active", issued: "2026-12-20", stale: false, message: null }),
    hubSearch: async (text: string, sort: string, cursor: string | null) => {
      calls.push(["search", text, sort, cursor]);
      if (searchFails) {
        searchFails = false;
        throw { code: "capability", message: "Couldn't reach Hugging Face. Check your connection." };
      }
      if (text === "none") return { items: [], next: null };
      const item = (id: string) => ({ id, author: "org", downloads: 1200, likes: 3, last_modified: null, gated: false, pipeline_tag: null, license: "apache-2.0", tags: [] });
      return cursor === null ? { items: [item("org/Tiny-GGUF")], next: "page2" } : { items: [item("org/Other-GGUF")], next: null };
    },
    hubRepo: async (repo: string) => {
      calls.push(["repo", repo]);
      return view;
    },
    hubPull: (repo: string, sha: string, variant: string, onEvent: (e: HubPullEvent) => void) => {
      calls.push(["pull", repo, sha, variant]);
      pullEvents = onEvent;
      return new Promise<string>((res, rej) => {
        finishPull = res;
        failPull = rej;
      });
    },
    hubCancel: async (...a: string[]) => (calls.push(["cancel", ...a]), true),
    hubPullStatus: async (_r: string, _s: string, names: string[]) => {
      calls.push(["status", ...names]);
      return status;
    },
    hfTokenStatus: async () => false,
    setHfToken: async (t: string) => (calls.push(["token", t]), true),
    deleteHfToken: async () => false,
  } as unknown as Api;
  return {
    api,
    calls,
    progress: (done: number, total: number) => pullEvents?.({ type: "progress", part: 0, parts: 1, done_bytes: done, total_bytes: total }),
    finish: (ref: string) => finishPull?.(ref),
    fail: (e: unknown) => failPull?.(e),
    setStatus: (st: typeof status) => (status = st),
  };
}

const ui = (el: React.ReactElement) =>
  render(
    <ToastProvider>
      <TooltipProvider>{el}</TooltipProvider>
    </ToastProvider>,
  );

describe("AddFromHub", () => {
  it("searches with retry, empty results and paging", async () => {
    const f = fake();
    hubUi(f.api);
    fireEvent.change(screen.getByLabelText("Search models"), { target: { value: "tiny" } });
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(await screen.findByText(/Couldn't reach Hugging Face/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: /org\/Tiny-GGUF/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    expect(await screen.findByRole("button", { name: /org\/Other-GGUF/ })).toBeTruthy();
    expect(f.calls).toContainEqual(["search", "tiny", "downloads", "page2"]);

    fireEvent.change(screen.getByLabelText("Search models"), { target: { value: "none" } });
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(await screen.findByText("No GGUF models match “none”.")).toBeTruthy();
  });

  it("shows fit, licence and card first; Download hands the version over; unverifiable can't download", async () => {
    const f = fake();
    const wanted: HubDownload[] = [];
    hubUi(f.api, wanted);
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
    fireEvent.click(await screen.findByRole("button", { name: /org\/Tiny-GGUF/ }));
    expect(screen.getByText(/Checking model…/)).toBeTruthy();

    const [q4, f16] = await screen.findAllByTestId("hub-variant");
    expect(q4!.textContent).toContain("Fits");
    expect(q4!.textContent).not.toContain("(estimate)");
    expect(f16!.textContent).toContain("Won't fit (estimate)");
    expect(f16!.textContent).toContain("No published checksum");
    expect((within(f16!).getByRole("button", { name: "Download" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(/Licence: apache-2.0/)).toBeTruthy();
    expect(screen.getByText("Not on Almend's list")).toBeTruthy();
    expect(screen.getByText(/Almend hasn't tested this model. It comes from Hugging Face \(org\/Tiny-GGUF\)./)).toBeTruthy();
    expect(screen.getByText("huggingface.co/org/Tiny-GGUF")).toBeTruthy();

    fireEvent.click(within(q4!).getByRole("button", { name: "Download" }));
    expect(wanted).toEqual([
      { repo: "org/Tiny-GGUF", sha: "c".repeat(40), variant: "Tiny-Q4_K_M", label: "Tiny-GGUF Q4_K_M", total: 1e9 },
    ]);
    // The dialog doesn't download itself: the On this device list does.
    expect(f.calls.some((c) => c[0] === "pull")).toBe(false);
  });

  it("says how each version differs from the others on offer, with its details behind an ⓘ (#1726)", async () => {
    const f = fake(repoView({ params_b: 30.5 }));
    hubUi(f.api, []);
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
    fireEvent.click(await screen.findByRole("button", { name: /org\/Tiny-GGUF/ }));
    const [q4, f16] = await screen.findAllByTestId("hub-variant");
    // F16 is the larger: the best quality; Q4_K_M is 3 GB smaller.
    expect(f16!.textContent).toContain("Best quality · 4.0 GB · 2 files");
    expect(q4!.textContent).toContain("Smaller · uses about 3 GB less memory · 1.0 GB");
    fireEvent.click(within(q4!).getByRole("button", { name: "About this file: Tiny-GGUF Q4_K_M, Smaller" }));
    const tip = await screen.findByRole("tooltip");
    expect(tip.textContent).toContain("GGUF · Q4_K_M (4-bit, medium)");
    expect(tip.textContent).toContain("Bits per weight0.3");
  });

  it("shows no label for a repo that has a catalogue model's file (#1248)", async () => {
    const base = repoView();
    const f = fake(repoView({ variants: [{ ...base.variants[0]!, recommended: true }, base.variants[1]!] }));
    hubUi(f.api, []);
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
    fireEvent.click(await screen.findByRole("button", { name: /org\/Tiny-GGUF/ }));
    await screen.findAllByTestId("hub-variant");
    expect(screen.queryByText("Not on Almend's list")).toBeNull();
  });

  it("a version already downloading says where to see it", async () => {
    const view = repoView();
    view.variants[0] = { ...view.variants[0]!, progress: { part: 0, parts: 1, done_bytes: 100e6, total_bytes: 1e9 } };
    const f = fake(view);
    hubUi(f.api, [], [`org/Tiny-GGUF@${"c".repeat(40)}:Tiny-F16`]);
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
    fireEvent.click(await screen.findByRole("button", { name: /org\/Tiny-GGUF/ }));
    const [q4, f16] = await screen.findAllByTestId("hub-variant");
    expect(q4!.textContent).toContain("Downloading, see On this device");
    expect(f16!.textContent).toContain("Downloading, see On this device");
  });

  it("gated models ask for a token and warn about the licence", async () => {
    const f = fake(repoView({ gated: true, license: { id: "cc-by-nc-4.0", name: null, link: null, warning: "non_commercial" } }));
    hubUi(f.api);
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
    fireEvent.click(await screen.findByRole("button", { name: /org\/Tiny-GGUF/ }));
    expect(await screen.findByText(/doesn't allow commercial use/)).toBeTruthy();
    const token = (await screen.findByLabelText("Hugging Face token")) as HTMLInputElement;
    expect(token.type).toBe("password");
    fireEvent.change(token, { target: { value: "hf_abc" } });
    fireEvent.click(screen.getByRole("button", { name: "Save token" }));
    expect(await screen.findByText("Hugging Face token saved.")).toBeTruthy();
    expect(f.calls).toContainEqual(["token", "hf_abc"]);
  });
});

describe("AddFromHub, review fixes", () => {
  it("says it couldn't check the token instead of claiming there is none (#141)", async () => {
    const f = fake(repoView({ gated: true }));
    f.api.hfTokenStatus = async () => {
      throw { code: "key_store", message: "Couldn't use your system keychain. Try again." };
    };
    hubUi(f.api);
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
    fireEvent.click(await screen.findByRole("button", { name: /org\/Tiny-GGUF/ }));
    expect(await screen.findByText(/Couldn't check for a saved Hugging Face token/)).toBeTruthy();
  });

  const open = async (f: ReturnType<typeof fake>) => {
    hubUi(f.api);
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
    fireEvent.click(await screen.findByRole("button", { name: /org\/Tiny-GGUF/ }));
  };

  it("saving a token reads the repo again", async () => {
    const f = fake(repoView({ gated: true }));
    await open(f);
    fireEvent.change(await screen.findByLabelText("Hugging Face token"), { target: { value: "hf_abc" } });
    fireEvent.click(screen.getByRole("button", { name: "Save token" }));
    await waitFor(() => expect(f.calls.filter((c) => c[0] === "repo").length).toBe(2));
  });

  it("rate limits and being offline say what to do, with Retry", async () => {
    for (const message of [
      "Hugging Face is limiting requests. Try again in a moment.",
      "Couldn't reach Hugging Face. Check your connection.",
    ]) {
      const api = {
        hubSearch: async () => {
          throw { code: "capability", message };
        },
      } as unknown as Api;
      hubUi(api);
      fireEvent.click(screen.getByRole("button", { name: "Search" }));
      expect(await screen.findByText(message)).toBeTruthy();
      expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
      cleanup();
    }
  });
});

describe("LocalModelsCard with Hub and cache models", () => {
  it("adds rows from events, labels where they come from, and removes them", async () => {
    let sink: ((e: LocalModelEvent) => void) | null = null;
    const api = {
      denylistStatus: async () => ({ state: "active", issued: "2026-12-20", stale: false, message: null }),
      listHiddenLocalModels: async () => [],
      watchLocalModels: async (on: (e: LocalModelEvent) => void) => ((sink = on), []),
    } as unknown as Api;
    ui(<LocalModelsCard api={api} initial={[]} onReady={() => {}} />);
    await waitFor(() => expect(sink).not.toBeNull());
    const row: LocalModelRow = {
      id: "hfcache/org/M/M-Q8_0",
      origin: "hf_cache",
      on_list: false,
      location: "/Users/me/.cache/huggingface/hub/models--org--M/snapshots/x/M-Q8_0.gguf",
      model_ref: "local:hfcache/org/M/M-Q8_0",
      name: "M",
      repo: "org/M",
      quant: "Q8_0",
      size: 8e9,
      params_b: 0,
      capabilities: ["chat"],
      license: "",
      license_warning: true,
      card_url: "https://huggingface.co/org/M",
      notes: "",
      state: { state: "ready" },
      fit: fit("ready", false),
      traits: null,
      remove_blocked: null,
    };
    act(() => sink?.({ type: "changed", row }));
    expect(await screen.findByText(/From org on Hugging Face, used where it is/)).toBeTruthy();
    // Only the file name: the full path would show the person's folders (#1049).
    expect(screen.getByText("M-Q8_0.gguf")).toBeTruthy();
    expect(screen.queryByText(row.location!)).toBeNull();
    expect(screen.queryByText(/\/Users\/me/)).toBeNull();
    expect(screen.getByRole("heading", { name: "Found on this computer" })).toBeTruthy();
    act(() => sink?.({ type: "removed", id: row.id }));
    await waitFor(() => expect(screen.queryByText(/From org on Hugging Face/)).toBeNull());
  });
});

describe("Add a model dialog (#174)", () => {
  const card = (f: ReturnType<typeof fake>) => {
    (f.api as unknown as { watchLocalModels: unknown }).watchLocalModels = async () => [];
    return ui(<LocalModelsCard api={f.api} initial={[]} onReady={() => {}} />);
  };
  const pickQ4 = async () => {
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    fireEvent.click(await screen.findByRole("button", { name: "Retry" }));
    fireEvent.click(await screen.findByRole("button", { name: /org\/Tiny-GGUF/ }));
    const [q4] = await screen.findAllByTestId("hub-variant");
    fireEvent.click(within(q4!).getByRole("button", { name: "Download" }));
  };

  it("opens from Add a model, and Esc closes it with focus back on the button", async () => {
    const f = fake();
    card(f);
    const add = screen.getByRole("button", { name: "Add a model" });
    fireEvent.click(add);
    const dialog = await screen.findByRole("dialog", { name: "Add a model" });
    expect(within(dialog).getByLabelText("Search models")).toBeTruthy();
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(add));
  });

  it("Download closes the dialog; the list shows progress, Pause and completion", async () => {
    const f = fake();
    card(f);
    fireEvent.click(screen.getByRole("button", { name: "Add a model" }));
    await screen.findByRole("dialog", { name: "Add a model" });
    await pickQ4();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(f.calls).toContainEqual(["pull", "org/Tiny-GGUF", "c".repeat(40), "Tiny-Q4_K_M"]);
    const row = await screen.findByTestId("hub-download");
    expect(row.textContent).toContain("Tiny-GGUF Q4_K_M");
    act(() => f.progress(250e6, 1e9));
    await waitFor(() => expect(within(row).getByRole("progressbar").getAttribute("aria-valuenow")).toBe("250000000"));
    fireEvent.click(within(row).getByRole("button", { name: /^Pause download of / }));
    expect(f.calls).toContainEqual(["cancel", "org/Tiny-GGUF", "c".repeat(40), "Tiny-Q4_K_M"]);
    act(() => f.fail({ code: "cancelled", message: "Paused. Resume to continue where it stopped." }));
    expect(await within(row).findByText(/Paused at 250 MB of 1.0 GB/)).toBeTruthy();
    expect(within(row).queryByRole("alert")).toBeNull();
    fireEvent.click(within(row).getByRole("button", { name: /^Resume download of / }));
    await waitFor(() => expect(f.calls.filter((c) => c[0] === "pull").length).toBe(2));
    act(() => f.finish("local:hf/org/Tiny-GGUF/Tiny-Q4_K_M"));
    await waitFor(() => expect(screen.queryByTestId("hub-download")).toBeNull());
  });

  it("a failed download says why and offers Retry", async () => {
    const f = fake();
    card(f);
    fireEvent.click(screen.getByRole("button", { name: "Add a model" }));
    await pickQ4();
    act(() => f.fail({ code: "capability", message: "Not enough disk space." }));
    const row = await screen.findByTestId("hub-download");
    expect(await within(row).findByText("Not enough disk space.")).toBeTruthy();
    fireEvent.click(within(row).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(f.calls.filter((c) => c[0] === "pull").length).toBe(2));
  });

  it("a download keeps going and shows again after the list closes and opens", async () => {
    const f = fake();
    const { unmount } = card(f);
    fireEvent.click(screen.getByRole("button", { name: "Add a model" }));
    await pickQ4();
    act(() => f.progress(400e6, 1e9));
    unmount();
    card(f);
    const row = await screen.findByTestId("hub-download");
    expect(within(row).getByRole("progressbar").getAttribute("aria-valuenow")).toBe("400000000");
  });

  it("keeps the search text when the dialog closes and opens again", async () => {
    const f = fake();
    card(f);
    fireEvent.click(screen.getByRole("button", { name: "Add a model" }));
    fireEvent.change(await screen.findByLabelText("Search models"), { target: { value: "qwen coder" } });
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Add a model" }));
    expect(((await screen.findByLabelText("Search models")) as HTMLInputElement).value).toBe("qwen coder");
  });

  it("an almend:// link opens the dialog on that model", async () => {
    const f = fake();
    (f.api as unknown as { hubResolveLink: unknown }).hubResolveLink = async () => repoView({ selected: "Tiny-Q4_K_M" });
    (f.api as unknown as { watchLocalModels: unknown }).watchLocalModels = async () => [];
    let closed = 0;
    ui(
      <LocalModelsCard
        api={f.api}
        initial={[]}
        onReady={() => {}}
        link={{ repo: "org/Tiny-GGUF", file: null, quant: "Q4_K_M", revision: null }}
        onLinkClosed={() => closed++}
      />,
    );
    const dialog = await screen.findByRole("dialog", { name: "Add a model" });
    expect(await within(dialog).findByText("Chosen by the link")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(closed).toBe(1));
  });
});

describe("LocalModelsCard says where local models run", () => {
  const api = { watchLocalModels: async () => [], listHiddenLocalModels: async () => [], denylistStatus: async () => ({ state: "active", issued: "2026-12-20", stale: false, message: null }) } as unknown as Api;

  it("labels the processor mode as a notice", async () => {
    ui(
      <LocalModelsCard
        api={api}
        initial={[]}
        onReady={() => {}}
        compute={{
          mode: "cpu",
          reason: "no_gpu",
          description: "Local models run on the processor: no graphics chip Almend can use was found, so replies are slower.",
        }}
      />,
    );
    const el = await screen.findByTestId("local-compute");
    expect(el.dataset["mode"]).toBe("cpu");
    expect(within(el).getByRole("status").textContent).toContain("run on the processor");
  });

  it("names the graphics card when there is one", async () => {
    ui(
      <LocalModelsCard
        api={api}
        initial={[]}
        onReady={() => {}}
        compute={{
          mode: "gpu",
          name: "NVIDIA GeForce RTX 3060",
          backend: "Vulkan",
          vram: 12 * 2 ** 30,
          description: "Local models run on the graphics card: NVIDIA GeForce RTX 3060 (12 GB).",
        }}
      />,
    );
    const el = await screen.findByTestId("local-compute");
    expect(el.dataset["mode"]).toBe("gpu");
    expect(el.textContent).toContain("RTX 3060 (12 GB)");
  });
});
