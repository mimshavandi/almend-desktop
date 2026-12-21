// The window opens before the database does (ADR-0038): this shows what the start is doing
// (the one-time encryption of a database made before it), or why it can't finish, and lets
// the app in once it is open. Used in `main.tsx` around the app.

import { type ReactNode, useEffect, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type StartNotice, type StartPhase } from "../ipc/types";
import { Button, InlineMessage } from "./primitives";

type StartApi = Pick<Api, "watchStart" | "restartApp">;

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
