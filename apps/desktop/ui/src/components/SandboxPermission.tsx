import { Check, ExternalLink } from "lucide-react";
import { type ReactElement, type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorCode, errorMessage, type McpServerStatus, type SandboxPermission } from "../ipc/types";
import { useT } from "../messages/useT";
import { Dialog } from "./Dialog";
import { Badge, Button, ICON, InlineMessage } from "./primitives";
import { useToast } from "./toast";

/**
 * Linux, on an Ubuntu that restricts user namespaces: the person's permission for the
 * sandbox to give tool servers their own network (ADR-0021 Amendment B, Option 1 with
 * consent; Design System › SandboxPermission).
 *
 * - The dialog never opens on its own: only from Review permission or Allow….
 * - Allow runs a fixed root helper through pkexec; the system asks for the password.
 * - Remove has no confirmation of its own: the system's password prompt is the confirmation.
 */

/** "About the sandbox": the user docs' section on this permission. */
export const SANDBOX_DOCS_URL =
  "https://github.com/mimshavandi/almend-desktop/blob/main/docs/user/tools-and-approvals.md#tool-servers-that-need-the-internet-on-ubuntu";

// i18n-ok: the place of a file, not a word
const LAUNCHER = "/usr/bin/dn-sandbox-launch";

/** Stands for a name in a message that sets it in code type: the message decides where it goes. */
export const MARK = "\uE000";

/**
 * `text` with the mark replaced by `node`. A sentence about what the rule changes must never lose
 * the program's path: a text that doesn't place the mark exactly once gets the path after it.
 */
export function around(text: string, node: ReactNode): ReactNode {
  const parts = text.split(MARK);
  if (parts.length !== 2) {
    return (
      <>
        {parts.join("")} {node}
      </>
    );
  }
  return (
    <>
      {parts[0]}
      {node}
      {parts[1]}
    </>
  );
}

/**
 * Whether a server's row shows "Needs permission" with Review permission (ToolServers): it
 * needs the internet, and the sandbox needs the person's permission for its network here.
 */
export function needsSandboxPermission(status: Pick<McpServerStatus, "state">): boolean {
  return status.state === "needs_sandbox_permission";
}

type PermissionApi = Pick<
  Api,
  | "sandboxPermissionStatus"
  | "sandboxPermissionAllow"
  | "sandboxPermissionRemove"
  | "sandboxPermissionCancel"
  | "openLink"
>;

type Phase =
  | { kind: "asking" }
  | { kind: "waiting" }
  | { kind: "cancelled" }
  | { kind: "failed"; message: string };

export function SandboxPermissionDialog({
  api,
  open,
  onOpenChange,
  onAllowed,
  review = false,
}: {
  api: PermissionApi;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onAllowed: (s: SandboxPermission) => void;
  /** A new version changes the rule: the same dialog, titled for review. */
  review?: boolean;
}) {
  const t = useT("sandbox");
  const toast = useToast();
  const [phase, setPhase] = useState<Phase>({ kind: "asking" });
  const notNow = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (open) setPhase({ kind: "asking" });
  }, [open]);

  const allow = async () => {
    setPhase({ kind: "waiting" });
    try {
      const s = await api.sandboxPermissionAllow();
      onAllowed(s);
      onOpenChange(false);
      toast({ tone: "success", title: t("sandbox-allowed-toast") });
    } catch (e) {
      if (errorCode(e) === "sandbox_permission_cancelled") setPhase({ kind: "cancelled" });
      else setPhase({ kind: "failed", message: errorMessage(e) });
    }
  };

  const close = (next: boolean) => {
    if (!next && phase.kind === "waiting") void api.sandboxPermissionCancel().catch(() => {});
    onOpenChange(next);
  };

  const openDocs = () => {
    api.openLink(SANDBOX_DOCS_URL).catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));
  };

  const waiting = phase.kind === "waiting";
  return (
    <Dialog
      open={open}
      onOpenChange={close}
      size="medium"
      title={review ? t("sandbox-title-review") : t("sandbox-title")}
      description={t("sandbox-description")}
      testId="sandbox-permission"
    >
      <div className="sp-body" aria-busy={waiting || undefined}>
        {phase.kind === "failed" && <InlineMessage tone="error">{phase.message}</InlineMessage>}
        {phase.kind === "cancelled" && <InlineMessage tone="info">{t("sandbox-password-cancelled")}</InlineMessage>}
        {waiting && (
          <p className="dn-visually-hidden" role="status">
            {t("sandbox-waiting-status")}
          </p>
        )}
        <p className="sp-h">{t("sandbox-what-changes")}</p>
        <ul>
          <li>{around(t("sandbox-change-program", { path: MARK }), <code className="sp-mono">{LAUNCHER}</code>)}</li>
          <li>{t("sandbox-change-hosts")}</li>
          <li>{t("sandbox-change-others")}</li>
        </ul>
        <p className="sp-h">{t("sandbox-what-know")}</p>
        <p className="sp-p">
          {t("sandbox-know")}{" "}
          <Button variant="ghost" size="sm" icon={<ExternalLink {...ICON} aria-hidden="true" />} onClick={openDocs}>
            {t("sandbox-about")}
          </Button>
        </p>
        <p className="dn-help sp-foot">{t("sandbox-foot")}</p>
        <div className="dn-dialog-actions">
          <Button ref={notNow} onClick={() => close(false)} autoFocus>
            {t("sandbox-not-now")}
          </Button>
          <Button variant="primary" loading={waiting} aria-disabled={waiting || undefined} onClick={() => !waiting && void allow()}>
            {waiting ? t("sandbox-waiting-button") : phase.kind === "failed" ? t("sandbox-try-again") : t("sandbox-allow")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}

/** "Added on 29 Nov 2026". */
function addedOn(ms: number): string {
  return new Date(ms).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

/** Settings › Tools › Sandbox on this computer. Shown only where the restriction applies. */
export function SandboxPermissionCard({
  api,
  onChanged,
}: {
  api: PermissionApi;
  onChanged?: (() => void) | undefined;
}) {
  const t = useT("sandbox");
  const toast = useToast();
  const [status, setStatus] = useState<SandboxPermission | null>(null);
  const [dialog, setDialog] = useState(false);
  const [removing, setRemoving] = useState(false);

  const load = useCallback(() => {
    api
      .sandboxPermissionStatus()
      .then(setStatus)
      .catch(() => setStatus({ state: "not_needed" }));
  }, [api]);

  useEffect(load, [load]);

  if (status === null || status.state === "not_needed") return null;

  const changed = (s: SandboxPermission) => {
    setStatus(s);
    onChanged?.();
  };

  const remove = async () => {
    setRemoving(true);
    try {
      changed(await api.sandboxPermissionRemove());
      toast({ tone: "info", title: t("sandbox-removed-toast") });
    } catch (e) {
      if (errorCode(e) !== "sandbox_permission_cancelled") toast({ tone: "error", title: errorMessage(e) });
    } finally {
      setRemoving(false);
    }
  };

  let line: string;
  let badge: ReactElement | null = null;
  let action: ReactElement | null = null;
  switch (status.state) {
    case "no_package":
      line = t("sandbox-no-package");
      break;
    case "not_allowed":
      line = t("sandbox-not-allowed-line");
      badge = <Badge>{t("sandbox-badge-not-allowed")}</Badge>;
      action = (
        <Button size="sm" onClick={() => setDialog(true)}>
          {t("sandbox-button-allow")}
        </Button>
      );
      break;
    case "allowed":
      line = t("sandbox-allowed-line", { date: addedOn(status.since_ms) });
      badge = (
        <Badge tone="success" icon={<Check size={12} strokeWidth={1.5} aria-hidden="true" />}>
          {t("sandbox-badge-allowed")}
        </Badge>
      );
      action = (
        <Button size="sm" loading={removing} onClick={() => !removing && void remove()}>
          {t("sandbox-button-remove")}
        </Button>
      );
      break;
    case "needs_review":
      line = t("sandbox-needs-review-line");
      badge = <Badge tone="warning">{t("sandbox-badge-review")}</Badge>;
      action = (
        <Button size="sm" onClick={() => setDialog(true)}>
          {t("sandbox-button-review")}
        </Button>
      );
      break;
  }

  return (
    <section className="card" aria-labelledby="sandbox-permission-h">
      <h2 id="sandbox-permission-h">{t("sandbox-card-title")}</h2>
      <div className="row" data-state={status.state}>
        <div className="row-main">
          <span className="row-title">{t("sandbox-network-title")}</span>
          <span className="dn-help">{line}</span>
        </div>
        {(badge || action) && (
          <div className="row-actions">
            {badge}
            {action}
          </div>
        )}
      </div>
      <SandboxPermissionDialog
        api={api}
        open={dialog}
        onOpenChange={setDialog}
        onAllowed={changed}
        review={status.state === "needs_review"}
      />
    </section>
  );
}
