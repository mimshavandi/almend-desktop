// Settings › Voice (ADR-0026 stage 1). Changes apply at once.

import { useEffect, useState } from "react";
import type { Api } from "../ipc/commands";
import type { VoiceSettings, VoiceStatus } from "../ipc/types";
import { SHORTCUT, SpeechModelCard } from "./Dictation";
import { Button, EmptyState, InlineMessage, Select, Skeleton, Switch } from "./primitives";

const LENGTH: Record<number, string> = { 30: "30 s", 60: "60 s", 120: "2 min", 300: "5 min" };

function languageName(code: string): string {
  try {
    return new Intl.DisplayNames(["en"], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}

export function VoicePage({ api }: { api: Api }) {
  const [load, setLoad] = useState<{ kind: "loading" } | { kind: "error"; text: string } | { kind: "ready"; s: VoiceStatus }>({
    kind: "loading",
  });
  const [saveError, setSaveError] = useState<string | null>(null);
  const [download, setDownload] = useState(false);

  const fetch = () => {
    setLoad({ kind: "loading" });
    api.voiceStatus().then(
      (s) => setLoad({ kind: "ready", s }),
      (e: { message?: string }) => setLoad({ kind: "error", text: e.message ?? String(e) }),
    );
  };
  useEffect(fetch, [api]);

  if (load.kind === "loading") {
    return (
      <div data-testid="voice-loading">
        <Skeleton />
        <Skeleton />
        <Skeleton />
      </div>
    );
  }
  if (load.kind === "error") {
    return (
      <InlineMessage tone="error" action={<Button size="sm" onClick={fetch}>Retry</Button>}>
        {load.text}
      </InlineMessage>
    );
  }
  const s = load.s;
  const set = (patch: Partial<VoiceSettings>) => {
    setSaveError(null);
    api.voiceSetSettings({ ...s.settings, ...patch }).then(
      (next) => setLoad({ kind: "ready", s: next }),
      (e: { message?: string }) => setSaveError(e.message ?? String(e)),
    );
  };
  const ready = s.models.filter((m) => m.download.state === "ready");

  return (
    <div className="voice-page" data-testid="voice-page">
      {s.problem !== null && <InlineMessage tone="warning">{s.problem}</InlineMessage>}
      {saveError !== null && <InlineMessage tone="error">{saveError}</InlineMessage>}
      {ready.length === 0 && !download ? (
        <EmptyState
          title="Dictate instead of typing"
          action={
            <Button variant="primary" onClick={() => setDownload(true)}>
              Download a speech model
            </Button>
          }
        >
          Speak into the microphone and the words appear in the message box. It runs on this device.
        </EmptyState>
      ) : null}
      {download && <SpeechModelCard api={api} status={s} onStatus={(n) => setLoad({ kind: "ready", s: n })} onClose={() => setDownload(false)} />}
      <section className="card" aria-label="Voice">
        <Switch
          label="Dictation"
          description="Shows the mic button in the composer"
          checked={s.dictation_on}
          onCheckedChange={(v) => set({ dictation: v })}
        />
        <div className="dn-field">
          <label htmlFor="voice-model">Speech model</label>
          <Select
            id="voice-model"
            value={s.settings.model ?? ""}
            placeholder="Recommended for this computer"
            emptyText="No speech model downloaded yet"
            aria-describedby="voice-model-d"
            groups={[{ label: "Downloaded", options: ready.map((m) => ({ value: m.id, label: m.name })) }]}
            onValueChange={(v) => set({ model: v === "" ? null : v })}
          />
          <p id="voice-model-d" className="dn-help">
            Runs on this device
          </p>
          {!download && ready.length > 0 && (
            <Button size="sm" onClick={() => setDownload(true)}>
              Download model
            </Button>
          )}
        </div>
        <div className="dn-field">
          <label htmlFor="voice-language">Language</label>
          <Select
            id="voice-language"
            value={s.settings.language ?? ""}
            placeholder="Detect automatically"
            emptyText="No languages"
            aria-describedby="voice-language-d"
            groups={[{ label: "Languages", options: s.languages.map((l) => ({ value: l, label: languageName(l) })) }]}
            onValueChange={(v) => set({ language: v === "" ? null : v })}
          />
          <p id="voice-language-d" className="dn-help">
            Choosing one makes dictation more accurate
          </p>
        </div>
        <div className="dn-field">
          <span>Shortcut</span>
          <p className="dn-help">
            <kbd>{SHORTCUT}</kbd> Hold to talk, or press to start and stop. Esc cancels.
          </p>
        </div>
        <Switch
          label="Close the mic when the window loses focus"
          checked={s.settings.close_on_blur}
          onCheckedChange={(v) => set({ close_on_blur: v })}
        />
        <div className="dn-field">
          <label htmlFor="voice-length">Longest dictation</label>
          <Select
            id="voice-length"
            value={String(s.settings.max_seconds)}
            placeholder="60 s"
            emptyText="No choices"
            aria-describedby="voice-length-d"
            groups={[
              { label: "Length", options: s.max_seconds_choices.map((n) => ({ value: String(n), label: LENGTH[n] ?? `${n} s` })) },
            ]}
            onValueChange={(v) => set({ max_seconds: v === "" ? 60 : Number(v) })}
          />
          <p id="voice-length-d" className="dn-help">
            You'll get a warning 5 s before it closes
          </p>
        </div>
        <p className="dn-help">Recordings aren't kept: the audio is gone once it's turned into text.</p>
      </section>
    </div>
  );
}
