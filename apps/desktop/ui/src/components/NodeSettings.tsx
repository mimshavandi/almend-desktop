import {
  BadgeAlert,
  CircleCheck,
  CircleOff,
  Clock,
  ExternalLink,
  Globe,
  Laptop,
  MoreHorizontal,
  Server,
  Smartphone,
  Trash2,
  Unlink,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import type { Api } from "../ipc/commands";
import { notInThisBuild } from "../buildFeatures";
import { takeNodeMade, type HowNodeMade } from "../nodeMade";
import {
  errorMessage,
  type JoinStarted,
  type NodeDevice,
  type NodeLicence,
  type NodeOverview,
  type RoleView,
  type SyncStatus,
} from "../ipc/types";
import { Coded, COMMAND_HERE } from "./Coded";
import { ConfirmDialog } from "./ConfirmDialog";
import { isolate } from "./isolate";
import { DevicesLoading, FreeDevices, RoleError, ThisNode } from "./NodeRole";
import { PairDeviceDialog } from "./PairDeviceDialog";
import { Dialog } from "./Dialog";
import { DropdownMenu } from "./DropdownMenu";
import { Badge, Button, ICON, InlineMessage, TextField } from "./primitives";
import { PLAN_NAME } from "../plan";
import { useT, type T } from "../messages/useT";
import { useToast } from "./toast";

export { isolate };

/** "03:12" today, otherwise "26 Nov, 03:12". A time of day follows the computer's clock setting. */
export function whenText(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return new Date(now).toDateString() === d.toDateString()
    ? time
    : `${d.toLocaleDateString([], { day: "numeric", month: "short" })}, ${time}`;
}

/** "Syncing now", "Last synced 2 min ago", "Not synced yet". */
export function lastSyncedText(ms: number | null, now: number, t: T): string {
  if (ms === null) return t("last-synced-never");
  const min = Math.floor((now - ms) / 60_000);
  if (min < 1) return t("last-synced-now");
  if (min < 60) return t("last-synced-minutes", { count: min, shown: t.num(min) });
  return t("last-synced-at", { when: whenText(ms, now) });
}

/** This device's row: where sync stands ("Syncing now", "Up to date · last synced …"). */
export function thisDeviceSyncText(sync: SyncStatus, now: number, t: T): string {
  switch (sync.state) {
    case "syncing":
      return t("sync-syncing");
    case "up_to_date": {
      const ms = sync.last_synced_at;
      if (ms === null) return t("sync-up-to-date-never");
      const min = Math.floor((now - ms) / 60_000);
      if (min < 1) return t("sync-up-to-date-now");
      if (min < 60) return t("sync-up-to-date-minutes", { count: min, shown: t.num(min) });
      return t("sync-up-to-date-at", { when: whenText(ms, now) });
    }
    case "retrying":
      return t("sync-retrying");
    case "stopped":
      return t("sync-stopped");
    case "off":
      return lastSyncedText(sync.last_synced_at, now, t);
  }
}

/** "Sync stopped: your Node removed this computer. …" */
function stoppedText(error: string | null, t: T): string {
  if (error === null) return t("sync-stopped-plain");
  return t("sync-stopped-reason", { reason: `${error.charAt(0).toLowerCase()}${error.slice(1)}` });
}

const KIND_ICON = { desktop: Laptop, node: Server, phone: Smartphone } as const;

/** The user docs' section for a lost or broken computer, opened only when the person asks. */
export const LOST_COMPUTER_URL =
  "https://github.com/mimshavandi/almend-desktop/blob/main/docs/user/node.md#lost-or-broken-computer";

/** Where to read about the paid plan; opened in the browser only when the person asks. */
export const PLAN_URL = "https://almend.ai";

const DAY_MS = 86_400_000;

/** The commands a person types on the Node, set as code in the messages that name them. */
const PAIR_COMMAND = "dn node pair";
const LICENCE_ADD_COMMAND = "dn node licence add <file>";
const REMOVE_DEVICE_COMMAND = "dn node remove-device";
/** What the link looks like, an example the person replaces (a scheme, not a word). */
const JOIN_PLACEHOLDER = "almend://pair?…";

/** "31 Dec 2027". */
export function dateText(unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
}

/** Whole days left, rounded up: "9 days left" on the ninth-to-last day. */
export function daysLeft(unixSeconds: number, now = Date.now()): number {
  return Math.max(0, Math.ceil((unixSeconds * 1000 - now) / DAY_MS));
}

/** True when the licence stops sync, jobs and pairing on the Node. */
export function licenceBlocks(licence: NodeLicence | undefined): boolean {
  return licence !== undefined && licence.state !== "valid";
}

/** Why the Node stopped, for the error under its facts. */
function licenceStoppedText(licence: NodeLicence, t: T): string {
  switch (licence.state) {
    case "ended":
      return t("licence-stopped-ended", { date: dateText(licence.ended_at) });
    case "unusable":
      return t("licence-stopped-unusable", { reason: licence.reason });
    case "missing":
      return t("licence-stopped-missing");
    case "valid":
      return "";
  }
}

/** Settings › Devices › Licence (#377; design: NodeSettings › Licence). */
function LicenceFact({ licence, onSeePlan, t }: { licence: NodeLicence; onSeePlan: () => void; t: T }) {
  const seePlan = (
    <Button variant="ghost" size="sm" icon={<ExternalLink {...ICON} aria-hidden="true" />} onClick={onSeePlan}>
      {t("licence-see")}
    </Button>
  );
  if (licence.state === "valid" && licence.kind === "trial" && licence.expires_at !== null) {
    const left = daysLeft(licence.expires_at);
    const help = t("licence-trial-help", { date: dateText(licence.expires_at).replace(/ \d{4}$/, "") });
    return (
      <dd>
        {left <= 3 ? (
          <Badge tone="warning" icon={<Clock size={12} strokeWidth={1.5} aria-hidden="true" />}>
            {left <= 1 ? t("licence-trial-ends-today") : t("licence-trial-ends-in", { count: left, shown: t.num(left) })}
          </Badge>
        ) : (
          t("licence-trial-left", { count: left, shown: t.num(left) })
        )}
        <div className="dn-help">{help}</div>
        {seePlan}
      </dd>
    );
  }
  if (licence.state === "valid") {
    return (
      <dd>
        {licence.expires_at === null
          ? t("licence-no-end", { kind: licence.kind, plan: PLAN_NAME })
          : t("licence-until", { kind: licence.kind, plan: PLAN_NAME, date: dateText(licence.expires_at) })}
        <div className="dn-help">{t("licence-licensed-to", { licensee: licence.licensee })}</div>
      </dd>
    );
  }
  if (licence.state === "ended") {
    return (
      <dd>
        {t("licence-ended", { kind: licence.kind, plan: PLAN_NAME, date: dateText(licence.ended_at) })}
        <div className="dn-help">{t("licence-licensed-to", { licensee: licence.licensee })}</div>
      </dd>
    );
  }
  return <dd>{licence.state === "missing" ? t("licence-none") : t("licence-unusable")}</dd>;
}

type Load =
  | { kind: "loading" }
  /** `role`: it was this computer's role that couldn't be read, not the paired Node. */
  | { kind: "error"; message: string; role: boolean }
  /** `view` is null in a build without the Node. */
  | { kind: "ready"; view: NodeOverview | null; role: RoleView };

/**
 * Settings › Devices (ADR-0014; design: Devices page): four cards, each answering one
 * question: what this computer is in the setup, whether the Node works, which other devices
 * can reach the data, and how to add one. Pair this computer with an Almend Node, see the
 * Node's status and the devices paired with it, remove a device, or unpair.
 * - The overview is asked of the Node when the page opens and on Retry. When the Node
 *   doesn't answer, the page says since when; it never shows a frozen "Online".
 * - Removing a device can't be undone (its key is dropped at once), so it asks first.
 * - Who can connect (#308): the Node's own network by default, or a warning when it was set
 *   up to be reachable from outside. An older Node doesn't say, and the row isn't shown.
 */
export function NodeSettings({
  api,
  remove,
  onOpenPlan,
}: {
  api: Api;
  remove?: string | undefined;
  /** Opens Settings › Plan. Given only by a build that has the paid features. */
  onOpenPlan?: (() => void) | undefined;
}) {
  const toast = useToast();
  const t = useT("devices");
  const [load, setLoad] = useState<Load>({ kind: "loading" });
  // What made this computer the Node a moment ago (a trial, a licence, a restore): said once.
  const [made, setMade] = useState<HowNodeMade | null>(() => takeNodeMade());
  const [retrying, setRetrying] = useState(false);
  /** Shows a newer view of the paired Node, keeping what is known about this computer's role. */
  const show = (view: NodeOverview) =>
    setLoad((l) => ({ kind: "ready", view, role: l.kind === "ready" ? l.role : { role: "not_active" } }));
  // The website opens at once (a trusted address, links.rs); nothing is sent by Almend.
  const openPlan = async () => {
    try {
      if (await api.openTrustedLink(PLAN_URL)) toast({ tone: "info", title: t("link-opened") });
    } catch (e) {
      toast({ tone: "error", title: t("open-page-failed", { reason: errorMessage(e) }) });
    }
  };
  const openLostComputer = async () => {
    try {
      await api.openLink(LOST_COMPUTER_URL);
    } catch (e) {
      toast({ tone: "error", title: t("open-page-failed", { reason: errorMessage(e) }) });
    }
  };
  const [joining, setJoining] = useState(false);
  const [pairingDevice, setPairingDevice] = useState(false);
  const pairDeviceRef = useRef<HTMLButtonElement>(null);
  const [removing, setRemoving] = useState<NodeDevice | null>(null);
  const [forgetting, setForgetting] = useState(false);
  // "Keep paired" closed the out-of-date-device notice for this device; sync stays paused.
  const [keptFor, setKeptFor] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pairRef = useRef<HTMLButtonElement>(null);
  const focusAfter = useRef("node-devices-h");
  const afterRemove = useMemo<RefObject<HTMLElement | null>>(
    () => ({
      get current() {
        return document.getElementById(focusAfter.current);
      },
    }),
    [],
  );

  const refresh = useCallback(async () => {
    setLoad({ kind: "loading" });
    const [role, overview] = await Promise.allSettled([api.nodeRole(), api.nodeOverview()]);
    if (role.status === "rejected") {
      setLoad({ kind: "error", message: errorMessage(role.reason), role: true });
    } else if (overview.status === "fulfilled") {
      setLoad({ kind: "ready", view: overview.value, role: role.value });
    } else if (notInThisBuild(overview.reason)) {
      setLoad({ kind: "ready", view: null, role: role.value });
    } else {
      setLoad({ kind: "error", message: errorMessage(overview.reason), role: false });
    }
  }, [api]);

  // The licence arrived but the Node couldn't be set up: try again with the licence kept.
  const retryRole = async () => {
    setRetrying(true);
    try {
      await api.nodeRoleRetry();
    } catch (e) {
      toast({ tone: "error", title: t("role-retry-failed", { reason: errorMessage(e) }) });
    } finally {
      setRetrying(false);
    }
    await refresh();
  };

  // The person gives up on the kept licence.
  const discardRole = async () => {
    setRetrying(true);
    try {
      await api.nodeRoleDiscard();
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    } finally {
      setRetrying(false);
    }
    await refresh();
  };

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // Opened from a chat's "Remove Work laptop…": the confirmation opens once the list is in.
  const asked = useRef(false);
  useEffect(() => {
    if (remove === undefined || asked.current || load.kind !== "ready" || load.view === null) return;
    asked.current = true;
    const d = load.view.devices.find((x) => x.id === remove && !x.this_device);
    if (d !== undefined) setRemoving(d);
  }, [remove, load]);

  if (load.kind === "loading") {
    return <DevicesLoading t={t} />;
  }
  if (load.kind === "error" && load.role) {
    return <RoleError t={t} reason={load.message} onRetry={() => void refresh()} />;
  }
  if (load.kind === "error") {
    return (
      <InlineMessage tone="error" action={<Button onClick={() => void refresh()}>{t("retry")}</Button>}>
        {load.message}
      </InlineMessage>
    );
  }
  const { role } = load;
  const view = load.view;

  // No Node on this computer: what it would become, and how to pair with one elsewhere. The
  // pairing dialog is part of it, so it is made here for both a build with a Node and without.
  const noNode = (computer: string | null, problem: string | null) => (
    <>
      <FreeDevices
        t={t}
        computer={computer}
        paid={view !== null}
        onSeePlan={() => (onOpenPlan !== undefined ? onOpenPlan() : void openPlan())}
        onPair={() => setJoining(true)}
        pairRef={pairRef}
        failed={
          role.role === "failed"
            ? { reason: role.reason, endsAt: role.ends_at, busy: retrying, onRetry: () => void retryRole(), onDiscard: () => void discardRole(), dateOf: dateText }
            : null
        }
      >
        {problem !== null && <InlineMessage tone="warning">{problem}</InlineMessage>}
      </FreeDevices>
      <JoinNodeDialog
        api={api}
        open={joining}
        onOpenChange={setJoining}
        returnFocusTo={pairRef}
        onJoined={(next) => {
          show(next);
          setJoining(false);
          toast({
            tone: "success",
            title: next.paired === null ? t("joined-toast-unnamed") : t("joined-toast", { name: next.paired.name }),
          });
        }}
      />
    </>
  );

  if (role.role === "active") {
    const licence = role.licence;
    const trialLeft =
      licence.state === "valid" && licence.kind === "trial" && licence.expires_at !== null
        ? daysLeft(licence.expires_at)
        : null;
    return (
      <>
        <ThisNode
        t={t}
        computer={view?.this_computer ?? ""}
        made={made}
        onCloseMade={() => setMade(null)}
        network={role.network}
        pair={{ onPair: () => setPairingDevice(true), blocked: licenceBlocks(licence), buttonRef: pairDeviceRef }}
        licence={
          trialLeft !== null ? (
            <dd>{t("licence-trial-named", { plan: PLAN_NAME, count: trialLeft, shown: t.num(trialLeft) })}</dd>
          ) : (
            <LicenceFact licence={licence} onSeePlan={() => void openPlan()} t={t} />
          )
        }
      />
        <PairDeviceDialog
          api={api}
          open={pairingDevice}
          onOpenChange={setPairingDevice}
          returnFocusTo={pairDeviceRef}
          onPaired={(name) => {
            setPairingDevice(false);
            toast({ tone: "success", title: t("pair-added", { name: isolate(name) }) });
            void refresh();
          }}
        />
      </>
    );
  }
  if (view === null) return noNode(null, null);

  const confirmRemove = async () => {
    if (removing === null) return;
    const after = removing.this_device ? "node-this-h" : "node-devices-h";
    setBusy(true);
    setError(null);
    try {
      const next = removing.this_device ? await api.nodeUnpair() : await api.nodeRemoveDevice(removing.id);
      show(next);
      toast({
        tone: "success",
        title: removing.this_device
          ? t("unpaired-toast")
          : t("removed-toast", { name: isolate(removing.name) }),
      });
      // The row (or the button) that opened the dialog is gone: focus goes to the card's heading.
      focusAfter.current = after;
      setRemoving(null);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const syncNow = async () => {
    setBusy(true);
    setError(null);
    try {
      show(await api.nodeSyncNow());
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const confirmForget = async () => {
    setBusy(true);
    setError(null);
    try {
      show(await api.nodeForget());
      toast({ tone: "success", title: t("forgot-toast") });
      setForgetting(false);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  // A record that can't be read has no address at all (`paired_view` in `node.rs`): the Node's
  // card says so and the cards about other devices don't show.
  const unreadable = view.paired !== null && view.paired.address === "";
  const thisComputer = (
    <section className="card" aria-labelledby="node-this-h">
      <h2 id="node-this-h" tabIndex={-1}>
        {t("this-computer")}
      </h2>
      <div className="row-main node-device">
        <Laptop {...ICON} aria-hidden="true" />
        <div>
          <span className="row-title">
            <bdi>{view.this_computer}</bdi>
          </span>
          <div className="dn-help">
            {view.paired === null
              ? t("this-alone")
              : unreadable
                ? t("this-paired-unreadable")
                : t("this-paired-with", { name: isolate(view.paired.name) })}
          </div>
          {view.paired !== null && !unreadable && (
            <div className="dn-help">{thisDeviceSyncText(view.sync, Date.now(), t)}</div>
          )}
        </div>
      </div>
    </section>
  );

  if (view.paired === null) return noNode(view.this_computer, view.problem);

  const paired = view.paired;
  const status = view.status;
  const licence = status?.licence;
  const blocked = view.online && licenceBlocks(licence);
  // Sync stopped because this device keeps message versions and a device can't show them.
  const held = view.sync.held_by?.[0];
  const heldDevice = held?.removable === true ? view.devices.find((d) => d.id === held.id && !d.this_device) : undefined;
  // The Node answered and lists this computer: it can unpair here, as it could from its row.
  const thisDevice = view.devices.find((d) => d.this_device);
  // Everything but this computer and the Node, which have cards of their own.
  const others = view.devices.filter((d) => !d.this_device && d.kind !== "node");
  return (
    <>
      {thisComputer}
      <section className="card node-card" aria-labelledby="node-h">
        <h2 id="node-h">
          <bdi>{paired.name}</bdi>{" "}
          {blocked ? (
            <Badge tone="warning" icon={<BadgeAlert size={12} strokeWidth={1.5} aria-hidden="true" />}>
              {licence?.state === "ended" ? t("node-licence-ended") : t("node-licence-unusable")}
            </Badge>
          ) : view.online ? (
            <Badge tone="success" icon={<CircleCheck size={12} strokeWidth={1.5} aria-hidden="true" />}>
              {t("node-online")}
            </Badge>
          ) : (
            <Badge tone="warning" icon={<CircleOff size={12} strokeWidth={1.5} aria-hidden="true" />}>
              {t("node-offline")}
            </Badge>
          )}
        </h2>
        {view.problem !== null && (
          <InlineMessage tone="error" action={<Button size="sm" onClick={() => void refresh()}>{t("retry")}</Button>}>
            {view.problem}
          </InlineMessage>
        )}
        {!view.online && view.problem === null && (
          <InlineMessage tone="warning" action={<Button size="sm" onClick={() => void refresh()}>{t("retry")}</Button>}>
            {paired.last_reached_at === null
              ? t("node-silent-never")
              : t("node-silent-since", { when: whenText(paired.last_reached_at) })}
          </InlineMessage>
        )}
        {blocked && licence !== undefined && (
          <InlineMessage
            tone="error"
            action={
              <Button size="sm" onClick={() => void openPlan()}>
                {t("licence-see")}
              </Button>
            }
          >
            {licenceStoppedText(licence, t)}
            <div className="dn-help">
              <Coded text={t("licence-add-help", { command: COMMAND_HERE })} command={LICENCE_ADD_COMMAND} />
            </div>
          </InlineMessage>
        )}
        {!blocked && view.sync.state === "retrying" && view.sync.error !== null && (
          <InlineMessage tone="warning">{t("sync-error-retry", { reason: view.sync.error })}</InlineMessage>
        )}
        {!blocked && view.sync.state === "stopped" && held !== undefined && keptFor === held.id && (
          <InlineMessage
            tone="warning"
            action={
              <Button size="sm" disabled={busy} onClick={() => void syncNow()}>
                {t("sync-now")}
              </Button>
            }
          >
            {t("sync-paused-until", { name: held.name })}
          </InlineMessage>
        )}
        {!blocked && view.sync.state === "stopped" && held !== undefined && keptFor !== held.id && (
          <InlineMessage
            tone="error"
            action={
              <>
                <Button size="sm" variant="primary" disabled={busy} onClick={() => setKeptFor(held.id)}>
                  {t("sync-keep-paired")}
                </Button>
                {heldDevice !== undefined && (
                  <Button size="sm" disabled={busy} onClick={() => setRemoving(heldDevice)}>
                    {t("sync-remove-device", { name: held.name })}
                  </Button>
                )}
                <Button size="sm" disabled={busy} onClick={() => void syncNow()}>
                  {t("sync-now")}
                </Button>
                <Button size="sm" variant="ghost" disabled={busy} onClick={() => setForgetting(true)}>
                  {t("sync-forget")}
                </Button>
              </>
            }
          >
            {t("sync-update-first", { name: held.name })}
            <div className="dn-help">{t("sync-update-why", { name: held.name })}</div>
          </InlineMessage>
        )}
        {!blocked && view.sync.state === "stopped" && held === undefined && (
          <InlineMessage
            tone="error"
            action={
              <Button size="sm" disabled={busy} onClick={() => void syncNow()}>
                {t("sync-now")}
              </Button>
            }
          >
            {stoppedText(view.sync.error, t)}
          </InlineMessage>
        )}
        <dl className="node-facts">
          {status !== null && (
            <>
              <dt>{t("fact-version")}</dt>
              <dd>{status.version}</dd>
            </>
          )}
          {licence !== undefined && (
            <>
              <dt>{t("fact-licence")}</dt>
              <LicenceFact licence={licence} onSeePlan={() => void openPlan()} t={t} />
            </>
          )}
          <dt>{t("fact-reached-through")}</dt>
          <dd>{paired.address}</dd>
          {status?.reachable_from_outside !== undefined && (
            <>
              <dt>{t("fact-who-connects")}</dt>
              <dd>
                {status.reachable_from_outside ? (
                  <>
                    <Badge tone="warning" icon={<Globe size={12} strokeWidth={1.5} aria-hidden="true" />}>
                      {t("fact-outside-badge")}
                    </Badge>
                    <div className="dn-help">{t("fact-outside-help")}</div>
                  </>
                ) : (
                  t("fact-own-network")
                )}
              </dd>
            </>
          )}
          {status !== null && (
            <>
              <dt>{t("fact-secrets")}</dt>
              <dd>
                {status.secret_store_label}{" "}
                {!status.protected_at_rest && <Badge tone="warning">{t("fact-unprotected")}</Badge>}
              </dd>
            </>
          )}
          <dt>{t("fact-relay")}</dt>
          <dd>{t("fact-relay-none")}</dd>
          <dt>{t("fact-wakeups")}</dt>
          <dd>{t("fact-wakeups-off")}</dd>
        </dl>
        {(thisDevice !== undefined || !view.online || view.problem !== null) && (
          <div className="node-actions">
            {thisDevice !== undefined && (
              <Button
                variant="ghost"
                size="sm"
                icon={<Unlink {...ICON} aria-hidden="true" />}
                onClick={() => {
                  setError(null);
                  setRemoving(thisDevice);
                }}
              >
                {t("unpair-button")}
              </Button>
            )}
            {(!view.online || view.problem !== null) && (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  setError(null);
                  setForgetting(true);
                }}
              >
                {t("forget-button")}
              </Button>
            )}
          </div>
        )}
        {thisDevice === undefined && !view.online && (
          <p className="dn-help">{t("unpair-needs-node")}</p>
        )}
      </section>

      {!unreadable && (
        <>
          <section className="card" aria-labelledby="node-devices-h">
            <h2 id="node-devices-h" tabIndex={-1}>
              {t("devices-title")}
            </h2>
            {others.length === 0 ? (
              <p className="dn-help">
                {view.online ? t("devices-none") : t("devices-need-node")}
              </p>
            ) : (
              <ul className="node-devices">
                {others.map((d) => {
                  const Icon = KIND_ICON[d.kind];
                  return (
                    <li key={d.id} className="row">
                      <div className="row-main node-device">
                        <Icon {...ICON} aria-hidden="true" />
                        <div>
                          <span className="row-title">
                            <bdi>{d.name}</bdi>
                          </span>{" "}
                          <Badge>{d.kind === "phone" ? t("device-phone") : t("device-desktop")}</Badge>
                          <div className="dn-help">{lastSyncedText(d.last_synced_at, Date.now(), t)}</div>
                        </div>
                      </div>
                      <div className="row-actions">
                        <DropdownMenu
                          label={t("device-more", { name: isolate(d.name) })}
                          trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
                          entries={[
                            {
                              kind: "item",
                              label: t("device-remove"),
                              icon: <Trash2 {...ICON} aria-hidden="true" />,
                              danger: true,
                              failure: t("device-remove-failed"),
                              run: () => {
                                setError(null);
                                setRemoving(d);
                              },
                            },
                          ]}
                        />
                      </div>
                    </li>
                  );
                })}
              </ul>
            )}
            {others.length > 0 && (
              <Button
                variant="ghost"
                size="sm"
                icon={<ExternalLink {...ICON} aria-hidden="true" />}
                onClick={() => void openLostComputer()}
              >
                {t("device-lost")}
              </Button>
            )}
          </section>

          <section className="card" aria-labelledby="node-pair-h">
            <h2 id="node-pair-h">{t("pair-card-title")}</h2>
            <p className="dn-help">
              {!view.online ? t("pair-card-offline") : blocked ? t("pair-card-blocked") : t("pair-card-help")}
            </p>
            <div className="node-actions">
              <Button
                ref={pairDeviceRef}
                variant="primary"
                disabled={!view.online || blocked}
                onClick={() => setPairingDevice(true)}
              >
                {t("pair-card-button")}
              </Button>
            </div>
            <p className="dn-help">
              <Coded text={t("pair-card-command", { command: COMMAND_HERE })} command={PAIR_COMMAND} />
            </p>
          </section>
          <PairDeviceDialog
            api={api}
            open={pairingDevice}
            onOpenChange={setPairingDevice}
            returnFocusTo={pairDeviceRef}
            onPaired={(name) => {
              setPairingDevice(false);
              toast({ tone: "success", title: t("pair-added", { name: isolate(name) }) });
              void refresh();
            }}
          />
        </>
      )}

      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(o) => {
          if (!o) setRemoving(null);
        }}
        title={
          removing?.this_device
            ? t("unpair-title")
            : removing
              ? t("remove-title", { name: isolate(removing.name) })
              : t("remove-title-unnamed")
        }
        confirmLabel={removing?.this_device ? t("unpair-confirm") : t("remove-confirm")}
        busy={busy}
        error={error}
        returnFocusTo={afterRemove}
        onConfirm={() => void confirmRemove()}
      >
        <p>
          {removing?.this_device ? t("unpair-body") : t("remove-body")}
        </p>
      </ConfirmDialog>
      <ConfirmDialog
        open={forgetting}
        onOpenChange={setForgetting}
        title={t("forget-title", { name: isolate(paired.name) })}
        confirmLabel={t("forget-confirm")}
        busy={busy}
        error={error}
        onConfirm={() => void confirmForget()}
      >
        <p>
          <Coded text={t("forget-body", { command: COMMAND_HERE })} command={REMOVE_DEVICE_COMMAND} />
        </p>
      </ConfirmDialog>
    </>
  );
}

type Step =
  | { kind: "link" }
  | { kind: "connecting" }
  | { kind: "numbers"; started: JoinStarted };

/**
 * The join dialog (design: PairDevice, "Join a Node"): paste the link from `dn node pair`,
 * then compare the check numbers and confirm on the Node. Any mismatch stops pairing, and
 * nothing is shared.
 */
export function JoinNodeDialog({
  api,
  open,
  onOpenChange,
  onJoined,
  returnFocusTo,
}: {
  api: Api;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onJoined: (view: NodeOverview) => void;
  returnFocusTo?: React.RefObject<HTMLElement | null>;
}) {
  const t = useT("devices");
  const [link, setLink] = useState("");
  const [step, setStep] = useState<Step>({ kind: "link" });
  const [error, setError] = useState<string | null>(null);
  // Answers that arrive after the dialog closed are ignored.
  const live = useRef(0);

  useEffect(() => {
    if (open) {
      setLink("");
      setStep({ kind: "link" });
      setError(null);
    }
    live.current += 1;
  }, [open]);

  const close = (stopJoin: boolean) => {
    if (stopJoin) void api.nodeJoinCancel();
    onOpenChange(false);
  };

  const connect = async () => {
    const token = live.current;
    setError(null);
    setStep({ kind: "connecting" });
    try {
      const started = await api.nodeJoinBegin(link.trim());
      if (token !== live.current) return;
      setStep({ kind: "numbers", started });
      // No time limit: the person is comparing the numbers on the Node.
      const view = await api.nodeJoinWait();
      if (token !== live.current) return;
      onJoined(view);
    } catch (e) {
      if (token !== live.current) return;
      setError(errorMessage(e));
      setStep({ kind: "link" });
    }
  };

  const mismatch = () => {
    live.current += 1;
    void api.nodeJoinCancel();
    setStep({ kind: "link" });
    setError(t("join-mismatch"));
  };

  const numbers = step.kind === "numbers" ? step.started.numbers : null;
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        if (!o) close(step.kind !== "link");
      }}
      title={numbers === null ? t("join-title") : t("join-check-title")}
      size="medium"
      testId="join-node-dialog"
      {...(returnFocusTo !== undefined ? { returnFocusTo } : {})}
    >
      {numbers === null ? (
        <form
          className="dn-dialog-body"
          onSubmit={(e) => {
            e.preventDefault();
            void connect();
          }}
        >
          <p className="dn-help">{t("join-explain")}</p>
          <TextField
            label={t("join-link-label")}
            placeholder={JOIN_PLACEHOLDER}
            value={link}
            autoFocus
            onChange={(e) => setLink(e.target.value)}
            help={<Coded text={t("join-link-help", { command: COMMAND_HERE })} command={PAIR_COMMAND} />}
          />
          {step.kind === "connecting" && (
            <p className="dn-help" role="status">
              {t("join-connecting")}
            </p>
          )}
          {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
          <div className="dn-dialog-actions">
            <Button variant="ghost" onClick={() => close(step.kind === "connecting")}>
              {t("join-cancel")}
            </Button>
            <Button
              type="submit"
              variant="primary"
              loading={step.kind === "connecting"}
              disabled={link.trim() === "" || step.kind === "connecting"}
            >
              {t("join-connect")}
            </Button>
          </div>
        </form>
      ) : (
        <div className="dn-dialog-body">
          <p className="pd-numbers" aria-label={numbers.join(", ")} data-testid="check-numbers">
            {numbers.join(" ")}
          </p>
          <p>{t("join-check-instructions")}</p>
          <p className="pd-live" role="status">
            {t("join-waiting")}
          </p>
          <div className="dn-dialog-actions">
            <Button variant="ghost" onClick={() => close(true)}>
              {t("join-cancel")}
            </Button>
            <Button onClick={mismatch}>{t("join-no-match")}</Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}
