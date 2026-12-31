import { useEffect, useId, useState } from "react";
import type { Api } from "../ipc/commands";
import {
  errorCode,
  errorMessage,
  type AddonConsentRequest,
  type AddonPermission,
  type NodeShown,
  type NodeKept,
  type Id,
  type ProjectSummary,
} from "../ipc/types";
import { useT } from "../messages/useT";
import { nodeOriginHelp, originHelp, permissionHelp, permissionLabel, sortPermissions } from "./addonText";
import { Dialog } from "./Dialog";
import { Button, InlineMessage, Select } from "./primitives";
import { useToast } from "./toast";

/**
 * What an add-on may do, one permission at a time (design system: AddonConsent).
 * Nothing is preselected and there is no "Allow all". "Not now" allows nothing and the
 * dialog comes back next start; the add-on runs either way, without what wasn't allowed.
 */
export function AddonConsent({
  api,
  request,
  onDone,
  node,
  shown,
  kept = [],
  onChanged,
}: {
  api: Api;
  request: AddonConsentRequest;
  /** Closed: answered (true) or "Not now" (false). */
  onDone: (answered: boolean) => void;
  /** The paired Node's name when this decides what the add-on may do on that Node: the
   * choice is signed here and sent to it (ADR-0014 §6a). */
  node?: string;
  /** What this dialog lists, as the Node's list had it; sent back so that what is signed
   * is what was shown. Required with `node`. */
  shown?: NodeShown;
  /** Already allowed on the Node from another computer: listed ticked. */
  kept?: NodeKept[];
  /** The Node refused the choice: its list changed, so the caller reloads it. */
  onChanged?: () => void;
}) {
  const toast = useToast();
  const t = useT("addons");
  const base = useId();
  const perms = sortPermissions(request.permissions);
  const [allowed, setAllowed] = useState<Set<AddonPermission>>(new Set(kept.map((k) => k.permission)));
  // Services with data rules whose content it may read, chosen here (ADR-0022 Amendment A).
  // On a Node, the ones it reads already are listed ticked, and signed again only if left so.
  const [origins, setOrigins] = useState<Set<string>>(
    new Set(node === undefined ? [] : (request.origins ?? []).filter((o) => o.granted && o.keepable !== false).map((o) => o.origin)),
  );
  const [chatsAll, setChatsAll] = useState(false);
  const [chatProjects, setChatProjects] = useState<Set<Id>>(new Set());
  const [knowledge, setKnowledge] = useState<Set<Id>>(new Set());
  const [projects, setProjects] = useState<ProjectSummary[] | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const needsProjects = perms.some((p) => p.permission === "chats.read" || p.permission === "knowledge.search");

  useEffect(() => {
    if (!needsProjects) return;
    api
      .listProjects()
      .then(setProjects)
      .catch((e: unknown) => setError(t("addons-consent-projects-error", { reason: errorMessage(e) })));
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the words are not a reason to ask again
  }, [api, needsProjects]);

  const toggle = (p: AddonPermission, on: boolean) =>
    setAllowed((s) => {
      const n = new Set(s);
      if (on) n.add(p);
      else n.delete(p);
      return n;
    });

  const save = async () => {
    setSaving(true);
    setError(null);
    const asked = perms.map((p) => p.permission);
    const answer = {
      allowed: [...allowed],
      chats_all: chatsAll,
      chats_projects: [...chatProjects],
      knowledge_projects: [...knowledge],
      ...(node === undefined || (request.origins ?? []).length === 0 ? {} : { origins: [...origins] }),
    };
    try {
      if (node === undefined) await api.addonConsent(request.id, asked, answer);
      else {
        // i18n-ok: a mistake in the code (a Node's dialog is always opened with what it showed), not a message for the person
        if (shown === undefined) throw new Error("A Node's consent needs what was shown.");
        await api.nodeAddonConsent(request.id, shown, answer);
      }
      // Each ticked service is its own grant, after the permissions are saved (this device).
      if (node === undefined) {
        for (const o of request.origins ?? []) {
          if (origins.has(o.origin)) await api.addonSetOriginGrant(request.id, o.origin, true);
        }
      }
      if (allowed.size === 0 && (node !== undefined || origins.size === 0))
        toast({
          tone: "info",
          title:
            node === undefined
              ? t("addons-consent-none", { name: request.name })
              : t("addons-consent-none-node", { name: request.name, node }),
        });
      onDone(true);
    } catch (e) {
      if (node === undefined) setError(t("addons-consent-save-error", { reason: errorMessage(e) }));
      else if (errorCode(e) === "node_unreachable")
        setError(t("addons-consent-unreachable", { node }));
      else if (errorCode(e) === "node_relay") setError(errorMessage(e));
      else if (errorCode(e) === "node_unconfirmed") {
        // It may still apply: the Node's list is read again to show what is in force.
        setError(errorMessage(e));
        onChanged?.();
      } else if (errorCode(e) === "node_changed") {
        setAllowed(new Set());
        setError(errorMessage(e));
        onChanged?.();
      } else if (errorCode(e) === "node_refused") {
        // The Node's list is the truth: it is read again, and nothing is allowed.
        setAllowed(new Set());
        setOrigins(new Set());
        setError(t("addons-consent-refused", { node, reason: errorMessage(e) }));
        onChanged?.();
      } else setError(t("addons-consent-send-error", { node, reason: errorMessage(e) }));
    } finally {
      setSaving(false);
    }
  };

  const projectBoxes = (chosen: Set<Id>, set: (s: Set<Id>) => void, label: string) =>
    projects === null ? null : projects.length === 0 ? (
      <p className="dn-help">{t("addons-consent-no-projects")}</p>
    ) : (
      <fieldset className="addon-projects">
        <legend className="dn-visually-hidden">{label}</legend>
        {projects.map((p) => (
          <label key={p.id} className="addon-check">
            <input
              type="checkbox"
              checked={chosen.has(p.id)}
              onChange={(e) => {
                const n = new Set(chosen);
                if (e.target.checked) n.add(p.id);
                else n.delete(p.id);
                set(n);
              }}
            />
            {p.name}
          </label>
        ))}
      </fieldset>
    );

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onDone(false);
      }}
      size="medium"
      title={
        node === undefined
          ? request.first
            ? t("addons-consent-title-first", { name: request.name })
            : t("addons-consent-title-more", { name: request.name, version: request.version })
          : request.first
            ? t("addons-consent-title-first-node", { name: request.name, node })
            : t("addons-consent-title-more-node", { name: request.name, version: request.version, node })
      }
      description={
        node !== undefined
          ? t("addons-consent-desc-node", { name: request.name, node })
          : request.first
            ? t("addons-consent-desc-first", { name: request.name })
            : t("addons-consent-desc-more")
      }
      testId="addon-consent"
    >
      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
      <ul className="addon-consent-list">
        {perms.map((v, i) => {
          const id = `${base}-${v.permission}`;
          const on = allowed.has(v.permission);
          return (
            <li key={v.permission} className="addon-check-item">
              <input
                type="checkbox"
                id={id}
                checked={on}
                aria-describedby={`${id}-d`}
                autoFocus={i === 0}
                onChange={(e) => toggle(v.permission, e.target.checked)}
              />
              <label htmlFor={id}>{permissionLabel(t, v.permission)}</label>
              <div className="addon-check-more">
                <span id={`${id}-d`} className="dn-help">
                  {permissionHelp(t, v, node)}
                </span>
                {v.permission === "chats.read" && on && (
                  <>
                    <Select
                      id={`${id}-scope`}
                      value={chatsAll ? "all" : "projects"}
                      placeholder={t("addons-consent-which")}
                      emptyText=""
                      groups={[
                        {
                          label: t("addons-consent-which"),
                          options: [
                            { value: "all", label: t("addons-consent-all-chats") },
                            { value: "projects", label: t("addons-consent-chosen-chats") },
                          ],
                        },
                      ]}
                      onValueChange={(x) => setChatsAll(x === "all")}
                    />
                    {!chatsAll && projectBoxes(chatProjects, setChatProjects, t("addons-consent-chats-legend"))}
                  </>
                )}
                {v.permission === "knowledge.search" && on &&
                  projectBoxes(knowledge, setKnowledge, t("addons-consent-knowledge-legend"))}
              </div>
            </li>
          );
        })}
        {(request.origins ?? []).map((o) => {
          const id = `${base}-origin-${o.origin}`;
          return (
            <li key={o.origin} className="addon-check-item">
              <input
                type="checkbox"
                id={id}
                checked={origins.has(o.origin)}
                disabled={o.keepable === false}
                aria-describedby={`${id}-d`}
                onChange={(e) =>
                  setOrigins((s) => {
                    const n = new Set(s);
                    if (e.target.checked) n.add(o.origin);
                    else n.delete(o.origin);
                    return n;
                  })
                }
              />
              <label htmlFor={id}>{node === undefined ? t("addons-origin-label", { service: o.service }) : t("addons-origin-label-node", { service: o.service, node })}</label>
              <div className="addon-check-more">
                <span id={`${id}-d`} className="dn-help">
                  {node === undefined ? originHelp(t, request.name, o.service, false) : nodeOriginHelp(t, request.name, o.service, node)}
                  {o.note !== undefined && o.note !== null ? ` ${o.note}` : ""}
                </span>
              </div>
            </li>
          );
        })}
        {kept.map((k) => {
          const id = `${base}-kept-${k.permission}`;
          return (
            <li key={`kept-${k.request_sha256}`} className="addon-check-item">
              <input
                type="checkbox"
                id={id}
                checked={allowed.has(k.permission)}
                aria-describedby={`${id}-d`}
                onChange={(e) => toggle(k.permission, e.target.checked)}
              />
              <label htmlFor={id}>{permissionLabel(t, k.permission)}</label>
              <div className="addon-check-more">
                <span id={`${id}-d`} className="dn-help">
                  {t("addons-consent-kept", { from: k.from })}
                  {k.scope !== "" && `. ${k.scope}`}
                  {k.hosts.length > 0 && `. ${k.hosts.join(", ")}`}
                  {k.tools.length > 0 && `. ${k.tools.join(", ")}`}
                </span>
              </div>
            </li>
          );
        })}
      </ul>
      <div className="dn-dialog-actions">
        <Button variant="secondary" onClick={() => onDone(false)} disabled={saving}>
          {t("addons-consent-not-now")}
        </Button>
        <Button variant="primary" onClick={() => void save()} loading={saving}>
          {node === undefined ? t("addons-consent-allow") : t("addons-consent-allow-node", { node })}
        </Button>
      </div>
    </Dialog>
  );
}
