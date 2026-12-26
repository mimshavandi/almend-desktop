// Demo and test host. It plays the desktop shell: holds a store, applies model operations,
// shows the artifact panel. Tests drive it through the buttons and `window.dnDemo`.
import { ArtifactView, MemoryArtifactStore, versionLabel, StoreError, type Artifact, type ArtifactFile, type ArtifactOp, type ArtifactType, type BridgeReply, type BridgeSession } from "../src/index";
import { SAMPLES } from "./samples";

const params = new URL(location.href).searchParams;
const frameUrl = params.get("frame") ?? "http://localhost:4175/frame/";
const CONV = "conv-demo";

const store = new MemoryArtifactStore();
const log = document.getElementById("log") as HTMLOListElement;
const panel = document.getElementById("panel") as HTMLElement;
const fixRequests: unknown[] = [];
const issueReports: unknown[] = [];

function note(text: string): void {
  const li = document.createElement("li");
  li.textContent = text;
  log.appendChild(li);
}

const networkAllowed = new Set<string>();
// A stand-in for the desktop app's bridge (apps/desktop/src/artifact_bridge.rs): sessions per
// render, storage per artifact, refused unless a test allows it. Tests read the log.
const bridgeLog: { session: number; method: string; params: unknown }[] = [];
const bridgeState = { allow: false, sessions: 0, open: new Set<number>(), stores: new Map<string, Map<string, string>>() };
function openBridge(a: Artifact): Promise<BridgeSession> {
  const session = ++bridgeState.sessions;
  bridgeState.open.add(session);
  const store = bridgeState.stores.get(a.id) ?? new Map<string, string>();
  bridgeState.stores.set(a.id, store);
  const refuse = (code: string, message: string): BridgeReply => ({ ok: false, error: { code, message } });
  return Promise.resolve({
    close: () => void bridgeState.open.delete(session),
    call: async (method, params) => {
      bridgeLog.push({ session, method, params });
      if (!bridgeState.open.has(session)) return refuse("ended", "This artifact was closed or shown again");
      if (!bridgeState.allow) return refuse("not_allowed", "Storage isn't allowed for this artifact");
      const p = params as { key?: string; value?: string };
      switch (method) {
        case "storage.get":
          return { ok: true, value: store.get(p.key ?? "") ?? null };
        case "storage.set":
          store.set(p.key ?? "", p.value ?? "");
          return { ok: true, value: null };
        case "storage.delete":
          return { ok: true, value: store.delete(p.key ?? "") };
        case "storage.keys":
          return { ok: true, value: [...store.keys()] };
        case "model.complete": {
          // Stands in for the app's model: it answers with the last turn it was sent.
          const turns = (params as { messages?: { content?: string }[] }).messages ?? [];
          return { ok: true, value: { text: `echo: ${turns[turns.length - 1]?.content ?? ""}` } };
        }
        case "files.open":
          // Stands in for the host's open dialog: a file named a.txt holding "hi".
          return { ok: true, value: { name: "a.txt", bytes: "aGk=" } };
        case "files.save":
          return { ok: true, value: { saved: (params as { name?: string }).name === "ok.txt" } };
        default:
          return refuse("unknown_method", `\`${method}\` isn't part of window.almend`);
      }
    },
  });
}

// Stands in for the host's version menu: the desktop app draws a "…" menu in the bar's slot.
const versionSelect = document.createElement("select");
versionSelect.setAttribute("aria-label", "Version");
versionSelect.dataset["testid"] = "version-select";

const fill = new URLSearchParams(location.search).has("fill");
if (fill) Object.assign(panel.style, { height: "600px", display: "flex", flexDirection: "column" });
const view = new ArtifactView(panel, {
  frameUrl,
  fill,
  bridge: (a) => openBridge(a),
  onShow: (a, v) => {
    versionSelect.replaceChildren(
      ...[...a.versions].reverse().map((x) => {
        const o = document.createElement("option");
        o.value = String(x.n);
        o.textContent = versionLabel(x);
        o.selected = x.n === v.n;
        return o;
      }),
    );
  },
  // The desktop app names the model and adds its AI-generated markers (ui/src/ai.ts) here.
  madeBy: (v) => (v.author === "model" ? "demo model" : null),
  mark: (a, v) =>
    v.author === "model" && a.artifact_type.kind === "html"
      ? v.content.replace(/<head>/i, '<head><meta name="generator" content="Almend (AI-generated with demo model)">')
      : v.content,
  allowNetwork: (id) => networkAllowed.has(id),
  // `?designcheck=1` plays the host turning the design check on (ADR-0040 §5.2).
  designCheck: params.get("designcheck") === "1",
  // The app's theme for the starter tokens: `?theme=light|dark` plays a forced one.
  theme: () => (params.get("theme") === "light" || params.get("theme") === "dark" ? (params.get("theme") as "light" | "dark") : "system"),
  onAllowNetwork: (id) => {
    networkAllowed.add(id);
    note(`network allowed for ${id}`);
  },
  onRestore: (id, n) => {
    const a = store.rollback(id, n);
    note(`rollback ${id} → v${a.versions.length} (restored v${n})`);
    void view.setArtifact(a);
  },
  onIssues: (req) => {
    issueReports.push(req);
  },
  onFix: (req) => {
    fixRequests.push(req);
    note(`fix request sent to model: v${req.version}, ${req.issues.length} problem(s): ${req.issues[0]?.message ?? ""}`);
  },
});

view.barSlot.append(versionSelect);
versionSelect.addEventListener("change", () => void view.showVersion(Number(versionSelect.value)));

let current: Artifact | null = null;

function apply(op: ArtifactOp): Artifact | null {
  try {
    const a = store.apply(CONV, op);
    current = a;
    note(`${op.op} → ${a.id} v${a.versions.length}`);
    void view.setArtifact(a);
    return a;
  } catch (e) {
    note(`${op.op} failed: ${e instanceof StoreError ? `${e.code}: ${e.message}` : String(e)}`);
    return null;
  }
}

const PAGE_V1 = `<!doctype html>
<html><head><style>
  body { font-family: system-ui, sans-serif; margin: 0; padding: 24px; background: linear-gradient(135deg,#fdf6e3,#e8f1f8); }
  .card { background: white; border-radius: 12px; padding: 20px 24px; box-shadow: 0 2px 12px rgba(0,0,0,.08); max-width: 420px; }
  h1 { margin: 0 0 8px; font-size: 22px; color: #1d3557; }
  button { font: inherit; padding: 6px 14px; border-radius: 6px; border: 0; background: #1d3557; color: white; cursor: pointer; }
  #count { font-weight: 700; }
</style></head>
<body><div class="card">
  <h1 id="greeting">Hello from version 1</h1>
  <p>Clicked <span id="count">0</span> times.</p>
  <button id="btn" type="button">Click me</button>
</div>
<script>
  let n = 0;
  document.getElementById("btn").addEventListener("click", () => { document.getElementById("count").textContent = String(++n); });
</script></body></html>`;

function byId(id: string): HTMLElement {
  return document.querySelector(`[data-testid="${id}"]`) as HTMLElement;
}

byId("op-create").addEventListener("click", () => {
  apply({ op: "create", artifact_type: { kind: "html" }, title: "Counter card", content: PAGE_V1 });
});
byId("op-update").addEventListener("click", () => {
  if (current) apply({ op: "update", id: current.id, old_str: "Hello from version 1", new_str: "Hello from version 2" });
});
byId("op-rewrite").addEventListener("click", () => {
  if (current) apply({ op: "rewrite", id: current.id, content: PAGE_V1.replace("version 1", "a rewrite") });
});
byId("op-break").addEventListener("click", () => {
  if (current) apply({ op: "update", id: current.id, old_str: "let n = 0;", new_str: "let n = 0; undefinedFunction();" });
});
for (const b of document.querySelectorAll<HTMLButtonElement>("[data-sample]")) {
  b.addEventListener("click", () => {
    const s = SAMPLES[b.dataset["sample"] ?? ""];
    if (s) apply({ op: "create", artifact_type: s.type, title: s.title, content: s.content });
  });
}

declare global {
  interface Window {
    dnDemo: {
      store: MemoryArtifactStore;
      view: ArtifactView;
      apply: typeof apply;
      show: (type: ArtifactType, content: string, opts?: { allowNetwork?: boolean }) => Promise<void>;
      /** A multi-file React version as the app delivers it (no store rules: tests forge tables). */
      showFiles: (files: ArtifactFile[]) => Promise<void>;
      bridge: { log: typeof bridgeLog; state: typeof bridgeState };
      fixRequests: unknown[];
      issueReports: unknown[];
    };
  }
}

window.dnDemo = {
  store,
  view,
  apply,
  fixRequests,
  issueReports,
  show: (type, content, opts = {}) => {
    const a = store.apply(CONV, { op: "create", artifact_type: type, title: "Test artifact", content });
    if (opts.allowNetwork) networkAllowed.add(a.id);
    current = a;
    return view.setArtifact(a);
  },
  bridge: { log: bridgeLog, state: bridgeState },
  showFiles: (files) => {
    const a: Artifact = {
      id: `files-${Date.now()}-${Math.random()}`,
      conversation_id: CONV,
      artifact_type: { kind: "react" },
      title: "Files artifact",
      versions: [{ n: 1, content: "", files, author: "model", parent_n: null, message_id: null, created_at: new Date().toISOString() }],
    };
    current = a;
    return view.setArtifact(a);
  },
};
