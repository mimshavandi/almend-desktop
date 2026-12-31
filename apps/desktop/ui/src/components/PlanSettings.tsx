// Settings › Plan (#1486; design: PlanSettings, PlanCheck; ADR-0041): which plan this computer is on,
// what the Pro plan includes, and the ways to start a trial, buy, enter a licence, restore a
// purchase or manage the subscription. Every licence is checked by the Node's own check and
// stored through the Node role; this page only shows what comes back.

import { Clock, ExternalLink, Server, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import type { Api } from "../ipc/commands";
import { errorCode, errorMessage, type NodeLicence, type NodeOverview, type PlanView } from "../ipc/types";
import { Dialog } from "./Dialog";
import { dateText, daysLeft } from "./NodeSettings";
import { Badge, Button, ICON, InlineMessage, Skeleton, TextField } from "./primitives";
import { BUY_OPEN, PLAN_NAME, PLAN_SHORT } from "../plan";
import { PurchaseRefused, PurchaseWait, type Wait } from "./PurchaseWait";
import { useToast } from "./toast";

const DAY = 86_400;
/** A paid licence ends 14 days after the paid period (ADR-0041 §5). */
const GRACE = 14 * DAY;
/** Wait for a payment: ask every 3 seconds for 2 minutes, then only on Check now. */
const POLL_MS = 3_000;
const POLL_FOR_MS = 120_000;
const MAX_LICENCE_BYTES = 64 * 1024;
/** The emailed code's length (ADR-0041 §4.1). */
const CODE_DIGITS = 8;

type Load =
  | { kind: "loading" }
  | { kind: "error"; message: string }
  | { kind: "ready"; view: PlanView; overview: NodeOverview | null };

/** `offline`: a purchase waits and almend.ai can't be reached to check it. */
type Checkout = "idle" | "waiting" | "slow" | "offline" | "done";

/** The licence service's refusals that end a purchase for this Node (ADR-0041 §4.7). */
const REFUSED = new Set(["plan_already_paid", "plan_other_node"]);

/** The checks Plan runs by itself (on open, back from the subscription page): at most once a
 * minute, across the whole app (#2034). Check now isn't limited. */
const AUTO_CHECK_MS = 60_000;
let lastAutoCheck = -Infinity;
/** For tests: forget the last automatic check. */
export function resetPlanAutoCheck() {
  lastAutoCheck = -Infinity;
}

/** The check line under "Your plan" (design: PlanCheck). */
type CheckLine =
  | { kind: "idle" }
  | { kind: "running" }
  | { kind: "same" }
  | { kind: "changed" }
  | { kind: "failed"; text: string };

/** What a check can change: the plan's state as the card shows it. */
function planKey(view: PlanView, overview: NodeOverview | null): string {
  const n = view.node;
  const licence = n.role === "active" ? n.licence : (overview?.status?.licence ?? null);
  const sub = view.subscription;
  return JSON.stringify([
    n.role,
    view.from_service,
    licence,
    sub && [sub.state, sub.renews_at ?? null, sub.ends_at ?? null, sub.grace_until ?? null],
  ]);
}

/** "today at 14:02" or "3 Jan at 09:15". */
function checkedWhen(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return new Date(now).toDateString() === d.toDateString()
    ? `today at ${time}`
    : `${d.toLocaleDateString("en-GB", { day: "numeric", month: "short" })} at ${time}`;
}

const nowSecs = () => Math.floor(Date.now() / 1000);
const shortDate = (s: number) => dateText(s).replace(/ \d{4}$/, "");

/** The Pro plan's features, as the app already names them. */
function Adds({ paused }: { paused: boolean }) {
  const pausedBadge = paused ? (
    <>
      {" "}
      <Badge tone="neutral">Paused</Badge>
    </>
  ) : null;
  return (
    <>
      <h3 className="card-subhead">{PLAN_SHORT} includes</h3>
      <ul className="plan-adds">
        <li>
          <strong>A Node</strong>
          {pausedBadge}
          <div className="dn-help">
            Almend keeps working on a computer you own while this app is closed: background jobs, and approvals that wait
            for you.
          </div>
        </li>
        <li>
          <strong>Sync between your devices</strong>
          {pausedBadge}
          <div className="dn-help">
            Your chats, projects and memory on your phone and your other computers, through your Node.
          </div>
        </li>
      </ul>
    </>
  );
}

function OpensBrowser() {
  return <ExternalLink {...ICON} aria-hidden="true" />;
}

/** Settings › Plan. */
export function PlanSettings({ api }: { api: Api }) {
  const toast = useToast();
  const [load, setLoad] = useState<Load>({ kind: "loading" });
  const [busy, setBusy] = useState(false);
  const [checkout, setCheckout] = useState<Checkout>("idle");
  const [codeDialog, setCodeDialog] = useState<"trial" | "restore" | null>(null);
  const [entering, setEntering] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [announce, setAnnounce] = useState("");
  /** The service's words when it refused a purchase for this Node. */
  const [refused, setRefused] = useState<string | null>(null);
  const pollUntil = useRef(0);
  const [checkLine, setCheckLine] = useState<CheckLine>({ kind: "idle" });
  /** When the plan was last read on this computer, for "Checked on this computer …". */
  const [readAt, setReadAt] = useState(() => Date.now());
  /** Re-renders the check line every half minute, so "just now" doesn't stay. */
  const [, setTick] = useState(0);
  useEffect(() => {
    const t = setInterval(() => setTick((n) => n + 1), 30_000);
    return () => clearInterval(t);
  }, []);
  /** Manage subscription was opened: the next focus checks once. */
  const backFromPage = useRef(false);

  const refresh = useCallback(async () => {
    try {
      const view = await api.planView();
      // A paired device's plan is its Node's: asked of the Node, and missing when it's away.
      const overview = view.node.role === "not_active" ? await api.nodeOverview().catch(() => null) : null;
      setLoad({ kind: "ready", view, overview });
      setReadAt(Date.now());
      return view;
    } catch (e) {
      setLoad({ kind: "error", message: errorMessage(e) });
      return null;
    }
  }, [api]);

  // A check (#2034): a licence bought through Almend asks almend.ai for the newest licence, the
  // withdrawal list and the subscription's state; any other plan is read again here (and a
  // paired device asks its Node). An automatic check shows only a change or a failure.
  const loadRef = useRef(load);
  loadRef.current = load;
  const check = useCallback(
    async (auto: boolean) => {
      const before = loadRef.current;
      if (before.kind !== "ready") return;
      if (!auto) setCheckLine({ kind: "running" });
      try {
        let after: { view: PlanView; overview: NodeOverview | null };
        if (before.view.from_service) {
          const view = await api.planRefresh();
          setLoad((l) => (l.kind === "ready" ? { ...l, view } : l));
          after = { view, overview: before.overview };
        } else {
          const view = await api.planView();
          const overview = view.node.role === "not_active" ? await api.nodeOverview() : null;
          // A paired device's plan is its Node's: with the Node away, nothing was checked.
          if (overview?.paired && !overview.online) throw new Error("your Node didn't answer.");
          setLoad({ kind: "ready", view, overview });
          after = { view, overview };
        }
        setReadAt(Date.now());
        const changed = planKey(before.view, before.overview) !== planKey(after.view, after.overview);
        if (changed) setCheckLine({ kind: "changed" });
        else if (!auto) setCheckLine({ kind: "same" });
        else setCheckLine((c) => (c.kind === "failed" ? { kind: "idle" } : c));
      } catch (e) {
        setCheckLine({
          kind: "failed",
          text:
            errorCode(e) === "plan_unreachable"
              ? "Couldn't reach almend.ai, so your plan stays as it was."
              : `Couldn't check: ${errorMessage(e).replace(/\.$/, "")}. Your plan stays as it was.`,
        });
      }
    },
    [api],
  );

  /** An automatic check, unless one ran in the last minute; returns false when limited. */
  const autoCheck = useCallback(() => {
    if (loadRef.current.kind !== "ready") return true;
    if (Date.now() - lastAutoCheck < AUTO_CHECK_MS) return false;
    lastAutoCheck = Date.now();
    void check(true);
    return true;
  }, [check]);

  useEffect(() => {
    void refresh().then((view) => {
      // A purchase that was waiting when the app quit is asked about once now (#1975).
      if (view?.waiting_for_payment) {
        setCheckout("slow");
        void checkPayment();
      }
    });
    // Once, when the screen opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refresh]);

  // The plan is shown first, then checked once (inside the minute, not at all).
  const openedCheck = useRef(false);
  useEffect(() => {
    if (load.kind !== "ready" || openedCheck.current) return;
    openedCheck.current = true;
    autoCheck();
  }, [load.kind, autoCheck]);

  // Back from the subscription page: check once. Inside the minute, the check waits for it.
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const onFocus = () => {
      if (!backFromPage.current) return;
      backFromPage.current = false;
      if (!autoCheck()) {
        clearTimeout(timer);
        timer = setTimeout(autoCheck, AUTO_CHECK_MS - (Date.now() - lastAutoCheck));
      }
    };
    window.addEventListener("focus", onFocus);
    return () => {
      window.removeEventListener("focus", onFocus);
      clearTimeout(timer);
    };
  }, [autoCheck]);

  const open = async (url: string) => {
    try {
      if (await api.openTrustedLink(url)) toast({ tone: "info", title: "Opened in your browser" });
    } catch (e) {
      toast({ tone: "error", title: `Couldn't open the page. ${errorMessage(e)}` });
    }
  };

  // Asks whether the payment arrived; true when waiting is over (it arrived, or a problem
  // needs the person). One question at a time.
  // The ask in flight, so a second asker waits for its answer instead of guessing.
  const checking = useRef<Promise<boolean> | null>(null);
  const arrived = useCallback(async () => {
    setCheckout("done");
    const view = await refresh();
    const licence = view?.node.role === "active" ? view.node.licence : null;
    setAnnounce(
      licence?.state === "valid" && licence.expires_at !== null
        ? `${PLAN_NAME} is on, until ${dateText(licence.expires_at)}. We emailed your receipt and a copy of your licence.`
        : `${PLAN_NAME} is on. We emailed your receipt and a copy of your licence.`,
    );
  }, [refresh]);

  // What a failed check or stop means for the screen. A purchase the service can't be asked
  // about stays waiting and never offers the checkout again.
  const failed = useCallback(
    async (e: unknown) => {
      const code = errorCode(e);
      if (code === "plan_unreachable") {
        setCheckout("offline");
      } else if (code !== null && REFUSED.has(code)) {
        setRefused(errorMessage(e));
        setCheckout("idle");
      } else {
        setProblem(errorMessage(e));
        setCheckout("slow");
      }
      await refresh();
    },
    [refresh],
  );

  const checkPayment = useCallback((): Promise<boolean> => {
    if (checking.current !== null) return checking.current;
    const ask = (async () => {
      try {
        if (await api.planCheckPayment()) {
          await arrived();
          return true;
        }
      } catch (e) {
        // Not reaching almend.ai for a moment doesn't end the wait; the next ask tries again.
        if (errorCode(e) === "plan_unreachable" && Date.now() < pollUntil.current) return false;
        await failed(e);
        return true;
      } finally {
        checking.current = null;
      }
      return false;
    })();
    checking.current = ask;
    return ask;
  }, [api, arrived, failed]);

  const [notYet, setNotYet] = useState(false);
  const checkNowPayment = async () => {
    setProblem(null);
    if (checkout === "offline") setCheckout("slow");
    // Asked by the person: not reaching almend.ai is said at once, not retried quietly.
    pollUntil.current = 0;
    setNotYet(false);
    setBusy(true);
    try {
      if (!(await checkPayment())) setNotYet(true);
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    if (checkout !== "waiting") return;
    const t = setInterval(() => {
      void checkPayment().then((stop) => {
        if (!stop && Date.now() > pollUntil.current) setCheckout("slow");
      });
    }, POLL_MS);
    return () => clearInterval(t);
  }, [checkout, checkPayment]);

  const buy = async () => {
    setProblem(null);
    setBusy(true);
    try {
      const url = await api.planBuy();
      pollUntil.current = Date.now() + POLL_FOR_MS;
      setCheckout("waiting");
      await open(url);
      await refresh();
    } catch (e) {
      const code = errorCode(e);
      if (code !== null && REFUSED.has(code)) setRefused(errorMessage(e));
      else setProblem(errorMessage(e));
      // Refused because a purchase is already kept (another window): show it.
      await refresh();
    } finally {
      setBusy(false);
    }
  };

  // Stop waiting asks once more first: a paid purchase's licence is collected instead.
  const cancelCheckout = async () => {
    setProblem(null);
    setBusy(true);
    pollUntil.current = 0;
    try {
      // An ask already in flight finishes first; if it brought the licence, there's nothing to stop.
      if (checking.current !== null && (await checking.current)) return;
      if (await api.planCancelPayment()) {
        await arrived();
      } else {
        setCheckout("idle");
        await refresh();
      }
    } catch (e) {
      await failed(e);
    } finally {
      setBusy(false);
    }
  };

  const manage = async () => {
    setProblem(null);
    try {
      await api.planOpenSubscriptionPage();
      backFromPage.current = true;
      toast({ tone: "info", title: "Opened in your browser" });
    } catch (e) {
      setProblem(errorMessage(e));
    }
  };

  const checkNow = async () => {
    setProblem(null);
    setBusy(true);
    try {
      await check(false);
    } finally {
      setBusy(false);
    }
  };

  // A refused purchase's Check now asks the licence service, whatever this computer holds.
  const refreshFromService = async () => {
    setProblem(null);
    setBusy(true);
    try {
      const view = await api.planRefresh();
      setLoad((l) => (l.kind === "ready" ? { ...l, view } : l));
    } catch (e) {
      setProblem(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  if (load.kind === "loading") {
    return (
      <section className="card" aria-busy="true" aria-label="Your plan">
        <Skeleton width="40%" />
        <Skeleton kind="block" />
      </section>
    );
  }
  if (load.kind === "error") {
    return (
      <section className="card" aria-labelledby="plan-h">
        <h2 id="plan-h">Your plan</h2>
        <InlineMessage tone="error" action={<Button size="sm" onClick={() => void refresh()}>Retry</Button>}>
          Couldn't read your plan: {load.message} Everything on this computer keeps working.
        </InlineMessage>
      </section>
    );
  }

  const { view, overview } = load;
  const getPlan = (label = `Upgrade to ${PLAN_SHORT}`, primary = true) =>
    BUY_OPEN && (
      <Button
        variant={primary ? "primary" : "secondary"}
        icon={<OpensBrowser />}
        loading={busy}
        disabled={busy || checkout === "waiting" || view.waiting_for_payment}
        aria-label={`${label}, opens your browser`}
        onClick={() => void buy()}
      >
        {label}
      </Button>
    );
  const enter = (
    <Button variant="ghost" onClick={() => setEntering(true)}>
      Enter a licence
    </Button>
  );
  const restore = (
    <Button variant="ghost" onClick={() => setCodeDialog("restore")}>
      Restore a purchase
    </Button>
  );
  const manageButton = (primary: boolean) => (
    <Button
      variant={primary ? "primary" : "secondary"}
      icon={<OpensBrowser />}
      aria-label="Manage subscription, opens your browser"
      onClick={() => void manage()}
    >
      Manage subscription
    </Button>
  );

  const wait: Wait | null =
    checkout === "waiting" ? "waiting" : view.waiting_for_payment && (checkout === "slow" || checkout === "offline") ? checkout : null;

  const body = planBody({ view, overview, getPlan, enter, restore, manageButton, checkNow, busy, setCodeDialog });

  return (
    <section className="card plan-card" aria-labelledby="plan-h">
      <h2 id="plan-h">
        Your plan {body.badge}
      </h2>
      <div role="status" className="dn-visually-hidden">
        {checkout === "done" ? "" : announce}
      </div>
      {wait !== null && (
        <PurchaseWait
          wait={wait}
          notYet={notYet}
          busy={busy}
          onCheck={() => void checkNowPayment()}
          onStop={() => void cancelCheckout()}
        />
      )}
      {refused !== null && (
        <PurchaseRefused
          message={refused}
          busy={busy}
          onCheck={() => void refreshFromService()}
          onRestore={() => setCodeDialog("restore")}
          onClose={() => setRefused(null)}
        />
      )}
      {checkout === "done" && announce !== "" && <InlineMessage tone="success">{announce}</InlineMessage>}
      {problem !== null && (
        <InlineMessage tone="error" action={<Button size="sm" onClick={() => setProblem(null)}>Close</Button>}>
          {problem}
        </InlineMessage>
      )}
      {body.content}
      <div className="plan-check">
        <span role="status">
          {checkLineText(checkLine, view, readAt)}
        </span>
        {/* One Check now per screen: a waiting or refused purchase, or the warning, has its own. */}
        {!body.ownCheck && wait === null && refused === null && (
          <Button
            size="sm"
            loading={checkLine.kind === "running"}
            icon={<RefreshCw {...ICON} aria-hidden="true" />}
            onClick={() => void checkNow()}
          >
            Check now
          </Button>
        )}
      </div>
      {body.actions !== null && <div className="plan-actions">{body.actions}</div>}
      {codeDialog !== null && (
        <CodeDialog
          key={codeDialog}
          api={api}
          mode={codeDialog}
          onClose={() => setCodeDialog(null)}
          onDone={(next, message) => {
            setCodeDialog(null);
            setLoad((l) => (l.kind === "ready" ? { ...l, view: next } : l));
            setAnnounce(message);
            setCheckout("done");
          }}
          onRestore={() => setCodeDialog("restore")}
        />
      )}
      {entering && (
        <EnterLicenceDialog
          api={api}
          onClose={() => setEntering(false)}
          onDone={(next) => {
            setEntering(false);
            setLoad((l) => (l.kind === "ready" ? { ...l, view: next } : l));
          }}
        />
      )}
    </section>
  );
}

/** The check line's words (design: PlanCheck). */
function checkLineText(line: CheckLine, view: PlanView, readAt: number): ReactNode {
  const sub = view.subscription;
  const checked =
    view.from_service && sub !== null
      ? `Checked ${checkedWhen(sub.checked_at * 1000)}`
      : Date.now() - readAt < 60_000
        ? "Checked on this computer just now"
        : `Checked on this computer ${checkedWhen(readAt)}`;
  switch (line.kind) {
    case "running":
      return "Checking…";
    case "same":
      return (
        <>
          <strong>Up to date.</strong> {checked}.
        </>
      );
    case "changed":
      return <strong>Your plan changed.</strong>;
    case "failed":
      return `${line.text}${view.from_service && sub !== null ? ` Checked ${checkedWhen(sub.checked_at * 1000)}.` : ""}`;
    case "idle":
      return checked;
  }
}

interface BodyArgs {
  view: PlanView;
  overview: NodeOverview | null;
  getPlan: (label?: string, primary?: boolean) => ReactNode;
  enter: ReactNode;
  restore: ReactNode;
  manageButton: (primary: boolean) => ReactNode;
  checkNow: () => Promise<void>;
  busy: boolean;
  setCodeDialog: (m: "trial" | "restore") => void;
}

/** The badge, the content and the actions for each state of the design. */
/** `ownCheck`: the card's warning has its own Check now, so the check line shows only its text. */
function planBody(a: BodyArgs): { badge: ReactNode; content: ReactNode; actions: ReactNode; ownCheck?: boolean } {
  const { view, overview } = a;
  const free = <Badge tone="neutral">Free</Badge>;
  const meshBadge = <Badge tone="success">{PLAN_NAME}</Badge>;

  if (view.node.role === "not_active") {
    if (overview?.paired) {
      // State 16: the plan lives on the Node (ADR-0025).
      const licence = overview.status?.licence;
      return {
        badge: <Badge tone="neutral" icon={<Server size={12} strokeWidth={1.5} aria-hidden="true" />}>The Node's</Badge>,
        content: (
          <p>
            {!overview.online || licence === undefined
              ? "Your plan shows when your Node answers."
              : throughNode(overview.paired.name, licence)}
            <span className="dn-help"> Your plan is kept on your Node; manage it there.</span>
          </p>
        ),
        actions: null,
      };
    }
    // State 1: Free.
    return {
      badge: free,
      content: (
        <>
          <p className="pl-lead">The whole Almend app on this computer, free, with nothing switched off.</p>
          <Adds paused={false} />
          <p className="dn-help">No card needed for the trial. One trial per email.</p>
        </>
      ),
      actions: (
        <>
          <Button variant="primary" onClick={() => a.setCodeDialog("trial")}>
            Start 14-day trial
          </Button>
          {a.getPlan(undefined, false)}
          {a.enter}
          {a.restore}
        </>
      ),
    };
  }

  const licence = view.node.licence;
  if (licence.state === "valid" && licence.kind === "trial" && licence.expires_at !== null) {
    // States 5 and 6.
    const left = daysLeft(licence.expires_at);
    return {
      badge:
        left <= 3 ? (
          <Badge tone="warning" icon={<Clock size={12} strokeWidth={1.5} aria-hidden="true" />}>
            {left <= 1 ? "Trial ends today" : `Trial ends in ${left} days`}
          </Badge>
        ) : (
          <Badge tone="accent">Trial</Badge>
        ),
      content: (
        <>
          <p className="pl-lead">
            {PLAN_SHORT} trial, {left} {left === 1 ? "day" : "days"} left.
          </p>
          <dl className="plan-facts">
            <dt>Ends</dt>
            <dd>
              {dateText(licence.expires_at)}
              <div className="dn-help">After that, Almend goes back to Free. Nothing is deleted.</div>
            </dd>
            <dt>Email</dt>
            <dd>
              <bdi>{licence.licensee}</bdi>
            </dd>
          </dl>
          <Adds paused={false} />
        </>
      ),
      actions: (
        <>
          {a.getPlan()}
          {a.enter}
          {a.restore}
        </>
      ),
    };
  }
  if (licence.state === "valid") {
    // States 11, 12, 13.
    const sub = view.subscription;
    const end = licence.expires_at;
    const now = nowSecs();
    let warning: ReactNode = null;
    let ownCheck = false;
    if (sub?.state === "past_due") {
      warning = (
        <InlineMessage tone="warning" action={a.manageButton(false)}>
          Your last payment didn't go through, and it will be tried again. {PLAN_NAME} keeps working until{" "}
          {dateText(sub.grace_until ?? end ?? now)}. You can change how you pay in Manage subscription.
        </InlineMessage>
      );
    } else if (view.from_service && end !== null && sub?.state !== "cancelled" && now > end - GRACE) {
      ownCheck = true;
      warning = (
        <InlineMessage
          tone="warning"
          action={
            <Button size="sm" loading={a.busy} icon={<RefreshCw {...ICON} aria-hidden="true" />} onClick={() => void a.checkNow()}>
              Check now
            </Button>
          }
        >
          Couldn't check your renewal
          {sub !== null ? `: Almend hasn't reached almend.ai since ${shortDate(sub.checked_at)}` : ""}. {PLAN_NAME} keeps
          working until {dateText(end)}. Connect to the internet once before then.
        </InlineMessage>
      );
    }
    // A missing date falls back to the licence's end, never to today (#2034).
    const endsAt = sub?.ends_at ?? end;
    const renewal =
      (sub?.state === "cancelled" || sub?.state === "ended") && endsAt !== null ? (
        <>
          <dt>Renewal</dt>
          <dd>
            Ends on {dateText(endsAt)}, won't renew
            <div className="dn-help">
              After that, Almend goes back to Free. Nothing is deleted. To keep {PLAN_SHORT}, turn renewal back on in
              Manage subscription.
            </div>
          </dd>
        </>
      ) : sub?.state === "active" && sub.renews_at !== undefined ? (
        <>
          <dt>Renewal</dt>
          <dd>Renews on {dateText(sub.renews_at)}</dd>
        </>
      ) : end !== null ? (
        <>
          <dt>Until</dt>
          <dd>{dateText(end)}</dd>
        </>
      ) : null;
    return {
      badge: meshBadge,
      ownCheck,
      content: (
        <>
          {warning}
          <dl className="plan-facts">
            {renewal}
            <dt>Licensed to</dt>
            <dd>
              <bdi>{licence.licensee}</bdi>
            </dd>
            <dt>Licence</dt>
            <dd>Kept on this computer, your Node. Checked here; nothing is sent to check it.</dd>
          </dl>
        </>
      ),
      actions: view.from_service ? (
        <>
          {a.manageButton(sub?.state === "cancelled" || sub?.state === "ended")}
          {a.enter}
        </>
      ) : (
        a.enter
      ),
    };
  }
  if (licence.state === "ended") {
    // States 8 (trial) and 14 (paid).
    const trial = licence.kind === "trial";
    return {
      badge: free,
      content: (
        <>
          <InlineMessage tone="info">
            {trial
              ? `Your trial ended on ${dateText(licence.ended_at)}.`
              : `${PLAN_NAME} ended on ${dateText(licence.ended_at)}.`}{" "}
            Your Node and sync are paused. Nothing was deleted, and everything picks up where it stopped when you{" "}
            {BUY_OPEN ? `get ${PLAN_NAME}` : "enter a licence or restore a purchase"}.
          </InlineMessage>
          <Adds paused />
        </>
      ),
      actions: (
        <>
          {a.getPlan(trial ? `Upgrade to ${PLAN_SHORT}` : `Renew ${PLAN_SHORT}`)}
          {a.enter}
          {a.restore}
        </>
      ),
    };
  }
  // State 15: no licence, or one that can't be used.
  const clock = licence.state === "unusable" && /clock|date and time/i.test(licence.reason);
  return {
    badge: free,
    content: (
      <>
        <InlineMessage tone="error">
          {licence.state === "missing"
            ? "Your Node has no licence."
            : `The licence can't be used: ${licence.reason}.`}{" "}
          Your Node and sync are paused. Nothing was deleted.
        </InlineMessage>
        <Adds paused />
      </>
    ),
    actions: clock ? null : (
      <>
        {a.restore}
        {a.enter}
      </>
    ),
  };
}

function throughNode(name: string, licence: NodeLicence): string {
  if (licence.state === "valid") {
    return licence.expires_at === null
      ? `Through your Node, ${name}.`
      : `Through your Node, ${name}, until ${dateText(licence.expires_at)}.`;
  }
  if (licence.state === "ended") return `Your Node's licence ended on ${dateText(licence.ended_at)}. Its sync is paused.`;
  return "Your Node has no licence it can use. Its sync is paused.";
}

const EMAIL = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

/** Start the trial, or restore a purchase: an email, then the emailed 8-digit code. */
function CodeDialog({
  api,
  mode,
  onClose,
  onDone,
  onRestore,
}: {
  api: Api;
  mode: "trial" | "restore";
  onClose: () => void;
  onDone: (view: PlanView, message: string) => void;
  onRestore: () => void;
}) {
  const [step, setStep] = useState<"email" | "code">("email");
  const [email, setEmail] = useState("");
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [fieldError, setFieldError] = useState<string | null>(null);
  const [error, setError] = useState<{ code: string | null; message: string } | null>(null);
  const [resendAt, setResendAt] = useState(0);
  const [, tick] = useState(0);
  const codeRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (step !== "code") return;
    codeRef.current?.focus();
    const t = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(t);
  }, [step]);

  const send = async () => {
    if (!EMAIL.test(email.trim())) {
      setFieldError("Enter an email address, like jo@example.com.");
      return;
    }
    setFieldError(null);
    setError(null);
    setBusy(true);
    try {
      await api.planSendCode(email.trim(), mode === "restore");
      setStep("code");
      setCode("");
      setResendAt(Date.now() + 60_000);
    } catch (e) {
      setError({ code: errorCode(e), message: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };

  const finish = async () => {
    setError(null);
    setBusy(true);
    try {
      if (mode === "trial") {
        const view = await api.planStartTrial(email.trim(), code.trim());
        onDone(view, `Your ${PLAN_SHORT} trial started.`);
      } else {
        const view = await api.planRestore(email.trim(), code.trim());
        const l = view.node.role === "active" ? view.node.licence : null;
        const until = l?.state === "valid" && l.expires_at !== null ? `, until ${dateText(l.expires_at)}` : "";
        onDone(view, `Found ${PLAN_NAME} for ${email.trim()}${until}. It's on for this computer now.`);
      }
    } catch (e) {
      setError({ code: errorCode(e), message: errorMessage(e) });
    } finally {
      setBusy(false);
    }
  };

  const wait = Math.max(0, Math.ceil((resendAt - Date.now()) / 1000));
  const errorBox =
    error === null ? null : error.code === "plan_already_had_trial" ? (
      <InlineMessage
        tone="error"
        action={
          <Button size="sm" onClick={onRestore}>
            Restore a purchase
          </Button>
        }
      >
        This email has already had a trial. To keep using {PLAN_NAME}, get it on almend.ai. Already bought it? Restore
        your purchase.
      </InlineMessage>
    ) : error.code === "plan_no_purchase" ? (
      <InlineMessage tone="error">
        No purchase found for <bdi>{email.trim()}</bdi>. Check that it's the email you paid with, or write to
        hello@almend.ai.
      </InlineMessage>
    ) : error.code === "plan_code_expired" ? (
      <InlineMessage
        tone="error"
        action={
          <Button size="sm" onClick={() => void send()}>
            Send a new code
          </Button>
        }
      >
        This code expired.
      </InlineMessage>
    ) : (
      <InlineMessage tone="error">{error.message}</InlineMessage>
    );

  const title =
    step === "code" ? "Check your email" : mode === "trial" ? "Start your 14-day trial" : "Restore a purchase";
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={title} size="medium" testId="plan-code-dialog">
      {step === "email" ? (
        <>
          <p>
            {mode === "trial"
              ? `${PLAN_NAME} turns on right away and ends by itself after 14 days. No card, nothing to cancel.`
              : "Enter the email you paid with. We send a code to check it's yours."}
          </p>
          <TextField
            label="Email"
            type="email"
            autoComplete="email"
            autoFocus
            value={email}
            error={fieldError}
            help="We send an 8-digit code to check it. It's used for your trial and receipts, never for marketing."
            onChange={(e) => setEmail(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && void send()}
          />
          {errorBox}
          <div className="dn-dialog-actions">
            <Button onClick={onClose}>Cancel</Button>
            <Button variant="primary" loading={busy} disabled={busy} onClick={() => void send()}>
              Send code
            </Button>
          </div>
        </>
      ) : (
        <>
          <p>
            Enter the 8-digit code we sent to <bdi>{email.trim()}</bdi>. It works for 15 minutes.
          </p>
          <TextField
            ref={codeRef}
            label="Code"
            inputMode="numeric"
            autoComplete="one-time-code"
            dir="ltr"
            maxLength={CODE_DIGITS}
            value={code}
            help="Not there? Check your spam folder."
            onChange={(e) => setCode(e.target.value.replace(/\D/g, ""))}
            onKeyDown={(e) => e.key === "Enter" && code.length === CODE_DIGITS && void finish()}
          />
          <div className="plan-code-links">
            <Button variant="ghost" size="sm" disabled={wait > 0 || busy} onClick={() => void send()}>
              {wait > 0 ? `Send again in ${wait} s` : "Send again"}
            </Button>
            <Button variant="ghost" size="sm" onClick={() => setStep("email")}>
              Use another email
            </Button>
          </div>
          {errorBox}
          <div className="dn-dialog-actions">
            <Button onClick={() => setStep("email")}>Back</Button>
            <Button variant="primary" loading={busy} disabled={busy || code.length !== CODE_DIGITS} onClick={() => void finish()}>
              {mode === "trial" ? "Start trial" : "Restore"}
            </Button>
          </div>
        </>
      )}
    </Dialog>
  );
}

/** Enter a licence: paste its text or open its file. Checked before anything is stored. */
function EnterLicenceDialog({
  api,
  onClose,
  onDone,
}: {
  api: Api;
  onClose: () => void;
  onDone: (view: PlanView) => void;
}) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fileRef = useRef<HTMLInputElement>(null);

  const openFile = async (file: File | undefined) => {
    if (file === undefined) return;
    if (file.size > MAX_LICENCE_BYTES) {
      setError("That file is too large to be a licence (at most 64 KB).");
      return;
    }
    setError(null);
    setText(await file.text());
  };

  const add = async () => {
    setError(null);
    setBusy(true);
    try {
      onDone(await api.planEnterLicence(text));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="Enter a licence" size="medium" testId="plan-enter-dialog">
      <p>Paste the licence you got by email, or open its file. It's checked on this computer before anything is kept.</p>
      <label className="dn-field">
        <span>Licence</span>
        <textarea
          className="plan-licence-text"
          rows={6}
          spellCheck={false}
          dir="ltr"
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
      </label>
      <Button variant="ghost" size="sm" className="plan-file" onClick={() => fileRef.current?.click()}>
        Open file…
      </Button>
      <input
        ref={fileRef}
        type="file"
        accept=".json,application/json"
        hidden
        aria-label="Licence file"
        onChange={(e) => void openFile(e.target.files?.[0])}
      />
      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
      <div className="dn-dialog-actions">
        <Button onClick={onClose}>Cancel</Button>
        <Button variant="primary" loading={busy} disabled={busy || text.trim() === ""} onClick={() => void add()}>
          Add licence
        </Button>
      </div>
    </Dialog>
  );
}

/** The end-of-trial reminder (design PlanSettings): a Toast at most twice per trial, once in
 * its last 3 days and once after it ended, never again once shown. Asked once at start,
 * after any answer being written has finished. */
export function usePlanReminder(api: Api, openPlan: () => void, answering: boolean) {
  const toast = useToast();
  const asked = useRef(false);
  useEffect(() => {
    // Never while an answer is being written: it waits for the answer to finish.
    if (answering || asked.current) return;
    asked.current = true;
    void api
      .planView()
      .then((view) => {
        if (view.node.role !== "active") return;
        const l = view.node.licence;
        if ((l.state !== "valid" && l.state !== "ended") || l.kind !== "trial") return;
        const end = l.state === "valid" ? l.expires_at : l.state === "ended" ? l.ended_at : null;
        if (end === null) return;
        const ended = l.state === "ended";
        if (!ended && end - nowSecs() > 3 * DAY) return;
        const key = `${end}:${ended ? "ended" : "ending"}`;
        if (view.reminders_shown.includes(key)) return;
        void api.planReminderShown(key).catch((e: unknown) =>
          toast({ tone: "error", title: `Couldn't note that this reminder was shown, so it may show again. ${errorMessage(e)}` }),
        );
        toast({
          tone: "info",
          duration: Infinity,
          title: ended
            ? "Your trial has ended. Your Node and sync are paused. Nothing was deleted."
            : BUY_OPEN
              ? `Your trial ends on ${shortDate(end)}. Upgrade to ${PLAN_SHORT} to keep your Node and sync running. Nothing is deleted either way.`
              : `Your trial ends on ${shortDate(end)}. Your Node and sync pause then. Nothing is deleted.`,
          ...(BUY_OPEN && { action: { label: `Upgrade to ${PLAN_SHORT}`, onAction: openPlan } }),
        });
      })
      // A plan that can't be read shows its error on the Plan screen; the reminder waits
      // for the next start.
      .catch(() => {});
  }, [api, openPlan, toast, answering]);
}
