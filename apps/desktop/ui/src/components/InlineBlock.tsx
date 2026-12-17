// Inline blocks in chat (ADR-0033, spike): a model writes one block as A2UI v1.0 data in an
// ```a2ui fence; the Rust engine checks it; only what passed is drawn. Everything here is
// plain text in React elements: no HTML, no links, no code from the block. A button or a form
// does one thing: it puts a message in the chat as if the person had typed it. A button sends
// its own label, so what the person reads is what is sent.

import { useEffect, useState } from "react";
import type { BlockCheck, InlineBlockComponent } from "../ipc/types";
import { Button } from "./primitives";

/** A message's text, cut into prose and a2ui fences (complete fences only). */
export type Segment =
  { kind: "text"; text: string } | { kind: "block"; raw: string };

const FENCE = /(^|\n)```a2ui[ \t]*\n([\s\S]*?)\n```[ \t]*(?=\n|$)/g;

export function splitBlocks(text: string): Segment[] {
  const out: Segment[] = [];
  let at = 0;
  for (const m of text.matchAll(FENCE)) {
    const start = m.index + (m[1]?.length ?? 0);
    if (start > at) out.push({ kind: "text", text: text.slice(at, m.index) });
    out.push({ kind: "block", raw: m[2] ?? "" });
    at = m.index + m[0].length;
  }
  if (at < text.length) out.push({ kind: "text", text: text.slice(at) });
  return out.filter((s) => s.kind === "block" || s.text.trim() !== "");
}

type Check = (raw: string) => Promise<BlockCheck>;
let check: Check | null = null;

/** Set once by the app with its IPC (the real one, or the browser mock). */
export function configureBlocks(c: Check): void {
  check = c;
}

export function InlineBlock({
  raw,
  onSend,
}: {
  raw: string;
  onSend?: ((text: string) => void) | undefined;
}) {
  const [res, setRes] = useState<BlockCheck | null>(null);
  useEffect(() => {
    let live = true;
    if (check === null) throw new Error("configureBlocks was not called");
    void check(raw).then((r) => live && setRes(r));
    return () => {
      live = false;
    };
  }, [raw]);
  if (res === null) return <div className="ib ib-loading" aria-busy="true" />;
  if (res.component === null) return <BlockError problems={res.problems} />;
  return <Block c={res.component} onSend={onSend} />;
}

function BlockError({ problems }: { problems: string[] }) {
  return (
    <div
      className="ib ib-status ib-status-error"
      role="alert"
      data-testid="inline-block-error"
    >
      <div className="ib-title">This block couldn’t be shown</div>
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
  onSend,
}: {
  c: InlineBlockComponent;
  onSend: ((text: string) => void) | undefined;
}) {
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
    case "ActionButton":
      return (
        <div className="ib ib-action" data-testid="inline-block-action">
          <Button
            size="sm"
            disabled={onSend === undefined}
            onClick={() => onSend?.(c.label)}
          >
            {c.label}
          </Button>
        </div>
      );
    case "Form":
      return <FormBlock c={c} onSend={onSend} />;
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
  const W = 360;
  const H = 180;
  const pad = 28;
  const max = Math.max(...c.points.map((p) => p.value), 0) || 1;
  const min = Math.min(...c.points.map((p) => p.value), 0);
  const span = max - min || 1;
  const n = c.points.length;
  const x = (i: number) => pad + (W - pad * 2) * (n === 1 ? 0.5 : i / (n - 1));
  const y = (v: number) => H - pad - ((H - pad * 2) * (v - min)) / span;
  const label = `${c.title ?? "Chart"}: ${c.points.map((p) => `${p.label} ${p.value}${c.unit ?? ""}`).join(", ")}`;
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
            {p.label}: {p.value}
            {c.unit ?? ""}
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

function FormBlock({
  c,
  onSend,
}: {
  c: Extract<InlineBlockComponent, { component: "Form" }>;
  onSend: ((text: string) => void) | undefined;
}) {
  const [v, setV] = useState<Record<string, string>>({});
  const missing = c.fields.some(
    (f) => f.required === true && (v[f.name] ?? "").trim() === "",
  );
  return (
    <div
      className="ib ib-form"
      data-testid="inline-block-form"
      role="group"
      aria-label={c.title ?? "Form"}
    >
      {c.title !== undefined && <div className="ib-title">{c.title}</div>}
      {c.fields.map((f) => (
        <label key={f.name} className="ib-field">
          <span>
            {f.label}
            {f.required === true && " *"}
          </span>
          {f.kind === "choice" ? (
            <select
              value={v[f.name] ?? ""}
              onChange={(e) => setV({ ...v, [f.name]: e.target.value })}
            >
              <option value="" />
              {(f.options ?? []).map((o) => (
                <option key={o} value={o}>
                  {o}
                </option>
              ))}
            </select>
          ) : (
            <input
              type={f.kind}
              value={v[f.name] ?? ""}
              onChange={(e) => setV({ ...v, [f.name]: e.target.value })}
            />
          )}
        </label>
      ))}
      <div className="ib-note">This goes to the chat’s model.</div>
      <Button
        size="sm"
        disabled={onSend === undefined || missing}
        onClick={() =>
          onSend?.(
            c.fields.map((f) => `${f.label}: ${v[f.name] ?? ""}`).join("\n"),
          )
        }
      >
        {c.submitLabel}
      </Button>
    </div>
  );
}
