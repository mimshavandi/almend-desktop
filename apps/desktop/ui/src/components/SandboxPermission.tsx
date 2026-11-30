import { Check, ExternalLink } from "lucide-react";
import { type ReactElement, useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorCode, errorMessage, type McpServerStatus, type SandboxPermission } from "../ipc/types";
import { Dialog } from "./Dialog";
import { Badge, Button, ICON, InlineMessage } from "./primitives";
import { useToast } from "./toast";

/**
 * Linux, on an Ubuntu that restricts user namespaces: the person's permission for the
 * sandbox to give tool servers their own network (ADR-0021 Amendment B, Option 1 with
 * consent; Design System › SandboxPermission, approved by the owner 2026-11-30).
 *
 * - The dialog never opens on its own: only from Review permission or Allow….
 * - Allow runs a fixed root helper through pkexec; the system asks for the password.
 * - Remove has no confirmation of its own: the system's password prompt is the confirmation.
 */

/** "How the sandbox works": the user docs' section on this permission. */
export const SANDBOX_DOCS_URL =
  "https://github.com/mimshavandi/almend-desktop/blob/main/docs/user/tools-and-approvals.md#tool-servers-that-need-the-internet-on-ubuntu";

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
      toast({ tone: "success", title: "The sandbox can now give tool servers their own network." });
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
      title={
        review
          ? "Almend changes the sandbox's rule"
          : "Let the sandbox give tool servers their own network?"
      }
      description="On this Ubuntu, a program can make the private network a sandboxed tool server needs only if the system allows it for that program. Almend can add that rule for its sandbox program, and nothing else."
      testId="sandbox-permission"
    >
      <div className="sp-body" aria-busy={waiting || undefined}>
        {phase.kind === "failed" && <InlineMessage tone="error">{phase.message}</InlineMessage>}
        {phase.kind === "cancelled" && <InlineMessage tone="info">Password cancelled. Nothing was changed.</InlineMessage>}
        {waiting && (
          <p className="dn-visually-hidden" role="status">
            Waiting for your password
          </p>
        )}
        <p className="sp-h">What changes</p>
        <ul>
          <li>
            Almend's sandbox program, <code className="sp-mono">/usr/bin/dn-sandbox-launch</code>, may create a private
            network for each tool server.
          </li>
          <li>Each tool server in it can still reach only its allowed hosts, through Almend.</li>
          <li>Your other programs stay as they are.</li>
        </ul>
        <p className="sp-h">What to know</p>
        <p className="sp-p">
          Ubuntu restricts this because flaws in this part of Linux have been used to break out of other sandboxes. With
          the rule, any program already running as you could use Almend's sandbox program to get past Ubuntu's
          restriction. Tool servers inside the sandbox can't.{" "}
          <Button variant="ghost" size="sm" icon={<ExternalLink {...ICON} aria-hidden="true" />} onClick={openDocs}>
            How the sandbox works
          </Button>
        </p>
        <p className="dn-help sp-foot">Adding the rule needs your password once. You can remove it in Settings › Tools.</p>
        <div className="dn-dialog-actions">
          <Button ref={notNow} onClick={() => close(false)} autoFocus>
            Not now
          </Button>
          <Button variant="primary" loading={waiting} aria-disabled={waiting || undefined} onClick={() => !waiting && void allow()}>
            {waiting ? "Waiting for your password…" : phase.kind === "failed" ? "Try again" : "Allow (needs your password)"}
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
      toast({ tone: "info", title: "Removed. Tool servers that need the internet stop and can't start until you allow it again." });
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
      line = "Tool servers that need the internet need Almend's .deb on this system.";
      break;
    case "not_allowed":
      line = "Tool servers that need the internet can't run here until you allow it.";
      badge = <Badge>Not allowed</Badge>;
      action = (
        <Button size="sm" onClick={() => setDialog(true)}>
          Allow…
        </Button>
      );
      break;
    case "allowed":
      line = `Tool servers get their own private network. Added on ${addedOn(status.since_ms)}.`;
      badge = (
        <Badge tone="success" icon={<Check size={12} strokeWidth={1.5} aria-hidden="true" />}>
          Allowed
        </Badge>
      );
      action = (
        <Button size="sm" loading={removing} onClick={() => !removing && void remove()}>
          Remove permission
        </Button>
      );
      break;
    case "needs_review":
      line = "This version of Almend changes the sandbox's rule. It's off until you review it.";
      badge = <Badge tone="warning">Needs your review</Badge>;
      action = (
        <Button size="sm" onClick={() => setDialog(true)}>
          Review…
        </Button>
      );
      break;
  }

  return (
    <section className="card" aria-labelledby="sandbox-permission-h">
      <h2 id="sandbox-permission-h">Sandbox on this computer</h2>
      <div className="row" data-state={status.state}>
        <div className="row-main">
          <span className="row-title">Network for tool servers</span>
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
