import { Check, ExternalLink, LogIn } from "lucide-react";
import { useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type ConnectEntryView } from "../ipc/types";
import { useT } from "../messages/useT";
import { ConfirmDialog } from "./ConfirmDialog";
import { Badge, Button, ICON, InlineMessage } from "./primitives";

/** What the card knows of the paired Node: nothing paired, offline, or its services. */
export type NodeState =
  | { kind: "none" }
  | { kind: "offline"; node: string }
  | { kind: "ok"; node: string; servers: { server: string; signed_in: boolean }[] };

type Doing = "adding" | "signing_in" | "removing";

/**
 * The "On ‹Node›" line under a Connect row (design: ConnectOnNode). Adding a reviewed service
 * to the paired Node, signing the Node in to it, and removing it again. Nothing is shown as
 * done before the Node says so; removal always works, and says when the service couldn't
 * cancel the Node's sign-in. The Node's sign-in is its own: nothing of this computer's is copied.
 */
export function ConnectOnNode({
  api,
  entry,
  node,
  reload,
}: {
  api: Api;
  entry: ConnectEntryView;
  node: Extract<NodeState, { kind: "offline" | "ok" }>;
  reload: () => Promise<void>;
}) {
  const t = useT("devices");
  const [doing, setDoing] = useState<Doing | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [warning, setWarning] = useState<string | null>(null);
  const [confirm, setConfirm] = useState(false);
  const [announce, setAnnounce] = useState("");
  const addRef = useRef<HTMLButtonElement>(null);
  const name = node.node;
  const svc = entry.service;
  const on = node.kind === "ok" ? node.servers.find((s) => s.server === entry.id) : undefined;
  const offline = node.kind === "offline";

  // A service the Node already has can always be removed, whatever its entry has become; only
  // adding and signing in need a reviewed entry a Node can take.
  const canAct = entry.reviewed && entry.node_ok;
  if (on === undefined && !entry.reviewed) return null;
  if (on === undefined && !entry.node_ok) {
    return (
      <div className="row connect-node" data-testid="connect-node">
        <div className="row-main">
          <span className="dn-help">{t("connect-not-offered")}</span>
        </div>
      </div>
    );
  }

  const run = async (what: Doing, f: () => Promise<void>, said: string) => {
    setDoing(what);
    setError(null);
    try {
      await f();
      setAnnounce(said);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setDoing(null);
      await reload();
    }
  };

  const add = () =>
    run(
      "adding",
      async () => {
        setWarning(null);
        await api.nodeConnectAdd(entry.id);
      },
      t("connect-added-announce", { service: svc, node: name }),
    );
  const signIn = () =>
    run(
      "signing_in",
      async () => {
        setWarning(null);
        await api.nodeConnectSignin(entry.id);
      },
      t("connect-signed-in-announce", { service: svc, node: name }),
    );
  const cancel = () => void api.nodeConnectCancelSignin(entry.id).catch(() => undefined);
  const remove = async () => {
    setDoing("removing");
    setError(null);
    try {
      const done = await api.nodeConnectRemove(entry.id);
      setWarning(done.warning);
      setConfirm(false);
      setAnnounce(t("connect-removed-announce", { service: svc, node: name }));
      await reload();
      // Focus returns to the line's own Add button once it is back.
      window.setTimeout(() => addRef.current?.focus(), 0);
    } catch (e) {
      // Kept in the dialog: nothing changed on the Node.
      const code = (e as { code?: string } | null)?.code;
      setError(
        code === "node_unreachable" || code === "node_relay" || code === "node_offline"
          ? t("connect-remove-offline", { node: name })
          : errorMessage(e),
      );
    } finally {
      setDoing(null);
    }
  };

  let status: React.ReactNode;
  let actions: React.ReactNode;
  const offlineWhy = offline ? t("connect-offline-why", { node: name }) : undefined;
  if (doing === "signing_in") {
    status = (
      <span className="dn-help connect-status">
        <ExternalLink {...ICON} aria-hidden="true" />
        {t("connect-signing-in", { vendor: entry.vendor, node: name })}
      </span>
    );
    actions = (
      <>
        <Button variant="ghost" size="sm" aria-label={t("connect-cancel-signin-label", { service: svc, node: name })} onClick={cancel}>
          {t("connect-cancel")}
        </Button>
        <Button loading aria-label={t("connect-signing-in-label", { service: svc, node: name })}>
          {t("connect-signing-in-button")}
        </Button>
      </>
    );
  } else if (on === undefined) {
    status = <span className="dn-help">{offlineWhy ?? t("connect-not-on", { node: name })}</span>;
    actions = (
      <Button
        ref={addRef}
        variant="secondary"
        size="sm"
        loading={doing === "adding"}
        disabled={offline}
        title={offlineWhy}
        aria-label={t("connect-add-label", { service: svc, node: name })}
        onClick={() => void add()}
      >
        {doing === "adding" ? t("connect-adding") : t("connect-add", { node: name })}
      </Button>
    );
  } else if (!on.signed_in) {
    status = offline ? <span className="dn-help">{offlineWhy}</span> : null;
    actions = (
      <>
        <Badge tone="warning" icon={<LogIn {...ICON} aria-hidden="true" />}>
          {t("connect-needs-signin", { node: name })}
        </Badge>
        {canAct && (
          <Button disabled={offline} title={offlineWhy} aria-label={t("connect-signin-label", { service: svc, node: name })} onClick={() => void signIn()}>
            {t("connect-signin", { node: name })}
          </Button>
        )}
        <Button variant="ghost" size="sm" disabled={offline} title={offlineWhy} aria-label={t("connect-remove-label", { service: svc, node: name })} onClick={() => setConfirm(true)}>
          {t("connect-remove", { node: name })}
        </Button>
      </>
    );
  } else {
    status = offline ? <span className="dn-help">{offlineWhy}</span> : null;
    actions = (
      <>
        <Badge tone="success" icon={<Check {...ICON} aria-hidden="true" />}>
          {t("connect-on", { node: name })}
        </Badge>
        <Button variant="ghost" size="sm" disabled={offline} title={offlineWhy} aria-label={t("connect-remove-label", { service: svc, node: name })} onClick={() => setConfirm(true)}>
          {t("connect-remove", { node: name })}
        </Button>
      </>
    );
  }

  return (
    <div className="row connect-node" data-testid="connect-node">
      <div className="row-main">
        <span className="row-title">{t("connect-on", { node: name })}</span>
        {status}
        {error !== null && !confirm && (
          <InlineMessage tone="error">{t("connect-change-failed", { node: name, service: svc, reason: error })}</InlineMessage>
        )}
        {warning !== null && <InlineMessage tone="warning">{warning}</InlineMessage>}
      </div>
      <div className="row-actions mcp-actions">{actions}</div>
      <ConfirmDialog
        open={confirm}
        onOpenChange={(o) => {
          if (!o) {
            setConfirm(false);
            setError(null);
          }
        }}
        title={t("connect-remove-title", { service: svc, node: name })}
        confirmLabel={t("connect-remove", { node: name })}
        busy={doing === "removing"}
        error={error}
        onConfirm={() => void remove()}
      >
        <p>{t("connect-remove-body", { node: name, vendor: entry.vendor })}</p>
      </ConfirmDialog>
      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {announce}
      </div>
    </div>
  );
}
