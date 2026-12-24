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
import {
  errorMessage,
  type JoinStarted,
  type NodeDevice,
  type LicenceKind,
  type NodeLicence,
  type NodeOverview,
  type SyncStatus,
} from "../ipc/types";
import { ConfirmDialog } from "./ConfirmDialog";
import { isolate } from "./isolate";
import { PairDeviceDialog } from "./PairDeviceDialog";
import { Dialog } from "./Dialog";
import { DropdownMenu } from "./DropdownMenu";
import { Badge, Button, EmptyState, ICON, InlineMessage, Skeleton, TextField } from "./primitives";
import { PLAN_NAME } from "../plan";
import { useToast } from "./toast";

export { isolate };

/** "03:12" today, otherwise "26 Nov, 03:12". */
export function whenText(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return new Date(now).toDateString() === d.toDateString()
    ? time
    : `${d.toLocaleDateString([], { day: "numeric", month: "short" })}, ${time}`;
}

/** "Syncing now", "Last synced 2 min ago", "Not synced yet". */
export function lastSyncedText(ms: number | null, now = Date.now()): string {
  if (ms === null) return "Not synced yet";
  const min = Math.floor((now - ms) / 60_000);
  if (min < 1) return "Last synced just now";
  if (min < 60) return `Last synced ${min} min ago`;
  return `Last synced ${whenText(ms, now)}`;
}

/** This device's row: where sync stands ("Syncing now", "Up to date · last synced …"). */
export function thisDeviceSyncText(sync: SyncStatus, now = Date.now()): string {
  switch (sync.state) {
    case "syncing":
      return "Syncing now";
    case "up_to_date":
      return `Up to date · ${lastSyncedText(sync.last_synced_at, now).replace("Last synced", "synced")}`;
    case "retrying":
      return "Trying again soon";
    case "stopped":
      return "Sync stopped";
    case "off":
      return lastSyncedText(sync.last_synced_at, now);
  }
}

/** "Sync stopped: your Node removed this computer. …" */
function stoppedText(error: string | null): string {
  if (error === null) return "Sync stopped.";
  return `Sync stopped: ${error.charAt(0).toLowerCase()}${error.slice(1)}`;
}

const KIND_ICON = { desktop: Laptop, node: Server, phone: Smartphone } as const;

/** The user docs' section for a lost or broken computer, opened only when the person asks. */
export const LOST_COMPUTER_URL =
  "https://github.com/mimshavandi/almend-desktop/blob/main/docs/user/node.md#lost-or-broken-computer";

/** Where to read about the Mesh plan; opened in the browser only when the person asks. */
export const PLAN_URL = "https://almend.ai";

const DAY_MS = 86_400_000;

/** "31 Dec 2027". */
export function dateText(unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
}

/** Whole days left, rounded up: "9 days left" on the ninth-to-last day. */
export function daysLeft(unixSeconds: number, now = Date.now()): number {
  return Math.max(0, Math.ceil((unixSeconds * 1000 - now) / DAY_MS));
}

function kindName(kind: LicenceKind): string {
  return kind === "pro" ? PLAN_NAME : kind === "founding" ? "Founding" : kind === "alpha" ? "Alpha" : "Trial";
}

/** True when the licence stops sync, jobs and pairing on the Node. */
export function licenceBlocks(licence: NodeLicence | undefined): boolean {
  return licence !== undefined && licence.state !== "valid";
}

/** Why the Node stopped, for the error under its facts. */
function licenceStoppedText(licence: NodeLicence): string {
  switch (licence.state) {
    case "ended":
      return `Your Node's licence ended on ${dateText(licence.ended_at)}. Sync and jobs on the Node have stopped. Everything stays on the Node and on your devices, and nothing was deleted.`;
    case "unusable":
      return `Your Node's licence can't be used: ${licence.reason}. Sync and jobs on the Node have stopped. Nothing was deleted.`;
    case "missing":
      return "Your Node has no licence. Sync and jobs on the Node have stopped. Nothing was deleted.";
    case "valid":
      return "";
  }
}

/** Settings › Devices › Licence (#377; design: NodeSettings › Licence). */
function LicenceFact({ licence, onSeeTeams }: { licence: NodeLicence; onSeeTeams: () => void }) {
  const seeTeams = (
    <Button variant="ghost" size="sm" icon={<ExternalLink {...ICON} aria-hidden="true" />} onClick={onSeeTeams}>
      See licences
    </Button>
  );
  if (licence.state === "valid" && licence.kind === "trial" && licence.expires_at !== null) {
    const left = daysLeft(licence.expires_at);
    const help = `Ends ${dateText(licence.expires_at).replace(/ \d{4}$/, "")}. Get a licence to keep the Node running after that.`;
    return (
      <dd>
        {left <= 3 ? (
          <Badge tone="warning" icon={<Clock size={12} strokeWidth={1.5} aria-hidden="true" />}>
            {left <= 1 ? "Trial ends today" : `Trial ends in ${left} days`}
          </Badge>
        ) : (
          `Trial, ${left} days left`
        )}
        <div className="dn-help">{help}</div>
        {seeTeams}
      </dd>
    );
  }
  if (licence.state === "valid") {
    return (
      <dd>
        {licence.expires_at === null
          ? `${kindName(licence.kind)} licence`
          : `${kindName(licence.kind)} licence until ${dateText(licence.expires_at)}`}
        <div className="dn-help">Licensed to {licence.licensee}</div>
      </dd>
    );
  }
  if (licence.state === "ended") {
    return (
      <dd>
        {kindName(licence.kind)} licence, ended {dateText(licence.ended_at)}
        <div className="dn-help">Licensed to {licence.licensee}</div>
      </dd>
    );
  }
  return <dd>{licence.state === "missing" ? "None" : "Can't be used"}</dd>;
}

type Load = { kind: "loading" } | { kind: "error"; message: string } | { kind: "ready"; view: NodeOverview };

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
export function NodeSettings({ api, remove }: { api: Api; remove?: string | undefined }) {
  const toast = useToast();
  const [load, setLoad] = useState<Load>({ kind: "loading" });
  // Through the same native "Open link?" confirm as other links; nothing is sent by Almend.
  const openTeams = async () => {
    try {
      await api.openLink(PLAN_URL);
    } catch (e) {
      toast({ tone: "error", title: `Couldn't open the page. ${errorMessage(e)}` });
    }
  };
  const openLostComputer = async () => {
    try {
      await api.openLink(LOST_COMPUTER_URL);
    } catch (e) {
      toast({ tone: "error", title: `Couldn't open the page. ${errorMessage(e)}` });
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
    try {
      setLoad({ kind: "ready", view: await api.nodeOverview() });
    } catch (e) {
      setLoad({ kind: "error", message: errorMessage(e) });
    }
  }, [api]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  // Opened from a chat's "Remove Work laptop…": the confirmation opens once the list is in.
  const asked = useRef(false);
  useEffect(() => {
    if (remove === undefined || asked.current || load.kind !== "ready") return;
    asked.current = true;
    const d = load.view.devices.find((x) => x.id === remove && !x.this_device);
    if (d !== undefined) setRemoving(d);
  }, [remove, load]);

  if (load.kind === "loading") {
    return (
      <section className="card" aria-busy="true" aria-label="Devices">
        <Skeleton />
        <Skeleton />
      </section>
    );
  }
  if (load.kind === "error") {
    return (
      <InlineMessage tone="error" action={<Button onClick={() => void refresh()}>Retry</Button>}>
        {load.message}
      </InlineMessage>
    );
  }
  const view = load.view;

  const confirmRemove = async () => {
    if (removing === null) return;
    const after = removing.this_device ? "node-this-h" : "node-devices-h";
    setBusy(true);
    setError(null);
    try {
      const next = removing.this_device ? await api.nodeUnpair() : await api.nodeRemoveDevice(removing.id);
      setLoad({ kind: "ready", view: next });
      toast({
        tone: "success",
        title: removing.this_device
          ? "This computer is unpaired. Your data stays here."
          : `${isolate(removing.name)} removed. It can't connect or sync again.`,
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
      setLoad({ kind: "ready", view: await api.nodeSyncNow() });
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
      setLoad({ kind: "ready", view: await api.nodeForget() });
      toast({ tone: "success", title: "This computer forgot the Node. Your data stays here." });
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
        This computer
      </h2>
      <div className="row-main node-device">
        <Laptop {...ICON} aria-hidden="true" />
        <div>
          <span className="row-title">
            <bdi>{view.this_computer}</bdi>
          </span>
          <div className="dn-help">
            {view.paired === null
              ? "This computer is not paired with a Node"
              : unreadable
                ? "This computer is paired with a Node"
                : `This computer is paired with ${isolate(view.paired.name)}`}
          </div>
          {view.paired !== null && !unreadable && <div className="dn-help">{thisDeviceSyncText(view.sync)}</div>}
        </div>
      </div>
    </section>
  );

  if (view.paired === null) {
    return (
      <>
        {thisComputer}
        <section className="card" aria-label="Your Node">
          {view.problem !== null && <InlineMessage tone="warning">{view.problem}</InlineMessage>}
          <EmptyState
            title="No Node paired"
            action={
              <Button ref={pairRef} variant="primary" onClick={() => setJoining(true)}>
                Pair a Node
              </Button>
            }
          >
            A Node is Almend running on a machine you own, such as a home PC, a Mac mini or a
            server. It runs your jobs while this app is closed. It keeps your chats, keys and
            memory on that machine, unencrypted, so it can work while this app is closed. Only
            pair one you control.
          </EmptyState>
        </section>
        <JoinNodeDialog
          api={api}
          open={joining}
          onOpenChange={setJoining}
          returnFocusTo={pairRef}
          onJoined={(next) => {
            setLoad({ kind: "ready", view: next });
            setJoining(false);
            toast({ tone: "success", title: `Paired with ${next.paired?.name ?? "your Node"}.` });
          }}
        />
      </>
    );
  }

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
              {licence?.state === "ended" ? "Licence ended" : "Licence can't be used"}
            </Badge>
          ) : view.online ? (
            <Badge tone="success" icon={<CircleCheck size={12} strokeWidth={1.5} aria-hidden="true" />}>
              Online
            </Badge>
          ) : (
            <Badge tone="warning" icon={<CircleOff size={12} strokeWidth={1.5} aria-hidden="true" />}>
              Offline
            </Badge>
          )}
        </h2>
        {view.problem !== null && (
          <InlineMessage tone="error" action={<Button size="sm" onClick={() => void refresh()}>Retry</Button>}>
            {view.problem}
          </InlineMessage>
        )}
        {!view.online && view.problem === null && (
          <InlineMessage tone="warning" action={<Button size="sm" onClick={() => void refresh()}>Retry</Button>}>
            {paired.last_reached_at === null
              ? "Your Node isn't answering."
              : `Your Node isn't answering. Last reached ${whenText(paired.last_reached_at)}.`}{" "}
            Changes made here are kept and sync when it's back.
          </InlineMessage>
        )}
        {blocked && licence !== undefined && (
          <InlineMessage
            tone="error"
            action={
              <Button size="sm" onClick={() => void openTeams()}>
                See licences
              </Button>
            }
          >
            {licenceStoppedText(licence)}
            <div className="dn-help">
              To add a new licence, run <code>dn node licence add &lt;file&gt;</code> on the Node.
            </div>
          </InlineMessage>
        )}
        {!blocked && view.sync.state === "retrying" && view.sync.error !== null && (
          <InlineMessage tone="warning">{view.sync.error} Trying again soon.</InlineMessage>
        )}
        {!blocked && view.sync.state === "stopped" && held !== undefined && keptFor === held.id && (
          <InlineMessage
            tone="warning"
            action={
              <Button size="sm" disabled={busy} onClick={() => void syncNow()}>
                Sync now
              </Button>
            }
          >
            Sync is paused until {held.name} is updated.
          </InlineMessage>
        )}
        {!blocked && view.sync.state === "stopped" && held !== undefined && keptFor !== held.id && (
          <InlineMessage
            tone="error"
            action={
              <>
                <Button size="sm" variant="primary" disabled={busy} onClick={() => setKeptFor(held.id)}>
                  Keep paired
                </Button>
                {heldDevice !== undefined && (
                  <Button size="sm" disabled={busy} onClick={() => setRemoving(heldDevice)}>
                    Remove {held.name}…
                  </Button>
                )}
                <Button size="sm" disabled={busy} onClick={() => void syncNow()}>
                  Sync now
                </Button>
                <Button size="sm" variant="ghost" disabled={busy} onClick={() => setForgetting(true)}>
                  Forget this Node…
                </Button>
              </>
            }
          >
            Update {held.name}, or remove it, first.
            <div className="dn-help">
              This device keeps message versions, and {held.name} can't show them yet.
            </div>
          </InlineMessage>
        )}
        {!blocked && view.sync.state === "stopped" && held === undefined && (
          <InlineMessage
            tone="error"
            action={
              <Button size="sm" disabled={busy} onClick={() => void syncNow()}>
                Sync now
              </Button>
            }
          >
            {stoppedText(view.sync.error)}
          </InlineMessage>
        )}
        <dl className="node-facts">
          {status !== null && (
            <>
              <dt>Version</dt>
              <dd>{status.version}</dd>
            </>
          )}
          {licence !== undefined && (
            <>
              <dt>Licence</dt>
              <LicenceFact licence={licence} onSeeTeams={() => void openTeams()} />
            </>
          )}
          <dt>Reached through</dt>
          <dd>{paired.address}</dd>
          {status?.reachable_from_outside !== undefined && (
            <>
              <dt>Who can connect</dt>
              <dd>
                {status.reachable_from_outside ? (
                  <>
                    <Badge tone="warning" icon={<Globe size={12} strokeWidth={1.5} aria-hidden="true" />}>
                      Reachable from outside your network
                    </Badge>
                    <div className="dn-help">
                      Anyone who can reach its port can try to connect. Only paired devices get in.
                    </div>
                  </>
                ) : (
                  "Devices on its network"
                )}
              </dd>
            </>
          )}
          {status !== null && (
            <>
              <dt>Secrets kept in</dt>
              <dd>
                {status.secret_store_label}{" "}
                {!status.protected_at_rest && <Badge tone="warning">Unprotected</Badge>}
              </dd>
            </>
          )}
          <dt>Relay</dt>
          <dd>None. Devices sync only when they reach the Node directly.</dd>
          <dt>Phone wake-ups</dt>
          <dd>Off</dd>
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
                Unpair this device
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
                Forget this Node
              </Button>
            )}
          </div>
        )}
        {thisDevice === undefined && !view.online && (
          <p className="dn-help">
            Unpair needs your Node to answer. Until it does, you can forget it here; the Node keeps
            listing this computer until you remove it there.
          </p>
        )}
      </section>

      {!unreadable && (
        <>
          <section className="card" aria-labelledby="node-devices-h">
            <h2 id="node-devices-h" tabIndex={-1}>
              Paired devices
            </h2>
            {others.length === 0 ? (
              <p className="dn-help">
                {view.online
                  ? "No other devices paired yet. Choose Pair a device to add a phone or another computer."
                  : "The device list shows when your Node answers."}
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
                          <Badge>{d.kind === "phone" ? "Phone" : "Desktop"}</Badge>
                          <div className="dn-help">{lastSyncedText(d.last_synced_at)}</div>
                        </div>
                      </div>
                      <div className="row-actions">
                        <DropdownMenu
                          label={`More for ${isolate(d.name)}`}
                          trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
                          entries={[
                            {
                              kind: "item",
                              label: "Remove device",
                              icon: <Trash2 {...ICON} aria-hidden="true" />,
                              danger: true,
                              failure: "Couldn't remove the device",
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
                Lost or broken computer?
              </Button>
            )}
          </section>

          <section className="card" aria-labelledby="node-pair-h">
            <h2 id="node-pair-h">Pair a new device</h2>
            <p className="dn-help">
              {!view.online
                ? "Pairing needs your Node to answer."
                : blocked
                  ? "Pairing is off while the Node's licence can't be used."
                  : "Add a phone or another computer. You confirm the numbers on both devices."}
            </p>
            <div className="node-actions">
              <Button
                ref={pairDeviceRef}
                variant="primary"
                disabled={!view.online || blocked}
                onClick={() => setPairingDevice(true)}
              >
                Pair a device
              </Button>
            </div>
            <p className="dn-help">
              Or run <code>dn node pair</code> on the Node and open its link on the device.
            </p>
          </section>
          <PairDeviceDialog
            api={api}
            open={pairingDevice}
            onOpenChange={setPairingDevice}
            returnFocusTo={pairDeviceRef}
            onPaired={(name) => {
              setPairingDevice(false);
              toast({ tone: "success", title: `${isolate(name)} was added.` });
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
        title={removing?.this_device ? "Unpair this device?" : `Remove ${removing ? isolate(removing.name) : "device"}?`}
        confirmLabel={removing?.this_device ? "Unpair this device" : "Remove device"}
        busy={busy}
        error={error}
        returnFocusTo={afterRemove}
        onConfirm={() => void confirmRemove()}
      >
        <p>
          {removing?.this_device
            ? "This device stops syncing. Your data stays here."
            : "It won't be able to connect or sync again. Its copy of your data stays on it, because it may be offline or lost. If you have it, use Delete all on it first."}
        </p>
      </ConfirmDialog>
      <ConfirmDialog
        open={forgetting}
        onOpenChange={setForgetting}
        title={`Forget ${isolate(paired.name)}?`}
        confirmLabel="Forget this Node"
        busy={busy}
        error={error}
        onConfirm={() => void confirmForget()}
      >
        <p>
          This computer stops syncing with it, and your data stays here. The Node keeps its copy of
          your data, and still lists this computer until you run <code>dn node remove-device</code>{" "}
          on the Node, or remove it from another paired device.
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
    setError("Pairing stopped. Nothing was shared. Start again with a new link.");
  };

  const numbers = step.kind === "numbers" ? step.started.numbers : null;
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        if (!o) close(step.kind !== "link");
      }}
      title={numbers === null ? "Pair a Node" : "Check the numbers"}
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
          <TextField
            label="Pairing link"
            placeholder="almend://pair?…"
            value={link}
            autoFocus
            onChange={(e) => setLink(e.target.value)}
            help={
              <>
                On the Node, run <code>dn node pair</code>. It shows a link that works for 10 minutes.
              </>
            }
          />
          {step.kind === "connecting" && (
            <p className="dn-help" role="status">
              Connecting…
            </p>
          )}
          {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
          <div className="dn-dialog-actions">
            <Button variant="ghost" onClick={() => close(step.kind === "connecting")}>
              Cancel
            </Button>
            <Button
              type="submit"
              variant="primary"
              loading={step.kind === "connecting"}
              disabled={link.trim() === "" || step.kind === "connecting"}
            >
              Connect
            </Button>
          </div>
        </form>
      ) : (
        <div className="dn-dialog-body">
          <p className="pd-numbers" aria-label={numbers.join(", ")} data-testid="check-numbers">
            {numbers.join(" ")}
          </p>
          <p>
            Your Node shows the same numbers. If they match, confirm on the Node. If not, stop:
            someone may be between this device and your Node.
          </p>
          <p className="pd-live" role="status">
            Waiting for you to confirm on the Node…
          </p>
          <div className="dn-dialog-actions">
            <Button variant="ghost" onClick={() => close(true)}>
              Cancel
            </Button>
            <Button onClick={mismatch}>They don't match</Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}
