// Settings › General › Limits (#1252; design StopEverything, approved 2026-12-20): the most
// tokens one answer may use, input and output of all its steps together. It applies to the
// next answer; an answer that reaches it stops and keeps what it wrote.

import { useEffect, useId, useState } from "react";
import type { Api } from "../ipc/commands";
import { DEFAULT_ANSWER_TOKEN_LIMIT, errorMessage, type Settings } from "../ipc/types";
import { parseSize } from "./ContextSize";
import { Button, Skeleton, TextField } from "./primitives";
import { useToast } from "./toast";

const INVALID = "Enter a whole number of tokens, from 1,024 to 10,000,000.";
const fmt = (n: number) => n.toLocaleString("en-US");

/** Roughly how many words `tokens` are: three quarters of a word to a token, to 100. */
export const wordsFor = (tokens: number) => Math.max(100, Math.round((tokens * 0.75) / 100) * 100);

export function AnswerLimit({ api }: { api: Api }) {
  const toast = useToast();
  const headingId = useId();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let alive = true;
    api
      .getSettings()
      .then((s) => {
        if (!alive) return;
        setSettings(s);
        setText(fmt(s.answer_token_limit ?? DEFAULT_ANSWER_TOKEN_LIMIT));
      })
      .catch((e: unknown) => alive && setLoadError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [api]);

  const saved = settings?.answer_token_limit ?? DEFAULT_ANSWER_TOKEN_LIMIT;
  const typed = parseSize(text);

  // The settings are read again just before they are written, so nothing another screen
  // changed since this one loaded is put back.
  const write = async (limit: number | undefined) => {
    setSaving(true);
    try {
      const current = await api.getSettings();
      const next: Settings = { ...current };
      if (limit === undefined) delete next.answer_token_limit;
      else next.answer_token_limit = limit;
      const stored = await api.updateSettings(next);
      setSettings(stored);
      setText(fmt(stored.answer_token_limit ?? DEFAULT_ANSWER_TOKEN_LIMIT));
      setError(null);
      toast({ tone: "success", title: "Limit saved. It applies from the next answer." });
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  };

  const commit = () => {
    if (settings === null || saving) return;
    if (typed === null) {
      setError(INVALID);
      return;
    }
    if (typed === saved) {
      setError(null);
      setText(fmt(typed));
      return;
    }
    void write(typed === DEFAULT_ANSWER_TOKEN_LIMIT ? undefined : typed);
  };

  return (
    <section className="card" aria-labelledby={headingId} id="limits">
      <h2 id={headingId}>Limits</h2>
      {loadError !== null ? (
        <p className="dn-help" role="alert">
          Couldn't read the limit. {loadError}
        </p>
      ) : settings === null ? (
        <Skeleton width="16rem" />
      ) : (
        <form
          className="row"
          onSubmit={(e) => {
            e.preventDefault();
            commit();
          }}
        >
          <div className="row-main">
            <TextField
              label="Tokens for one answer"
              inputMode="numeric"
              value={text}
              onChange={(e) => {
                setText(e.target.value);
                setError(null);
              }}
              onBlur={commit}
              error={error}
              disabled={saving}
              help={`About ${fmt(wordsFor(typed ?? saved))} words. Answers that reach it stop and keep what they wrote.`}
            />
          </div>
          <div className="row-actions">
            <Button
              disabled={saving || settings.answer_token_limit === undefined}
              onClick={() => void write(undefined)}
            >
              Reset to default
            </Button>
          </div>
        </form>
      )}
    </section>
  );
}
