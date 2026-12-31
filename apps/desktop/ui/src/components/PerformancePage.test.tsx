import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { GpuDevice, LoadedChatModel, PerformanceDisk, PerformanceMachine, PerformanceSample } from "../ipc/types";
import { PerformancePage, SAMPLE_EVERY_MS, mainGpu, powerText } from "./PerformancePage";
import { noteAnswerSpeed, resetAnswerSpeed } from "../state/speed";

const MACHINE: PerformanceMachine = {
  chip: "Apple M3 Max",
  cores_logical: 16,
  cores_physical: 16,
  memory_bytes: 128 * 2 ** 30,
  unified_memory: true,
  system: "macOS 15.2",
  disk_free_bytes: 612e9,
};
const SAMPLE: PerformanceSample = {
  cpu_percent: 12.4,
  memory_bytes: 2.5 * 2 ** 30,
  total_memory_bytes: 128 * 2 ** 30,
  battery: { percent: 63, state: "on_battery" },
  battery_unreadable: false,
};
const MODEL: LoadedChatModel = {
  id: "qwen",
  name: "Qwen3 30B",
  quant: "Q4_K_M",
  weights_bytes: 18.6e9,
  kv_bytes: 1.6e9,
  n_ctx: 16384,
  placement: "gpu",
  last_used_unix_ms: Date.now() - 5 * 60_000,
  in_use: false,
};
const GPU: GpuDevice = {
  name: "Metal",
  description: "Apple M3 Max",
  backend: "Metal",
  kind: "igpu",
  memory_total: 96 * 2 ** 30,
  memory_free: 70 * 2 ** 30,
};
const DISK: PerformanceDisk = { models_bytes: 31e9, data_bytes: 1.9e9, partial: false };

function api(over: Partial<Record<"performanceMachine" | "performanceSample" | "performanceDisk" | "performanceStop" | "performanceLoadedModels" | "performanceGpus" | "performanceUnload", unknown>> = {}): Api {
  return {
    performanceStop: vi.fn(async () => null),
    performanceLoadedModels: vi.fn(async () => [MODEL]),
    performanceGpus: vi.fn(async () => [GPU]),
    performanceUnload: vi.fn(async () => null),
    performanceMachine: vi.fn(async () => MACHINE),
    performanceSample: vi.fn(async () => SAMPLE),
    performanceDisk: vi.fn(async () => DISK),
    ...over,
  } as unknown as Api;
}

beforeEach(() => vi.useFakeTimers({ shouldAdvanceTime: true }));
afterEach(() => {
  cleanup();
  resetAnswerSpeed();
  vi.useRealTimers();
});

describe("PerformancePage (#1694)", () => {
  it("says what this computer is and how much of it Almend uses", async () => {
    render(<PerformancePage api={api()} />);
    expect(await screen.findByText("Apple M3 Max")).toBeTruthy();
    expect(screen.getByText("128 GiB, shared with the graphics")).toBeTruthy();
    expect(screen.getByText("macOS 15.2")).toBeTruthy();
    expect(screen.getByText("612.0 GB")).toBeTruthy();
    expect(await screen.findByText("Almend (this app), including its models, of 16 cores")).toBeTruthy();
    expect(screen.getByText(/of 128 GiB · 2% of this computer/)).toBeTruthy();
    expect(screen.getByText("Live · every 2 seconds")).toBeTruthy();
    expect(screen.getByText("On battery, 63%")).toBeTruthy();
    expect(screen.getByText(/aren't counted/)).toBeTruthy();
  });

  it("stops measuring the disk when the tab closes", async () => {
    const a = api();
    const { unmount } = render(<PerformancePage api={a} />);
    await screen.findByText("Apple M3 Max");
    unmount();
    expect(a.performanceStop).toHaveBeenCalledTimes(1);
  });

  it("doesn't measure while the window is hidden", async () => {
    const a = api();
    render(<PerformancePage api={a} />);
    await screen.findByText("Apple M3 Max");
    const state = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SAMPLE_EVERY_MS * 3);
    });
    expect(a.performanceSample).toHaveBeenCalledTimes(1);
    state.mockReturnValue("visible");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SAMPLE_EVERY_MS);
    });
    expect(a.performanceSample).toHaveBeenCalledTimes(2);
    state.mockRestore();
  });

  it("drops the old numbers when a reading fails", async () => {
    const sample = vi.fn().mockResolvedValueOnce(SAMPLE).mockRejectedValue(new Error("no"));
    render(<PerformancePage api={api({ performanceSample: sample })} />);
    expect(await screen.findByText("Live · every 2 seconds")).toBeTruthy();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SAMPLE_EVERY_MS);
    });
    expect(await screen.findByText("Couldn't read this computer's numbers.")).toBeTruthy();
    expect(screen.queryByText("Live · every 2 seconds")).toBeNull();
    expect(screen.queryByText("On battery, 63%")).toBeNull();
  });

  it("says when the battery can't be read, and when the disk figure is partial", async () => {
    render(
      <PerformancePage
        api={api({
          performanceSample: vi.fn(async () => ({ ...SAMPLE, battery: null, battery_unreadable: true })),
          performanceDisk: vi.fn(async () => ({ ...DISK, partial: true })),
        })}
      />,
    );
    expect(await screen.findByText("Couldn't read the battery.")).toBeTruthy();
    expect(await screen.findByText(/At least 32.9 GB/)).toBeTruthy();
  });

  it("measures again every two seconds while open and stops when it closes", async () => {
    const a = api();
    const { unmount } = render(<PerformancePage api={a} />);
    await screen.findByText("Apple M3 Max");
    expect(a.performanceSample).toHaveBeenCalledTimes(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SAMPLE_EVERY_MS * 3);
    });
    expect(a.performanceSample).toHaveBeenCalledTimes(4);
    unmount();
    await vi.advanceTimersByTimeAsync(SAMPLE_EVERY_MS * 3);
    expect(a.performanceSample).toHaveBeenCalledTimes(4);
  });

  it("shows a dash until the first comparison exists, and no battery row without a battery", async () => {
    render(
      <PerformancePage
        api={api({ performanceSample: vi.fn(async () => ({ ...SAMPLE, cpu_percent: null, battery: null })) })}
      />,
    );
    await screen.findByText("Apple M3 Max");
    await waitFor(() => expect(screen.getByText("Almend (this app), including its models, of 16 cores")).toBeTruthy());
    expect(screen.queryByText("Battery")).toBeNull();
    expect(screen.getAllByText("—").length).toBeGreaterThan(0);
  });

  it("splits the disk between models and the rest", async () => {
    render(<PerformancePage api={api()} />);
    expect(await screen.findByText("32.9 GB in Almend's folder on this computer.")).toBeTruthy();
    expect(screen.getByText("31.0 GB")).toBeTruthy();
    expect(screen.getByText("1.9 GB")).toBeTruthy();
    expect(screen.getByRole("img", { name: "Models 31.0 GB, everything else 1.9 GB" })).toBeTruthy();
  });

  it("says when the numbers can't be read and tries again on request", async () => {
    const sample = vi.fn().mockRejectedValueOnce(new Error("no")).mockResolvedValue(SAMPLE);
    render(<PerformancePage api={api({ performanceSample: sample })} />);
    expect(await screen.findByText("Couldn't read this computer's numbers.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByText("Couldn't read this computer's numbers.")).toBeNull());
    expect(await screen.findByText("Live · every 2 seconds")).toBeTruthy();
  });

  it("says when Almend's folder can't be measured", async () => {
    render(<PerformancePage api={api({ performanceDisk: vi.fn(async () => Promise.reject(new Error("x"))) })} />);
    expect(await screen.findByText("Couldn't measure Almend's folder.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("words the power state", () => {
    expect(powerText({ percent: 80, state: "charging" })).toBe("Charging, 80%");
    expect(powerText({ percent: 100, state: "full" })).toBe("Plugged in, full");
    expect(powerText({ percent: 90, state: "plugged_in" })).toBe("Plugged in, 90%");
    expect(powerText({ percent: 50, state: "unknown" })).toBe("50%");
  });

  it("shows graphics memory in use, with the card named", async () => {
    render(<PerformancePage api={api()} />);
    expect(await screen.findByText(/in use on Apple M3 Max, of 96 GiB/)).toBeTruthy();
    expect(screen.getByText("26.0")).toBeTruthy();
  });

  it("says so when there is no graphics device, and when the list can't be read", async () => {
    render(<PerformancePage api={api({ performanceGpus: vi.fn(async () => []) })} />);
    expect(await screen.findByText(/No graphics device found/)).toBeTruthy();
    cleanup();
    render(<PerformancePage api={api({ performanceGpus: vi.fn(async () => Promise.reject(new Error("x"))) })} />);
    expect(await screen.findByText("Couldn't list the graphics devices.")).toBeTruthy();
  });

  it("picks the biggest graphics device and ignores the processor", () => {
    const cpu: GpuDevice = { ...GPU, kind: "cpu", memory_total: 2 ** 40 };
    const small: GpuDevice = { ...GPU, name: "small", memory_total: 2 ** 30 };
    expect(mainGpu([cpu])).toBeNull();
    expect(mainGpu([cpu, small, GPU])?.description).toBe("Apple M3 Max");
  });

  it("lists a loaded model with its estimates and unloads it on request", async () => {
    const unload = vi.fn(async () => null);
    render(<PerformancePage api={api({ performanceUnload: unload })} />);
    expect(await screen.findByText("Qwen3 30B · Q4_K_M")).toBeTruthy();
    expect(screen.getByText(/On the graphics card · weights about 18.6 GB, cache about 1.6 GB · context 16,384 · used 5 min ago/)).toBeTruthy();
    expect(screen.getByText(/Sizes are estimates/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Unload Qwen3 30B" }));
    await waitFor(() => expect(unload).toHaveBeenCalledWith("qwen"));
  });

  it("shows the reason in plain words when a model can't be unloaded", async () => {
    const unload = vi.fn(async () => {
      throw { code: "busy", message: "Qwen3 30B is answering. Stop the answer or wait for it to finish, then unload it." };
    });
    render(<PerformancePage api={api({ performanceUnload: unload })} />);
    fireEvent.click(await screen.findByRole("button", { name: "Unload Qwen3 30B" }));
    expect(await screen.findByText(/Qwen3 30B is answering/)).toBeTruthy();
    // The row stays: nothing was unloaded.
    expect(screen.getByText("Qwen3 30B · Q4_K_M")).toBeTruthy();
  });

  it("says no model is loaded when none is, and shows a model that is answering", async () => {
    render(<PerformancePage api={api({ performanceLoadedModels: vi.fn(async () => []) })} />);
    expect(await screen.findByText(/No model is loaded/)).toBeTruthy();
    cleanup();
    render(<PerformancePage api={api({ performanceLoadedModels: vi.fn(async () => [{ ...MODEL, in_use: true, kv_bytes: 0 }]) })} />);
    expect(await screen.findByText(/answering now/)).toBeTruthy();
    expect(screen.queryByText(/cache about/)).toBeNull();
  });

  it("shows how fast the last answer came out, and a dash before one", async () => {
    render(<PerformancePage api={api()} />);
    expect(await screen.findByText(/Shown after an answer from a model on this computer/)).toBeTruthy();
    act(() => {
      noteAnswerSpeed({ input_tokens: 1000, cached_input_tokens: 200, output_tokens: 100, gen_ms: 2000, prompt_ms: 1600 } as never);
    });
    expect(await screen.findByText("50.0")).toBeTruthy();
    expect(screen.getByText(/prompt read at 500 tokens\/s/)).toBeTruthy();
  });

  it("asks about loaded models one at a time and says a model may be loading while it waits", async () => {
    let release: (m: LoadedChatModel[]) => void = () => undefined;
    const slow = vi.fn(() => new Promise<LoadedChatModel[]>((r) => (release = r)));
    render(<PerformancePage api={api({ performanceLoadedModels: slow })} />);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SAMPLE_EVERY_MS * 3);
    });
    expect(slow).toHaveBeenCalledTimes(1);
    expect(screen.getByText(/A model may be loading/)).toBeTruthy();
    await act(async () => {
      release([MODEL]);
    });
    expect(await screen.findByText("Qwen3 30B · Q4_K_M")).toBeTruthy();
    expect(screen.queryByText(/A model may be loading/)).toBeNull();
  });

  it("names each Unload button for its model", async () => {
    const two = vi.fn(async () => [MODEL, { ...MODEL, id: "gemma", name: "Gemma 3" }]);
    render(<PerformancePage api={api({ performanceLoadedModels: two })} />);
    expect(await screen.findByRole("button", { name: "Unload Qwen3 30B" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Unload Gemma 3" })).toBeTruthy();
  });

  it("shows the app's words when a model is loading or isn't loaded any more", async () => {
    for (const message of ["A model is loading or unloading. Try again in a moment.", "That model isn't loaded."]) {
      cleanup();
      const unload = vi.fn(async () => {
        throw { code: "x", message };
      });
      render(<PerformancePage api={api({ performanceUnload: unload })} />);
      fireEvent.click(await screen.findByRole("button", { name: "Unload Qwen3 30B" }));
      expect(await screen.findByText(message)).toBeTruthy();
    }
  });

  it("doesn't ask about models or graphics after it closes, or while the window is hidden", async () => {
    const a = api();
    const { unmount } = render(<PerformancePage api={a} />);
    await screen.findByText("Qwen3 30B · Q4_K_M");
    const state = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SAMPLE_EVERY_MS * 6);
    });
    expect(a.performanceLoadedModels).toHaveBeenCalledTimes(1);
    expect(a.performanceGpus).toHaveBeenCalledTimes(1);
    state.mockReturnValue("visible");
    unmount();
    await vi.advanceTimersByTimeAsync(SAMPLE_EVERY_MS * 6);
    expect(a.performanceLoadedModels).toHaveBeenCalledTimes(1);
    state.mockRestore();
  });

  it("doesn't read again after an unload finishes if the page has closed", async () => {
    let finish: () => void = () => undefined;
    const unload = vi.fn(() => new Promise<null>((r) => (finish = () => r(null))));
    const a = api({ performanceUnload: unload });
    const { unmount } = render(<PerformancePage api={a} />);
    fireEvent.click(await screen.findByRole("button", { name: "Unload Qwen3 30B" }));
    unmount();
    await act(async () => {
      finish();
    });
    expect(a.performanceLoadedModels).toHaveBeenCalledTimes(1);
    expect(a.performanceGpus).toHaveBeenCalledTimes(1);
  });
});
