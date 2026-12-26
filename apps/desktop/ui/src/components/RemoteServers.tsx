import { List, Plus, RefreshCw, Settings2, Trash2, Wrench } from "lucide-react";
import { type RefObject, useCallback, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import {
  errorMessage,
  type FreePlanPreset,
  type KeyState,
  type ModelCatalog,
  type RemoteModelView,
  type RemoteServerStatus,
  type RemoteServerView,
  type ServerAddress,
} from "../ipc/types";
import { Dialog } from "./Dialog";
import { Badge, Button, EmptyState, ICON, IconButton, InlineMessage, Switch, TextField } from "./primitives";
import { ContextSize } from "./ContextSize";
import { SetDefault } from "./SetDefault";
import { useToast } from "./toast";
import { DataUseBadge, OPENROUTER_MODEL_USE, dataUseFor, hostsLine, usePresets } from "./FreePlans";

/** How long Undo stays on the toast after a server is removed (the backend keeps it 15 s). */
const UNDO_MS = 10_000;

/**
 * Settings › Models › Model servers (T-PRV-05, issue #113): OpenAI-compatible servers such
 * as Ollama, LM Studio, llama.cpp or vLLM, added by address with an optional key.
 * - Each server shows whether it answers now: Connected, Needs key, or Unreachable with Retry.
 * - Each model shows whether it makes tool calls, as the server reports it. When the server
 *   doesn't say, the user can turn tool calls on; nothing is assumed.
 * - Remove takes effect at once, with Undo for 10 seconds.
 * - A compact list: adding a server and each server's models open in a dialog (design
 *   ModelServersList).
 * - A server on this computer or the local network is asked whether it passes requests on
 *   to another service (design ModelServerForwarding, ADR-0022 §4a). Until it's answered,
 *   it counts as cloud.
 */
export function RemoteServersCard({
  api,
  catalog,
  onCatalog,
}: {
  api: Api;
  catalog: ModelCatalog;
  onCatalog: (c: ModelCatalog) => void;
}) {
  const toast = useToast();
  const [busy, setBusy] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [status, setStatus] = useState<Record<string, RemoteServerStatus | "checking">>({});
  const [modelsOf, setModelsOf] = useState<string | null>(null);
  const [addBusy, setAddBusy] = useState(false);
  const addRef = useRef<HTMLButtonElement>(null);
  const servers = catalog.remote_servers;
  const presets = usePresets(api);
  const [answering, setAnswering] = useState<RemoteServerView | null>(null);
  // An id, not a copy: the dialog always shows the server as the catalog has it now.
  const [editingId, setEditingId] = useState<string | null>(null);
  const editing = servers.find((r) => r.id === editingId) ?? null;
  const [announce, setAnnounce] = useState("");
  const changeRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const returnTo = useRef<HTMLElement | null>(null);

  const check = useCallback(
    async (id: string) => {
      setStatus((s) => ({ ...s, [id]: "checking" }));
      try {
        const st = await api.checkRemoteServer(id);
        setStatus((s) => ({ ...s, [id]: st }));
      } catch (e) {
        setStatus((s) => ({ ...s, [id]: { state: "unreachable", message: errorMessage(e) } }));
      }
    },
    [api],
  );

  // Check each server once when it appears (and again after Refresh or Retry).
  const ids = servers.map((s) => s.id).join(",");
  useEffect(() => {
    for (const id of ids.split(",").filter(Boolean)) {
      if (status[id] === undefined) void check(id);
    }
    // `status` is read only to skip servers already checked, so it isn't a dependency.
  }, [ids, check]);

  const refresh = async (s: RemoteServerView) => {
    setBusy(`refresh:${s.id}`);
    try {
      onCatalog(await api.refreshRemoteServer(s.id));
      toast({ tone: "success", title: `${s.name}: model list updated` });
      void check(s.id);
    } catch (e) {
      toast({ tone: "error", title: `Couldn't refresh ${s.name}. ${errorMessage(e)}` });
    } finally {
      setBusy(null);
    }
  };

  const remove = async (s: RemoteServerView) => {
    setBusy(`remove:${s.id}`);
    try {
      onCatalog(await api.removeRemoteServer(s.id));
      toast({
        tone: "info",
        title: `${s.name} removed`,
        duration: UNDO_MS,
        action: {
          label: "Undo",
          onAction: () => {
            void api
              .restoreRemoteServer(s.id)
              .then((c) => {
                onCatalog(c);
                toast({ tone: "success", title: `${s.name} restored` });
              })
              .catch((e: unknown) => toast({ tone: "error", title: errorMessage(e) }));
          },
        },
      });
    } catch (e) {
      toast({ tone: "error", title: `Couldn't remove ${s.name}. ${errorMessage(e)}` });
    } finally {
      setBusy(null);
    }
  };

  const setTools = async (s: RemoteServerView, m: RemoteModelView, enabled: boolean) => {
    try {
      onCatalog(await api.setRemoteModelTools(s.id, m.id, enabled));
    } catch (e) {
      toast({ tone: "error", title: errorMessage(e) });
    }
  };

  const addButton = (
    <Button
      ref={addRef}
      variant="primary"
      icon={<Plus {...ICON} aria-hidden="true" />}
      data-testid="add-model-server"
      onClick={() => setAdding(true)}
    >
      Add model server
    </Button>
  );
  const shownModels = servers.find((s) => s.id === modelsOf) ?? null;

  return (
    <section className="card" aria-labelledby="remote-h" data-testid="remote-servers">
      <div className="card-head">
        <h2 id="remote-h">Model servers</h2>
        {servers.length > 0 && addButton}
      </div>
      <p className="dn-help">
        Ollama, LM Studio, llama.cpp, vLLM or any server with an OpenAI-compatible API. Servers on this computer or your
        local network can use http://; any other server needs https://. Messages in chats that use a server's models are sent
        to that server.
      </p>
      {servers.length === 0 ? (
        <EmptyState title="No model servers yet" action={addButton}>
          Add the address of a server you run, such as http://localhost:11434 for Ollama.
        </EmptyState>
      ) : (
        <ul className="compact-list">
          {servers.map((s) => (
            <li key={s.id} className="compact-item" data-testid="remote-server">
              <div className="row-main">
                <span className="row-title">
                  {s.name} <StatusBadge status={status[s.id]} keyState={s.key} onRetry={() => void check(s.id)} />{" "}
                  <PlaceBadge server={s} />
                </span>
                <span className="dn-help">
                  {s.base_url} · {s.models.length === 1 ? "1 model" : `${s.models.length} models`}
                </span>
                <PresetLine preset={presets?.find((p) => p.id === s.preset) ?? null} />
                <PlaceHelp
                  server={s}
                  onAnswer={(el) => {
                    returnTo.current = el;
                    setAnswering(s);
                  }}
                />
              </div>
              <div className="compact-icons">
                <IconButton
                  size="sm"
                  label={`Models of ${s.name}`}
                  onClick={(e) => {
                    returnTo.current = e.currentTarget;
                    setModelsOf(s.id);
                  }}
                >
                  <List {...ICON} aria-hidden="true" />
                </IconButton>
                <IconButton
                  size="sm"
                  label={`Settings of ${s.name}`}
                  ref={(el) => {
                    changeRefs.current[s.id] = el;
                  }}
                  onClick={(e) => {
                    returnTo.current = e.currentTarget;
                    setEditingId(s.id);
                  }}
                >
                  <Settings2 {...ICON} aria-hidden="true" />
                </IconButton>
                <IconButton
                  size="sm"
                  label={`Refresh ${s.name}`}
                  aria-busy={busy === `refresh:${s.id}`}
                  onClick={() => {
                    if (busy === null) void refresh(s);
                  }}
                >
                  <RefreshCw {...ICON} className={busy === `refresh:${s.id}` ? "dn-spin" : undefined} aria-hidden="true" />
                </IconButton>
                <IconButton
                  size="sm"
                  label={`Remove ${s.name}`}
                  aria-busy={busy === `remove:${s.id}`}
                  onClick={() => {
                    if (busy === null) void remove(s);
                  }}
                >
                  <Trash2 {...ICON} aria-hidden="true" />
                </IconButton>
              </div>
            </li>
          ))}
        </ul>
      )}
      <Dialog
        open={adding}
        onOpenChange={(o) => {
          // While Add is running the dialog stays: closing it then could add the server twice.
          if (o || !addBusy) setAdding(o);
        }}
        title="Add model server"
        size="medium"
        returnFocusTo={addRef}
        testId="add-server-dialog"
      >
        <AddServerForm api={api} onCatalog={onCatalog} onBusy={setAddBusy} onDone={() => setAdding(false)} />
      </Dialog>
      {shownModels !== null && (
        <Dialog
          open
          onOpenChange={(o) => {
            if (!o) setModelsOf(null);
          }}
          title={`Models of ${shownModels.name}`}
          description={shownModels.models.length === 1 ? "1 model" : `${shownModels.models.length} models`}
          returnFocusTo={returnTo}
          testId="server-models-dialog"
        >
          {shownModels.models.length === 0 && (
            <InlineMessage tone="info">
              The server has no models yet. Load or download one there, then choose Refresh.
            </InlineMessage>
          )}
          {shownModels.models.map((m) => (
            <ModelRow
              key={m.id}
              api={api}
              server={shownModels.name}
              model={m}
              freeModel={shownModels.preset === "openrouter-free"}
              onTools={(on) => void setTools(shownModels, m, on)}
            />
          ))}
        </Dialog>
      )}
      <div className="dn-visually-hidden" role="status" aria-live="polite" data-testid="forwarding-announce">
        {announce}
      </div>
      {answering !== null && (
        <ForwardingDialog
          server={answering}
          returnTo={returnTo}
          onCancel={() => setAnswering(null)}
          onSave={async (forwards) => {
            const c = await api.setRemoteServerForwards(answering.id, forwards);
            onCatalog(c);
            const id = answering.id;
            const saved = c.remote_servers.find((r) => r.id === id);
            // Focus goes to the row's Change button, which exists once it's answered.
            returnTo.current = null;
            setAnswering(null);
            setTimeout(() => changeRefs.current[id]?.focus(), 0);
            if (saved !== undefined) setAnnounce(`${saved.name}: ${placeLabel(saved)}`);
          }}
        />
      )}
      {editing !== null && (
        <ServerSettingsDialog
          server={editing}
          returnTo={returnTo}
          onCancel={() => setEditingId(null)}
          onUpdate={async (name, apiKey, removeKey) => {
            onCatalog(await api.updateRemoteServer(editing.id, name, apiKey, removeKey));
          }}
          onForwards={async (forwards) => {
            onCatalog(await api.setRemoteServerForwards(editing.id, forwards));
          }}
          onDone={(saved) => {
            setEditingId(null);
            if (saved) toast({ tone: "success", title: "Settings saved" });
          }}
        />
      )}
    </section>
  );
}

/**
 * A server's settings: its name, its key and, for a server on this computer or the network,
 * whether it passes requests on. A new key is tried on the server before it's saved, and
 * it goes only to the system keychain. The address can't change: add the other address as a
 * new server.
 */
function ServerSettingsDialog({
  server: s,
  returnTo,
  onCancel,
  onUpdate,
  onForwards,
  onDone,
}: {
  server: RemoteServerView;
  returnTo: RefObject<HTMLElement | null>;
  onCancel: () => void;
  onUpdate: (name: string, apiKey: string | null, removeKey: boolean) => Promise<void>;
  onForwards: (forwards: boolean) => Promise<void>;
  onDone: (saved: boolean) => void;
}) {
  const [name, setName] = useState(s.name);
  const [apiKey, setApiKey] = useState("");
  const [removeKey, setRemoveKey] = useState(false);
  const [forwards, setForwards] = useState<boolean | null>(s.forwards);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const local = s.address.place !== "cloud";
  // A free plan's server needs its key; any other server works without one.
  const canRemove = s.key === "saved" && (s.preset ?? null) === null;
  // Compared with the server as it is now, so after a save that half failed, Save again
  // sends only what still differs (a key once saved is cleared from the field).
  const save = async () => {
    setSaving(true);
    setError(null);
    let saved = false;
    try {
      if (name.trim() !== s.name || apiKey.trim() !== "" || removeKey) {
        await onUpdate(name, apiKey.trim() === "" ? null : apiKey, removeKey);
        saved = true;
        setApiKey("");
        setRemoveKey(false);
      }
      if (local && forwards !== null && forwards !== s.forwards) {
        await onForwards(forwards);
        saved = true;
      }
      onDone(saved);
    } catch (e) {
      setError(saved ? `The name and key are saved, but not the answer. ${errorMessage(e)}` : errorMessage(e));
      setSaving(false);
    }
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => {
        // A save in progress may already have changed the key: the dialog stays until it ends.
        if (!o && !saving) onCancel();
      }}
      title={`Settings of ${s.name}`}
      description={s.base_url}
      size="medium"
      returnFocusTo={returnTo}
      testId="server-settings-dialog"
    >
      <form
        className="mcp-form"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <TextField label="Name" value={name} maxLength={60} onChange={(e) => setName(e.target.value)} />
        <TextField
          label="New API key"
          type="password"
          autoComplete="off"
          spellCheck={false}
          value={apiKey}
          disabled={removeKey}
          onChange={(e) => setApiKey(e.target.value)}
          help={
            s.key === "saved"
              ? "Leave empty to keep the current key. A new key is tried on the server, then saved in your system keychain."
              : "Optional. It's tried on the server, then saved in your system keychain."
          }
        />
        {canRemove && (
          <Switch
            label="Remove the key"
            description="The server is then used without a key."
            checked={removeKey}
            onCheckedChange={(v) => {
              setRemoveKey(v);
              if (v) setApiKey("");
            }}
          />
        )}
        {local && (
          <ForwardingQuestion
            value={forwards}
            onChange={setForwards}
            namedHost={s.address.named ? hostOf(s.base_url) : null}
            help="Content from services like Gmail goes to a local server without asking. To a cloud one, only if you've allowed it."
          />
        )}
        {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
        <div className="mcp-form-actions">
          <Button variant="ghost" disabled={saving} onClick={onCancel}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" loading={saving}>
            Save
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

/** The Badge text for where a server answers. */
function placeLabel(s: RemoteServerView): string {
  if (s.address.place === "cloud") return "Cloud";
  if (s.forwards === null) return "Not answered";
  if (s.forwards) return "Passes requests on";
  return s.address.place === "this_computer" ? "On this computer" : "On your network";
}

function PlaceBadge({ server: s }: { server: RemoteServerView }) {
  return (
    <Badge tone={s.address.place !== "cloud" && s.forwards === null ? "warning" : "neutral"}>
      {placeLabel(s)}
    </Badge>
  );
}

/** The help line under the address, with Answer while it isn't answered. */
function PlaceHelp({ server: s, onAnswer }: { server: RemoteServerView; onAnswer: (el: HTMLElement) => void }) {
  if (s.address.place === "cloud" || s.forwards === false) return null;
  if (s.forwards === true) return <span className="dn-help">Almend treats it as a cloud service.</span>;
  return (
    <span className="dn-help">
      Almend treats it as a cloud service. Answer to change that.{" "}
      <Button size="sm" variant="ghost" aria-label={`Answer for ${s.name}`} onClick={(e) => onAnswer(e.currentTarget)}>
        Answer
      </Button>
    </span>
  );
}

/**
 * Does this server send requests on to another service? Neither answer is preselected.
 * `host` is the address's host when it's a name, for the help under "answers by itself".
 */
function ForwardingQuestion({
  value,
  onChange,
  namedHost,
  help,
}: {
  value: boolean | null;
  onChange: (forwards: boolean) => void;
  namedHost: string | null;
  help: string;
}) {
  const name = useId();
  const helpId = useId();
  return (
    <fieldset className="mcp-kind" aria-describedby={helpId} data-testid="forwarding-question">
      <legend>Does this server send requests on to another service?</legend>
      <label>
        <input type="radio" name={name} checked={value === false} onChange={() => onChange(false)} />
        No, it answers by itself
        <span className="dn-help"> Like Ollama or LM Studio running a model on this computer.</span>
      </label>
      <label>
        <input type="radio" name={name} checked={value === true} onChange={() => onChange(true)} />
        Yes, it passes them on
        <span className="dn-help"> Like a proxy or gateway that sends them to a cloud provider.</span>
      </label>
      <p className="dn-help" id={helpId}>
        {help}
      </p>
      {value === false && namedHost !== null && (
        <p className="dn-help" data-testid="named-host-help">
          Almend trusts this server by its name, {namedHost}. If that name could later point to another machine, use its IP
          address instead.
        </p>
      )}
    </fieldset>
  );
}

function hostOf(url: string): string | null {
  try {
    return new URL(url.trim()).hostname;
  } catch {
    return null;
  }
}

function ForwardingDialog({
  server: s,
  returnTo,
  onCancel,
  onSave,
}: {
  server: RemoteServerView;
  returnTo: RefObject<HTMLElement | null>;
  onCancel: () => void;
  onSave: (forwards: boolean) => Promise<void>;
}) {
  const [value, setValue] = useState<boolean | null>(s.forwards);
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  const save = async () => {
    if (value === null) return;
    setSaving(true);
    setFailed(false);
    try {
      await onSave(value);
    } catch {
      setFailed(true);
      setSaving(false);
    }
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => {
        if (!o) onCancel();
      }}
      title={`Where ${s.name} answers`}
      size="medium"
      returnFocusTo={returnTo}
      testId="forwarding-dialog"
    >
      <ForwardingQuestion
        value={value}
        onChange={setValue}
        namedHost={s.address.named ? hostOf(s.base_url) : null}
        help="Content from services like Gmail goes to a local server without asking. To a cloud one, only if you've allowed it."
      />
      {failed && <InlineMessage tone="error">Couldn't save your answer. Try again.</InlineMessage>}
      <div className="mcp-form-actions">
        <Button variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        <Button variant="primary" loading={saving} disabled={value === null} onClick={() => void save()}>
          Save
        </Button>
      </div>
    </Dialog>
  );
}

function StatusBadge({
  status,
  keyState,
  onRetry,
}: {
  status: RemoteServerStatus | "checking" | undefined;
  keyState: KeyState;
  onRetry: () => void;
}) {
  if (status === undefined || status === "checking") {
    return <Badge tone="neutral">Checking…</Badge>;
  }
  if (status.state === "connected") {
    return <Badge tone="success">Connected</Badge>;
  }
  if (status.state === "needs_key") {
    return (
      <span className="row-actions" title={status.message}>
        <Badge tone="warning">
          {keyState === "saved" ? "Key refused" : keyState === "none" ? "Needs key" : "Key unreadable"}
        </Badge>
      </span>
    );
  }
  return (
    <span className="row-actions" title={status.message}>
      <Badge tone="danger">Unreachable</Badge>
      <Button size="sm" variant="ghost" onClick={onRetry}>
        Retry
      </Button>
    </span>
  );
}

/** Ollama's cloud models, and those it couldn't check, count as cloud (ADR-0022 §4a). */
function CloudBadge({ model: m }: { model: RemoteModelView }) {
  if (m.ollama_cloud) return <Badge tone="neutral">Ollama cloud</Badge>;
  if (m.ollama_unchecked) return <Badge tone="warning">Not checked</Badge>;
  return null;
}

function CloudNote({ model: m }: { model: RemoteModelView }) {
  if (m.ollama_cloud) return <span className="dn-help">Ollama runs this model on its cloud.</span>;
  if (m.ollama_unchecked)
    return (
      <span className="dn-help">
        Almend couldn't check whether Ollama runs this model on its cloud, so it treats it as cloud. Choose Refresh to
        check again.
      </span>
    );
  return null;
}

/** A server added from a free plan: its limits and what the provider does with prompts (#854). */
function PresetLine({ preset }: { preset: FreePlanPreset | null }) {
  if (preset === null) return null;
  const use = dataUseFor(preset, undefined);
  return (
    <span className="free-plan-data">
      <span className="dn-help">Free plan · {preset.limits}</span>
      {use !== null && <DataUseBadge use={use} />}
    </span>
  );
}

function ModelRow({
  api,
  server,
  model: m,
  freeModel = false,
  onTools,
}: {
  api: Api;
  server: string;
  model: RemoteModelView;
  /** An OpenRouter free model: show its host and that its data use is unclear. */
  freeModel?: boolean;
  onTools: (on: boolean) => void;
}) {
  const size = (
    <>
      {freeModel && (
        <span className="free-plan-data">
          <span className="dn-help">{hostsLine(m.hosts)}</span>
          <DataUseBadge use={OPENROUTER_MODEL_USE} />
        </span>
      )}
      {m.embedding ? null : <ContextSize api={api} modelRef={m.model_ref} name={m.id} provider={server} />}
    </>
  );
  if (!m.embedding && !m.tool_support_reported) {
    return (
      <div className="row" data-testid="remote-model" data-model={m.id}>
        <div className="row-main">
          <Switch
            label={`${m.id}: tool calls`}
            description="The server doesn't say whether this model makes tool calls. Turn this on only if it does: without them it can't make artifacts or use tools."
            checked={m.tool_support === "supported"}
            onCheckedChange={onTools}
          />
          <CloudNote model={m} />
          {size}
        </div>
        <CloudBadge model={m} />
        <span className="row-actions">
          <SetDefault modelRef={m.model_ref} name={m.id} />
        </span>
      </div>
    );
  }
  return (
    <div className="row" data-testid="remote-model" data-model={m.id}>
      <div className="row-main">
        <span className="row-title">{m.id}</span>
        <CloudNote model={m} />
        {size}
      </div>
      <CloudBadge model={m} />
      {m.embedding ? (
        <Badge tone="neutral">Embeddings</Badge>
      ) : m.tool_support === "supported" ? (
        <Badge tone="success" icon={<Wrench size={12} strokeWidth={1.5} aria-hidden="true" />}>
          Tool calls
        </Badge>
      ) : (
        <Badge tone="neutral">No tool calls</Badge>
      )}
      <span className="row-actions">
        <SetDefault modelRef={m.model_ref} name={m.id} />
      </span>
    </div>
  );
}

function AddServerForm({
  api,
  onCatalog,
  onBusy,
  onDone,
}: {
  api: Api;
  onCatalog: (c: ModelCatalog) => void;
  onBusy: (busy: boolean) => void;
  onDone: () => void;
}) {
  const toast = useToast();
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [key, setKey] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [address, setAddress] = useState<ServerAddress | null>(null);
  // The answer to the forwarding question, with the address it was given for.
  const [answer, setAnswer] = useState<{ place: string; host: string | null; value: boolean } | null>(null);

  // Ask the forwarding question only for an address on this computer or the network.
  useEffect(() => {
    let live = true;
    // Until the new address is known, the question isn't shown (an answer then would be
    // for the old one).
    setAddress(null);
    if (url.trim() === "") return;
    api
      .serverAddress(url)
      .then((a) => {
        if (live) setAddress(a);
      })
      .catch(() => {
        if (live) setAddress(null);
      });
    return () => {
      live = false;
    };
  }, [api, url]);
  const local = address !== null && address.place !== "cloud";
  // The answer is about one address: a new place or host asks again. It is dropped while
  // rendering, never in an effect, so the question never shows a stale answer.
  const host = hostOf(url);
  const place = address?.place ?? "";
  if (answer !== null && (answer.place !== place || answer.host !== host)) setAnswer(null);
  const forwards = answer !== null && answer.place === place && answer.host === host ? answer.value : null;

  const add = async () => {
    if (url.trim() === "") {
      setError("Enter the server's address, for example http://localhost:11434.");
      return;
    }
    setBusy(true);
    onBusy(true);
    setError(null);
    try {
      const c = await api.addRemoteServer(name, url, key.trim() === "" ? null : key, local ? forwards : null);
      onCatalog(c);
      const added = c.remote_servers.at(-1);
      const n = added?.models.length ?? 0;
      toast({
        tone: "success",
        title: `${added?.name ?? "Server"} added: ${n === 0 ? "no models yet" : n === 1 ? "1 model" : `${n} models`}`,
      });
      onBusy(false);
      onDone();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
      onBusy(false);
    }
  };

  return (
    <form
      className="mcp-form"
      data-testid="add-server-form"
      onSubmit={(e) => {
        e.preventDefault();
        void add();
      }}
    >
      <TextField
        label="Address"
        type="url"
        value={url}
        placeholder="http://localhost:11434"
        spellCheck={false}
        autoComplete="off"
        autoFocus
        data-testid="server-url"
        error={error}
        help="Ollama: http://localhost:11434 · LM Studio: http://localhost:1234 · /v1 is added if the address has no path."
        onChange={(e) => {
          setUrl(e.target.value);
          if (error !== null) setError(null);
        }}
      />
      {local && (
        <ForwardingQuestion
          value={forwards}
          onChange={(value) => setAnswer({ place, host, value })}
          namedHost={address.named ? hostOf(url) : null}
          help="Not sure? Leave it. Almend treats it as a cloud service until you answer."
        />
      )}
      <TextField
        label="Name (optional)"
        value={name}
        placeholder="e.g. Ollama on my Mac"
        data-testid="server-name"
        onChange={(e) => setName(e.target.value)}
      />
      <TextField
        label="API key (optional)"
        type="password"
        value={key}
        autoComplete="off"
        spellCheck={false}
        placeholder="Only if the server needs one"
        help="Saved in your system keychain."
        data-testid="server-key"
        onChange={(e) => setKey(e.target.value)}
      />
      <div className="mcp-form-actions">
        <Button variant="ghost" disabled={busy} onClick={onDone}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" loading={busy} data-testid="add-server">
          Add
        </Button>
      </div>
    </form>
  );
}
