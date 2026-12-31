// An add-on's view (ADR-0013 §9.3 and §10; design: AddonView and MeetingBrief). The add-on
// sends blocks; the host checks them and fills in its own parts, and this draws them with the
// app's components as plain text. Nothing from an add-on is ever a link, markup, an image, a
// colour or an icon. The app's own marks (the "From ‹add-on›" line, the model badge and its
// note, the buttons' labels) are drawn here and nowhere else.

import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import {
  errorMessage,
  type Drawn,
  type DrawnAction,
  type DrawnItem,
  type HostVerb,
  type RenderedView,
  type VerbTarget,
} from "../ipc/types";
import { useT } from "../messages/useT";
import type { ModelBadgeInfo } from "../models";
import { ChooseModelDialog } from "./ChooseModelDialog";
import { ModelBadge } from "./ModelBadge";
import {
  Badge,
  Button,
  EmptyState,
  InlineMessage,
  Skeleton,
} from "./primitives";
import type { SettingsRoute } from "./SettingsView";
import { useToast } from "./toast";

/** A `loading` block that hasn't changed this long gets "This is taking longer than usual". */
export const LOADING_LONG_MS = 10 * 60 * 1000;

interface Props {
  api: Api;
  addon: string;
  addonName: string;
  view: string;
  /** The view's title while it loads (from the list of views). */
  title: string;
  /** Changes when the add-on asks for this view to be drawn again. */
  changed: number;
  /** The badge text for a model ref ("On this device · Qwen3 8B"). */
  describe: (modelRef: string) => ModelBadgeInfo | null;
  onSettings: (route: SettingsRoute) => void;
  /** Opens another of the add-on's views. */
  onOpenView: (addon: string, view: string) => void;
  /** Opens an address through the app's link confirmation (`open_link`), never directly. */
  onOpenLink: (url: string) => void;
}

type State =
  | { kind: "loading"; previous: RenderedView | null }
  | { kind: "ready"; view: RenderedView }
  | { kind: "error"; message: string };

export function AddonView(p: Props) {
  const { api, addon, view, changed } = p;
  const t = useT("addons");
  const [state, setState] = useState<State>({
    kind: "loading",
    previous: null,
  });
  const toast = useToast();
  // The pop-up that chooses the model a notice asks for (ModelTasks, #1667), and whether the add-on is on
  // "Local models only" (cloud models can't be chosen for it).
  const [choose, setChoose] = useState<{
    task: "background" | "chat";
    localOnly: boolean;
  } | null>(null);
  const seq = useRef(0);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const draw = useCallback(() => {
    const mine = ++seq.current;
    setState((s) =>
      // A redraw keeps what is on screen, quietly (nothing is announced, the scroll stays).
      s.kind === "ready" ? s : { kind: "loading", previous: null },
    );
    api
      .addonViewRender(addon, view)
      .then((v) => {
        if (mine === seq.current) setState({ kind: "ready", view: v });
      })
      .catch((e: unknown) => {
        if (mine === seq.current)
          setState({ kind: "error", message: errorMessage(e) });
      });
  }, [api, addon, view]);

  useEffect(() => {
    draw();
    return () => {
      seq.current++;
    };
  }, [draw, changed]);

  const press = useCallback(
    (verb: HostVerb) => {
      api
        .addonViewPress(addon, view, verb)
        .then((t: VerbTarget) => {
          // Left this view meanwhile: the answer is no longer wanted.
          if (!mounted.current) return;
          if (t.open === "model_choice") {
            const task = t.slot;
            // The dialog opens once the add-on's rule is known, so it never offers a cloud model it forbids.
            return api.addonDetail(addon).then((d) => {
              if (mounted.current)
                setChoose({ task, localOnly: d.models_local_only });
            });
          }
          if (t.open === "addon_setting")
            p.onSettings({ section: "addons", addon: t.addon, setting: t.key });
          else p.onOpenLink(t.url);
        })
        .catch((e: unknown) =>
          toast({ tone: "error", title: errorMessage(e) }),
        );
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the callbacks are the parent's
    [api, addon, view, toast, p.onSettings, p.onOpenLink],
  );

  const title = state.kind === "ready" ? state.view.title : p.title;
  return (
    <section
      className="addon-view"
      aria-label={t("addons-view-region", { title, addon: p.addonName })}
      aria-busy={state.kind === "loading"}
      data-testid="addon-view"
    >
      <p className="dn-help addon-view-from">{t("addons-view-from", { addon: p.addonName })}</p>
      <h2 className="addon-view-title">{title}</h2>
      {state.kind === "loading" && (
        <div role="status" aria-label={t("addons-view-loading", { title: p.title })}>
          {[90, 70, 80].map((w) => (
            <div key={w} className="addon-view-skeleton">
              <Skeleton width={`${w}%`} />
            </div>
          ))}
        </div>
      )}
      {state.kind === "error" && (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={draw}>
              {t("addons-view-retry")}
            </Button>
          }
        >
          {state.message}
        </InlineMessage>
      )}
      {state.kind === "ready" && (
        <Blocks
          blocks={state.view.blocks}
          ctx={{
            addonName: p.addonName,
            describe: p.describe,
            press,
            openView: (v) => p.onOpenView(addon, v),
          }}
        />
      )}
      {choose !== null && (
        <ChooseModelDialog
          api={api}
          task={choose.task}
          localOnly={choose.localOnly}
          open
          onSettings={p.onSettings}
          onClose={(chosen) => {
            setChoose(null);
            // The notice that asked for a model goes away once there is one.
            if (chosen) draw();
          }}
        />
      )}
    </section>
  );
}

interface Ctx {
  addonName: string;
  describe: (modelRef: string) => ModelBadgeInfo | null;
  press: (verb: HostVerb) => void;
  openView: (view: string) => void;
}

/** True when `blocks` hold a `loading` block, however deep. */
function hasLoading(blocks: Drawn[]): boolean {
  return blocks.some(
    (b) =>
      b.kind === "loading" || (b.kind === "section" && hasLoading(b.blocks)),
  );
}

function Blocks({ blocks, ctx }: { blocks: Drawn[]; ctx: Ctx }) {
  // The model's note goes once per model, source and completeness, under the last model text
  // that has them, so a text is never drawn under another model's badge.
  const key = (b: Drawn) =>
    b.kind === "model_text"
      ? JSON.stringify([b.model, b.source, b.complete])
      : null;
  const keys = blocks.map(key);
  const t = useT("addons");
  const noteBase = useId();
  const [slow, setSlow] = useState(false);
  const loading = hasLoading(blocks);
  useEffect(() => {
    setSlow(false);
    if (!loading) return;
    const t = window.setTimeout(() => setSlow(true), LOADING_LONG_MS);
    return () => window.clearTimeout(t);
  }, [loading, blocks]);
  return (
    <>
      {blocks.map((b, i) => (
        <BlockView
          key={i}
          block={b}
          ctx={ctx}
          noteId={
            keys[i] === null
              ? null
              : `${noteBase}-note-${keys.lastIndexOf(keys[i] ?? null)}`
          }
          isNote={keys[i] !== null && keys.lastIndexOf(keys[i] ?? null) === i}
        />
      ))}
      {slow && <p className="dn-help">{t("addons-view-slow")}</p>}
    </>
  );
}

function BlockView({
  block: b,
  ctx,
  noteId,
  isNote,
}: {
  block: Drawn;
  ctx: Ctx;
  /** The id of the host's note that covers this block, if it's model text. */
  noteId: string | null;
  /** This block carries that note, under its lines. */
  isNote: boolean;
}) {
  const t = useT("addons");
  switch (b.kind) {
    case "heading":
      return <h3 className="addon-view-heading">{b.text}</h3>;
    case "text":
      return <p className="addon-view-text">{b.text}</p>;
    case "notice":
      return (
        <InlineMessage
          tone={
            b.tone === "error"
              ? "error"
              : b.tone === "warning"
                ? "warning"
                : "info"
          }
          action={
            b.actions.length > 0 ? (
              <span className="addon-view-actions">
                {b.actions.slice(0, 2).map((a, i) => (
                  <Action
                    key={i}
                    action={a}
                    ctx={ctx}
                    name={b.text}
                    variant="secondary"
                  />
                ))}
              </span>
            ) : undefined
          }
        >
          {b.text}
        </InlineMessage>
      );
    case "key_value":
      return (
        <dl className="addon-view-kv">
          {b.entries.map(([k, v], i) => (
            <div key={i}>
              <dt>{k}</dt>
              <dd>{v}</dd>
            </div>
          ))}
        </dl>
      );
    case "items":
      return (
        <ul className="addon-view-items">
          {b.items.map((it, i) => (
            <Item key={i} item={it} ctx={ctx} />
          ))}
        </ul>
      );
    case "draft":
      return (
        <Draft fields={b.fields} body={b.body} previous={b.previous_body} />
      );
    case "empty":
      return <EmptyState title={b.title}>{b.text ?? ""}</EmptyState>;
    case "section":
      return (
        <section className="card addon-view-section" aria-label={b.title}>
          <h3 className="addon-view-heading">{b.title}</h3>
          {b.subtitle !== null && <p className="dn-help">{b.subtitle}</p>}
          <Blocks blocks={b.blocks} ctx={ctx} />
        </section>
      );
    case "model_text":
      return <ModelText block={b} ctx={ctx} noteId={noteId} isNote={isNote} />;
    case "model_unknown":
      return (
        <p className="dn-help">{t("addons-view-unknown-model")}</p>
      );
    case "loading":
      return (
        <div role="status" aria-label={b.label} className="addon-view-loading">
          {b.lines === null ? (
            <Skeleton kind="block" />
          ) : (
            Array.from(
              { length: Math.min(6, Math.max(1, b.lines)) },
              (_, i) => (
                <div key={i} className="addon-view-skeleton">
                  <Skeleton width={i === 0 ? "90%" : "70%"} />
                </div>
              ),
            )
          )}
        </div>
      );
    default:
      return <p className="dn-help">{t("addons-view-unsupported-part")}</p>;
  }
}

function Item({ item, ctx }: { item: DrawnItem; ctx: Ctx }) {
  const t = useT("addons");
  const first = item.badges[0];
  return (
    <li
      className="addon-view-item"
      aria-label={first === undefined ? item.title : t("addons-view-item-aria", { title: item.title, badge: first })}
    >
      <div className="addon-view-item-head">
        <span className="addon-view-item-title">{item.title}</span>
        {item.badges.slice(0, 3).map((t, i) => (
          <Badge key={i}>{t}</Badge>
        ))}
      </div>
      {item.subtitle !== null && <p className="dn-help">{item.subtitle}</p>}
      {item.reason !== null && <p className="dn-help">{item.reason}</p>}
      {item.actions.length > 0 && (
        <div className="addon-view-actions">
          {item.actions.slice(0, 10).map((a, i) => (
            <Action
              key={i}
              action={a}
              ctx={ctx}
              name={item.title}
              variant="ghost"
            />
          ))}
        </div>
      )}
    </li>
  );
}

/** A button the host draws, or, where it can't be used here, plain text saying so. */
function Action({
  action: a,
  ctx,
  name,
  variant,
}: {
  action: DrawnAction;
  ctx: Ctx;
  /** What the button is about (the item's title or the notice), for its accessible name. */
  name: string;
  variant: "secondary" | "ghost";
}) {
  const t = useT("addons");
  switch (a.kind) {
    case "verb": {
      if (!a.available)
        return <span className="dn-help">{t("addons-view-cant-open")}</span>;
      const label =
        a.verb.verb === "open_mail_thread"
          ? t("addons-view-open-mail", { name })
          : a.verb.verb === "open_addon_setting"
            ? t("addons-view-setting-for", { label: a.label, addon: ctx.addonName })
            : a.label;
      return (
        <Button
          size="sm"
          variant={variant}
          aria-label={label}
          onClick={() => ctx.press(a.verb)}
        >
          {a.label}
        </Button>
      );
    }
    case "view":
      return (
        <Button
          size="sm"
          variant={variant}
          onClick={() => ctx.openView(a.view)}
        >
          {a.label}
        </Button>
      );
    case "tool":
      return <span className="dn-help">{t("addons-view-cant-run")}</span>;
    default:
      return <span className="dn-help">{t("addons-view-unsupported-action")}</span>;
  }
}

function ModelText({
  block: b,
  ctx,
  noteId,
  isNote,
}: {
  block: Extract<Drawn, { kind: "model_text" }>;
  ctx: Ctx;
  noteId: string | null;
  isNote: boolean;
}) {
  const t = useT("addons");
  const info = ctx.describe(b.model) ?? { local: b.local, text: b.model };
  return (
    <>
      <ul
        className="addon-view-model-lines"
        aria-describedby={noteId ?? undefined}
      >
        {b.lines.map(([label, text], i) => (
          <li key={i}>
            <span className="addon-view-label">{label}: </span>
            {text}
          </li>
        ))}
      </ul>
      {isNote && (
        <div id={noteId ?? undefined}>
          <InlineMessage tone="info">
            <ModelBadge info={info} />{" "}
            {b.complete
              ? t("addons-view-model-complete", { source: b.source })
              : t("addons-view-model-partial", { source: b.source })}
          </InlineMessage>
        </div>
      )}
    </>
  );
}

// ---- Draft: fields, the body, and what changed since the earlier version (shown at once)

type Line = { sign: "+" | "-" | " "; text: string };

/** A line diff of `before` to `after` (longest common lines), in order. */
export const MAX_DIFF_CELLS = 250_000;

/** A line diff of `before` to `after`, or `null` when they're too long to compare here. */
export function diffLines(before: string, after: string): Line[] | null {
  const a = before.split("\n");
  const b = after.split("\n");
  if ((a.length + 1) * (b.length + 1) > MAX_DIFF_CELLS) return null;
  const lcs: number[][] = Array.from({ length: a.length + 1 }, () =>
    new Array<number>(b.length + 1).fill(0),
  );
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      lcs[i]![j] =
        a[i] === b[j]
          ? lcs[i + 1]![j + 1]! + 1
          : Math.max(lcs[i + 1]![j]!, lcs[i]![j + 1]!);
    }
  }
  const out: Line[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      out.push({ sign: " ", text: b[j]! });
      i++;
      j++;
    } else if (lcs[i + 1]![j]! >= lcs[i]![j + 1]!) {
      out.push({ sign: "-", text: a[i]! });
      i++;
    } else {
      out.push({ sign: "+", text: b[j]! });
      j++;
    }
  }
  for (; i < a.length; i++) out.push({ sign: "-", text: a[i]! });
  for (; j < b.length; j++) out.push({ sign: "+", text: b[j]! });
  return out;
}

function Draft({
  fields,
  body,
  previous,
}: {
  fields: [string, string][];
  body: string;
  previous: string | null;
}) {
  const t = useT("addons");
  const diff = previous === null ? null : diffLines(previous, body);
  return (
    <div className="addon-view-draft">
      {fields.length > 0 && (
        <dl className="addon-view-kv">
          {fields.map(([k, v], i) => (
            <div key={i}>
              <dt>{k}</dt>
              <dd>{v}</dd>
            </div>
          ))}
        </dl>
      )}
      <div className="addon-view-draft-body">
        {diff === null ? (
          <>
            {previous !== null && (
              <p className="dn-help">{t("addons-view-diff-too-long")}</p>
            )}
            {body}
          </>
        ) : (
          <>
            <p className="dn-help">{t("addons-view-diff-title")}</p>
            {diff.map((l, i) => (
              <div
                key={i}
                className={
                  l.sign === "+"
                    ? "diff-add"
                    : l.sign === "-"
                      ? "diff-del"
                      : undefined
                }
                data-sign={l.sign}
              >
                <span aria-hidden="true">
                  {l.sign === " " ? " " : l.sign === "+" ? "+" : "−"}{" "}
                </span>
                {l.sign === "+" && (
                  <span className="dn-visually-hidden">{t("addons-view-added")} </span>
                )}
                {l.sign === "-" && (
                  <span className="dn-visually-hidden">{t("addons-view-removed")} </span>
                )}
                {l.text}
              </div>
            ))}
          </>
        )}
      </div>
    </div>
  );
}
