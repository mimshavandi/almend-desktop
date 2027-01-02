import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type RefObject } from "react";
import type { Api } from "../ipc/commands";
import { errorCode, errorMessage, type PairOffer, type PairProgress } from "../ipc/types";
import { useT, type T } from "../messages/useT";
import { Coded, COMMAND_HERE, NAME_HERE, Titled } from "./Coded";
import { Dialog } from "./Dialog";
import { isolate } from "./isolate";
import { Button, InlineMessage } from "./primitives";
import { useToast } from "./toast";

/** How often the Node is asked where the pairing stands. */
const POLL_MS = 1500;

/** "9:05", or "0:42". */
export function timeLeftText(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** The command a Node with no app pairs a device with. */
const PAIR_COMMAND = "dn node pair";

type Code =
  | { kind: "making" }
  | { kind: "error"; message: string; code: string | null }
  | { kind: "offer"; offer: PairOffer }
  | { kind: "numbers"; offer: PairOffer; name: string; device: string; numbers: string; attempt: string }
  | { kind: "ended"; message: string };

/** The code as an image: black on white with a quiet zone in both themes, which a scanner needs (so no theme tokens). */
function QrCode({ rows, label }: { rows: string[]; label: string }) {
  const size = rows.length;
  const quiet = 4;
  const dark: string[] = [];
  rows.forEach((row, y) => {
    for (let x = 0; x < row.length; x++) {
      if (row.charAt(x) === "1") dark.push(`M${x + quiet} ${y + quiet}h1v1h-1z`);
    }
  });
  const side = size + quiet * 2;
  return (
    <svg
      className="pd-qr"
      role="img"
      aria-label={label}
      viewBox={`0 0 ${side} ${side}`}
      width={200}
      height={200}
      shapeRendering="crispEdges"
    >
      <rect width={side} height={side} fill="white" />
      <path d={dark.join("")} fill="black" />
    </svg>
  );
}

/**
 * Settings › Devices › Pair a device (design: Devices page, "Pair a device"): this computer
 * asks its Node for a code, shows it for a phone (a QR code) or another computer (a link),
 * then shows the check numbers the new device shows too, and sends the person's answer.
 * The code is the Node's: closing the dialog, or Esc, closes it there. The link is a live
 * one-time secret, so on the phone path it stays hidden until asked for and has no Copy.
 */
export function PairDeviceDialog({
  api,
  open,
  onOpenChange,
  returnFocusTo,
  onPaired,
}: {
  api: Api;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  returnFocusTo?: RefObject<HTMLElement | null>;
  onPaired: (name: string) => void;
}) {
  const toast = useToast();
  const t = useT("devices");
  const [device, setDevice] = useState<"phone" | "computer">("phone");
  const [code, setCode] = useState<Code>({ kind: "making" });
  const [showLink, setShowLink] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const [announce, setAnnounce] = useState("");
  const [answering, setAnswering] = useState(false);
  const live = useRef(0);
  const opened = useRef(false);
  const stepRef = useRef<HTMLHeadingElement>(null);
  // The status line: where focus goes when the person asks for a code again, because the
  // button they pressed is gone by then.
  const statusRef = useRef<HTMLParagraphElement>(null);
  const refocus = useRef(false);
  const againRef = useRef<HTMLButtonElement>(null);
  const radioName = useId();
  const onPairedRef = useRef(onPaired);
  onPairedRef.current = onPaired;

  const make = useCallback(async () => {
    const token = ++live.current;
    setCode({ kind: "making" });
    setShowLink(false);
    setAnnounce("");
    opened.current = true;
    try {
      const offer = await api.nodePairStart();
      if (token !== live.current) {
        void api.nodePairCancel().catch(() => undefined);
        return;
      }
      setNow(Date.now());
      setCode({ kind: "offer", offer });
    } catch (e) {
      if (token !== live.current) return;
      setCode({ kind: "error", message: errorMessage(e), code: errorCode(e) });
    }
  }, [api]);

  // A code is made when the dialog opens, and closed on the Node when it closes.
  useEffect(() => {
    if (open) {
      setDevice("phone");
      void make();
      return () => {
        live.current += 1;
        if (opened.current) {
          opened.current = false;
          void api.nodePairCancel().catch(() => undefined);
        }
      };
    }
    return undefined;
  }, [open, make, api]);

  const offer = code.kind === "offer" || code.kind === "numbers" ? code.offer : null;
  const active = code.kind === "offer" || code.kind === "numbers";

  // Where the Node says the pairing stands.
  useEffect(() => {
    if (!open || !active) return;
    const token = live.current;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const look = async () => {
      try {
        const p: PairProgress = await api.nodePairProgress();
        if (token !== live.current) return;
        if (p.state === "paired") {
          // Seen here before the answer call came back (or when it failed): the same end.
          live.current += 1;
          opened.current = false;
          onPairedRef.current(p.name);
          return;
        }
        setCode((current) => next(current, p, t));
      } catch (e) {
        if (token !== live.current) return;
        setCode({ kind: "ended", message: t("pair-lost-node", { reason: errorMessage(e) }) });
        return;
      }
      timer = setTimeout(() => void look(), POLL_MS);
    };
    timer = setTimeout(() => void look(), POLL_MS);
    return () => {
      if (timer !== undefined) clearTimeout(timer);
    };
  }, [open, active, api, t]);

  // The time left, once a second while a code is shown.
  useEffect(() => {
    if (!open || offer === null) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [open, offer]);

  const left = offer === null ? 0 : offer.expires_at - now / 1000;
  // Polite announcements at one minute left and at the end, not every second.
  useEffect(() => {
    if (code.kind !== "offer") return;
    if (left <= 0) {
      setCode({ kind: "ended", message: t("pair-expired") });
      setAnnounce(t("pair-expired"));
    } else if (left <= 60 && left > 59) {
      setAnnounce(t("pair-one-minute-left"));
    }
  }, [left, code.kind, t]);

  // On a new step, focus its heading; never a button that answers.
  useEffect(() => {
    if (code.kind === "numbers") stepRef.current?.focus();
  }, [code.kind]);

  // After "Try again" or "Show a new code" the button is gone: focus follows to the status
  // line, which stays on screen from "Making a code…" through "Waiting for your device to
  // connect…", or to the new button if it fails again. Focused again on reaching "Waiting":
  // anything that took focus while the code was being made (#1327) doesn't keep it. A layout
  // effect, so focus is in place when the button is drawn and not left for later (#1573).
  useLayoutEffect(() => {
    if (!refocus.current) return;
    if (code.kind === "making") return statusRef.current?.focus();
    refocus.current = false;
    if (code.kind === "offer") statusRef.current?.focus();
    else if (code.kind === "error" || code.kind === "ended") againRef.current?.focus();
  }, [code.kind]);

  const again = () => {
    refocus.current = true;
    void make();
  };

  const answer = async (accepted: boolean, shown: { attempt: string; numbers: string }) => {
    const token = live.current;
    setAnswering(true);
    try {
      const p = await api.nodePairAnswer(accepted, shown.attempt, shown.numbers);
      if (token !== live.current) return;
      if (p.state === "paired") {
        opened.current = false;
        onPaired(p.name);
        return;
      }
      setCode((current) => next(current, p, t));
    } catch (e) {
      if (token !== live.current) return;
      setCode({ kind: "ended", message: errorMessage(e) });
    } finally {
      setAnswering(false);
    }
  };

  const copy = async () => {
    if (offer === null) return;
    try {
      await navigator.clipboard.writeText(offer.link);
      toast({ tone: "success", title: t("pair-link-copied") });
    } catch (e) {
      toast({ tone: "error", title: t("pair-link-copy-failed", { reason: errorMessage(e) }) });
    }
  };

  const numbers = code.kind === "numbers" ? code : null;
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={numbers === null ? t("pair-title") : t("pair-check-title")}
      size="medium"
      testId="pair-device-dialog"
      {...(returnFocusTo !== undefined ? { returnFocusTo } : {})}
    >
      <div className="dn-dialog-body">
        <p className="pd-sr" role="status" aria-live="polite">
          {announce}
        </p>
        {numbers !== null ? (
          <>
            <h3 ref={stepRef} tabIndex={-1} className="pd-step">
              <Titled text={t("pair-wants-to-join", { name: NAME_HERE })} name={numbers.name} />
            </h3>
            <div role="group" aria-label={t("pair-numbers-label")}>
              <p className="pd-numbers" aria-hidden="true" data-testid="check-numbers" dir="ltr">
                {numbers.numbers}
              </p>
              {/* Read digit by digit, in the groups they are shown in. */}
              <span className="pd-sr">
                {numbers.numbers
                  .split(" ")
                  .map((group) => group.split("").join(" "))
                  .join(", ")}
              </span>
            </div>
            <p>{t("pair-check-instructions", { device: deviceKind(numbers.device) })}</p>
            <div className="dn-dialog-actions">
              <Button disabled={answering} onClick={() => void answer(false, numbers)}>
                {t("pair-no-match")}
              </Button>
              <Button variant="primary" disabled={answering} onClick={() => void answer(true, numbers)}>
                {t("pair-match")}
              </Button>
            </div>
          </>
        ) : (
          <>
            <fieldset className="dn-field pd-choice">
              <legend>{t("pair-choose-device")}</legend>
              {(
                [
                  ["phone", t("pair-device-phone")],
                  ["computer", t("pair-device-computer")],
                ] as const
              ).map(([value, label]) => (
                <label key={value}>
                  <input
                    type="radio"
                    name={radioName}
                    checked={device === value}
                    autoFocus={value === "phone"}
                    onChange={() => {
                      setDevice(value);
                      setShowLink(false);
                    }}
                  />{" "}
                  {label}
                </label>
              ))}
            </fieldset>

            {code.kind === "error" && (
              <InlineMessage
                tone="error"
                action={
                  code.code === "node_pair_licence" ||
                  code.code === "node_pair_full" ||
                  code.code === "node_pair_kind" ||
                  code.code === "node_version" ? undefined : (
                    <Button ref={againRef} size="sm" onClick={again}>
                      {t("pair-try-again")}
                    </Button>
                  )
                }
              >
                {code.code === "node_pair_busy" ||
                code.code === "node_pair_licence" ||
                code.code === "node_pair_full" ||
                code.code === "node_pair_kind" ||
                code.code === "node_version"
                  ? code.message
                  : t("pair-make-failed", { reason: code.message })}
              </InlineMessage>
            )}
            {code.kind === "ended" && (
              <InlineMessage
                tone="warning"
                action={
                  <Button ref={againRef} size="sm" onClick={again}>
                    {t("pair-new-code")}
                  </Button>
                }
              >
                {code.message}
              </InlineMessage>
            )}
            {code.kind === "offer" && device === "phone" && (
              <>
                <div className="pd-qr-wrap">
                  <QrCode
                    rows={code.offer.qr}
                    label={t("pair-qr-label")}
                  />
                </div>
                <p>{t("pair-phone-instructions")}</p>
                <p className="dn-help">{t("pair-phone-expiry", { time: timeLeftText(left) })}</p>
                {showLink ? (
                  <p className="pd-link" data-testid="pair-link">
                    {code.offer.link}
                  </p>
                ) : (
                  <div>
                    <Button variant="ghost" size="sm" onClick={() => setShowLink(true)}>
                      {t("pair-show-link")}
                    </Button>
                  </div>
                )}
              </>
            )}
            {code.kind === "offer" && device === "computer" && (
              <>
                <p className="pd-link" data-testid="pair-link">
                  {code.offer.link}
                </p>
                <div>
                  <Button size="sm" onClick={() => void copy()}>
                    {t("pair-copy-link")}
                  </Button>
                </div>
                <p>{t("pair-computer-instructions")}</p>
                <p className="dn-help">
                  <Coded
                    text={t("pair-computer-expiry", { command: COMMAND_HERE, time: timeLeftText(left) })}
                    command={PAIR_COMMAND}
                  />
                </p>
              </>
            )}
            <p ref={statusRef} tabIndex={-1} className="pd-live" role="status">
              {code.kind === "making" ? t("pair-making") : code.kind === "offer" ? t("pair-waiting") : ""}
            </p>
          </>
        )}
        {numbers === null && (
          <div className="dn-dialog-actions">
            <Button variant="ghost" onClick={() => onOpenChange(false)}>
              {t("pair-cancel")}
            </Button>
          </div>
        )}
      </div>
    </Dialog>
  );
}

/** What the joining device is, for the sentence that asks the person to compare the numbers. */
function deviceKind(kind: string): "phone" | "node" | "computer" {
  return kind === "phone" ? "phone" : kind === "node" ? "node" : "computer";
}

/** What the Node's answer changes on screen. */
function next(current: Code, p: PairProgress, t: T): Code {
  if (current.kind !== "offer" && current.kind !== "numbers") return current;
  const offer = current.offer;
  switch (p.state) {
    case "waiting":
      return current.kind === "numbers" ? { kind: "offer", offer } : current;
    case "joining":
      return { kind: "numbers", offer, name: p.name, device: p.kind, numbers: p.numbers, attempt: p.attempt };
    case "declined":
      return { kind: "ended", message: t("pair-declined") };
    case "expired":
      return { kind: "ended", message: t("pair-expired") };
    case "locked":
      return { kind: "ended", message: t("pair-locked") };
    case "failed":
      return { kind: "ended", message: p.message };
    case "full": {
      const max = p.kind === "phone" ? p.max_phones : p.max_computers;
      const phone = p.kind === "phone";
      // A licence with none of this kind: removing a device wouldn't help.
      if (max === 0) return { kind: "ended", message: t(phone ? "pair-full-phone-none" : "pair-full-computer-none") };
      return {
        kind: "ended",
        message: t(phone ? "pair-full-phone" : "pair-full-computer", { count: max, shown: t.num(max) }),
      };
    }
    case "none":
      return { kind: "ended", message: t("pair-stopped") };
    case "unknown":
      return { kind: "ended", message: t("pair-update-needed") };
    case "paired":
      // The dialog that answered closes itself; a poll that sees it first does the same.
      return { kind: "ended", message: t("pair-added", { name: isolate(p.name) }) };
  }
}
