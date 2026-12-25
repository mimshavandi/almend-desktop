import { ChevronRight, FolderPlus, KeyRound, LogIn, LogOut, MoreHorizontal, Pencil, Plus, RotateCcw, ShieldCheck, ShieldOff, Trash2, X } from "lucide-react";
import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import {
  errorMessage,
  type McpSandboxActivity,
  type McpSandboxInput,
  type McpSandboxView,
  type McpServerInput,
  type McpServerStatus,
  type McpServerView,
  type McpServersView,
  type McpValueView,
} from "../ipc/types";
import { CloudConsentRow } from "./CloudConsentRow";
import { DropdownMenu } from "./DropdownMenu";
import { McpToolsPanel } from "./McpTools";
import { SandboxPermissionDialog, needsSandboxPermission } from "./SandboxPermission";
import { Dialog } from "./Dialog";
import { Badge, Button, EmptyState, ICON, IconButton, InlineMessage, Skeleton, Switch, TextField } from "./primitives";
import { useToast } from "./toast";

/** How long Undo stays on the toast after a server is removed (the backend keeps it 15 s). */
const UNDO_MS = 10_000;

/**
 * Settings › Tools (#174) (T-SHELL-08, issue #49): add, edit and remove MCP servers,
 * sign in and out, and per-server status. Secret values are never shown: a saved secret reads
 * "Saved"; typing a new value replaces it.
 */
export function McpServersCard({
  api,
  live,
  version = 0,
  onChanged,
}: {
  api: Api;
  live: McpServerStatus[];
  /** Changes when Connect added or removed a server: the list loads again. */
  version?: number;
  /** Called after this card added, changed or removed a server. */
  onChanged?: () => void;
}) {
  const toast = useToast();
  const [view, setView] = useState<McpServersView | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [editing, setEditing] = useState<{ server: McpServerView | null; focusHow?: boolean } | null>(null);
  // What each sandboxed server's proxy refused (loaded on mount, on a status change and when
  // Details or Edit open: it changes while the server runs).
  const [activity, setActivity] = useState<ReadonlyMap<string, McpSandboxActivity>>(new Map());
  const [openDetails, setOpenDetails] = useState<ReadonlySet<string>>(new Set());
  const toggleDetails = (id: string) =>
    setOpenDetails((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  // The server whose Review permission dialog is open (ADR-0021 Amendment B).
  const [permissionFor, setPermissionFor] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  // Servers whose Tools section is open (T-SHELL-11).
  const [openTools, setOpenTools] = useState<ReadonlySet<string>>(new Set());
  const toggleTools = (id: string) =>
    setOpenTools((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const addRef = useRef<HTMLButtonElement>(null);
  const cardRef = useRef<HTMLElement>(null);
  // Where focus goes when the form closes: the button that opened it (§7).
  const returnFocus = useRef<string | null>(null);
  // Esc, the close button and a click outside ask the form, which knows if it has unsaved text.
  const [closeAsk, setCloseAsk] = useState(0);
  const [formBusy, setFormBusy] = useState(false);

  const closeForm = () => {
    setEditing(null);
    const label = returnFocus.current;
    requestAnimationFrame(() => {
      const el =
        label === null
          ? addRef.current
          : [...(cardRef.current?.querySelectorAll<HTMLButtonElement>("button[aria-label]") ?? [])].find(
              (b) => b.getAttribute("aria-label") === label,
            );
      (el ?? addRef.current)?.focus();
    });
  };

  const load = useCallback(async () => {
    setLoadError(null);
    try {
      setView(await api.listMcpServers());
    } catch (e) {
      setLoadError(errorMessage(e));
    }
  }, [api]);

  useEffect(() => {
    void load();
  }, [load, version]);

  const refreshActivity = useCallback(async () => {
    try {
      setActivity(new Map((await api.mcpSandboxActivity()).map((a) => [a.server_id, a] as const)));
    } catch {
      // The blocked list is extra detail: the screen works without it.
    }
  }, [api]);
  const liveKey = live.map((l) => `${l.server_id}:${l.state}`).join(",");
  // biome-ignore lint/correctness/useExhaustiveDependencies: reload when a status changes
  useEffect(() => {
    void refreshActivity();
  }, [refreshActivity, liveKey, view === null, editing === null]);

  const status = (s: McpServerView): McpServerStatus | null =>
    live.find((l) => l.server_id === s.id) ?? s.status;

  // One live region for the card (not one per row, which reads every row out on load): it
  // says when a server's state changes after the list is shown.
  const [announce, setAnnounce] = useState("");
  const seen = useRef<Map<string, string> | null>(null);
  useEffect(() => {
    const now = new Map(live.map((l) => [l.server_id, l.state] as const));
    const before = seen.current;
    seen.current = now;
    if (before === null) return;
    const changed = live.filter((l) => before.has(l.server_id) && before.get(l.server_id) !== l.state);
    if (changed.length === 0) return;
    setAnnounce(changed.map((l) => `${l.name}: ${statusText(l)}`).join(". "));
  }, [live]);

  const run = async (key: string, what: string, f: () => Promise<McpServersView | null>) => {
    setBusy(key);
    try {
      const v = await f();
      if (v !== null) setView(v);
      else await load();
    } catch (e) {
      toast({ tone: "error", title: `${what} ${errorMessage(e)}` });
    } finally {
      setBusy(null);
    }
  };

  /** Removes at once; Undo on the toast puts it back (#189). Errors go to the menu's toast. */
  const remove = async (s: McpServerView) => {
    setView(await api.removeMcpServer(s.id));
    onChanged?.();
    toast({
      tone: "info",
      title: `Removed “${s.name}”`,
      duration: UNDO_MS,
      action: {
        label: "Undo",
        onAction: () => {
          void api
            .restoreMcpServer(s.id)
            .then((v) => {
              setView(v);
              onChanged?.();
              toast({ tone: "success", title: `Restored “${s.name}”` });
            })
            .catch((e: unknown) => toast({ tone: "error", title: `Couldn't restore ${s.name}. ${errorMessage(e)}` }));
        },
      },
    });
  };

  /** After a removal: the next row's actions, or Add tool server. */
  const focusAfterRemoving = (s: McpServerView) => (): HTMLElement | null => {
    const list = view?.servers ?? [];
    const next = list[list.findIndex((x) => x.id === s.id) + 1];
    const el =
      next === undefined
        ? null
        : (cardRef.current?.querySelector<HTMLButtonElement>(
            `button[aria-label="${CSS.escape(`More actions for ${next.name}`)}"]`,
          ) ?? null);
    return el ?? addRef.current;
  };

  return (
    <section className="card" aria-labelledby="servers-h" ref={cardRef}>
      <div className="card-head">
        <h2 id="servers-h">Tool servers</h2>
        {view !== null && view.servers.length > 0 && (
          <Button
            ref={addRef}
            size="sm"
            variant="primary"
            icon={<Plus {...ICON} aria-hidden="true" />}
            onClick={() => {
              returnFocus.current = null;
              setEditing({ server: null });
            }}
          >
            Add tool server
          </Button>
        )}
      </div>
      <p className="dn-help">
        Tool servers (MCP) give models tools, such as reading files or searching an issue tracker. Read-only tools run
        without asking. Tools that change something ask for your approval first. Open a server's Tools to see what each
        tool does and choose when it asks.
      </p>
      {view === null && loadError === null && (
        <div aria-busy="true" aria-label="Loading tool servers">
          <Skeleton kind="block" />
        </div>
      )}
      {loadError !== null && (
        <InlineMessage
          tone="error"
          action={
            <Button size="sm" onClick={() => void load()}>
              Retry
            </Button>
          }
        >
          Couldn't load tool servers. {loadError}
        </InlineMessage>
      )}
      {view !== null && view.servers.length === 0 && (
        <EmptyState
          title="No tool servers yet"
          action={
            <Button
              ref={addRef}
              variant="primary"
              icon={<Plus {...ICON} aria-hidden="true" />}
              onClick={() => {
                returnFocus.current = null;
                setEditing({ server: null });
              }}
            >
              Add tool server
            </Button>
          }
        >
          Add a server to let models use its tools.
        </EmptyState>
      )}
      {view !== null &&
        [...view.servers]
          .sort((a, b) => a.name.localeCompare(b.name))
          .map((s) => {
            const st = status(s);
            const oauth = s.transport.type === "streamable_http" ? s.transport.oauth : null;
            const signedIn = oauth?.signed_in === true && st?.state !== "needs_auth";
            const toolsOpen = openTools.has(s.id);
            const toolsId = `mcp-tools-${s.id}`;
            const how = s.transport.type === "stdio" ? s.transport.sandbox : null;
            const act = activity.get(s.id);
            const detailsOpen = openDetails.has(s.id);
            const detailsId = `mcp-details-${s.id}`;
            const needsChoice = how?.mode === "missing";
            return (
              <Fragment key={s.id}>
              <div className="row" data-testid="mcp-server-row">
                <div className="row-main">
                  <span className="row-title">{s.name}</span>
                  <span className="dn-help mcp-where">
                    {s.transport.type === "stdio"
                      ? [s.transport.command, ...s.transport.args].join(" ")
                      : s.transport.url}
                  </span>
                  {how !== null && how.mode !== "missing" && <span className="dn-help">{mayUse(how)}</span>}
                  {needsChoice ? (
                    <InlineMessage
                      tone="error"
                      action={
                        <Button
                          size="sm"
                          variant="secondary"
                          onClick={() => {
                            returnFocus.current = `More actions for ${s.name}`;
                            setEditing({ server: s, focusHow: true });
                          }}
                        >
                          Edit server
                        </Button>
                      }
                    >
                      Choose how {s.name} runs before it can start: in the sandbox, or with your full access.
                    </InlineMessage>
                  ) : st !== null && needsSandboxPermission(st) ? (
                    <InlineMessage
                      tone="warning"
                      action={
                        <Button
                          size="sm"
                          variant="secondary"
                          icon={<KeyRound {...ICON} aria-hidden="true" />}
                          onClick={() => {
                            returnFocus.current = `More actions for ${s.name}`;
                            setPermissionFor(s.id);
                          }}
                        >
                          Review permission
                        </Button>
                      }
                    >
                      {statusText(st)}
                    </InlineMessage>
                  ) : st?.state === "failed" && how !== null ? (
                    <InlineMessage tone="error">
                      {st.message ?? "Couldn't connect."}
                      {how.mode === "sandboxed" && " You can choose Run without sandbox in Edit, if you trust it."}
                    </InlineMessage>
                  ) : (
                    <span className="dn-help">{statusText(st)}</span>
                  )}
                </div>
                <div className="row-actions mcp-actions">
                  {how !== null && <HowBadge how={how} />}
                  {!needsChoice && <StatusBadge status={st} />}
                  {act !== undefined && act.refused > 0 && (
                    <button
                      type="button"
                      className="mcp-blocked"
                      aria-expanded={detailsOpen}
                      onClick={() => {
                        if (!detailsOpen) toggleDetails(s.id);
                      }}
                    >
                      <Badge tone="warning">
                        <span aria-hidden="true">{act.refused} blocked</span>
                        <span className="dn-visually-hidden">
                          {act.refused} {act.refused === 1 ? "connection" : "connections"} blocked
                        </span>
                      </Badge>
                    </button>
                  )}
                  {st?.state === "connected" && st.review > 0 && <Badge tone="warning">{st.review} to review</Badge>}
                  {how !== null && (
                    <Button
                      size="sm"
                      variant="ghost"
                      aria-expanded={detailsOpen}
                      aria-controls={detailsOpen ? detailsId : undefined}
                      aria-label={`Details of ${s.name}`}
                      icon={<ChevronRight {...ICON} className="mcp-tools-chevron" aria-hidden="true" />}
                      onClick={() => {
                        if (!detailsOpen) void refreshActivity();
                        toggleDetails(s.id);
                      }}
                    >
                      Details
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-expanded={toolsOpen}
                    aria-controls={toolsOpen ? toolsId : undefined}
                    aria-label={`Tools of ${s.name}`}
                    icon={<ChevronRight {...ICON} className="mcp-tools-chevron" aria-hidden="true" />}
                    onClick={() => toggleTools(s.id)}
                  >
                    Tools
                  </Button>
                  {oauth !== null && !signedIn && (
                    <Button
                      size="sm"
                      variant="secondary"
                      loading={busy === `signin:${s.id}` || st?.state === "signing_in"}
                      icon={<LogIn {...ICON} aria-hidden="true" />}
                      onClick={() => void run(`signin:${s.id}`, "Sign-in failed.", async () => (await api.signInMcpServer(s.id), null))}
                    >
                      Sign in
                    </Button>
                  )}
                  <DropdownMenu
                    label={`More actions for ${s.name}`}
                    trigger={<MoreHorizontal {...ICON} aria-hidden="true" />}
                    entries={[
                      ...(st?.state === "failed"
                        ? [
                            {
                              kind: "item" as const,
                              label: "Reconnect",
                              icon: <RotateCcw {...ICON} aria-hidden="true" />,
                              failure: "Couldn't reconnect",
                              run: () => run(`reconnect:${s.id}`, "Couldn't reconnect.", async () => (await api.reconnectMcpServer(s.id), null)),
                            },
                          ]
                        : []),
                      ...(oauth !== null && signedIn
                        ? [
                            {
                              kind: "item" as const,
                              label: "Sign out",
                              icon: <LogOut {...ICON} aria-hidden="true" />,
                              failure: "Couldn't sign out",
                              run: () =>
                                run(`signout:${s.id}`, "Couldn't sign out.", async () => {
                                  const v = await api.signOutMcpServer(s.id);
                                  toast({ tone: "info", title: `Signed out of ${s.name}` });
                                  return v;
                                }),
                            },
                          ]
                        : []),
                      {
                        kind: "item",
                        label: "Edit",
                        icon: <Pencil {...ICON} aria-hidden="true" />,
                        failure: "Couldn't open the server",
                        run: () => {
                          returnFocus.current = `More actions for ${s.name}`;
                          setEditing({ server: s });
                        },
                      },
                      { kind: "separator" },
                      {
                        kind: "item",
                        label: "Remove",
                        icon: <Trash2 {...ICON} aria-hidden="true" />,
                        danger: true,
                        failure: `Couldn't remove ${s.name}`,
                        run: () => remove(s),
                        focusAfter: focusAfterRemoving(s),
                      },
                    ]}
                  />
                </div>
              </div>
              {s.cloud_consent != null && (
                <CloudConsentRow
                  api={api}
                  serverId={s.id}
                  service={s.name}
                  allowed={s.cloud_consent.allowed}
                  asked={s.cloud_consent.asked}
                  onChanged={() => void load()}
                />
              )}
              {detailsOpen && how !== null && (
                <div id={detailsId}>
                  <SandboxDetails id={s.id} how={how} stateRoot={view.sandbox.state_root} blocked={act?.blocked ?? []} />
                </div>
              )}
              {toolsOpen && (
                <div id={toolsId}>
                  <McpToolsPanel
                    api={api}
                    serverId={s.id}
                    serverName={s.name}
                    version={`${st?.state ?? "none"}:${st?.tools ?? 0}:${st?.review ?? 0}:${st?.revision ?? 0}`}
                  />
                </div>
              )}
              </Fragment>
            );
          })}
      <div className="dn-visually-hidden" role="status" aria-live="polite">
        {announce}
      </div>
      {editing !== null && view !== null && (
        <Dialog
          open
          onOpenChange={(o) => {
            // While Save is running the dialog stays: closing it then could add the server twice.
            if (!o && !formBusy) setCloseAsk((n) => n + 1);
          }}
          title={editing.server === null ? "Add a tool server" : `Edit ${editing.server.name}`}
          {...(editing.focusHow === true ? { description: "Choose how it runs before it can start." } : {})}
          testId="server-dialog"
        >
          <ServerForm
            api={api}
            server={editing.server}
            focusHow={editing.focusHow === true}
            blocked={editing.server === null ? [] : (activity.get(editing.server.id)?.blocked ?? [])}
            stateRoot={view.sandbox.state_root}
            localAllowed={view.local_servers_allowed}
            closeAsk={closeAsk}
            onBusy={setFormBusy}
            onCancel={closeForm}
            onSave={async (input) => {
              const v = await api.saveMcpServer(input, editing.server?.id ?? null);
              setView(v);
              onChanged?.();
              closeForm();
              toast({ tone: "success", title: `${input.name ?? input.id} saved. Connecting…` });
            }}
          />
        </Dialog>
      )}
      <SandboxPermissionDialog
        api={api}
        open={permissionFor !== null}
        onOpenChange={(o) => {
          if (!o) setPermissionFor(null);
        }}
        onAllowed={() => {
          setPermissionFor(null);
          void load();
        }}
      />
    </section>
  );
}


/** What a local server may use, in a line under its command. */
function mayUse(how: McpSandboxView): string {
  switch (how.mode) {
    case "missing":
      return "";
    case "unsandboxed":
      return "Runs with your full access.";
    case "sandboxed": {
      const hosts =
        how.allow.length === 0
          ? "No internet"
          : how.allow.length === 1
            ? `Reaches ${how.allow[0]}`
            : `Reaches ${how.allow[0]} and ${how.allow.length - 1} more`;
      const dirs = how.read.length === 0 ? "Reads no folders" : `Reads ${how.read.length} ${how.read.length === 1 ? "folder" : "folders"}`;
      return `${hosts} · ${dirs}`;
    }
  }
}

function HowBadge({ how }: { how: McpSandboxView }) {
  switch (how.mode) {
    case "sandboxed":
      return (
        <Badge tone="neutral" icon={<ShieldCheck {...ICON} aria-hidden="true" />}>
          Sandboxed
        </Badge>
      );
    case "unsandboxed":
      return (
        <Badge tone="warning" icon={<ShieldOff {...ICON} aria-hidden="true" />}>
          Full access
        </Badge>
      );
    case "missing":
      return <Badge tone="warning">Needs a choice</Badge>;
  }
}

function SandboxDetails({
  id,
  how,
  stateRoot,
  blocked,
}: {
  id: string;
  how: McpSandboxView;
  stateRoot: string | null;
  blocked: McpSandboxActivity["blocked"];
}) {
  if (how.mode === "missing") {
    return (
      <dl className="mcp-details">
        <dt>Runs</dt>
        <dd>Not yet: choose how it runs in Edit.</dd>
      </dl>
    );
  }
  if (how.mode === "unsandboxed") {
    return (
      <dl className="mcp-details">
        <dt>Runs</dt>
        <dd>With your full access: it can read and change your files and reach the internet.</dd>
      </dl>
    );
  }
  const lines = (v: string[], none: string) =>
    v.length === 0 ? (
      <dd>{none}</dd>
    ) : (
      <dd>
        {v.map((x) => (
          <div key={x} className="mcp-mono">
            {x}
          </div>
        ))}
      </dd>
    );
  return (
    <dl className="mcp-details">
      <dt>Runs</dt>
      <dd>In the sandbox.</dd>
      <dt>Reaches</dt>
      {lines(how.allow, "Nothing: it has no internet.")}
      <dt>Reads</dt>
      <dd>
        {how.read.map((x) => (
          <div key={x} className="mcp-mono">
            {x}
          </div>
        ))}
        <div>Its program's folder{how.read.length === 0 ? ", nothing else." : "."}</div>
      </dd>
      {how.executables.length > 0 && (
        <>
          <dt>Also starts</dt>
          {lines(how.executables, "")}
        </>
      )}
      <dt>Writes</dt>
      <dd>
        Only its own folder
        {stateRoot !== null && (
          <>
            , <span className="mcp-mono">{`${stateRoot}/${id}`}</span>
          </>
        )}
        . Removing the server deletes it.
      </dd>
      {blocked.length > 0 && (
        <>
          <dt>Blocked recently</dt>
          <dd>
            {blocked.map((b) => (
              <div key={b.target} className="mcp-mono">
                {b.target} · {b.count} {b.count === 1 ? "time" : "times"}
              </div>
            ))}
            <div className="dn-help">A server that needs a host you trust can be given it in Edit.</div>
          </dd>
        </>
      )}
    </dl>
  );
}

function statusText(st: McpServerStatus | null): string {
  switch (st?.state) {
    case undefined:
      return "Not connected yet.";
    case "connected":
      return `${st.tools} ${st.tools === 1 ? "tool" : "tools"}`;
    case "connecting":
      return "Connecting…";
    case "signing_in":
      return st.message ?? "Finish signing in in your browser.";
    case "needs_auth":
      return st.message ?? "Sign in to use this server's tools.";
    case "failed":
      return st.message ?? "Couldn't connect.";
    case "needs_sandbox_permission":
      return st.message ?? "It needs the internet, and the sandbox needs your permission first.";
  }
}

function StatusBadge({ status }: { status: McpServerStatus | null }) {
  switch (status?.state) {
    case "connected":
      return <Badge tone="success">Connected</Badge>;
    case "failed":
      return <Badge tone="danger">Failed</Badge>;
    case "needs_auth":
      return <Badge tone="warning">Needs sign-in</Badge>;
    case "needs_sandbox_permission":
      return (
        <Badge tone="warning" icon={<KeyRound {...ICON} aria-hidden="true" />}>
          Needs permission
        </Badge>
      );
    case "signing_in":
      return <Badge tone="neutral">Signing in</Badge>;
    case "connecting":
      return <Badge tone="neutral">Connecting</Badge>;
    default:
      return <Badge tone="neutral">Not connected</Badge>;
  }
}

// ---- form

interface ValueRow {
  key: number;
  name: string;
  secret: boolean;
  value: string;
  /** A secret is stored; an empty value keeps it. */
  stored: boolean;
}

let rowKey = 0;
const toRows = (v: McpValueView[]): ValueRow[] =>
  v.map((x) => ({ key: ++rowKey, name: x.name, secret: x.secret, value: x.value ?? "", stored: x.stored }));

/** Names that should hold a secret (mirrors dn-tools' rule, which refuses plain values). */
const looksSecret = (name: string) =>
  /KEY|TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIAL|AUTHORIZATION|COOKIE|SESSION|PRIVATE|DATABASE_URL|CONNECTION_STRING|(^|[^A-Z0-9])(O?AUTH|BASICAUTH|PAT|DSN)([^A-Z0-9]|$)/i.test(
    name.replace(/-/g, "_"),
  );

/** A host:port as the sandbox's allow list takes it (a name, not an address). */
function hostProblem(entry: string): string | null {
  const m = /^(\*\.)?([^:\s]+):(\d{1,5})$/.exec(entry);
  const port = m === null ? 0 : Number(m[3]);
  if (m === null || port < 1 || port > 65535) {
    return `${entry} isn't a host:port. Use a name and a port, like api.example.com:443.`;
  }
  if (/^[\d.]+$/.test(m[2] ?? "") || (m[2] ?? "").includes("[")) return "Use a host name, not an IP address.";
  return null;
}

const lines = (text: string) =>
  text
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l !== "");

function ServerForm({
  api,
  server,
  focusHow,
  blocked,
  stateRoot,
  localAllowed,
  closeAsk,
  onBusy,
  onSave,
  onCancel,
}: {
  api: Api;
  server: McpServerView | null;
  /** Opened by "Edit server" on a server with no choice: focus goes to the group. */
  focusHow: boolean;
  /** What its proxy refused (Edit only). */
  blocked: { target: string; count: number }[];
  stateRoot: string | null;
  localAllowed: boolean;
  /** Goes up each time the dialog is asked to close: unsaved text asks before it is lost. */
  closeAsk: number;
  onBusy: (busy: boolean) => void;
  onSave: (input: McpServerInput) => Promise<void>;
  onCancel: () => void;
}) {
  const t = server?.transport;
  const [kind, setKind] = useState<"stdio" | "streamable_http">(
    t?.type ?? (localAllowed ? "stdio" : "streamable_http"),
  );
  const [name, setName] = useState(server?.name ?? "");
  const [id, setId] = useState(server?.id ?? "");
  const [command, setCommand] = useState(t?.type === "stdio" ? t.command : "");
  const [args, setArgs] = useState(t?.type === "stdio" ? t.args.join("\n") : "");
  const [env, setEnv] = useState<ValueRow[]>(t?.type === "stdio" ? toRows(t.env) : []);
  const [url, setUrl] = useState(t?.type === "streamable_http" ? t.url : "");
  const [headers, setHeaders] = useState<ValueRow[]>(t?.type === "streamable_http" ? toRows(t.headers) : []);
  const [oauth, setOauth] = useState(t?.type === "streamable_http" && t.oauth !== null);
  const [scopes, setScopes] = useState(t?.type === "streamable_http" ? (t.oauth?.scopes.join(" ") ?? "") : "");
  const [clientId, setClientId] = useState(t?.type === "streamable_http" ? (t.oauth?.client_id ?? "") : "");
  // How it runs. A new server starts in the sandbox; one with no choice has to pick.
  const was = t?.type === "stdio" ? t.sandbox : null;
  const [how, setHow] = useState<"sandboxed" | "unsandboxed" | null>(
    was === null ? "sandboxed" : was.mode === "missing" ? null : was.mode,
  );
  const [allow, setAllow] = useState(was?.mode === "sandboxed" ? was.allow.join("\n") : "");
  const [read, setRead] = useState<string[]>(was?.mode === "sandboxed" ? was.read : []);
  const [execs, setExecs] = useState(was?.mode === "sandboxed" ? was.executables.join("\n") : "");
  // Full access needs this tick every time it is saved. Limits: 1 GB and 2 minutes unless changed.
  const [trusted, setTrusted] = useState(false);
  const [memoryMb, setMemoryMb] = useState(String(t?.type === "stdio" ? t.memory_mb : 1024));
  const [callSeconds, setCallSeconds] = useState(String(t?.type === "stdio" ? t.call_seconds : 120));
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const formRef = useRef<HTMLFormElement>(null);
  const initial = useRef<string | null>(null);
  const snapshot = JSON.stringify([kind, name, id, command, args, env, url, headers, oauth, scopes, clientId, how, allow, read, execs, trusted, memoryMb, callSeconds]);
  if (initial.current === null) initial.current = snapshot;
  const dirty = snapshot !== initial.current;
  // Saved secrets aren't reused for a new address or program (including new arguments:
  // `npx pkg-a` vs `npx pkg-b`): they must be typed again.
  const argList = args
    .split("\n")
    .map((a) => a.trim())
    .filter((a) => a !== "");
  const moved =
    t !== undefined &&
    (t.type === "stdio"
      ? command.trim() !== t.command || JSON.stringify(argList) !== JSON.stringify(t.args)
      : url.trim() !== t.url);

  const howRef = useRef<HTMLInputElement>(null);
  // Focus starts on Name (or on the choice, from "Edit server"). The dialog puts it on its first
  // button as it opens, so this goes after.
  useEffect(() => {
    const timer = setTimeout(() => {
      (focusHow ? howRef.current : formRef.current?.querySelector<HTMLInputElement>("input"))?.focus();
    }, 0);
    return () => clearTimeout(timer);
  }, [focusHow]);
  useEffect(() => onBusy(saving), [saving, onBusy]);
  const asked = useRef(closeAsk);
  useEffect(() => {
    if (closeAsk === asked.current) return;
    asked.current = closeAsk;
    if (dirty) setConfirmDiscard(true);
    else onCancel();
  });

  // Suggest an id from the name while adding.
  const suggestedId = name
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40);

  const values = (rows: ValueRow[]) =>
    rows
      .filter((r) => r.name.trim() !== "" || r.value !== "")
      .map((r) => ({ name: r.name.trim(), secret: r.secret, value: r.secret && r.value === "" ? null : r.value }));

  const submit = async () => {
    setError(null);
    if (kind === "stdio" && how === null) {
      setError("Choose how it runs.");
      return;
    }
    let sandbox: McpSandboxInput | undefined;
    if (kind === "stdio" && how === "sandboxed") {
      if (!command.trim().startsWith("/") && !/^[A-Za-z]:[\\/]/.test(command.trim())) {
        setError(
          "A sandboxed server's command must be a full path, like /usr/local/bin/mcp-server-files. The sandbox doesn't search PATH.",
        );
        return;
      }
      for (const h of lines(allow)) {
        const problem = hostProblem(h);
        if (problem !== null) {
          setError(problem);
          return;
        }
      }
      sandbox = { mode: "sandboxed", allow: lines(allow), read, executables: lines(execs) };
    } else if (kind === "stdio") {
      if (!trusted) {
        setError("To run this program with your full access, tick “I trust this program”.");
        return;
      }
      sandbox = { mode: "unsandboxed", trusted };
    }
    const mb = Number(memoryMb);
    const secs = Number(callSeconds);
    if (kind === "stdio" && (!Number.isInteger(mb) || mb < 1 || mb > 65536)) {
      setError("The memory limit is a whole number of MB, from 1 to 65536.");
      return;
    }
    if (kind === "stdio" && (!Number.isInteger(secs) || secs < 1 || secs > 3600)) {
      setError("The time limit for a call is a whole number of seconds, from 1 to 3600.");
      return;
    }
    const finalId = server?.id ?? (id.trim() || suggestedId);
    if (finalId === "") {
      setError("Give the server a name.");
      return;
    }
    const input: McpServerInput = {
      id: finalId,
      name: name.trim() === "" ? null : name.trim(),
      transport:
        kind === "stdio"
          ? {
              type: "stdio",
              command: command.trim(),
              args: argList,
              env: values(env),
              ...(sandbox === undefined ? {} : { sandbox }),
              limits: { memory_mb: mb, call_seconds: secs },
            }
          : {
              type: "streamable_http",
              url: url.trim(),
              headers: values(headers),
              oauth,
              scopes: scopes.split(/[\s,]+/).filter((s) => s !== ""),
              client_id: clientId.trim() === "" ? null : clientId.trim(),
            },
    };
    setSaving(true);
    try {
      await onSave(input);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <form
      className="mcp-form"
      ref={formRef}
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <TextField label="Name" value={name} placeholder="e.g. Work files" onChange={(e) => setName(e.target.value)} />
      {server === null ? (
        <TextField
          label="ID"
          value={id}
          placeholder={suggestedId === "" ? "e.g. work-files" : suggestedId}
          help="Lowercase letters, digits, - and _. Tools are named after it; it can't change later."
          spellCheck={false}
          onChange={(e) => setId(e.target.value)}
        />
      ) : (
        <TextField label="ID" value={server.id} readOnly help="The ID can't change." />
      )}

      <fieldset className="mcp-kind">
        <legend>Where it runs</legend>
        {localAllowed && (
          <label>
            <input type="radio" name="mcp-kind" checked={kind === "stdio"} onChange={() => setKind("stdio")} disabled={server !== null} />
            On this computer (a program Almend starts)
          </label>
        )}
        <label>
          <input
            type="radio"
            name="mcp-kind"
            checked={kind === "streamable_http"}
            onChange={() => setKind("streamable_http")}
            disabled={server !== null}
          />
          Remote (an HTTPS address)
        </label>
        {!localAllowed && (
          <p className="dn-help">The Flatpak version of Almend runs in a sandbox and can't start programs on your computer, so only remote (HTTPS) servers work.</p>
        )}
      </fieldset>

      {kind === "stdio" ? (
        <>
          <fieldset className="mcp-how" aria-describedby={how === null ? "mcp-how-error" : undefined}>
            <legend>How it runs</legend>
            <label>
              <input
                type="radio"
                name="mcp-how"
                ref={howRef}
                checked={how === "sandboxed"}
                onChange={() => setHow("sandboxed")}
              />
              Sandboxed
            </label>
            {how === "sandboxed" && (
              <div className="mcp-how-body">
                <p className="dn-help">
                  It can read only the folders you list, write only in its own folder, and reach only the hosts you list.
                  Everything else is blocked.
                </p>
                <div className="dn-field">
                  <label htmlFor="mcp-allow">Allowed hosts</label>
                  <textarea
                    id="mcp-allow"
                    className="mcp-textarea"
                    rows={3}
                    value={allow}
                    placeholder="api.example.com:443"
                    spellCheck={false}
                    aria-describedby="mcp-allow-help"
                    onChange={(e) => setAllow(e.target.value)}
                  />
                  <span id="mcp-allow-help" className="dn-field-help">
                    One per line, as host:port. The server can reach only these. With none, it has no internet.
                  </span>
                </div>
                {blocked.length > 0 && (
                  <div className="mcp-blocked-chips">
                    <span className="dn-field-label">Blocked recently</span>
                    {blocked.map((b) => (
                      <span className="mcp-chip" key={b.target}>
                        <span className="mcp-mono">{b.target}</span>
                        {b.target.includes(":") && !lines(allow).includes(b.target) ? (
                          <Button
                            size="sm"
                            variant="ghost"
                            aria-label={`Add ${b.target} to allowed hosts`}
                            onClick={() => setAllow((a) => (a.trim() === "" ? b.target : `${a.replace(/\n+$/, "")}\n${b.target}`))}
                          >
                            Add
                          </Button>
                        ) : (
                          <span className="dn-help">{b.target.includes(":") ? "Added" : "Not a host"}</span>
                        )}
                      </span>
                    ))}
                  </div>
                )}
                <div className="dn-field" role="group" aria-labelledby="mcp-read-h">
                  <span id="mcp-read-h" className="dn-field-label">
                    Folders it may read
                  </span>
                  {read.map((f) => (
                    <div className="mcp-folder" key={f}>
                      <span className="mcp-mono">{f}</span>
                      <IconButton size="sm" label={`Remove ${f} from folders it may read`} onClick={() => setRead(read.filter((x) => x !== f))}>
                        <X {...ICON} aria-hidden="true" />
                      </IconButton>
                    </div>
                  ))}
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={<FolderPlus {...ICON} aria-hidden="true" />}
                    onClick={() => {
                      void api
                        .pickMcpFolder()
                        .then((p) => {
                          if (p !== null && !read.includes(p)) setRead((r) => (r.includes(p) ? r : [...r, p]));
                        })
                        .catch((e: unknown) => setError(errorMessage(e)));
                    }}
                  >
                    Add folder…
                  </Button>
                  <span className="dn-field-help">Read-only. It can also read its own program's folder.</span>
                </div>
                <details className="mcp-disclosure">
                  <summary>Other programs it starts</summary>
                  <div className="dn-field">
                    <label htmlFor="mcp-execs">Full paths, one per line</label>
                    <textarea
                      id="mcp-execs"
                      className="mcp-textarea"
                      rows={2}
                      value={execs}
                      spellCheck={false}
                      aria-describedby="mcp-execs-help"
                      onChange={(e) => setExecs(e.target.value)}
                    />
                    <span id="mcp-execs-help" className="dn-field-help">
                      Only if it starts another program, such as an interpreter's real binary. Full paths.
                    </span>
                  </div>
                </details>
                <p className="dn-help">
                  Its own folder:{" "}
                  <span className="mcp-mono">{stateRoot === null ? "its own folder in Almend's data folder" : `${stateRoot}/${server?.id ?? (id.trim() || suggestedId || "‹id›")}`}</span>. It can write
                  only here. Removing the server deletes it.
                </p>
              </div>
            )}
            <label>
              <input type="radio" name="mcp-how" checked={how === "unsandboxed"} onChange={() => setHow("unsandboxed")} />
              Run without sandbox <span className="mcp-warn-note">Runs with your full access</span>
            </label>
            {how === "unsandboxed" && (
              <div className="mcp-full-access" data-testid="full-access-confirm">
                <InlineMessage tone="warning">
                  This program can read and change your files and reach the internet, like any program you start
                  yourself. Choose this only for a program you trust.
                </InlineMessage>
                <p className="dn-help">
                  It will run: <span className="mcp-mono">{[command.trim() || "‹command›", ...argList].join(" ")}</span>
                </p>
                <label>
                  <input type="checkbox" checked={trusted} onChange={(e) => setTrusted(e.target.checked)} />I trust this
                  program
                </label>
              </div>
            )}
            {how === null && (
              <span id="mcp-how-error" className="dn-field-error">
                Choose how it runs
              </span>
            )}
          </fieldset>
          <TextField
            label="Command"
            value={command}
            placeholder="e.g. /usr/local/bin/mcp-server-files"
            help={
              how === "unsandboxed"
                ? "The program Almend starts. It runs with your full access, so add only programs you trust."
                : "The program Almend starts, with its full path. The sandbox doesn't search PATH."
            }
            spellCheck={false}
            onChange={(e) => setCommand(e.target.value)}
          />
          <div className="dn-field" data-testid="server-limits">
            <label htmlFor="mcp-memory">Memory limit (MB)</label>
            <input id="mcp-memory" inputMode="numeric" value={memoryMb} onChange={(e) => setMemoryMb(e.target.value)} />
            <label htmlFor="mcp-call-seconds">Longest a call may take (seconds)</label>
            <input
              id="mcp-call-seconds"
              inputMode="numeric"
              value={callSeconds}
              onChange={(e) => setCallSeconds(e.target.value)}
            />
            <p className="dn-help">
              The program is stopped if it uses more memory than this, and a call that takes longer is cancelled.
            </p>
          </div>
          <div className="dn-field">
            <label htmlFor="mcp-args">Arguments</label>
            <textarea
              id="mcp-args"
              className="mcp-textarea"
              rows={3}
              value={args}
              spellCheck={false}
              aria-describedby="mcp-args-help"
              onChange={(e) => setArgs(e.target.value)}
            />
            <span id="mcp-args-help" className="dn-field-help">
              One per line.
            </span>
          </div>
          <ValueRows label="Environment variables" what="variable" rows={env} onChange={setEnv} moved={moved} />
        </>
      ) : (
        <>
          <TextField
            label="Server address"
            type="url"
            value={url}
            placeholder="https://example.com/mcp"
            spellCheck={false}
            onChange={(e) => setUrl(e.target.value)}
          />
          <ValueRows label="Headers" what="header" rows={headers} onChange={setHeaders} moved={moved} />
          <Switch
            label="Sign in with the server's account (OAuth)"
            description="After saving, use Sign in to open the server's sign-in page in your browser."
            checked={oauth}
            onCheckedChange={setOauth}
          />
          {oauth && (
            <>
              <TextField label="Scopes (optional)" value={scopes} placeholder="e.g. read write" onChange={(e) => setScopes(e.target.value)} />
              <TextField
                label="Client ID (optional)"
                value={clientId}
                help="Only if the server gave you one; otherwise Almend registers itself."
                spellCheck={false}
                onChange={(e) => setClientId(e.target.value)}
              />
            </>
          )}
        </>
      )}

      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
      {confirmDiscard && (
        <InlineMessage
          tone="warning"
          action={
            <>
              <Button size="sm" variant="danger" onClick={onCancel}>
                Discard changes
              </Button>
              <Button size="sm" onClick={() => setConfirmDiscard(false)}>
                Keep editing
              </Button>
            </>
          }
        >
          You have unsaved changes.
        </InlineMessage>
      )}
      <div className="mcp-form-actions">
        <Button variant="ghost" disabled={saving} onClick={() => (dirty ? setConfirmDiscard(true) : onCancel())}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" loading={saving} disabled={kind === "stdio" && how === null}>
          {server === null ? "Add tool server" : "Save changes"}
        </Button>
      </div>
    </form>
  );
}

function ValueRows({
  label,
  what,
  rows,
  onChange,
  moved = false,
}: {
  label: string;
  what: string;
  rows: ValueRow[];
  onChange: (rows: ValueRow[]) => void;
  /** The address or program changed: saved secrets must be typed again. */
  moved?: boolean;
}) {
  const set = (key: number, patch: Partial<ValueRow>) =>
    onChange(
      rows.map((r) => {
        if (r.key !== key) return r;
        const next = { ...r, ...patch };
        // A secret-looking name becomes a secret (plain values are refused for it).
        if (patch.name !== undefined && !r.secret && looksSecret(next.name)) next.secret = true;
        return next;
      }),
    );
  return (
    <fieldset className="mcp-values">
      <legend>{label}</legend>
      {rows.length === 0 && <p className="dn-help">None.</p>}
      {rows.map((r) => (
        <div className="mcp-value-row" key={r.key}>
          <TextField
            label={`Name of ${what}`}
            value={r.name}
            spellCheck={false}
            onChange={(e) => set(r.key, { name: e.target.value })}
          />
          <TextField
            label={r.secret ? "Secret value" : "Value"}
            type={r.secret ? "password" : "text"}
            autoComplete="off"
            spellCheck={false}
            value={r.value}
            placeholder={r.secret && r.stored ? (moved ? "Type it again" : "Saved") : ""}
            onChange={(e) => set(r.key, { value: e.target.value })}
          />
          <label className="mcp-secret">
            <input
              type="checkbox"
              checked={r.secret}
              disabled={looksSecret(r.name)}
              onChange={(e) => set(r.key, { secret: e.target.checked, value: "" })}
            />
            Secret
          </label>
          <IconButton size="sm" label={`Remove ${what} ${r.name || ""}`.trim()} onClick={() => onChange(rows.filter((x) => x.key !== r.key))}>
            <X {...ICON} aria-hidden="true" />
          </IconButton>
        </div>
      ))}
      <Button
        size="sm"
        variant="ghost"
        icon={<Plus {...ICON} aria-hidden="true" />}
        onClick={() => onChange([...rows, { key: ++rowKey, name: "", secret: false, value: "", stored: false }])}
      >
        Add {what}
      </Button>
      <p className="dn-help">
        {moved
          ? "The address or program changed, so saved secrets aren't reused: type them again."
          : "Secret values are kept in your system keychain and are never shown again. Leave a saved one empty to keep it."}
      </p>
    </fieldset>
  );
}
