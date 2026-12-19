import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createRef, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { VoiceStatus } from "../ipc/types";
import { Dictation } from "./Dictation";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const model = {
  id: "whisper-small-q5_1",
  name: "Whisper small",
  size: 190_000_000,
  memory_mb: 900,
  license: "mit",
  model_card: "https://huggingface.co/ggerganov/whisper.cpp",
  recommended: true,
  fit: "ready" as const,
};

function status(ready: boolean, dictation: boolean | null = null): VoiceStatus {
  return {
    settings: { dictation, model: null, language: null, close_on_blur: true, max_seconds: 60 },
    models: [{ ...model, download: ready ? { state: "ready" } : { state: "not_downloaded" } }],
    active_model: ready ? model.id : null,
    dictation_on: dictation ?? ready,
    problem: null,
    languages: ["de", "en"],
    max_seconds_choices: [30, 60, 120, 300],
  };
}

function Harness({ api, initial = "" }: { api: Api; initial?: string }) {
  const [draft, setDraft] = useState(initial);
  const [panel, setPanel] = useState<HTMLDivElement | null>(null);
  const ref = createRef<HTMLTextAreaElement>();
  return (
    <TooltipProvider>
      <ToastProvider>
        <div ref={setPanel} />
        <textarea data-testid="box" ref={ref} value={draft} onChange={(e) => setDraft(e.target.value)} />
        <Dictation api={api} composerRef={ref} draft={draft}
          // A new function each render, as a careless parent would pass.
          setDraft={(d) => setDraft(d)}
          enabled
          panel={panel}
        />
      </ToastProvider>
    </TooltipProvider>
  );
}

/** A microphone whose permission prompt is still open: `grant()` hands the stream over. */
function slowMic() {
  const track = { stop: vi.fn() };
  let grant = () => {};
  fakeMic();
  (navigator.mediaDevices.getUserMedia as ReturnType<typeof vi.fn>).mockImplementation(
    () =>
      new Promise((ok) => {
        grant = () => ok({ getTracks: () => [track] });
      }),
  );
  return { track, grant: () => act(async () => grant()) };
}

/** A fake microphone: getUserMedia and an AudioContext that hands one buffer of samples. */
function fakeMic(fail?: string) {
  const track = { stop: vi.fn() };
  vi.stubGlobal("navigator", {
    ...navigator,
    mediaDevices: {
      getUserMedia: vi.fn(async () => {
        if (fail !== undefined) throw new DOMException("no", fail);
        return { getTracks: () => [track] };
      }),
    },
  });
  class Ctx {
    destination = {};
    createMediaStreamSource() {
      return { connect: vi.fn(), disconnect: vi.fn() };
    }
    createScriptProcessor() {
      const node = {
        onaudioprocess: null as null | ((e: unknown) => void),
        connect: () => {
          node.onaudioprocess?.({ inputBuffer: { getChannelData: () => new Float32Array([0.1, 0.2]) } });
        },
        disconnect: vi.fn(),
      };
      return node;
    }
    close = vi.fn(async () => {});
  }
  vi.stubGlobal("AudioContext", Ctx);
  return track;
}

describe("Dictation", () => {
  it("without a speech model, the mic opens the model card and downloads only on the click", async () => {
    const voiceDownload = vi.fn(async () => null);
    const api = { voiceStatus: async () => status(false), voiceDownload, voiceSetSettings: vi.fn() } as unknown as Api;
    render(<Harness api={api} />);
    fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
    expect(await screen.findByTestId("speech-model-card")).toBeTruthy();
    expect(screen.getByText(/Licence: MIT/)).toBeTruthy();
    expect(voiceDownload).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("speech-download"));
    await waitFor(() => expect(voiceDownload).toHaveBeenCalledWith(model.id));
  });

  it("puts the text heard into the composer and never sends it", async () => {
    const track = fakeMic();
    const voiceTranscribe = vi.fn(async (_: Float32Array) => ({ text: "hello there" }));
    const api = { voiceStatus: async () => status(true), voiceTranscribe } as unknown as Api;
    render(<Harness api={api} initial="Say" />);
    fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
    fireEvent.click(await screen.findByRole("button", { name: "Stop dictation" }));
    await waitFor(() => expect((screen.getByTestId("box") as HTMLTextAreaElement).value).toBe("Say hello there"));
    expect(track.stop).toHaveBeenCalled();
    expect(Array.from(voiceTranscribe.mock.calls[0]![0])).toHaveLength(2);
    expect(screen.getByTestId("dictation-status").textContent).toBe("Microphone off. Text added, check it before sending");
  });

  it("while turning speech into text it says so, beside a Cancel button", async () => {
    fakeMic();
    const voiceTranscribe = vi.fn(() => new Promise<{ text: string }>(() => {}));
    const api = { voiceStatus: async () => status(true), voiceTranscribe } as unknown as Api;
    render(<Harness api={api} />);
    fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
    fireEvent.click(await screen.findByRole("button", { name: "Stop dictation" }));
    const pill = await screen.findByTestId("dictation-transcribing");
    expect(pill.textContent).toContain("Turning speech into text…");
    expect(screen.getByRole("button", { name: "Cancel" })).toBeTruthy();
  });

  it("Esc cancels: nothing is sent to be heard and nothing is added", async () => {
    const track = fakeMic();
    const voiceTranscribe = vi.fn();
    const api = { voiceStatus: async () => status(true), voiceTranscribe } as unknown as Api;
    render(<Harness api={api} />);
    fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
    await screen.findByRole("button", { name: "Stop dictation" });
    act(() => {
      fireEvent.keyDown(window, { key: "Escape" });
    });
    await waitFor(() => expect(screen.getByTestId("dictation-status").textContent).toBe("Dictation cancelled"));
    expect(voiceTranscribe).not.toHaveBeenCalled();
    expect(track.stop).toHaveBeenCalled();
  });

  it("a refused microphone says where to allow it", async () => {
    fakeMic("NotAllowedError");
    const api = { voiceStatus: async () => status(true) } as unknown as Api;
    render(<Harness api={api} />);
    fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
    expect(await screen.findByText(/Almend can't use the microphone/)).toBeTruthy();
  });

  it("nothing heard says so", async () => {
    fakeMic();
    const api = { voiceStatus: async () => status(true), voiceTranscribe: async () => ({ text: " " }) } as unknown as Api;
    render(<Harness api={api} />);
    fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
    fireEvent.click(await screen.findByRole("button", { name: "Stop dictation" }));
    expect(await screen.findByText(/Didn't catch anything/)).toBeTruthy();
  });

  it("is hidden when dictation is turned off", async () => {
    const voiceStatus = vi.fn(async () => status(true, false));
    render(<Harness api={{ voiceStatus } as unknown as Api} />);
    await waitFor(() => expect(voiceStatus).toHaveBeenCalled());
    expect(screen.queryByRole("button", { name: "Dictate" })).toBeNull();
  });

  describe("while the mic is still opening", () => {
    const ready = () => ({ voiceStatus: async () => status(true), voiceTranscribe: vi.fn() }) as unknown as Api;

    it("unmounting closes the stream when it arrives", async () => {
      const mic = slowMic();
      const r = render(<Harness api={ready()} />);
      fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
      r.unmount();
      await mic.grant();
      expect(mic.track.stop).toHaveBeenCalled();
    });

    it("Esc cancels, and the stream is closed when it arrives", async () => {
      const mic = slowMic();
      render(<Harness api={ready()} />);
      fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
      fireEvent.keyDown(window, { key: "Escape" });
      await mic.grant();
      expect(mic.track.stop).toHaveBeenCalled();
      expect(screen.queryByRole("button", { name: "Stop dictation" })).toBeNull();
    });

    it("after the permission prompt, focus coming back keeps the dictation going", async () => {
      const mic = slowMic();
      const focus = vi.spyOn(document, "hasFocus").mockReturnValue(false);
      render(<Harness api={ready()} />);
      fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
      fireEvent.blur(window);
      await mic.grant();
      expect(await screen.findByRole("button", { name: "Stop dictation" })).toBeTruthy();
      focus.mockReturnValue(true);
      fireEvent.focus(window);
      await act(() => new Promise((r) => setTimeout(r, 3100)));
      expect(screen.getByRole("button", { name: "Stop dictation" })).toBeTruthy();
      expect(mic.track.stop).not.toHaveBeenCalled();
      // From now on a blur closes it.
      fireEvent.blur(window);
      await waitFor(() => expect(mic.track.stop).toHaveBeenCalled());
      focus.mockRestore();
    }, 10_000);

    it("opened unfocused and focus never comes back: it closes after 3 s", async () => {
      const mic = slowMic();
      const focus = vi.spyOn(document, "hasFocus").mockReturnValue(false);
      render(<Harness api={ready()} />);
      fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
      await mic.grant();
      expect(await screen.findByRole("button", { name: "Stop dictation" })).toBeTruthy();
      await act(() => new Promise((r) => setTimeout(r, 3100)));
      expect(mic.track.stop).toHaveBeenCalled();
      focus.mockRestore();
    }, 10_000);

    it("hidden while opening: it closes as soon as it opens", async () => {
      const mic = slowMic();
      const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
      render(<Harness api={ready()} />);
      fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
      await mic.grant();
      await waitFor(() => expect(mic.track.stop).toHaveBeenCalled());
      hidden.mockRestore();
    });

    it("the longest dictation closes the mic by the clock, whatever the focus", async () => {
      const mic = slowMic();
      const focus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
      render(<Harness api={ready()} />);
      fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
      vi.useFakeTimers();
      await mic.grant();
      expect(screen.getByRole("button", { name: "Stop dictation" })).toBeTruthy();
      await act(async () => {
        vi.advanceTimersByTime(59_000);
      });
      expect(mic.track.stop).not.toHaveBeenCalled();
      await act(async () => {
        vi.advanceTimersByTime(1_100);
      });
      expect(mic.track.stop).toHaveBeenCalled();
      vi.useRealTimers();
      focus.mockRestore();
    });

    it("a parent's re-render doesn't restart the longest-dictation clock", async () => {
      const mic = slowMic();
      const focus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
      const api = ready();
      const view = render(<Harness api={api} />);
      fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
      vi.useFakeTimers();
      await mic.grant();
      await act(async () => {
        vi.advanceTimersByTime(40_000);
      });
      view.rerender(<Harness api={api} />);
      await act(async () => {
        vi.advanceTimersByTime(20_100);
      });
      expect(mic.track.stop).toHaveBeenCalled();
      vi.useRealTimers();
      focus.mockRestore();
    });

    it("hidden while listening closes it", async () => {
      const mic = slowMic();
      render(<Harness api={ready()} />);
      fireEvent.click(await screen.findByRole("button", { name: "Dictate" }));
      await mic.grant();
      await screen.findByRole("button", { name: "Stop dictation" });
      const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
      fireEvent(document, new Event("visibilitychange"));
      await waitFor(() => expect(mic.track.stop).toHaveBeenCalled());
      hidden.mockRestore();
    });
  });
});
