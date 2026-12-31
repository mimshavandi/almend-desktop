// Settings › Devices on a computer that is not paired with a Node: the page while it loads,
// when the role can't be read, with no Node (this build or this computer has none yet), and
// when this computer has just become the Node. NodeSettings decides which one to show.

import { Laptop, RefreshCw, ExternalLink } from "lucide-react";
import { useState, type ReactNode, type RefObject } from "react";
import { PLAN_NAME, PLAN_SHORT } from "../plan";
import { isMac, isWindows } from "../platform";
import type { HowNodeMade } from "../nodeMade";
import type { T } from "../messages/useT";
import { Badge, Button, ICON, InlineMessage, Skeleton } from "./primitives";

/** Two cards of placeholders while Devices reads this computer's role and its Node. */
export function DevicesLoading({ t }: { t: T }) {
  return (
    <>
      <section className="card node-card" aria-busy="true" aria-label={t("devices-label")}>
        <Skeleton width="70%" />
        <Skeleton width="45%" />
        <Skeleton width="55%" />
      </section>
      <section className="card" aria-busy="true" aria-hidden="true">
        <Skeleton kind="block" />
        <Skeleton width="40%" />
      </section>
    </>
  );
}

/** This computer's role couldn't be read: nothing was changed, and nothing else is affected. */
export function RoleError({ t, reason, onRetry }: { t: T; reason: string; onRetry: () => void }) {
  return (
    <section className="card node-card" aria-labelledby="node-h">
      <h2 id="node-h">{t("ready-title")}</h2>
      <InlineMessage
        tone="error"
        action={
          <Button icon={<RefreshCw {...ICON} aria-hidden="true" />} onClick={onRetry}>
            {t("role-retry")}
          </Button>
        }
      >
        <strong>{t("role-error-title")}</strong> {reason} {t("role-error-unchanged")}
      </InlineMessage>
      <p className="dn-help">{t("role-error-help")}</p>
    </section>
  );
}

/** What a licence that arrived but couldn't make this computer the Node says, with a way to try again. */
function FailedBanner({
  t,
  reason,
  endsAt,
  busy,
  onRetry,
  onDiscard,
  dateOf,
}: {
  t: T;
  reason: string;
  endsAt: number | null;
  busy: boolean;
  onRetry: () => void;
  onDiscard: () => void;
  dateOf: (unixSeconds: number) => string;
}) {
  const [details, setDetails] = useState(false);
  return (
    <InlineMessage
      tone="warning"
      action={
        <>
          <Button variant="primary" size="sm" loading={busy} onClick={onRetry}>
            {t("role-retry")}
          </Button>
          <Button size="sm" disabled={busy} onClick={onDiscard}>
            {t("role-discard")}
          </Button>
          <Button size="sm" aria-expanded={details} onClick={() => setDetails(!details)}>
            {t("failed-details")}
          </Button>
        </>
      }
    >
      <strong>{t("failed-title")}</strong>{" "}
      {endsAt === null ? t("failed-body") : t("failed-body-ends", { date: dateOf(endsAt) })}
      {details && <div className="dn-help">{reason}</div>}
    </InlineMessage>
  );
}

/**
 * No Node on this computer: what it would become with the paid plan, and (in a build that has
 * the Node) how to pair with a Node on another computer. In a build without the paid features
 * the plan is named neutrally and the page ends after the first card.
 */
export function FreeDevices({
  t,
  computer,
  paid,
  onSeePlan,
  onPair,
  pairRef,
  failed,
  children,
}: {
  t: T;
  /** This computer's name, when the Node's overview gave it. */
  computer: string | null;
  /** This build has the paid features. */
  paid: boolean;
  onSeePlan: () => void;
  onPair: () => void;
  pairRef: React.RefObject<HTMLButtonElement | null>;
  failed: { reason: string; endsAt: number | null; busy: boolean; onRetry: () => void; onDiscard: () => void; dateOf: (s: number) => string } | null;
  /** Anything that goes before the cards (a warning from the last pairing). */
  children?: ReactNode;
}) {
  return (
    <>
      {failed !== null && (
        <FailedBanner
          t={t}
          reason={failed.reason}
          endsAt={failed.endsAt}
          busy={failed.busy}
          onRetry={failed.onRetry}
          onDiscard={failed.onDiscard}
          dateOf={failed.dateOf}
        />
      )}
      {children}
      <section className="card" aria-labelledby="node-this-h">
        <h2 id="node-this-h" tabIndex={-1}>
          {t("this-computer")}
        </h2>
        <div className="row-main node-device">
          <Laptop {...ICON} aria-hidden="true" />
          <div>
            <span className="row-title">{computer === null ? t("this-computer") : <bdi>{computer}</bdi>}</span>
            <div className="dn-help">{t("this-alone")}</div>
          </div>
        </div>
      </section>
      <section className="card" aria-labelledby="node-free-h">
        <h2 id="node-free-h" tabIndex={-1}>
          {t("free-title")}
        </h2>
        <p>{paid ? t("free-lead", { plan: PLAN_NAME }) : t("free-lead-neutral")}</p>
        <p className="dn-help">{t("free-help")}</p>
        {isWindows && <p className="dn-help">{t("free-windows")}</p>}
        <div>
          <Button icon={<ExternalLink {...ICON} aria-hidden="true" />} onClick={onSeePlan}>
            {paid ? t("free-button", { plan: PLAN_NAME }) : t("free-button-neutral")}
          </Button>
        </div>
      </section>
      {paid && (
        <section className="card" aria-labelledby="node-other-h">
          <h2 id="node-other-h" tabIndex={-1}>
            {t("other-title")}
          </h2>
          <p className="dn-help">{t("other-help")}</p>
          <div>
            <Button ref={pairRef} onClick={onPair}>
              {t("other-button")}
            </Button>
          </div>
        </section>
      )}
    </>
  );
}

/** This computer is the Node. What it shows now is the role and its licence; pairing comes next. */
export function ThisNode({
  t,
  computer,
  made,
  onCloseMade,
  licence,
  network,
  pair,
}: {
  t: T;
  computer: string;
  made: HowNodeMade | null;
  onCloseMade: () => void;
  /** The licence row's value, as the page shows a licence everywhere else. */
  licence: ReactNode;
  /** The Node is listening now. */
  network: boolean;
  /** Pairing a device from this computer. */
  pair: { onPair: () => void; blocked: boolean; buttonRef: RefObject<HTMLButtonElement | null> };
}) {
  return (
    <>
      {made !== null && (
        <InlineMessage
          tone="success"
          action={
            <Button size="sm" onClick={onCloseMade}>
              {t("made-close")}
            </Button>
          }
        >
          <strong>{t("made-title")}</strong> {t("made-body", { how: made, plan: PLAN_SHORT })}
        </InlineMessage>
      )}
      <section className="card node-card" aria-labelledby="node-h">
        <h2 id="node-h" tabIndex={-1}>
          {t("ready-title")} <Badge tone="success">{t("ready-badge")}</Badge>
        </h2>
        <p>{t("ready-lead")}</p>
        <dl className="node-facts">
          <dt>{t("fact-computer")}</dt>
          <dd>
            <bdi>{t("ready-computer", { name: computer })}</bdi>
          </dd>
          <dt>{t("fact-licence")}</dt>
          {licence}
          <dt>{t("fact-network")}</dt>
          <dd>
            {network ? t("network-on") : t("network-off")}
            <div className="dn-help">{network ? t("network-on-help") : t("network-off-help")}</div>
          </dd>
          <dt>{t("fact-data")}</dt>
          <dd>
            {isMac ? t("data-mac") : t("data-other")}
            <div className="dn-help">{isMac ? t("data-mac-help") : t("data-other-help")}</div>
          </dd>
        </dl>
      </section>
      <section className="card" aria-labelledby="node-pair-h">
        <h2 id="node-pair-h">{t("pair-card-title")}</h2>
        <p className="dn-help">{pair.blocked ? t("pair-card-blocked") : t("pair-card-help")}</p>
        <div className="node-actions">
          <Button ref={pair.buttonRef} variant="primary" disabled={pair.blocked} onClick={pair.onPair}>
            {t("pair-card-button")}
          </Button>
        </div>
      </section>
    </>
  );
}
