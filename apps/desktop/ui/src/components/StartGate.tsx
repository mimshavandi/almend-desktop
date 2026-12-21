// The window opens before the database does (ADR-0038): this shows what the start is doing
// (the one-time encryption of a database made before it), or why it can't finish, and lets
// the app in once it is open. Used in `main.tsx` around the app.

import { type FormEvent, type ReactNode, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorCode, errorMessage, type StartNotice, type StartPhase } from "../ipc/types";
import { LOST_COMPUTER_URL } from "./NodeSettings";
import { Button, InlineMessage, TextField } from "./primitives";

type StartApi = Pick<Api, "watchStart" | "restartApp" | "recoverWithKey" | "startEmpty" | "openLink">;

export function StartGate({
  api,
  children,
}: {
  api: StartApi;
  children: (notice: StartNotice | null, offerRecovery: boolean) => ReactNode;
}) {
  const [phase, setPhase] = useState<StartPhase>({ kind: "opening" });
  useEffect(() => {
    let live = true;
    api.watchStart((p) => {
      if (live) setPhase(p);
    }).catch((e: unknown) => {
      if (live) setPhase({ kind: "failed", details: errorMessage(e), opened: false });
    });
    return () => {
      live = false;
    };
  }, [api]);

  switch (phase.kind) {
    case "opening":
      // Most starts take a moment: nothing is drawn, so it doesn't flash.
      return <div className="start" aria-busy="true" />;
    case "encrypting":
      return <Encrypting />;
    case "failed":
      return <CannotStart api={api} details={phase.details} opened={phase.opened} />;
    case "key_missing":
      return <KeyMissing api={api} />;
    case "unreadable":
      return <Unreadable api={api} details={phase.details} />;
    case "ready":
      return <>{children(phase.notice, phase.offer_recovery)}</>;
  }
}

function Encrypting() {
  return (
    <main className="start" data-testid="start-encrypting">
      <div className="start-drag" data-tauri-drag-region />
      <div className="start-body" role="status">
        <h1>Encrypting your data</h1>
        <p className="dn-help">This takes a moment and doesn't change anything you see.</p>
        <div className="start-bar" aria-hidden="true">
          <span />
        </div>
      </div>
    </main>
  );
}

function CannotStart({ api, details, opened }: { api: StartApi; details: string; opened: boolean }) {
  return (
    <main className="start" data-testid="start-failed">
      <div className="start-drag" data-tauri-drag-region />
      <div className="start-body">
        <h1>{opened ? "Almend couldn't finish starting" : "Almend can't open your data"}</h1>
        <InlineMessage tone="error" action={<StartActions api={api} details={details} />}>
          {opened
            ? "Almend opened your data but couldn't finish starting."
            : "Almend couldn't start. Your data is still in its folder."}{" "}
          Try again, and if it keeps happening, copy the details and report a problem.
        </InlineMessage>
      </div>
    </main>
  );
}

/** "Almend can't open your data" (design "Encrypted data" §3): the data is encrypted and the password store has no key for it. */
function KeyMissing({ api }: { api: StartApi }) {
  const [text, setText] = useState("");
  // A request is running: nothing else can be pressed. On success the app starts again from
  // the backend, so the window stays like this until it does.
  const [checking, setChecking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const field = useRef<HTMLInputElement>(null);
  // Focus starts in the key field, and comes back to it when a request has failed.
  useEffect(() => {
    if (!busy) field.current?.focus();
  }, [busy]);

  const open = (e: FormEvent) => {
    e.preventDefault();
    setChecking(true);
    setBusy(true);
    setError(null);
    setProblem(null);
    const typed = text;
    api
      .recoverWithKey(typed)
      // The password store has a key again and the app starts again, from the backend. The
      // typed key is not kept on the page.
      .then(() => setText(""))
      .catch((err: unknown) => {
        setChecking(false);
        setBusy(false);
        const code = errorCode(err);
        const input = code === "recovery_shape" || code === "recovery_wrong";
        // A key that was mistyped stays, so the typo can be found; any other failure
        // leaves no copy of it on the page.
        if (!input) setText("");
        setError(input ? errorMessage(err) : `Couldn't open your data. ${errorMessage(err)}`);
      });
  };
  const startEmpty = () => {
    setProblem(null);
    setBusy(true);
    api.startEmpty().catch((err: unknown) => {
      setBusy(false);
      setProblem(errorMessage(err));
    });
  };
  const restore = () => {
    setProblem(null);
    api.openLink(LOST_COMPUTER_URL).catch((err: unknown) => setProblem(`Couldn't open the page. ${errorMessage(err)}`));
  };

  return (
    <main className="start" data-testid="start-key-missing">
      <div className="start-drag" data-tauri-drag-region />
      <div className="start-body">
        <h1>Almend can't open your data</h1>
        <p>
          Your data is encrypted, and this computer's password store doesn't have the key. This happens after a
          reinstall, a new user account or a restored backup.
        </p>
        <form className="start-form" onSubmit={open}>
          <TextField
            ref={field}
            label="Recovery key"
            placeholder="XXXX-XXXX-XXXX-…"
            value={text}
            onChange={(e) => setText(e.target.value)}
            error={error}
            disabled={busy}
            autoComplete="off"
            autoCapitalize="characters"
            spellCheck={false}
          />
          <Button type="submit" variant="primary" loading={checking} disabled={busy || text.trim() === ""}>
            Open my data
          </Button>
        </form>
        <p>Your data is also on your paired Node, if you have one.</p>
        <div className="start-actions">
          <Button onClick={restore} disabled={busy}>
            Restore from a paired Node
          </Button>
          <Button onClick={startEmpty} disabled={busy}>
            Start with an empty Almend
          </Button>
        </div>
        <p className="dn-help">Your encrypted data stays in the data folder until you delete it.</p>
        {problem !== null && <InlineMessage tone="error">{problem}</InlineMessage>}
      </div>
    </main>
  );
}

/** The data folder can't be read at all (a drive that isn't connected, no permission). */
function Unreadable({ api, details }: { api: StartApi; details: string }) {
  return (
    <main className="start" data-testid="start-unreadable">
      <div className="start-drag" data-tauri-drag-region />
      <div className="start-body">
        <h1>Almend can't open your data</h1>
        <InlineMessage tone="error" action={<StartActions api={api} details={details} />}>
          Almend can't read its data folder. Check that the disk is connected and you may open it.
        </InlineMessage>
      </div>
    </main>
  );
}

/** Try again and Copy details, for a start that failed and for a data folder left as it was. */
export function StartActions({
  api,
  details,
  children,
}: {
  api: StartApi;
  details: string;
  children?: ReactNode;
}) {
  const [copied, setCopied] = useState<"yes" | "no" | null>(null);
  return (
    <span className="start-actions">
      <Button size="sm" onClick={() => void api.restartApp()}>
        Try again
      </Button>
      <Button
        size="sm"
        variant="ghost"
        onClick={() => {
          // The clipboard can refuse: it is said, not left looking like nothing happened.
          const write = navigator.clipboard?.writeText(details);
          if (write === undefined) setCopied("no");
          else write.then(() => setCopied("yes"), () => setCopied("no"));
        }}
      >
        {copied === "yes" ? "Copied" : copied === "no" ? "Couldn't copy" : "Copy details"}
      </Button>
      {children}
    </span>
  );
}
