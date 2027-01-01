// Inline blocks in chat (ADR-0034): a block exists only as the argument of a `show_block` call
// in an assistant message. The Rust engine checks it; only a component that passed is drawn.
// Everything here is plain text in React elements: no HTML, no links, no code from the block.
// A button or a form does one thing: it asks the engine to send a message as the person's. The
// engine builds that message from the stored block, so what the person reads is what is sent.

import { Check } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import type { BlockAction, BlockCheck, InlineBlockComponent } from "../ipc/types";
import { useT } from "../messages/useT";
import { Button, ICON, InlineMessage, Select } from "./primitives";

/** The tool whose calls are blocks. */
export const SHOW_BLOCK = "show_block";

type Check = (args: unknown) => Promise<BlockCheck>;
let check: Check | null = null;

/** Set once by the app with its IPC (the real one, or the browser mock). */
export function configureBlocks(c: Check): void {
  check = c;
}

export function InlineBlock({
  args,
  onAction,
  used,
  picked,
}: {
  /** The `show_block` call's arguments, as stored. */
  args: unknown;
  /** What the engine has stored for this block if it was already used: it stays locked. */
  used?: Record<string, string> | undefined;
  /** For a used Choices block: the option that was sent. Null or absent: not known (the message was removed). */
  picked?: string | null | undefined;
  /** Sends the person's click; resolves false if it did not start. Absent: nothing is clickable. */
  onAction?: ((a: BlockAction) => Promise<boolean>) | undefined;
}) {
  const t = useT("chat");
  const [res, setRes] = useState<BlockCheck | null>(null);
  const [now, setNow] = useState<Record<string, string> | "click" | null>(null);
  // The position of the option picked in this window just now (Choices).
  const [nowPick, setNowPick] = useState<number | null>(null);
  const stored = used === undefined ? null : Object.keys(used).length === 0 ? "click" : used;
  const sent = now ?? stored;
  const key = JSON.stringify(args);
  useEffect(() => {
    let live = true;
    if (check === null) throw new Error("configureBlocks was not called");
    setRes(null);
    check(args).then(
      (r) => live && setRes(r),
      (e: unknown) =>
        live &&
        setRes({
          component: null,
          problems: [t("block-check-failed", { error: String(e) })],
        }),
    );
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
  if (res === null) return <div className="ib ib-loading" aria-busy="true" />;
  if (res.component === null) return <BlockError problems={res.problems} />;
  // One click sends once; the engine refuses a second, and the stored record keeps it locked
  // across reloads.
  const act =
    sent !== null || onAction === undefined
      ? undefined
      : async (a: BlockAction) => {
          setNow(a.kind === "submit" ? a.values : "click");
          setNowPick(a.kind === "pick" ? a.index : null);
          const ok = await onAction(a);
          if (!ok) {
            setNow(null);
            setNowPick(null);
          }
          return ok;
        };
  const pickedLabel =
    res.component.component === "Choices" && nowPick !== null
      ? (res.component.options[nowPick] ?? null)
      : (picked ?? null);
  return <Block c={res.component} onAction={act} sent={sent} justSent={now !== null} pickedLabel={pickedLabel} />;
}

function BlockError({ problems }: { problems: string[] }) {
  const t = useT("chat");
  return (
    <div
      className="ib ib-status ib-status-error"
      role="alert"
      data-testid="inline-block-error"
    >
      <div className="ib-title">{t("block-error-title")}</div>
      <ul className="ib-problems">
        {problems.map((p, i) => (
          <li key={i}>{p}</li>
        ))}
      </ul>
    </div>
  );
}

function Block({
  c,
  onAction,
  sent,
  justSent,
  pickedLabel,
}: {
  c: InlineBlockComponent;
  onAction: ((a: BlockAction) => Promise<boolean>) | undefined;
  sent: Record<string, string> | "click" | null;
  /** Sent in this window just now (not a reloaded record): focus moves to "Sent". */
  justSent: boolean;
  /** The option of a used Choices block that was sent; null when it is not known. */
  pickedLabel: string | null;
}) {
  const t = useT("chat");
  switch (c.component) {
    case "Chart":
      return <ChartBlock c={c} />;
    case "KPI":
      return (
        <div className="ib ib-kpi" data-testid="inline-block-kpi">
          <div className="ib-kpi-label">{c.label}</div>
          <div className="ib-kpi-value">
            {c.value}
            {c.unit !== undefined && (
              <span className="ib-kpi-unit"> {c.unit}</span>
            )}
          </div>
          {c.delta !== undefined && (
            <div className={`ib-kpi-delta ib-trend-${c.trend ?? "flat"}`}>
              {/* The arrow is a symbol, not a word: it reads the same in every language, and the colour class says the same. */}
              {c.trend === "up" ? "▲ " : c.trend === "down" ? "▼ " : ""}
              {c.delta}
            </div>
          )}
        </div>
      );
    case "Table":
      return (
        <div className="ib ib-table-wrap" data-testid="inline-block-table">
          {c.title !== undefined && <div className="ib-title">{c.title}</div>}
          <table className="ib-table">
            <thead>
              <tr>
                {c.columns.map((h, i) => (
                  <th key={i}>{h}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {c.rows.map((r, i) => (
                <tr key={i}>
                  {r.map((v, j) => (
                    <td key={j}>{v === null ? "" : String(v)}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    case "Status":
      return (
        <div
          className={`ib ib-status ib-status-${c.level}`}
          role="status"
          data-testid="inline-block-status"
        >
          <div className="ib-title">{c.title}</div>
          {c.text !== undefined && <div className="ib-text">{c.text}</div>}
        </div>
      );
    case "List": {
      const Tag = c.kind === "numbered" ? "ol" : "ul";
      return (
        <div className="ib ib-list" data-testid="inline-block-list">
          {c.title !== undefined && <div className="ib-title">{c.title}</div>}
          <Tag>
            {c.items.map((item, i) => (
              <li key={i}>{item}</li>
            ))}
          </Tag>
        </div>
      );
    }
    case "ProgressBar": {
      const frac = Math.min(Math.max(c.value / c.max, 0), 1);
      const amount = { hasUnit: c.unit !== undefined ? "yes" : "no", value: String(c.value), max: String(c.max), unit: c.unit ?? "" };
      return (
        <div className="ib ib-progress" data-testid="inline-block-progress">
          <div className="ib-progress-head">
            <span>{c.label}</span>
            <span className="ib-progress-num">
              {t("block-progress-shown", amount)}
            </span>
          </div>
          <div
            className="ib-progress-track"
            role="progressbar"
            aria-label={c.label}
            aria-valuemin={0}
            aria-valuemax={c.max}
            aria-valuenow={c.value}
            aria-valuetext={t("block-progress-spoken", amount)}
          >
            <div className="ib-progress-fill" style={{ width: `${frac * 100}%` }} />
          </div>
        </div>
      );
    }
    case "ActionButton":
      return (
        <div className="ib ib-action" data-testid="inline-block-action">
          <Button
            size="sm"
            disabled={onAction === undefined}
            onClick={() => void onAction?.({ kind: "click" })}
          >
            {c.label}
          </Button>
          {sent === "click" && <SentMark focus={justSent} />}
        </div>
      );
    case "Choices":
      return <ChoicesBlock c={c} onAction={onAction} locked={sent !== null} pickedLabel={pickedLabel} justSent={justSent} />;
    case "Form":
      return <FormBlock c={c} onAction={onAction} sent={sent === "click" ? null : sent} justSent={justSent} />;
  }
}

const PALETTE = [
  "var(--dn-color-accent)",
  "var(--dn-color-success)",
  "var(--dn-color-warning)",
  "var(--dn-color-danger)",
  "var(--dn-color-local)",
  "var(--dn-color-text-muted)",
];

function ChartBlock({
  c,
}: {
  c: Extract<InlineBlockComponent, { component: "Chart" }>;
}) {
  const t = useT("chat");
  const W = 360;
  const H = 180;
  const pad = 28;
  const max = Math.max(...c.points.map((p) => p.value), 0) || 1;
  const min = Math.min(...c.points.map((p) => p.value), 0);
  const span = max - min || 1;
  const n = c.points.length;
  const x = (i: number) => pad + (W - pad * 2) * (n === 1 ? 0.5 : i / (n - 1));
  const y = (v: number) => H - pad - ((H - pad * 2) * (v - min)) / span;
  const label = t("block-chart-label", {
    title: c.title ?? t("block-chart-default"),
    points: t.list(c.points.map((p) => t("block-chart-point", { label: p.label, value: String(p.value), unit: c.unit ?? "" }))),
  });
  return (
    <figure className="ib ib-chart" data-testid="inline-block-chart">
      {c.title !== undefined && (
        <figcaption className="ib-title">{c.title}</figcaption>
      )}
      {c.kind === "pie" ? (
        <Pie c={c} label={label} />
      ) : (
        <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={label}>
          <line x1={pad} x2={W - pad} y1={y(0)} y2={y(0)} className="ib-axis" />
          {c.kind === "bar" ? (
            c.points.map((p, i) => {
              const bw = Math.min(40, ((W - pad * 2) / n) * 0.7);
              const cx = pad + ((W - pad * 2) * (i + 0.5)) / n;
              const top = Math.min(y(p.value), y(0));
              return (
                <g key={i}>
                  <rect
                    x={cx - bw / 2}
                    y={top}
                    width={bw}
                    height={Math.abs(y(p.value) - y(0))}
                    className="ib-bar"
                  />
                  <text
                    x={cx}
                    y={H - 10}
                    textAnchor="middle"
                    className="ib-tick"
                  >
                    {p.label}
                  </text>
                </g>
              );
            })
          ) : (
            <>
              <polyline
                fill="none"
                className="ib-line"
                points={c.points
                  .map((p, i) => `${x(i)},${y(p.value)}`)
                  .join(" ")}
              />
              {c.points.map((p, i) => (
                <g key={i}>
                  <circle cx={x(i)} cy={y(p.value)} r="3" className="ib-dot" />
                  <text
                    x={x(i)}
                    y={H - 10}
                    textAnchor="middle"
                    className="ib-tick"
                  >
                    {p.label}
                  </text>
                </g>
              ))}
            </>
          )}
        </svg>
      )}
      <ul className="ib-legend">
        {c.points.map((p, i) => (
          <li key={i}>
            {c.kind === "pie" && (
              <span
                className="ib-swatch"
                style={{ background: PALETTE[i % PALETTE.length] ?? "" }}
              />
            )}
            {t("block-legend-point", { label: p.label, value: String(p.value), unit: c.unit ?? "" })}
          </li>
        ))}
      </ul>
    </figure>
  );
}

function Pie({
  c,
  label,
}: {
  c: Extract<InlineBlockComponent, { component: "Chart" }>;
  label: string;
}) {
  const total = c.points.reduce((s, p) => s + Math.max(p.value, 0), 0) || 1;
  let a0 = -Math.PI / 2;
  return (
    <svg
      viewBox="-90 -90 180 180"
      role="img"
      aria-label={label}
      className="ib-pie"
    >
      {c.points.map((p, i) => {
        const frac = Math.max(p.value, 0) / total;
        const a1 = a0 + frac * Math.PI * 2;
        const large = frac > 0.5 ? 1 : 0;
        const d =
          frac >= 0.999
            ? "M0 -80 A80 80 0 1 1 -0.01 -80 Z"
            : `M0 0 L${80 * Math.cos(a0)} ${80 * Math.sin(a0)} A80 80 0 ${large} 1 ${80 * Math.cos(a1)} ${80 * Math.sin(a1)} Z`;
        a0 = a1;
        return (
          <path
            key={i}
            d={d}
            fill={PALETTE[i % PALETTE.length] ?? ""}
            className="ib-slice"
          />
        );
      })}
    </svg>
  );
}

/** "Sent". After a send in this window it takes focus: the button it replaces is disabled now. */
function SentMark({ focus }: { focus: boolean }) {
  const t = useT("chat");
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (focus) ref.current?.focus();
  }, [focus]);
  return (
    <span className="ib-sent" ref={ref} tabIndex={-1}>
      {t("block-sent")}
    </span>
  );
}

/**
 * Two to six options; one tap sends the option's own words as the person's message and locks the
 * block (Design System: Choices). The picked option keeps its place and is marked by more than
 * colour (the Check, the accent edge, and "(your choice)" for a screen reader); the others stay
 * readable. A failed send enables the options again and puts focus back on the one tapped.
 */
function ChoicesBlock({
  c,
  onAction,
  locked,
  pickedLabel,
  justSent,
}: {
  c: Extract<InlineBlockComponent, { component: "Choices" }>;
  onAction: ((a: BlockAction) => Promise<boolean>) | undefined;
  locked: boolean;
  pickedLabel: string | null;
  justSent: boolean;
}) {
  const t = useT("chat");
  const uid = useId();
  const [failed, setFailed] = useState(false);
  const tapped = useRef<number | null>(null);
  const buttons = useRef<(HTMLButtonElement | null)[]>([]);
  const status = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (failed && tapped.current !== null) buttons.current[tapped.current]?.focus();
  }, [failed]);
  useEffect(() => {
    if (locked && justSent) status.current?.focus();
  }, [locked, justSent]);
  const pick = async (index: number) => {
    tapped.current = index;
    setFailed(false);
    if ((await onAction?.({ kind: "pick", index })) === false) setFailed(true);
  };
  return (
    <div className="ib ib-choices" data-testid="inline-block-choices">
      <div className="ib-title" id={`${uid}-title`} dir="auto">
        {c.title}
      </div>
      <div className="ib-choices-group" role="group" aria-labelledby={`${uid}-title`}>
        {c.options.map((o, i) => {
          const mine = locked && pickedLabel === o;
          return (
            <Button
              key={i}
              ref={(el) => {
                buttons.current[i] = el;
              }}
              size="sm"
              className={`ib-choice${locked ? " is-locked" : ""}${mine ? " is-picked" : ""}`}
              disabled={locked || onAction === undefined}
              aria-label={mine ? t("block-choices-yours", { option: o }) : undefined}
              onClick={() => void pick(i)}
            >
              <span className="ib-choice-slot">{mine && <Check {...ICON} aria-hidden="true" />}</span>
              <span dir="auto">{o}</span>
            </Button>
          );
        })}
      </div>
      {locked && (
        <div className="ib-choices-sent" role="status" ref={status} tabIndex={-1}>
          <Check {...ICON} aria-hidden="true" />
          {pickedLabel === null ? (
            t("block-choices-answered")
          ) : (
            <span>
              <span className="sr-only">{t("block-choices-chose", { option: pickedLabel })} </span>
              {t("block-choices-sent")}
            </span>
          )}
        </div>
      )}
      {failed && <InlineMessage tone="error">{t("block-choices-failed")}</InlineMessage>}
    </div>
  );
}

function FormBlock({
  c,
  onAction,
  sent,
  justSent,
}: {
  c: Extract<InlineBlockComponent, { component: "Form" }>;
  onAction: ((a: BlockAction) => Promise<boolean>) | undefined;
  sent: Record<string, string> | null;
  justSent: boolean;
}) {
  const t = useT("chat");
  const uid = useId();
  const [v, setV] = useState<Record<string, string>>({});
  const shown = sent ?? v;
  const missing = c.fields.some(
    (f) => f.required === true && (v[f.name] ?? "").trim() === "",
  );
  return (
    <div
      className="ib ib-form"
      data-testid="inline-block-form"
      role="group"
      aria-label={c.title ?? t("block-form-default")}
    >
      {c.title !== undefined && <div className="ib-title">{c.title}</div>}
      {c.fields.map((f) => {
        const id = `${uid}-${f.name}`;
        return (
          <div key={f.name} className="ib-field">
            <label htmlFor={id}>
              {f.label}
              {/* The asterisk is a symbol for a required field, not a word; the input itself carries `required`. */}
              {f.required === true && " *"}
            </label>
            {sent !== null ? (
              // Sent: what was sent, read-only, on a sunken ground.
              <output id={id} className="ib-readonly">
                {shown[f.name] ?? ""}
              </output>
            ) : f.kind === "choice" ? (
              <Select
                id={id}
                value={v[f.name] ?? ""}
                aria-required={f.required === true}
                groups={[{ label: "", options: (f.options ?? []).map((o) => ({ value: o, label: o })) }]}
                placeholder={t("block-choose")}
                emptyText={t("block-no-choices")}
                onValueChange={(x) => setV({ ...v, [f.name]: x })}
              />
            ) : (
              <input
                id={id}
                type={f.kind}
                required={f.required === true}
                value={v[f.name] ?? ""}
                onChange={(e) => setV({ ...v, [f.name]: e.target.value })}
              />
            )}
          </div>
        );
      })}
      <div className="ib-note">{t("block-form-note")}</div>
      <div className="ib-actions">
        <Button
          size="sm"
          disabled={onAction === undefined || missing}
          onClick={() => void onAction?.({ kind: "submit", values: v })}
        >
          {c.submitLabel}
        </Button>
        {sent !== null && <SentMark focus={justSent} />}
      </div>
    </div>
  );
}
