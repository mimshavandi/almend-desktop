// Settings › About › Stored on this computer (design "Encrypted data", proposed): how the
// disk Almend's data is on is protected, as the system says. Read only, never blocks
// anything. Later steps add the rows for Almend's own database and its recovery key.

import { ExternalLink, HardDrive, LockKeyhole, LockKeyholeOpen, CircleHelp } from "lucide-react";
import { useCallback, useEffect, useId, useState, type ReactNode } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type DiskEncryption } from "../ipc/types";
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
