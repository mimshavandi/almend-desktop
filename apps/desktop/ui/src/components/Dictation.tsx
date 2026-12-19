// Dictation in the composer (ADR-0026 stage 1; design: voice stage 1 screens). The mic
// fills the composer only: nothing is ever sent by dictating.

import { Mic, Square } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import type { Api } from "../ipc/commands";
import type { SpeechModelRow, VoiceStatus } from "../ipc/types";
import { isMac } from "../platform";
import { micProblem, startCapture, type Capture, type MicProblem } from "../voice";
import { formatBytes } from "./LocalModels";
import { Button, ICON, IconButton, InlineMessage } from "./primitives";
import { useToast } from "./toast";

export const SHORTCUT = isMac ? "⌘⇧Space" : "Ctrl+Shift+Space";
/** Holding the shortcut longer than this is push-to-talk; a shorter press toggles. */
const HOLD_MS = 300;
const WARN_BEFORE_S = 5;
/** After the permission prompt, how long the window may stay unfocused with the mic open. */
const FOCUS_GRACE_MS = 3000;

type Phase =
  | { kind: "idle" }
  | { kind: "opening" }
  | { kind: "listening"; since: number }
  | { kind: "transcribing" };

type Message = { tone: "info" | "warning" | "error"; text: string; retry?: boolean; settings?: boolean };

const PROBLEM: Record<MicProblem, string> = {
  refused: isMac
    ? "Almend can't use the microphone. Allow it in System Settings › Privacy & Security › Microphone"
    : navigator.userAgent.includes("Windows")
      ? "Almend can't use the microphone. Allow it in Settings › Privacy › Microphone"
      : "Almend can't use the microphone. Allow it in your system's sound or privacy settings",
  missing: "No microphone found. Connect one, then try again",
  busy: "Microphone in use by another app. Close it there, then try again",
  other: "Couldn't turn speech into text. The microphone didn't open.",
};

function errText(e: unknown): { code: string; text: string } {
  if (typeof e === "object" && e !== null && "message" in e) {
    const o = e as { code?: string; message: unknown };
    return { code: o.code ?? "", text: String(o.message) };
  }
  return { code: "", text: String(e) };
}

/** Puts `text` into the composer at the cursor (or at the end) and selects it. */
function insertAt(box: HTMLTextAreaElement | null, draft: string, text: string): [string, number, number] {
  const at = box !== null && document.activeElement === box ? box.selectionStart : draft.length;
  const before = draft.slice(0, at);
  const after = draft.slice(at);
  const pad = before !== "" && !/\s$/.test(before) ? " " : "";
  const next = `${before}${pad}${text}${after}`;
  return [next, at + pad.length, at + pad.length + text.length];
}

export function useDictation({
  api,
  composerRef,
  draft,
  setDraft,
  enabled,
}: {
  api: Api;
  composerRef: RefObject<HTMLTextAreaElement | null>;
  draft: string;
  setDraft: (d: string) => void;
  /** A chat model is ready (the composer is usable). */
  enabled: boolean;
}): { button: ReactNode; panel: ReactNode } {
  const toast = useToast();
  const [status, setStatus] = useState<VoiceStatus | null>(null);
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [message, setMessage] = useState<Message | null>(null);
  const [card, setCard] = useState(false);
  const [announce, setAnnounce] = useState("");
  const [now, setNow] = useState(0);
  const capture = useRef<Capture | null>(null);
  const meter = useRef<HTMLSpanElement | null>(null);
  const micRef = useRef<HTMLButtonElement | null>(null);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const pressedAt = useRef<number | null>(null);
  /** Set while the mic is opening: Esc, blur or unmount abort it, and the stream that
   * arrives afterwards is closed at once instead of recording unseen. */
  const opening = useRef<{ aborted: boolean } | null>(null);
  const mounted = useRef(true);

  const refresh = useCallback(() => {
    api.voiceStatus().then(setStatus, () => setStatus(null));
  }, [api]);
  useEffect(refresh, [refresh]);

  const finish = useCallback(
    async (clip: Float32Array) => {
      setPhase({ kind: "transcribing" });
      setAnnounce("Turning speech into text");
      try {
        const { text } = await api.voiceTranscribe(clip);
        clip.fill(0);
        setPhase({ kind: "idle" });
        if (text.trim() === "") {
          setMessage({ tone: "info", text: "Didn't catch anything. Try again closer to the microphone" });
          return;
        }
        const box = composerRef.current;
        const [next, from, to] = insertAt(box, draftRef.current, text.trim());
        setDraft(next);
        setAnnounce("Microphone off. Text added, check it before sending");
        requestAnimationFrame(() => {
          box?.focus();
          box?.setSelectionRange(from, to);
        });
      } catch (e) {
        clip.fill(0);
        setPhase({ kind: "idle" });
        const { code, text } = errText(e);
        if (code === "cancelled") {
          setAnnounce("Dictation cancelled");
          return;
        }
        if (code === "no_speech_model") {
          setCard(true);
          setAnnounce("Download a speech model to dictate");
          return;
        }
        setMessage({ tone: "error", text, retry: true });
      }
    },
    [api, composerRef, setDraft],
  );

  const stop = useCallback(() => {
    const c = capture.current;
    if (c === null) return;
    capture.current = null;
    void finish(c.stop());
  }, [finish]);
  // The timers below call these through refs: a parent's new `api` or `setDraft` gives a
  // new `stop`, and that must not restart a timer and stretch its limit.
  const stopRef = useRef(stop);
  stopRef.current = stop;
  const toastRef = useRef(toast);
  toastRef.current = toast;

  const cancel = useCallback(() => {
    if (opening.current !== null) {
      opening.current.aborted = true;
      setAnnounce("Dictation cancelled");
    } else if (capture.current !== null) {
      capture.current.cancel();
      capture.current = null;
      setPhase({ kind: "idle" });
      setAnnounce("Dictation cancelled");
    } else if (phase.kind === "transcribing") {
      void api.voiceCancel();
    }
  }, [api, phase.kind]);

  const start = useCallback(async () => {
    if (status === null || !enabled || phase.kind !== "idle") return;
    setMessage(null);
    if (status.active_model === null) {
      setCard(true);
      setAnnounce("Download a speech model to dictate");
      return;
    }
    setPhase({ kind: "opening" });
    const attempt = { aborted: false };
    opening.current = attempt;
    try {
      const c = await startCapture(
        status.settings.max_seconds,
        (l) => {
          if (meter.current !== null) meter.current.style.setProperty("--level", String(l));
        },
        () => stop(),
      );
      opening.current = null;
      if (attempt.aborted) {
        c.cancel();
        if (mounted.current) setPhase({ kind: "idle" });
        return;
      }
      capture.current = c;
      setPhase({ kind: "listening", since: Date.now() });
      setNow(Date.now());
      setAnnounce("Microphone on");
    } catch (e) {
      opening.current = null;
      if (attempt.aborted) {
        if (mounted.current) setPhase({ kind: "idle" });
        return;
      }
      setPhase({ kind: "idle" });
      const p = micProblem(e);
      setMessage({ tone: p === "other" ? "error" : "warning", text: PROBLEM[p], retry: p === "other" });
    }
  }, [enabled, phase.kind, status, stop]);

  const toggle = useCallback(() => {
    if (phase.kind === "listening") stop();
    else void start();
  }, [phase.kind, start, stop]);

  // The elapsed time, and the warning before the mic closes.
  useEffect(() => {
    if (phase.kind !== "listening") return;
    const t = window.setInterval(() => setNow(Date.now()), 250);
    return () => window.clearInterval(t);
  }, [phase.kind]);
  const elapsed = phase.kind === "listening" ? Math.floor((now - phase.since) / 1000) : 0;
  const max = status?.settings.max_seconds ?? 60;
  const closing = phase.kind === "listening" && elapsed >= max - WARN_BEFORE_S;
  useEffect(() => {
    if (closing) setAnnounce(`Closing mic in ${WARN_BEFORE_S} s`);
  }, [closing]);

  // The shortcut (hold to talk, or press to start and stop) and Esc.
  useEffect(() => {
    const isShortcut = (e: KeyboardEvent) => e.code === "Space" && e.shiftKey && (isMac ? e.metaKey : e.ctrlKey);
    const down = (e: KeyboardEvent) => {
      if (isShortcut(e)) {
        e.preventDefault();
        if (e.repeat) return;
        pressedAt.current = Date.now();
        toggle();
      } else if (e.key === "Escape" && (phase.kind === "listening" || phase.kind === "transcribing" || phase.kind === "opening")) {
        e.preventDefault();
        cancel();
      }
    };
    const up = (e: KeyboardEvent) => {
      if (e.code !== "Space" || pressedAt.current === null) return;
      const held = Date.now() - pressedAt.current;
      pressedAt.current = null;
      if (held > HOLD_MS && capture.current !== null) stop();
    };
    window.addEventListener("keydown", down);
    window.addEventListener("keyup", up);
    return () => {
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
    };
  }, [cancel, phase.kind, stop, toggle]);

  // Close the mic when the window loses focus (Settings › Voice). The system's permission
  // prompt takes focus on first use, so focus lost while opening doesn't count: the mic may
  // open unfocused, but focus must come back within FOCUS_GRACE_MS or it closes. A hidden
  // window (minimised, another space) closes it at any time.
  useEffect(() => {
    if (phase.kind !== "listening" || status?.settings.close_on_blur === false) return;
    const blur = () => {
      stopRef.current();
      toastRef.current({ tone: "info", title: "Microphone off: window lost focus" });
    };
    const hidden = () => {
      if (document.hidden) blur();
    };
    let grace: number | undefined;
    const arm = () => {
      window.clearTimeout(grace);
      window.removeEventListener("focus", arm);
      window.addEventListener("blur", blur);
    };
    if (document.hidden) {
      blur();
      return;
    }
    document.addEventListener("visibilitychange", hidden);
    if (document.hasFocus()) arm();
    else {
      window.addEventListener("focus", arm);
      grace = window.setTimeout(() => {
        if (!document.hasFocus()) blur();
      }, FOCUS_GRACE_MS);
    }
    return () => {
      window.clearTimeout(grace);
      document.removeEventListener("visibilitychange", hidden);
      window.removeEventListener("focus", arm);
      window.removeEventListener("blur", blur);
    };
  }, [phase.kind, status?.settings.close_on_blur]);

  // The longest dictation, by the clock too: a hidden or throttled page may deliver audio
  // late, but the mic still closes on time.
  const since = phase.kind === "listening" ? phase.since : null;
  useEffect(() => {
    if (since === null) return;
    const t = window.setTimeout(() => stopRef.current(), since + max * 1000 - Date.now());
    return () => window.clearTimeout(t);
  }, [since, max]);

  // The mic never outlives the composer.
  useEffect(
    () => () => {
      mounted.current = false;
      if (opening.current !== null) opening.current.aborted = true;
      capture.current?.cancel();
    },
    [],
  );

  // "Didn't catch anything" goes after 5 s.
  useEffect(() => {
    if (message?.tone !== "info") return;
    const t = window.setTimeout(() => setMessage(null), 5000);
    return () => window.clearTimeout(t);
  }, [message]);

  // Hidden when turned off in Settings › Voice, or when this copy has no speech helper.
  if (status === null || status.problem !== null || status.settings.dictation === false) {
    return { button: null, panel: null };
  }

  const mm = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  let button: ReactNode;
  if (phase.kind === "listening") {
    button = (
      <span className="dictation-pill is-listening" data-testid="dictation-listening">
        <span className="dictation-dot" aria-hidden="true" />
        <span ref={meter} className="dictation-meter" aria-hidden="true" />
        <span className="dictation-where">On this device</span>
        <span className="dictation-time">{closing ? `Closing mic in ${WARN_BEFORE_S} s` : mm(elapsed)}</span>
        <IconButton label="Stop dictation" size="sm" onClick={stop}>
          <Square {...ICON} aria-hidden="true" />
        </IconButton>
      </span>
    );
  } else if (phase.kind === "transcribing") {
    button = (
      <span className="dictation-pill" data-testid="dictation-transcribing">
        <span className="dictation-where">Turning speech into text…</span>
        <Button size="sm" variant="ghost" loading onClick={cancel}>
          Cancel
        </Button>
      </span>
    );
  } else {
    button = (
      <IconButton
        ref={micRef}
        label="Dictate"
        shortcut={SHORTCUT}
        className={`composer-mic${status.active_model === null ? " needs-model" : ""}`}
        data-testid="dictate-button"
        data-tour="dictate"
        disabled={!enabled}
        aria-pressed={phase.kind === "opening" || undefined}
        onClick={toggle}
      >
        <Mic {...ICON} aria-hidden="true" />
      </IconButton>
    );
  }

  const panel = (
    <>
      {message !== null && (
        <InlineMessage
          tone={message.tone}
          action={
            message.retry === true ? (
              <Button size="sm" onClick={() => void start()}>
                Try again
              </Button>
            ) : undefined
          }
        >
          {message.text}
        </InlineMessage>
      )}
      {card && (
        <SpeechModelCard
          api={api}
          status={status}
          onStatus={setStatus}
          onClose={(ready) => {
            setCard(false);
            if (ready) toast({ tone: "success", title: `Ready to dictate. Press the mic or ${SHORTCUT}` });
            requestAnimationFrame(() => micRef.current?.focus());
          }}
        />
      )}
      <span className="dn-visually-hidden" role="status" aria-live="polite" data-testid="dictation-status">
        {announce}
      </span>
    </>
  );
  return { button, panel };
}

/** The mic in the composer bar; its messages and the model card go into `panel`. */
export function Dictation(props: Parameters<typeof useDictation>[0] & { panel: HTMLElement | null }) {
  const { button, panel } = useDictation(props);
  return (
    <>
      {button}
      {props.panel !== null && panel !== null && createPortal(panel, props.panel)}
    </>
  );
}

const FIT_TEXT: Record<SpeechModelRow["fit"], (m: SpeechModelRow) => string> = {
  ready: () => "Ready on this computer",
  caution: (m) => `Caution: uses ${(m.memory_mb / 1000).toFixed(1)} GB memory`,
  wont_fit: () => "Won't fit: needs more memory than this computer has",
};

/** "Download a speech model to dictate": the speech catalogue, with licence and fit. */
export function SpeechModelCard({
  api,
  status,
  onStatus,
  onClose,
}: {
  api: Api;
  status: VoiceStatus;
  onStatus: (s: VoiceStatus) => void;
  /** `ready`: a model finished downloading. */
  onClose?: (ready: boolean) => void;
}) {
  const recommended = status.models.find((m) => m.recommended)?.id ?? status.models[0]?.id ?? "";
  const [pick, setPick] = useState(status.settings.model ?? recommended);
  const row = status.models.find((m) => m.id === pick);
  const busy = row?.download.state === "downloading" || row?.download.state === "verifying";

  // While it downloads, follow it.
  useEffect(() => {
    if (!busy) return;
    const t = window.setInterval(() => {
      api.voiceStatus().then((s) => {
        onStatus(s);
        if (s.models.find((m) => m.id === pick)?.download.state === "ready") onClose?.(true);
      }, () => {});
    }, 1000);
    return () => window.clearInterval(t);
  }, [api, busy, onClose, onStatus, pick]);

  const download = async () => {
    if (status.settings.model !== pick) {
      onStatus(await api.voiceSetSettings({ ...status.settings, model: pick }));
    }
    await api.voiceDownload(pick);
    onStatus(await api.voiceStatus());
  };

  const d = row?.download;
  return (
    <section className="card speech-card" aria-labelledby="speech-card-title" data-testid="speech-model-card">
      <h2 id="speech-card-title" className="card-title">
        Download a speech model to dictate
      </h2>
      <div role="radiogroup" aria-label="Speech model">
        {status.models.map((m) => (
          <label key={m.id} className="speech-row">
            <input
              type="radio"
              name="speech-model"
              value={m.id}
              checked={pick === m.id}
              disabled={m.fit === "wont_fit" || busy}
              onChange={() => setPick(m.id)}
            />
            <span>
              {m.name} · {formatBytes(m.size)} · {FIT_TEXT[m.fit](m)}
              {m.recommended && " (recommended)"}
            </span>
          </label>
        ))}
      </div>
      {row !== undefined && (
        <p className="dn-help">
          Licence: {row.license.toUpperCase()} ·{" "}
          <a href={row.model_card} target="_blank" rel="noreferrer">
            Model card
          </a>{" "}
          · Runs on this device
        </p>
      )}
      {d?.state === "downloading" && (
        <p className="dn-help" role="status">
          Downloading {formatBytes(d.done)} of {formatBytes(d.total)}
        </p>
      )}
      {d?.state === "verifying" && (
        <p className="dn-help" role="status">
          Checking the download
        </p>
      )}
      {d?.state === "failed" && <InlineMessage tone="error">{d.message}</InlineMessage>}
      <div className="speech-actions">
        {onClose !== undefined && (
          <Button variant="ghost" size="sm" onClick={() => onClose(false)}>
            Not now
          </Button>
        )}
        <Button
          variant="primary"
          size="sm"
          loading={busy}
          disabled={row === undefined || row.fit === "wont_fit" || d?.state === "ready"}
          onClick={() => void download()}
          data-testid="speech-download"
        >
          {d?.state === "failed" ? "Retry" : "Download model"}
        </Button>
      </div>
    </section>
  );
}
