// Runs first inside the sandboxed frame, before any artifact code. It reports size, runtime
// errors, console errors and CSP violations to the host with postMessage. It is NOT a security
// boundary: artifact code shares this realm and can forge or suppress any of these messages. The
// boundary is the iframe sandbox (opaque origin) plus CSP; see docs/security/artifact-sandbox.md.

import { CHANNEL, isForwardedKey, type FrameMessage } from "../protocol";
import type { SandboxIssue } from "../types";
import { followPageScheme } from "./scheme";

(() => {
  const script = document.currentScript as HTMLScriptElement | null;
  const nonce = script?.dataset["nonce"] ?? "";
  const post = (msg: FrameMessage): void => {
    try {
      window.parent.postMessage({ channel: CHANNEL, nonce, ...msg }, "*");
    } catch {
      // Parent gone (frame being torn down).
    }
  };
  const issue = (i: SandboxIssue): void => post({ type: "issue", issue: i });
  const str = (v: unknown): string => {
    if (v instanceof Error) return `${v.name}: ${v.message}`;
    if (typeof v === "string") return v;
    try {
      return JSON.stringify(v) ?? String(v);
    } catch {
      return String(v);
    }
  };

  // WebRTC is not governed by CSP connect-src, so a peer connection with an attacker's STUN
  // server would be a network channel. Engines must disable it (docs/security/artifact-sandbox.md);
  // as defence in depth, remove it here before artifact code runs...
  for (const name of [
    "RTCPeerConnection",
    "webkitRTCPeerConnection",
    "RTCDataChannel",
    "RTCSessionDescription",
    "RTCIceCandidate",
  ]) {
    try {
      Object.defineProperty(window, name, { value: undefined, configurable: false, writable: false });
    } catch {
      // Not present in this engine.
    }
  }

  // ...and stop nested frames, which would be fresh realms with their own copy. CSP frame-src
  // blocks fetched frames but not `srcdoc` ones, so remove every nested frame before it loads
  // (frame loads are asynchronous; mutation records are delivered first). Shadow roots made with
  // attachShadow are watched too; declarative shadow roots are neutralised by the host
  // (document.ts) and in the parsing APIs patched below.
  // Artifact code runs later in this realm and may patch prototypes, so the guard only uses
  // built-ins captured here.
  const apply = Reflect.apply;
  const getter = (proto: object, key: string): ((this: unknown) => unknown) => {
    const d = Object.getOwnPropertyDescriptor(proto, key);
    if (!d?.get) throw new Error(`no getter ${key}`);
    return d.get as (this: unknown) => unknown;
  };
  const nodeType = getter(Node.prototype, "nodeType");
  const addedNodes = getter(MutationRecord.prototype, "addedNodes");
  const listLength = getter(NodeList.prototype, "length");
  const listItem = NodeList.prototype.item;
  const localName = getter(Element.prototype, "localName");
  const matches = Element.prototype.matches;
  const qsaElement = Element.prototype.querySelectorAll;
  const qsaFragment = DocumentFragment.prototype.querySelectorAll;
  const qsaDocument = Document.prototype.querySelectorAll;
  const removeElement = Element.prototype.remove;
  const observe = MutationObserver.prototype.observe;
  const attachShadow = Element.prototype.attachShadow;
  const replace = String.prototype.replace;
  const FRAMES = "iframe,frame,object,embed,portal,fencedframe";
  const ELEMENT = 1;
  const DOCUMENT = 9;
  const FRAGMENT = 11;

  const removeFrames = (root: Node): void => {
    const type = apply(nodeType, root, []) as number;
    const found: Element[] = [];
    if (type === ELEMENT && apply(matches, root, [FRAMES])) found[found.length] = root as Element;
    const qsa = type === ELEMENT ? qsaElement : type === FRAGMENT ? qsaFragment : type === DOCUMENT ? qsaDocument : null;
    if (qsa) {
      const list = apply(qsa, root, [FRAMES]) as NodeList;
      const n = apply(listLength, list, []) as number;
      for (let i = 0; i < n; i++) found[found.length] = apply(listItem, list, [i]) as Element;
    }
    for (let i = 0; i < found.length; i++) {
      const el = found[i] as Element;
      apply(removeElement, el, []);
      issue({ kind: "csp", message: `Blocked by the sandbox: nested <${String(apply(localName, el, []))}>`, detail: "Artifacts cannot embed frames." });
    }
  };
  const observer = new MutationObserver((records) => {
    for (let i = 0; i < records.length; i++) {
      const list = apply(addedNodes, records[i], []) as NodeList;
      const n = apply(listLength, list, []) as number;
      for (let j = 0; j < n; j++) removeFrames(apply(listItem, list, [j]) as Node);
    }
  });
  const watch = (root: Node): void => {
    apply(observe, observer, [root, { childList: true, subtree: true }]);
    removeFrames(root);
  };
  watch(document);
  Element.prototype.attachShadow = function (this: Element, init: ShadowRootInit): ShadowRoot {
    const root = apply(attachShadow, this, [init]) as ShadowRoot;
    watch(root);
    return root;
  };
  // Declarative shadow DOM (`<template shadowrootmode>`) would create closed roots that nothing
  // can observe; rename the attribute in every API that parses it.
  const DSD = /shadowrootmode/gi;
  const noDsd = (html: unknown): string => apply(replace, String(html), [DSD, "data-dn-blocked"]) as string;
  const docProto = Document.prototype as unknown as Record<string, (...a: unknown[]) => unknown>;
  for (const m of ["write", "writeln"]) {
    const orig = docProto[m];
    if (orig) docProto[m] = function (this: Document, ...a: unknown[]) { return apply(orig, this, a.map(noDsd)); };
  }
  for (const proto of [Element.prototype, ShadowRoot.prototype] as unknown as Record<string, (...a: unknown[]) => unknown>[]) {
    const orig = proto["setHTMLUnsafe"];
    if (orig) proto["setHTMLUnsafe"] = function (this: unknown, h: unknown, o?: unknown) { return apply(orig, this, [noDsd(h), o]); };
  }
  const docCtor = Document as unknown as Record<string, (...a: unknown[]) => unknown>;
  const parseUnsafe = docCtor["parseHTMLUnsafe"];
  if (parseUnsafe) docCtor["parseHTMLUnsafe"] = (h: unknown, o?: unknown) => apply(parseUnsafe, Document, [noDsd(h), o]);

  // Session history is shared with the host page: WebKit lets a sandboxed frame's
  // history.back()/go() move the app itself. Artifacts get no history or Navigation API
  // traversal. Locked (non-writable, non-configurable) so artifact code can't put them back.
  const blockHistory = (proto: object | undefined, names: string[], label: string): void => {
    if (!proto) return;
    for (const name of names) {
      try {
        Object.defineProperty(proto, name, {
          value: function blocked(): undefined {
            issue({ kind: "csp", message: `Blocked by the sandbox: ${label}.${name}()`, detail: "Artifacts cannot use session history." });
            return undefined;
          },
          writable: false,
          configurable: false,
        });
      } catch {
        // Already locked.
      }
    }
  };
  blockHistory(History.prototype, ["back", "forward", "go", "pushState", "replaceState"], "history");
  const nav = (window as unknown as { Navigation?: { prototype: object } }).Navigation;
  blockHistory(nav?.prototype, ["back", "forward", "traverseTo", "navigate", "reload"], "navigation");

  window.addEventListener("error", (e: ErrorEvent) => {
    const where = e.filename ? ` (line ${e.lineno}:${e.colno})` : "";
    // WebKit hides the details of errors in sandboxed frames ("Script error.", no error object).
    const muted = !e.error && /^script error\.?$/i.test(e.message);
    const message = muted
      ? "A script in this artifact threw an error (this engine hides the details for sandboxed content)"
      : e.message || str(e.error);
    issue({ kind: "error", message, detail: `${e.error?.stack ?? ""}${where}`.trim() });
  });
  window.addEventListener("unhandledrejection", (e: PromiseRejectionEvent) => {
    issue({ kind: "unhandledrejection", message: str(e.reason), detail: (e.reason as Error | undefined)?.stack ?? "" });
  });
  document.addEventListener("securitypolicyviolation", (e: SecurityPolicyViolationEvent) => {
    issue({
      kind: /^(https?|wss?):/i.test(e.blockedURI) ? "network" : "csp",
      message: `Blocked by the sandbox: ${e.effectiveDirective} ${e.blockedURI || "(inline)"}`,
      detail: "Artifacts run without network access. Inline the resource instead.",
    });
  });
  const origError = console.error.bind(console);
  console.error = (...args: unknown[]) => {
    issue({ kind: "console", message: args.map(str).join(" ").slice(0, 4000) });
    origError(...args);
  };

  let last = "";
  let scheduled = false;
  const sendSize = (): void => {
    scheduled = false;
    const el = document.documentElement;
    const body = document.body;
    const height = Math.ceil(Math.max(el.scrollHeight, body?.scrollHeight ?? 0));
    const width = Math.ceil(Math.max(el.scrollWidth, body?.scrollWidth ?? 0));
    const key = `${width}x${height}`;
    if (key === last) return;
    last = key;
    post({ type: "size", width, height });
  };
  const schedule = (): void => {
    if (scheduled) return;
    scheduled = true;
    requestAnimationFrame(sendSize);
  };
  new ResizeObserver(schedule).observe(document.documentElement);
  // Escape and app shortcuts (Ctrl/⌘ combinations) go to the host, which closes the pane or runs
  // the shortcut: a focused frame would otherwise swallow them. Only real key presses: artifact
  // code can also post these messages itself, which the host allows for (protocol.ts).
  window.addEventListener(
    "keydown",
    (e: KeyboardEvent) => {
      if (!e.isTrusted) return;
      const key = { key: e.key, ctrl: e.ctrlKey, meta: e.metaKey, alt: e.altKey, shift: e.shiftKey };
      if (isForwardedKey(key)) post({ type: "key", key });
    },
    true,
  );

  // A page that listens for key presses only hears them once the frame has focus, which a click
  // gives it. Tell the host once, so the pane can say so; artifact code can forge this message,
  // which at most shows a one-line hint. The listener itself is not touched.
  const nativeAdd = EventTarget.prototype.addEventListener;
  let keysSaid = false;
  EventTarget.prototype.addEventListener = function (this: EventTarget, type: string, ...rest: unknown[]): void {
    if (!keysSaid && (type === "keydown" || type === "keyup" || type === "keypress")) {
      keysSaid = true;
      post({ type: "keys" });
    }
    return (nativeAdd as (...a: unknown[]) => void).call(this, type, ...rest);
  } as typeof EventTarget.prototype.addEventListener;

  window.addEventListener("load", () => {
    if (document.body) new ResizeObserver(schedule).observe(document.body);
    schedule();
    post({ type: "ready" });
  });

  // window.almend (ADR-0024 §4): requests over the render's port, answered by the host after
  // its own checks. Not a boundary: artifact code shares this realm and can use the port
  // directly, which the host allows for. Without a port (a host with no bridge), every call is
  // refused here.
  const port = (window as unknown as { __dnPort?: MessagePort }).__dnPort;
  try {
    delete (window as unknown as { __dnPort?: MessagePort }).__dnPort;
  } catch {
    // Not there.
  }
  let next = 1;
  const waiting = new Map<number, { resolve: (v: unknown) => void; reject: (e: Error) => void }>();
  if (port) {
    port.onmessage = (m: MessageEvent) => {
      const d = m.data as { id?: unknown; ok?: unknown; value?: unknown; error?: { code?: unknown; message?: unknown } } | null;
      if (!d || typeof d.id !== "number") return;
      const w = waiting.get(d.id);
      if (!w) return;
      waiting.delete(d.id);
      if (d.ok === true) w.resolve(d.value);
      else {
        const e = new Error(typeof d.error?.message === "string" ? d.error.message : "Refused") as Error & { code?: string };
        e.code = typeof d.error?.code === "string" ? d.error.code : "failed";
        w.reject(e);
      }
    };
  }
  const request = (method: string, params: Record<string, unknown>): Promise<unknown> => {
    if (!port) {
      const e = new Error("window.almend isn't available here") as Error & { code?: string };
      e.code = "unavailable";
      return Promise.reject(e);
    }
    const id = next++;
    return new Promise((resolve, reject) => {
      waiting.set(id, { resolve, reject });
      port.postMessage({ id, method, params });
    });
  };
  const text = (v: unknown, what: string): string => {
    if (typeof v !== "string") throw new TypeError(`${what} must be a string`);
    return v;
  };
  const storage = Object.freeze({
    get: (key: string) => request("storage.get", { key: text(key, "key") }) as Promise<string | null>,
    set: (key: string, value: string) => request("storage.set", { key: text(key, "key"), value: text(value, "value") }) as Promise<void>,
    delete: (key: string) => request("storage.delete", { key: text(key, "key") }) as Promise<boolean>,
    keys: () => request("storage.keys", {}) as Promise<string[]>,
  });
  // The person's own chat model, within the budget they set (ADR-0024 §4.2). Only turns go
  // out; the host checks the shape again, so this only fails early on the obvious.
  const model = Object.freeze({
    complete: (messages: { role: "user" | "assistant"; content: string }[], options?: { max_tokens?: number }) => {
      if (!Array.isArray(messages)) throw new TypeError("messages must be a list");
      const turns = messages.map((m) => ({ role: text(m?.role, "role"), content: text(m?.content, "content") }));
      const params: Record<string, unknown> = { messages: turns };
      if (options?.max_tokens !== undefined) params["max_tokens"] = options.max_tokens;
      return request("model.complete", params) as Promise<{ text: string }>;
    },
  });
  // The host's own file dialogs (ADR-0024 §4.3): the person picks the file or the place. Bytes
  // cross as Base64; the artifact never sees a path.
  const toBase64 = (bytes: Uint8Array): string => {
    let out = "";
    for (let i = 0; i < bytes.length; i += 0x8000) out += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return btoa(out);
  };
  const files = Object.freeze({
    open: async (): Promise<{ name: string; bytes: Uint8Array }> => {
      const r = (await request("files.open", {})) as { name: string; bytes: string };
      const bin = atob(r.bytes);
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
      return { name: r.name, bytes };
    },
    save: (name: string, data: Uint8Array | string): Promise<{ saved: boolean }> => {
      const bytes = typeof data === "string" ? new TextEncoder().encode(data) : data;
      if (!(bytes instanceof Uint8Array)) throw new TypeError("bytes must be a Uint8Array or a string");
      return request("files.save", { name: text(name, "name"), bytes: toBase64(bytes) }) as Promise<{ saved: boolean }>;
    },
  });
  // A site the person allowed for this artifact (ADR-0024 Amendment E). The host checks the
  // address, the list and every redirect; a site that isn't on the list is refused with
  // `site_not_allowed`, so the artifact gets no hint beyond its own request.
  const fetchSite = async (
    url: string,
    init?: { method?: string; headers?: Record<string, string>; body?: string | Uint8Array },
  ): Promise<{ status: number; ok: boolean; headers: Record<string, string>; bytes: Uint8Array; text: () => string }> => {
    const params: Record<string, unknown> = { url: text(url, "url") };
    if (init?.method !== undefined) params["method"] = text(init.method, "method");
    if (init?.headers !== undefined) params["headers"] = init.headers;
    if (typeof init?.body === "string") params["body"] = init.body;
    else if (init?.body instanceof Uint8Array) params["bodyBase64"] = toBase64(init.body);
    else if (init?.body !== undefined) throw new TypeError("body must be a string or a Uint8Array");
    const r = (await request("network.fetch", params)) as { status: number; headers: Record<string, string>; bodyBase64: string };
    const bin = atob(r.bodyBase64);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    return { status: r.status, ok: r.status >= 200 && r.status < 300, headers: r.headers, bytes, text: () => new TextDecoder().decode(bytes) };
  };
  Object.defineProperty(window, "almend", { value: Object.freeze({ storage, model, files, fetch: fetchSite }), configurable: false, writable: false });

  // Renderers (markdown, mermaid, react) report their own failures through this hook.
  (window as unknown as { __dnIssue: typeof issue }).__dnIssue = issue;

  // Native controls and inherited text follow a page that paints itself light or dark (#1685).
  followPageScheme();
})();
