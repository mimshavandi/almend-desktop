import { useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { notInThisBuild } from "../buildFeatures";
import { errorCode, errorMessage, type NodeAddonRow, type NodeAddons } from "../ipc/types";
import { useT, type T } from "../messages/useT";
import { AddonConsent } from "./AddonConsent";
import { Badge, Button, InlineMessage, Skeleton, Switch } from "./primitives";
import { useToast } from "./toast";

/** What "this version can't ask a Node yet" answers with; the card then isn't shown. */
export const NODE_ADDONS_UNAVAILABLE = "node_addons_unavailable";

type Load =
  | { kind: "loading" }
  | { kind: "none" }
  | { kind: "unreachable"; message: string; relay: boolean }
  | { kind: "ready"; value: NodeAddons };

/** "2 Dec" in the person's locale, from Unix seconds. */
function dayText(unix: number): string {
  return new Date(unix * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

/** Where a Node add-on's consent came from, in words (ADR-0014 §6a). */
export function allowedFromText(row: NodeAddonRow, t: T): string | null {
  const from = row.allowed_from;
  if (from === null) return null;
  return from.removed
    ? t("addon-allowed-removed", { device: from.device })
    : t("addon-allowed-from", { device: from.device, date: dayText(from.at) });
}

/**
 * Settings › Add-ons › "On ‹Node›" (design system: AddonsSettings): the add-ons the paired
 * Node reports, which are allowed from this computer. Shown only when the Node reports some.
 * What is allowed is signed here and checked on the Node, and nothing is queued.
 */
export function NodeAddonsCard({ api, onFound }: { api: Api; onFound?: (found: boolean) => void }) {
  const toast = useToast();
  const t = useT("devices");
  const [paused, setPaused] = useState(false);
  const [pausing, setPausing] = useState(false);
  const [load, setLoad] = useState<Load>({ kind: "loading" });
  const [review, setReview] = useState<string | null>(null);
  const [announce, setAnnounce] = useState("");
  // The Node's name is only known once it has answered once.
  const name = useRef(t("addons-node-fallback"));
  const reviewButtons = useRef(new Map<string, HTMLButtonElement>());

  const reload = useCallback(
    async (quiet = false) => {
      if (!quiet) setLoad({ kind: "loading" });
      try {
        const value = await api.nodeAddons();
        name.current = value.node;
        setPaused(value.jobs_paused);
        setLoad(value.addons.length === 0 ? { kind: "none" } : { kind: "ready", value });
        onFound?.(value.addons.length > 0);
      } catch (e) {
        if (errorCode(e) === NODE_ADDONS_UNAVAILABLE || notInThisBuild(e)) setLoad({ kind: "none" });
        else setLoad({ kind: "unreachable", message: errorMessage(e), relay: errorCode(e) === "node_relay" });
      }
    },
    [api, onFound],
  );

  useEffect(() => {
    void reload();
  }, [reload]);

  if (load.kind === "none") return null;
  const node = name.current;

  // The switch shows what the Node says: it moves only once the Node has answered.
  const setPause = (v: boolean) => {
    setPausing(true);
    api
      .nodeAddonsSetPaused(v)
      .then((held) => {
        setPaused(held);
        setAnnounce(held ? t("addons-paused-announce", { node }) : t("addons-resumed-announce", { node }));
      })
      .catch((e: unknown) => {
        toast({ tone: "error", title: errorMessage(e) });
        void reload(true);
      })
      .finally(() => setPausing(false));
  };

  const reviewing = load.kind === "ready" ? load.value.addons.find((a) => a.id === review) : undefined;
  return (
    <section className="card" aria-labelledby="node-addons-h" aria-busy={load.kind === "loading"} data-testid="node-addons">
      <h3 id="node-addons-h">{t("addons-title", { node })}</h3>
      <p className="dn-help">{t("addons-help", { node })}</p>
      {load.kind === "loading" && (
        <>
          <div className="row">
            <div className="row-main">
              <Skeleton width="40%" />
            </div>
          </div>
          <div className="row">
            <div className="row-main">
              <Skeleton width="35%" />
            </div>
          </div>
        </>
      )}
      {load.kind === "unreachable" && (
        <InlineMessage
          tone="warning"
          action={
            <Button size="sm" onClick={() => void reload()}>
              {t("addons-retry")}
            </Button>
          }
        >
          {load.relay
            ? load.message
            : t("addons-unreachable", { node, reason: load.message })}
        </InlineMessage>
      )}
      {load.kind === "ready" && (
        <>
          {load.value.services_unavailable && (
            <InlineMessage tone="warning">{load.value.services_unavailable}</InlineMessage>
          )}
          {(load.value.jobs_paused || load.value.addons.some((a) => a.has_jobs)) && (
            <Switch
              label={t("addons-pause")}
              ariaLabel={t("addons-pause-label", { node })}
              description={t("addons-pause-help", { node })}
              checked={paused}
              disabled={pausing}
              onCheckedChange={setPause}
            />
          )}
          <ul className="addon-list">
            {load.value.addons.map((a) => (
              <li key={a.id} className="row" data-testid={`node-addon-row-${a.id}`}>
                <div className="row-main">
                  <span className="row-title">
                    {a.name} <RowBadge row={a} t={t} />
                  </span>
                  <span className="dn-help">
                    {a.state === "not_running" && a.reason !== null
                      ? a.reason
                      : (allowedFromText(a, t) ?? t("addon-version", { version: a.version }))}
                  </span>
                </div>
                <div className="row-actions">
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-label={
                      a.needs_consent
                        ? t("addon-review-label", { name: a.name, node })
                        : t("addon-open-label", { name: a.name, node })
                    }
                    ref={(el) => {
                      if (el === null) reviewButtons.current.delete(a.id);
                      else reviewButtons.current.set(a.id, el);
                    }}
                    onClick={() => setReview(a.id)}
                  >
                    {a.needs_consent ? t("addon-review") : t("addon-open")}
                  </Button>
                </div>
              </li>
            ))}
          </ul>
        </>
      )}
      {reviewing !== undefined && (
        <AddonConsent
          api={api}
          request={reviewing.consent}
          shown={reviewing.shown}
          kept={reviewing.kept}
          node={node}
          onChanged={() => void reload(true)}
          onDone={(answered) => {
            const id = reviewing.id;
            setReview(null);
            if (answered) setAnnounce(t("addon-saved-announce", { name: reviewing.name, node }));
            void reload(true);
            requestAnimationFrame(() => reviewButtons.current.get(id)?.focus());
          }}
        />
      )}
      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {announce}
      </div>
    </section>
  );
}

function RowBadge({ row, t }: { row: NodeAddonRow; t: T }) {
  if (row.state === "not_running") return <Badge tone="danger">{t("addon-not-running")}</Badge>;
  if (row.state === "off") return <Badge>{t("addon-off")}</Badge>;
  if (row.needs_consent) return <Badge tone="warning">{t("addon-needs-ok")}</Badge>;
  return null;
}
