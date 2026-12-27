import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { PerformanceDisk, PerformanceMachine, PerformanceSample } from "../ipc/types";
import { PerformancePage, SAMPLE_EVERY_MS, powerText } from "./PerformancePage";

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
const DISK: PerformanceDisk = { models_bytes: 31e9, data_bytes: 1.9e9, partial: false };

function api(over: Partial<Record<"performanceMachine" | "performanceSample" | "performanceDisk" | "performanceStop", unknown>> = {}): Api {
  return {
    performanceStop: vi.fn(async () => null),
    performanceMachine: vi.fn(async () => MACHINE),
    performanceSample: vi.fn(async () => SAMPLE),
    performanceDisk: vi.fn(async () => DISK),
    ...over,
  } as unknown as Api;
}

beforeEach(() => vi.useFakeTimers({ shouldAdvanceTime: true }));
afterEach(() => {
  cleanup();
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
});
