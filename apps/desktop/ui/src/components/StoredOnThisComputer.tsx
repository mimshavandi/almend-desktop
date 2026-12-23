// Settings › General › Stored on this computer (design "Encrypted data", proposed): how the
// disk Almend's data is on is protected, as the system says. Read only, never blocks
// anything. Later steps add the rows for Almend's own database and its recovery key.

import { Database, ExternalLink, HardDrive, KeyRound, LockKeyhole, LockKeyholeOpen, CircleHelp } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type DataProtection, type DiskEncryption, type RecoveryStatus } from "../ipc/types";
import { RecoveryKeyDialog } from "./RecoveryKeyDialog";
import { Badge, Button, ICON, InlineMessage, Skeleton } from "./primitives";
import { useToast } from "./toast";

/** The page that says how to turn disk encryption on; opened only when the person asks. */
export const DISK_ENCRYPTION_URL =
  "https://github.com/mimshavandi/almend-desktop/blob/main/docs/user/disk-encryption.md";

const METHOD = { file_vault: "FileVault", dm_crypt: "LUKS" } as const;

/** The badge and the help line for what the system said. Exported for the test. */
export function diskText(d: DiskEncryption): { badge: string; tone: "success" | "warning" | "neutral"; help: string } {
  switch (d.state) {
    case "encrypted":
      return {
        badge: `Encrypted (${METHOD[d.method]})`,
        tone: "success",
        help: "Your computer encrypts its disk, so a stolen computer's disk can't be read without your password. It doesn't protect a computer that is on and unlocked.",
      };
    case "not_encrypted":
      return {
        badge: "Not encrypted",
        tone: "warning",
        help: "A stolen computer's disk can be read. Turning on disk encryption protects everything on it, not only Almend.",
      };
    case "unknown":
      return {
        badge: "Can't tell",
        tone: "neutral",
        help:
          d.why === "windows_needs_admin"
            ? "Almend can't read this on Windows without administrator rights. Windows shows it in Settings › Privacy & security › Device encryption, or in BitLocker Drive Encryption."
            : d.why === "no_luks_found"
              ? "Almend found no LUKS disk encryption. It can't see an encrypted home folder or an encrypted drive."
              : "Almend can't see this on your system.",
      };
  }
}

/** The sentence the design uses wherever the state is explained, and nothing stronger. */
export const ENCRYPTED_SENTENCE =
  "Almend encrypts its database on this computer. That protects a copy of your data folder, and a computer that is stolen without disk encryption. It doesn't protect against a program running as you, or against a computer that is on and unlocked.";

/** The "Your chats and settings" row (design §1): how Almend's own database is stored, and Try again when it isn't encrypted. */
function DataRow({ api }: { api: Api }) {
  const [state, setState] = useState<DataProtection | null>(null);
  const [error, setError] = useState<string | null>(null);
  const toast = useToast();
  const load = useCallback(() => {
    setError(null);
    api
      .dataProtection()
      .then(setState)
      .catch((e: unknown) => setError(errorMessage(e)));
  }, [api]);
  useEffect(() => load(), [load]);
  if (error !== null) {
    return (
      <InlineMessage
        tone="error"
        action={
          <Button size="sm" onClick={load}>
            Retry
          </Button>
        }
      >
        Couldn't check how your data is stored. {error}
      </InlineMessage>
    );
  }
  const encrypted = state?.state === "encrypted";
  return (
    <div className="row" aria-busy={state === null} data-testid="data-row">
      <div className="row-main">
        <span className="row-title">
          <Database {...ICON} aria-hidden="true" /> Your chats and settings
        </span>
        {state === null ? (
          <>
            <Skeleton width="8rem" />
            <Skeleton width="60%" />
          </>
        ) : (
          <>
            <span>
              <Badge
                tone={encrypted ? "success" : "warning"}
                icon={
                  encrypted ? (
                    <LockKeyhole {...ICON} size={12} aria-hidden="true" />
                  ) : (
                    <LockKeyholeOpen {...ICON} size={12} aria-hidden="true" />
                  )
                }
              >
                {encrypted ? "Encrypted" : "Not encrypted"}
              </Badge>
            </span>
            <span className="dn-help">
              {state.state === "encrypted"
                ? ENCRYPTED_SENTENCE
                : state.reason === "no_password_store"
                  ? "Almend couldn't use your system's password store to keep a key."
                  : "Encrypting your data didn't finish. Nothing was lost."}
            </span>
          </>
        )}
      </div>
      {state?.state === "not_encrypted" && (
        <div className="row-actions">
          <Button
            onClick={() =>
              void api.restartApp().catch((e: unknown) => toast({ tone: "error", title: `Couldn't try again. ${errorMessage(e)}` }))
            }
          >
            Try again
          </Button>
        </div>
      )}
    </div>
  );
}

/** "20 Dec 2026". */
export function madeOn(seconds: number): string {
  return new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "short", year: "numeric" }).format(
    new Date(seconds * 1000),
  );
}

/** The Recovery key row (design §1): "Not made" until a key is made, then when. Not shown when the data isn't encrypted: there is no key to protect. */
function RecoveryRow({ api }: { api: Api }) {
  const [status, setStatus] = useState<RecoveryStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);

  const load = useCallback(() => {
    setError(null);
    api
      .recoveryKeyStatus()
      .then(setStatus)
      .catch((e: unknown) => setError(errorMessage(e)));
  }, [api]);
  useEffect(() => load(), [load]);

  if (error !== null) {
    return (
      <InlineMessage
        tone="error"
        action={
          <Button size="sm" onClick={load}>
            Retry
          </Button>
        }
      >
        Couldn't check the recovery key. {error}
      </InlineMessage>
    );
  }
  if (status === null) {
    return (
      <div className="row" aria-busy="true">
        <div className="row-main">
          <Skeleton width="8rem" />
          <Skeleton width="60%" />
        </div>
      </div>
    );
  }
  if (!status.available) return null;
  const made = status.made_at !== null;
  return (
    <div className="row" data-testid="recovery-row">
      <div className="row-main">
        <span className="row-title">
          <KeyRound {...ICON} aria-hidden="true" /> Recovery key
        </span>
        {!made && (
          <span>
            <Badge tone="warning" icon={<LockKeyholeOpen {...ICON} size={12} aria-hidden="true" />}>
              Not made
            </Badge>
          </span>
        )}
        <span className="dn-help">
          A recovery key opens your data again if this computer's password store loses Almend's key, for example after
          a reinstall or a new user account. Almend doesn't keep it.
          {status.made_at !== null &&
            ` Made on ${madeOn(status.made_at)}. Making a new one stops the old one working. Backups made before then still open with the old key.`}
        </span>
        {status.plain_copy && (
          <span className="dn-help" data-testid="plain-copy">
            A copy from before encryption is still in your data folder. Almend deletes it once you've saved a recovery
            key, or after 7 days.
          </span>
        )}
      </div>
      <div className="row-actions">
        <Button ref={button} onClick={() => setOpen(true)}>
          {made ? "Make a new recovery key" : "Make a recovery key"}
        </Button>
      </div>
      <RecoveryKeyDialog
        api={api}
        open={open}
        onOpenChange={setOpen}
        returnFocusTo={button}
        onMade={(s) => setStatus(s)}
      />
    </div>
  );
}

export function StoredOnThisComputer({ api }: { api: Api }) {
  const toast = useToast();
  const headingId = useId();
  const [disk, setDisk] = useState<DiskEncryption | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    setError(null);
    setDisk(null);
    let alive = true;
    api
      .diskEncryption()
      .then((d) => alive && setDisk(d))
      .catch((e: unknown) => alive && setError(errorMessage(e)));
    return () => {
      alive = false;
    };
  }, [api]);
  useEffect(() => load(), [load]);

  const open = async () => {
    try {
      await api.openLink(DISK_ENCRYPTION_URL);
    } catch (e) {
      toast({ tone: "error", title: `Couldn't open the page. ${errorMessage(e)}` });
    }
  };

  const text = disk === null ? null : diskText(disk);
  const icon: ReactNode =
    disk?.state === "encrypted" ? (
      <LockKeyhole {...ICON} size={12} aria-hidden="true" />
    ) : disk?.state === "not_encrypted" ? (
      <LockKeyholeOpen {...ICON} size={12} aria-hidden="true" />
    ) : (
      <CircleHelp {...ICON} size={12} aria-hidden="true" />
    );

  return (
    <section className="card" aria-labelledby={headingId}>
      <h2 id={headingId}>Stored on this computer</h2>
      <DataRow api={api} />
      <RecoveryRow api={api} />
      {error !== null ? (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={load}>
              Retry
            </Button>
          }
        >
          Couldn't check how your disk is protected. {error}
        </InlineMessage>
      ) : (
        <div className="row" aria-busy={disk === null}>
          <div className="row-main">
            <span className="row-title">
              <HardDrive {...ICON} aria-hidden="true" /> Your computer's disk
            </span>
            {text === null ? (
              <>
                <Skeleton width="8rem" />
                <Skeleton width="60%" />
              </>
            ) : (
              <>
                <span>
                  <Badge tone={text.tone} icon={icon}>
                    {text.badge}
                  </Badge>
                </span>
                <span className="dn-help">{text.help}</span>
              </>
            )}
          </div>
          {disk !== null && disk.state !== "encrypted" && (
            <div className="row-actions">
              <Button icon={<ExternalLink {...ICON} aria-hidden="true" />} onClick={() => void open()}>
                How to turn on disk encryption
              </Button>
            </div>
          )}
        </div>
      )}
    </section>
  );
}
