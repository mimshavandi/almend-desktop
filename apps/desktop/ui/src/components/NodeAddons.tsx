import { useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { notInThisBuild } from "../buildFeatures";
import { errorCode, errorMessage, type NodeAddonRow, type NodeAddons } from "../ipc/types";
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
export function allowedFromText(row: NodeAddonRow): string | null {
  const from = row.allowed_from;
  if (from === null) return null;
  return from.removed
    ? `Allowed from ${from.device}, which was removed. This no longer counts.`
    : `Allowed from ${from.device} on ${dayText(from.at)}`;
}

/**
 * Settings › Add-ons › "On ‹Node›" (design system: AddonsSettings): the add-ons the paired
 * Node reports, which are allowed from this computer. Shown only when the Node reports some.
 * What is allowed is signed here and checked on the Node, and nothing is queued.
 */
export function NodeAddonsCard({ api, onFound }: { api: Api; onFound?: (found: boolean) => void }) {
  const toast = useToast();
  const [paused, setPaused] = useState(false);
  const [pausing, setPausing] = useState(false);
  const [load, setLoad] = useState<Load>({ kind: "loading" });
  const [review, setReview] = useState<string | null>(null);
  const [announce, setAnnounce] = useState("");
  // The Node's name is only known once it has answered once.
  const name = useRef("Your Node");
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
        setAnnounce(held ? `Background jobs on ${node} paused` : `Background jobs on ${node} resumed`);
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
      <h3 id="node-addons-h">On {node}</h3>
      <p className="dn-help">
        Add-ons that run on {node}, also while this computer is off. What you allow here is signed by this computer and
        checked on {node}.
      </p>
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
              Retry
            </Button>
          }
        >
          {load.relay
            ? load.message
            : `${node} isn't reachable right now, so its add-ons can't be shown or changed. ${load.message}`}
        </InlineMessage>
      )}
      {load.kind === "ready" && (
        <>
          {load.value.services_unavailable && (
            <InlineMessage tone="warning">{load.value.services_unavailable}</InlineMessage>
          )}
          {(load.value.jobs_paused || load.value.addons.some((a) => a.has_jobs)) && (
            <Switch
              label="Pause all background jobs"
              ariaLabel={`Pause all background jobs on ${node}`}
              description={`Stops every job on ${node} until you turn it back on.`}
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
                    {a.name} <RowBadge row={a} />
                  </span>
                  <span className="dn-help">
                    {a.state === "not_running" && a.reason !== null
                      ? a.reason
                      : (allowedFromText(a) ?? `Version ${a.version}`)}
                  </span>
                </div>
                <div className="row-actions">
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-label={`${a.needs_consent ? "Review" : "Open"} ${a.name} on ${node}`}
                    ref={(el) => {
                      if (el === null) reviewButtons.current.delete(a.id);
                      else reviewButtons.current.set(a.id, el);
                    }}
                    onClick={() => setReview(a.id)}
                  >
                    {a.needs_consent ? "Review" : "Open"}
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
            if (answered) setAnnounce(`${reviewing.name} on ${node} saved`);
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

function RowBadge({ row }: { row: NodeAddonRow }) {
  if (row.state === "not_running") return <Badge tone="danger">Not running</Badge>;
  if (row.state === "off") return <Badge>Off</Badge>;
  if (row.needs_consent) return <Badge tone="warning">Needs your OK</Badge>;
  return null;
}
