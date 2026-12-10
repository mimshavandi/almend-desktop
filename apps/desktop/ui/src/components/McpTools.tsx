import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type McpServerToolsView, type McpToolView, type RiskTier, type ToolChoice } from "../ipc/types";
import { ConfirmDialog } from "./ConfirmDialog";
import { ChevronDown, ChevronRight } from "lucide-react";
import { Badge, Button, ICON, InlineMessage, Select, Skeleton, Switch } from "./primitives";
import { useToast } from "./toast";
import { RiskBadge } from "./ToolCards";

const CHOICES: { value: Exclude<ToolChoice, "default">; label: string }[] = [
  { value: "always_ask", label: "Ask every time" },
  { value: "ask_once_per_chat", label: "Ask once per chat" },
  { value: "run_without_asking", label: "Run without asking" },
  { value: "off", label: "Off: models can't use it" },
];

/** A tool that sends, answers or pays asks every time; only these can be chosen for it. */
const REQUIRED_CHOICES = CHOICES.filter((c) => c.value === "always_ask" || c.value === "off");

/** What a tool of this tier could do, for the confirm before it stops asking. */
const RISK_TEXT: Partial<Record<RiskTier, { label: string; harm: string }>> = {
  external_write: {
    label: "acts outside the app",
    harm: "It can send or change things outside Almend, such as messages, issues or files on a service.",
  },
  destructive: {
    label: "can delete or overwrite",
    harm: "It can delete or overwrite data, and that may not be undoable.",
  },
  sensitive: {
    label: "sensitive",
    harm: "It works with sensitive data, such as credentials, payments or personal records.",
  },
};

/**
 * Whether choosing `choice` for `t` loosens approval for a risky tool and needs a confirm:
 * "Run without asking" for a tool that acts outside the app, deletes or is sensitive, and
 * "Ask once per chat" for one that deletes or is sensitive. Read and low-write tools never do.
 */
export function needsConfirm(t: McpToolView, choice: ToolChoice): boolean {
  const r = t.seeded_risk;
  if (choice === "run_without_asking") return r === "external_write" || r === "destructive" || r === "sensitive";
  if (choice === "ask_once_per_chat") return r === "destructive" || r === "sensitive";
  return false;
}

function approvalText(t: McpToolView): string {
  if (t.disabled) return "Off";
  if (t.runs_without_asking) return "Runs without asking";
  return t.approval === "ask_once_per_conversation" ? "Asks once per chat" : "Asks every time";
}

/**
 * One server's tools (T-SHELL-11, issue #67): each tool's name and description as plain text,
 * the risk tier its server claims, whether it runs without asking, and the user's choice.
 * Tools that are new or changed since they were reviewed always ask until marked reviewed.
 * `version` changes when the server reconnects or its review count changes, and reloads.
 */
export function McpToolsPanel({
  api,
  serverId,
  serverName,
  version,
}: {
  api: Api;
  serverId: string;
  serverName: string;
  version: string;
}) {
  const toast = useToast();
  const [view, setView] = useState<McpServerToolsView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  // A risky choice waiting for its confirm; focus goes back to its select afterwards.
  const [pending, setPending] = useState<{ tool: McpToolView; choice: ToolChoice } | null>(null);
  const pendingTrigger = useRef<HTMLElement | null>(null);
  // Turning off the person's own "always ask first" waits for a confirm.
  const [stopAsking, setStopAsking] = useState<McpToolView | null>(null);
  const stopTrigger = useRef<HTMLElement | null>(null);

  const load = useCallback(async () => {
    setError(null);
    try {
      setView(await api.listMcpTools(serverId));
    } catch (e) {
      setError(errorMessage(e));
    }
  }, [api, serverId]);

  useEffect(() => {
    void load();
  }, [load, version]);

  const act = async (key: string, what: string, f: () => Promise<McpServerToolsView>) => {
    setBusy(key);
    try {
      setView(await f());
    } catch (e) {
      toast({ tone: "error", title: `${what} ${errorMessage(e)}` });
    } finally {
      setBusy(null);
    }
  };

  // "Mark reviewed" goes away once done, so focus moves to the first reviewed tool's choice.
  const review = async (tools: McpToolView[]) => {
    await act(`review:${tools.length === 1 ? tools[0]?.name : "*"}`, "Couldn't mark them reviewed.", () =>
      api.markMcpToolsReviewed(
        serverId,
        tools.map((t) => ({ name: t.name, fingerprint: t.fingerprint })),
      ),
    );
    requestAnimationFrame(() => {
      const row = [...(panelRef.current?.querySelectorAll<HTMLElement>("[data-tool]") ?? [])].find(
        (el) => el.dataset.tool === tools[0]?.name,
      );
      row?.querySelector<HTMLElement>("[role=combobox], button")?.focus();
    });
  };

  const save = (t: McpToolView, choice: ToolChoice) =>
    act(`choice:${t.name}`, "Couldn't save that.", () => api.setMcpToolChoice(serverId, t.name, choice));

  const setAlwaysAsk = (t: McpToolView, on: boolean) =>
    act(`ask:${t.name}`, "Couldn't save that.", () => api.setMcpToolAlwaysAsk(serverId, t.name, on));

  const pendingRisk = pending === null ? undefined : RISK_TEXT[pending.tool.seeded_risk];
  const pendingLabel = pending?.choice === "ask_once_per_chat" ? "Ask once per chat" : "Run without asking";

  const flagged = view?.tools.filter((t) => t.flag !== null) ?? [];

  return (
    <div className="mcp-tools" role="region" aria-label={`Tools of ${serverName}`} data-testid="mcp-tools" ref={panelRef}>
      {view === null && error === null && (
        <div aria-busy="true" aria-label="Loading tools">
          <Skeleton kind="block" />
        </div>
      )}
      {error !== null && (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={() => void load()}>
              Retry
            </Button>
          }
        >
          Couldn't load its tools. {error}
        </InlineMessage>
      )}
      {view !== null && !view.connected && <p className="dn-help">Connect the server to see its tools.</p>}
      {view !== null && view.connected && view.tools.length === 0 && <p className="dn-help">This server offers no tools.</p>}
      {flagged.length > 0 && (
        <InlineMessage
          tone="warning"
          action={
            flagged.length > 1 ? (
              <Button size="sm" loading={busy === "review:*"} onClick={() => void review(flagged)}>
                Mark all reviewed
              </Button>
            ) : undefined
          }
        >
          {flagged.length === 1 ? "1 tool is" : `${flagged.length} tools are`} new or changed since you last reviewed this
          server. They ask before every use until you mark them reviewed. Read the descriptions and inputs first: a server can
          use them to give models instructions.
        </InlineMessage>
      )}
      {view !== null && view.tools.length > 0 && (
        <ul className="mcp-tool-list">
          {view.tools.map((t) => (
            <ToolRow
              key={t.id}
              tool={t}
              busy={busy}
              onChoice={(choice, trigger) => {
                if (needsConfirm(t, choice)) {
                  pendingTrigger.current = trigger;
                  setPending({ tool: t, choice });
                } else {
                  void save(t, choice);
                }
              }}
              onReview={() => void review([t])}
              onAlwaysAsk={(on, trigger) => {
                if (on) {
                  void setAlwaysAsk(t, true);
                } else {
                  stopTrigger.current = trigger;
                  setStopAsking(t);
                }
              }}
            />
          ))}
        </ul>
      )}
      <ConfirmDialog
        open={pending !== null}
        onOpenChange={(o) => {
          if (!o) setPending(null);
        }}
        title={
          pending === null
            ? ""
            : pending.choice === "ask_once_per_chat"
              ? `Ask only once per chat for ${pending.tool.name} (${pendingRisk?.label ?? ""})?`
              : `Let ${pending.tool.name} (${pendingRisk?.label ?? ""}) run without asking?`
        }
        confirmLabel={pendingLabel}
        cancelLabel="Keep asking"
        onConfirm={() => {
          const p = pending;
          setPending(null);
          if (p !== null) void save(p.tool, p.choice);
        }}
        returnFocusTo={pendingTrigger}
      >
        <p>{pendingRisk?.harm}</p>
        <p>
          {pending?.choice === "ask_once_per_chat"
            ? "After you allow it once in a chat, models can use it again in that chat without showing you what it will do."
            : "Models could use it in any chat without showing you what it will do first."}{" "}
          You can change this back at any time.
        </p>
      </ConfirmDialog>
      <ConfirmDialog
        open={stopAsking !== null}
        onOpenChange={(o) => {
          if (!o) setStopAsking(null);
        }}
        title={`Stop always asking for ${stopAsking?.name ?? ""}?`}
        confirmLabel="Stop always asking"
        cancelLabel="Keep asking"
        onConfirm={() => {
          const t = stopAsking;
          setStopAsking(null);
          if (t !== null) void setAlwaysAsk(t, false);
        }}
        returnFocusTo={stopTrigger}
      >
        <p>
          After this it can ask once per chat or run without asking, and a job can use it without you. Each use is still
          recorded.
        </p>
      </ConfirmDialog>
    </div>
  );
}

function ToolRow({
  tool: t,
  busy,
  onChoice,
  onReview,
  onAlwaysAsk,
}: {
  tool: McpToolView;
  busy: string | null;
  onChoice: (c: ToolChoice, trigger: HTMLElement | null) => void;
  onReview: () => void;
  onAlwaysAsk: (on: boolean, trigger: HTMLElement | null) => void;
}) {
  const askId = useId();
  const selectId = useId();
  const helpId = useId();
  const inputsId = useId();
  // A new or changed tool shows its inputs: the review covers them. A reviewed one folds
  // them under "Inputs (n)" (#575).
  const flagged = t.flag !== null;
  const [inputsOpen, setInputsOpen] = useState(false);
  const showInputs = t.inputs.length > 0 && (flagged || inputsOpen);
  return (
    <li className="mcp-tool" data-testid="mcp-tool" data-tool={t.name}>
      <div className="mcp-tool-head">
        <span className="mcp-tool-name">{t.name}</span>
        {t.title !== null && <span className="dn-help">{t.title}</span>}
        {t.flag !== null && <Badge tone="warning">{t.flag === "new" ? "New" : "Changed"}</Badge>}
      </div>
      {/* Plain text from the server: rendered as text, never as Markdown or HTML. */}
      <p className="mcp-tool-desc">{t.description === "" ? "No description." : t.description}</p>
      {t.inputs.length > 0 && !flagged && (
        <div>
          <Button
            variant="ghost"
            size="sm"
            aria-expanded={inputsOpen}
            aria-controls={inputsOpen ? inputsId : undefined}
            aria-label={`Inputs of ${t.name} (${t.inputs.length})`}
            icon={inputsOpen ? <ChevronDown {...ICON} aria-hidden="true" /> : <ChevronRight {...ICON} aria-hidden="true" />}
            onClick={() => setInputsOpen((o) => !o)}
          >
            Inputs ({t.inputs.length})
          </Button>
        </div>
      )}
      {/* What the model reads about each input (#567), also plain text: a review covers it. */}
      {showInputs && (
        <dl id={inputsId} className="mcp-tool-inputs" aria-label={`Inputs of ${t.name}`} data-testid="mcp-tool-inputs">
          {t.inputs.map((i, n) => (
            <div key={`${i.name}-${n}`} className="mcp-tool-input">
              <dt>
                <span className="mcp-tool-input-name">{i.name === "" ? "All inputs" : i.name}</span>
                {i.kind !== "" && <span className="dn-help"> {i.kind}</span>}
                {i.required && <span className="dn-help"> · required</span>}
              </dt>
              {i.text.map((line, k) => (
                <dd key={k}>{line}</dd>
              ))}
              {i.values.length > 0 && <dd>One of: {i.values.join(", ")}</dd>}
            </div>
          ))}
        </dl>
      )}
      <div className="mcp-tool-meta">
        <span className="dn-help">Server says:</span>
        <RiskBadge risk={t.seeded_risk} />
        <span className="dn-help mcp-tool-now">Now:</span>
        <Badge tone={t.runs_without_asking ? "accent" : "neutral"}>{approvalText(t)}</Badge>
      </div>
      <div className="mcp-tool-actions">
        <label htmlFor={selectId} className="mcp-tool-label">
          When a model uses it
        </label>
        <Select
          id={selectId}
          value={
            t.choice === "default"
              ? ""
              : // A stored "ask once" or "run without asking" doesn't apply to a tool that
                // always asks: show what is in force.
                t.approval_required && t.choice !== "always_ask" && t.choice !== "off"
                ? "always_ask"
                : t.choice
          }
          placeholder="Follow its risk tier"
          emptyText=""
          groups={[{ label: "Your choice", options: t.approval_required ? REQUIRED_CHOICES : CHOICES }]}
          {...(t.flag !== null || t.approval_required ? { "aria-describedby": helpId } : {})}
          onValueChange={(v) => onChoice(v === "" ? "default" : (v as ToolChoice), document.getElementById(selectId))}
        />
        {busy === `choice:${t.name}` && <span className="dn-help">Saving…</span>}
        {t.approval_required && t.flag === null && (
          <span id={helpId} className="dn-help">
            {t.choice === "ask_once_per_chat" || t.choice === "run_without_asking"
              ? `Your choice, ${t.choice === "run_without_asking" ? "Run without asking" : "Ask once per chat"}, is ignored while this is on.`
              : "It sends, answers or pays, so it asks every time and each use is recorded."}
          </span>
        )}
        {t.flag !== null && (
          <>
            <span id={helpId} className="dn-help">
              Asks every time until reviewed.
            </span>
            <Button size="sm" variant="secondary" loading={busy === `review:${t.name}`} onClick={onReview}>
              Mark reviewed
            </Button>
          </>
        )}
      </div>
      <div className="mcp-tool-always" id={askId}>
        <Switch
          label="Always ask first"
          ariaLabel={`Always ask first for ${t.name}`}
          description={
            t.approval_required_by === "catalogue"
              ? "Set by the Connect list. It can't be turned off here."
              : "For tools that send, answer or pay. Every use asks you and is recorded."
          }
          checked={t.approval_required_by !== null}
          disabled={t.approval_required_by === "catalogue" || busy === `ask:${t.name}`}
          onCheckedChange={(on) => onAlwaysAsk(on, document.getElementById(askId)?.querySelector<HTMLElement>("[role=switch]") ?? null)}
        />
        {busy === `ask:${t.name}` && <span className="dn-help">Saving…</span>}
      </div>
    </li>
  );
}
