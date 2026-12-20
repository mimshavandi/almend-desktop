// "Save your recovery key" (design "Encrypted data" §2): shows a new recovery key once, for
// the person to keep. Nothing is stored until "I saved it"; "Not now", Esc and closing leave
// the Recovery key row on "Not made" (or the old key working), because a new key can always
// be made. The key is never logged or written by Almend except where the person saves it.

import { Copy, FileDown, Printer } from "lucide-react";
import { useEffect, useRef, useState, type RefObject } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type RecoveryStatus } from "../ipc/types";
import { Dialog } from "./Dialog";
import { Button, ICON, InlineMessage, Skeleton } from "./primitives";

type Shown = { kind: "making" } | { kind: "error"; message: string } | { kind: "key"; text: string };

/** "K7QM-2XD9-…" as seven groups on each of two lines. */
export function keyLines(text: string): [string, string] {
  const groups = text.split("-");
  return [groups.slice(0, 7).join("-"), groups.slice(7).join("-")];
}

/** What a screen reader says for the key: group by group, each character on its own. */
export function keySpoken(text: string): string {
  return text
    .split("-")
    .map((g) => g.split("").join(" "))
    .join(", ");
}

export function RecoveryKeyDialog({
  api,
  open,
  onOpenChange,
  returnFocusTo,
  onMade,
}: {
  api: Pick<
    Api,
    | "recoveryKeyMake"
    | "recoveryKeyConfirm"
    | "recoveryKeyDiscard"
    | "recoveryKeySave"
    | "recoveryKeyPrint"
  >;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  returnFocusTo?: RefObject<HTMLElement | null>;
  /** The key was stored ("I saved it"). */
  onMade: (status: RecoveryStatus) => void;
}) {
  const [shown, setShown] = useState<Shown>({ kind: "making" });
  const [problem, setProblem] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [saving, setSaving] = useState(false);
  const started = useRef(false);

  const make = () => {
    setShown({ kind: "making" });
    setProblem(null);
    api
      .recoveryKeyMake()
      .then((text) => setShown({ kind: "key", text }))
      .catch((e: unknown) => setShown({ kind: "error", message: errorMessage(e) }));
  };

  // One key per opening (the effect runs twice in development; the guard keeps it to one).
  useEffect(() => {
    if (!open) {
      started.current = false;
      return;
    }
    if (started.current) return;
    started.current = true;
    setCopied(false);
    make();
    // `make` only sets state from the api.
  }, [open]);

  useEffect(() => {
    if (!copied) return;
    const t = window.setTimeout(() => setCopied(false), 3000);
    return () => window.clearTimeout(t);
  }, [copied]);

  // Not now, Esc and the close button: the key is forgotten.
  const notNow = () => {
    setShown({ kind: "making" });
    void api.recoveryKeyDiscard().catch(() => {});
    onOpenChange(false);
  };

  const text = shown.kind === "key" ? shown.text : null;
  const [first, second] = text === null ? ["", ""] : keyLines(text);

  const copy = () => {
    if (text === null) return;
    navigator.clipboard
      ?.writeText(text)
      .then(() => setCopied(true))
      .catch(() => setProblem("Couldn't copy the key. Try Save as a file instead."));
  };
  const save = () => {
    setProblem(null);
    api.recoveryKeySave().catch(() => setProblem("Couldn't save the file. Try Copy instead."));
  };
  const print = () => {
    setProblem(null);
    api.recoveryKeyPrint().catch(() => setProblem("Couldn't print. Try Copy instead."));
  };
  const saved = () => {
    setSaving(true);
    setProblem(null);
    api
      .recoveryKeyConfirm()
      .then((status) => {
        setShown({ kind: "making" });
        onMade(status);
        onOpenChange(false);
      })
      .catch((e: unknown) => setProblem(`Couldn't store the recovery key. ${errorMessage(e)}`))
      .finally(() => setSaving(false));
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        if (!o) notNow();
      }}
      title="Save your recovery key"
      description="If this computer loses Almend's key, this opens your data again. Almend doesn't keep it and can't show it again."
      size="medium"
      {...(returnFocusTo === undefined ? {} : { returnFocusTo })}
      testId="recovery-key-dialog"
    >
      <div className="rk">
        {shown.kind === "error" ? (
          <InlineMessage
            tone="error"
            action={
              <Button size="sm" onClick={make}>
                Try again
              </Button>
            }
          >
            Couldn't make a recovery key. {shown.message}
          </InlineMessage>
        ) : (
          <>
            <div className="rk-print">
              <p className="rk-print-title">Almend recovery key</p>
              <div
                className="rk-key"
                data-testid="recovery-key"
                role="group"
                aria-label={text === null ? "Recovery key" : `Recovery key: ${keySpoken(text)}`}
                aria-busy={text === null}
              >
                {text === null ? (
                  <>
                    <Skeleton width="100%" />
                    <Skeleton width="100%" />
                  </>
                ) : (
                  <>
                    <span aria-hidden="true">{first}</span>
                    <span aria-hidden="true">{second}</span>
                  </>
                )}
              </div>
              <p className="rk-print-note">
                Keep it somewhere safe and away from the computer. Almend doesn't keep it.
              </p>
            </div>
            <div className="rk-actions">
              <Button icon={<Copy {...ICON} aria-hidden="true" />} onClick={copy} disabled={text === null}>
                {copied ? "Copied" : "Copy"}
              </Button>
              <Button icon={<FileDown {...ICON} aria-hidden="true" />} onClick={save} disabled={text === null}>
                Save as a file…
              </Button>
              <Button icon={<Printer {...ICON} aria-hidden="true" />} onClick={print} disabled={text === null}>
                Print…
              </Button>
              <span className="sr-only" role="status" aria-live="polite">
                {copied ? "Copied" : ""}
              </span>
            </div>
            <p className="dn-help">
              Keep it somewhere safe and away from this computer, such as a password manager or a sheet of paper.
            </p>
          </>
        )}
        {problem !== null && <InlineMessage tone="error">{problem}</InlineMessage>}
        <div className="dn-dialog-actions">
          <Button onClick={notNow}>Not now</Button>
          <Button variant="primary" onClick={saved} loading={saving} disabled={text === null || saving}>
            I saved it
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
