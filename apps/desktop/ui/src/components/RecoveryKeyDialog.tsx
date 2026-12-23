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

type Shown = { kind: "making" } | { kind: "error"; message: string } | { kind: "key"; text: string; generation: number };

/** How long a copied key may stay on the clipboard. */
export const CLIPBOARD_MS = 60_000;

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
  // Which making the page is waiting for, and whether the dialog is still open: a key that
  // arrives after the dialog closed is forgotten at once.
  const making = useRef(0);
  const live = useRef(false);
  // The making whose key is on screen: what Not now and Esc ask the backend to forget.
  const shownGeneration = useRef<number | null>(null);
  // What Copy put on the clipboard, until it is cleared.
  const onClipboard = useRef<{ text: string; timer: number } | null>(null);

  /** Empties the clipboard if it still holds the key (where the page may read it). */
  const clearClipboard = () => {
    const held = onClipboard.current;
    onClipboard.current = null;
    if (held === null) return;
    window.clearTimeout(held.timer);
    void navigator.clipboard
      ?.readText?.()
      .then((now) => (now === held.text ? navigator.clipboard.writeText("") : undefined))
      // The webview may not let the page read it; then it can't be told whether the key is
      // still there, and nothing is cleared.
      .catch(() => {});
  };

  const make = () => {
    const mine = ++making.current;
    shownGeneration.current = null;
    setShown({ kind: "making" });
    setProblem(null);
    api
      .recoveryKeyMake()
      .then((made) => {
        if (mine !== making.current) {
          // Replaced, or the dialog closed: this key is forgotten (a newer making's is not).
          void api.recoveryKeyDiscard(made.generation).catch(() => {});
          return;
        }
        shownGeneration.current = made.generation;
        setShown({ kind: "key", text: made.key, generation: made.generation });
      })
      .catch((e: unknown) => {
        if (mine === making.current) setShown({ kind: "error", message: errorMessage(e) });
      });
  };

  // One key per opening. Whatever closes it (Not now, Esc, "I saved it", the page going
  // away) forgets the key and the copy of it on the clipboard.
  useEffect(() => {
    if (!open) return;
    live.current = true;
    setCopied(false);
    make();
    return () => {
      live.current = false;
      making.current += 1;
      clearClipboard();
      const generation = shownGeneration.current;
      shownGeneration.current = null;
      if (generation !== null) void api.recoveryKeyDiscard(generation).catch(() => {});
    };
    // `make` and `clearClipboard` only use refs and the api.
  }, [open]);

  useEffect(() => {
    if (!copied) return;
    const t = window.setTimeout(() => setCopied(false), 3000);
    return () => window.clearTimeout(t);
  }, [copied]);

  // Not now, Esc and the close button: the key is forgotten.
  const notNow = () => {
    setShown({ kind: "making" });
    onOpenChange(false);
  };

  const text = shown.kind === "key" ? shown.text : null;
  const [first, second] = text === null ? ["", ""] : keyLines(text);

  const copy = () => {
    if (text === null) return;
    navigator.clipboard
      ?.writeText(text)
      .then(() => {
        setCopied(true);
        clearClipboard();
        onClipboard.current = { text, timer: window.setTimeout(clearClipboard, CLIPBOARD_MS) };
        // The dialog closed while the copy was on its way: nothing is left to clear it later.
        if (!live.current) clearClipboard();
      })
      .catch(() => setProblem("Couldn't copy the key. Try Save as a file instead."));
  };
  const save = () => {
    setProblem(null);
    if (shown.kind !== "key") return;
    api.recoveryKeySave(shown.generation).catch(() => setProblem("Couldn't save the file. Try Copy instead."));
  };
  const print = () => {
    setProblem(null);
    api.recoveryKeyPrint().catch(() => setProblem("Couldn't print. Try Copy instead."));
  };
  const saved = () => {
    if (shown.kind !== "key") return;
    setSaving(true);
    setProblem(null);
    api
      .recoveryKeyConfirm(shown.generation)
      .then((status) => {
        // The backend forgot the key when it stored it.
        shownGeneration.current = null;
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
