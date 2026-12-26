// The sandboxed frame. Security-relevant choices (see docs/security/artifact-sandbox.md):
// - The frame loads the shell page from a separate artifact origin (ADR-0004 `artifact://`),
//   served with the artifact CSP as a header. (A `srcdoc` frame would inherit the host's CSP,
//   and a strict host CSP would then block the artifact's own scripts.)
// - `sandbox="allow-scripts"` and never `allow-same-origin`: the frame gets an opaque origin, so
//   it cannot touch the host DOM, cookies, storage or the host's JS globals (incl. Tauri IPC).
// - No allow-top-navigation / allow-popups / allow-forms / allow-modals / allow-downloads.
// - Content is posted in exactly once per frame; a new version means a new frame (fresh realm).
//   A frame that reloads or navigates itself never gets the content again.
// - Messages from the frame are accepted only from that frame's window and current nonce, and
//   are treated as untrusted data (parseFrameMessage).

import { isSeparateOrigin } from "./origin";
import { CHANNEL, parseBridgeRequest, parseFrameMessage, type KeyPress } from "./protocol";
import { runtimesFor } from "./runtimes";
import { buildDocument, rendererFor, type DocumentOptions } from "./document";
import type { ArtifactTheme } from "../../design-tokens/artifact-tokens";
import type { ArtifactFile, ArtifactType, SandboxIssue } from "./types";

export const SANDBOX = "allow-scripts";


export interface ArtifactFrameOptions {
  /**
   * URL of the frame shell (`dist/frame/index.html`) on the artifact origin, e.g.
   * `artifact://localhost/frame/` in the desktop app. Must not be the host's own origin.
   */
  frameUrl: string;
  /** Grow the frame to its content height (reported by the frame), within [minHeight, maxHeight]. */
  autoHeight?: boolean;
  /**
   * The frame is as tall as the area it sits in (the host gives that area a height) and the page
   * scrolls inside it. A page sized to the viewport (`100vh`) then has the area's height, and the
   * frame never grows with its own content: a frame that grew to fit such a page made it taller,
   * which made the page taller still, until the frame hit its maximum with the page's content
   * far down in it and the host's pane scrolling as well. Implies no auto height.
   */
  fill?: boolean;
  minHeight?: number;
  maxHeight?: number;
  onIssue?: (issue: SandboxIssue) => void;
  onReady?: () => void;
  onSize?: (size: { width: number; height: number }) => void;
  /** Escape or an app shortcut pressed inside the frame (untrusted: see protocol.ts KeyPress). */
  onKey?: (key: KeyPress) => void;
  /** The page listens for key presses (they reach it only once the frame has focus). */
  onKeys?: () => void;
}

/**
 * What ArtifactView needs from a frame. `ArtifactFrame` is the iframe in the host's own page; a
 * host can supply another one (`ArtifactViewOptions.createFrame`), e.g. the desktop app on
 * Windows, which shows the iframe in a separate webview.
 */
export interface FrameLike {
  readonly element: HTMLElement;
  render(type: ArtifactType, content: string, opts?: RenderOptions): Promise<void>;
  /** The iframe, when it is in this document. */
  readonly frame: HTMLIFrameElement | null;
  /** Gives the content the keyboard focus (a deliberate Open); a frame that can't says nothing. */
  focus?(): void;
  destroy(): void;
}

/** The answer to one `window.almend` request: data, or a typed refusal for the artifact. */
export type BridgeReply = { ok: true; value: unknown } | { ok: false; error: { code: string; message: string } };

/**
 * The host's side of one render's bridge (ADR-0024 §4). The host opens one per frame; every
 * request is checked by the host's own code (in the desktop app, in Rust, against the render),
 * never by anything the frame sends. `ticket` is for hosts whose frame lives elsewhere (the
 * desktop's Windows artifact webview), which relay with it themselves.
 */
export interface BridgeSession {
  call(method: string, params: unknown): Promise<BridgeReply>;
  close(): void;
  readonly ticket?: { render: string; token: string };
}

/** What a render may carry besides the content. */
export interface RenderOptions {
  allowNetwork?: boolean;
  title?: string;
  /** A multi-file React version's files (ADR-0024 §2). */
  files?: ArtifactFile[] | undefined;
  /** The app's theme for the starter tokens; the system's when absent. */
  theme?: ArtifactTheme | undefined;
  /** The CSS the host compiled from the version's DESIGN.md (ADR-0040); none when it has no design. */
  designCss?: string | undefined;
  /** This render's bridge: the frame gets a port, and its requests go here. */
  bridge?: BridgeSession | undefined;
}

/** The document for one render, and the nonce its frame must use in every message. */
export async function prepareDocument(
  type: ArtifactType,
  content: string,
  opts: {
    allowNetwork?: boolean;
    libSources?: string;
    files?: ArtifactFile[] | undefined;
    theme?: ArtifactTheme | undefined;
    designCss?: string | undefined;
  } = {},
): Promise<{ html: string; nonce: string }> {
  const runtimes = await runtimesFor(rendererFor(type));
  const nonce = randomNonce();
  const doc: DocumentOptions = { nonce, allowNetwork: opts.allowNetwork === true };
  if (opts.libSources) doc.libSources = opts.libSources;
  if (opts.files && opts.files.length > 0) doc.files = opts.files;
  if (opts.theme) doc.theme = opts.theme;
  if (opts.designCss !== undefined) doc.designCss = opts.designCss;
  return { html: buildDocument(type, content, runtimes, doc), nonce };
}

export class ArtifactFrame implements FrameLike {
  readonly element: HTMLDivElement;
  private iframe: HTMLIFrameElement | null = null;
  private nonce = "";
  private renderSeq = 0;
  /** Content waiting for the current frame's shell; cleared once sent (sent at most once). */
  private pending: { html: string; resolve: () => void; bridge?: BridgeSession | undefined } | null = null;
  /** The current frame's bridge: our end of its port, and the session it relays to. */
  private bridge: { port: MessagePort; session: BridgeSession } | null = null;
  private readonly opts: ArtifactFrameOptions;
  private readonly onMessage = (e: MessageEvent): void => this.handle(e);

  constructor(container: HTMLElement, opts: ArtifactFrameOptions) {
    if (!isSeparateOrigin(opts.frameUrl, location.href)) {
      throw new Error("artifact frameUrl must be on a separate origin from the host");
    }
    this.opts = opts;
    this.element = document.createElement("div");
    this.element.className = "dn-artifact-frame";
    container.appendChild(this.element);
    window.addEventListener("message", this.onMessage);
  }

  /** Render content in a brand-new frame. Resolves once the content has been posted to it. */
  async render(type: ArtifactType, content: string, opts: RenderOptions = {}): Promise<void> {
    const seq = ++this.renderSeq;
    const allowNetwork = opts.allowNetwork === true;
    const libSources = new URL("/lib/", new URL(this.opts.frameUrl, location.href)).href;
    const { html, nonce } = await prepareDocument(type, content, { allowNetwork, libSources, files: opts.files, theme: opts.theme, designCss: opts.designCss });
    if (seq !== this.renderSeq) {
      opts.bridge?.close(); // superseded while loading
      return;
    }

    const url = new URL(this.opts.frameUrl, location.href);
    if (allowNetwork) url.searchParams.set("net", "1");

    const iframe = document.createElement("iframe");
    // Attributes must be set before the frame is inserted (the sandbox applies at navigation).
    iframe.setAttribute("sandbox", SANDBOX);
    iframe.setAttribute("referrerpolicy", "no-referrer");
    iframe.setAttribute("allow", "");
    iframe.setAttribute("title", opts.title ? `Artifact: ${opts.title}` : "Artifact");
    iframe.setAttribute("data-testid", "artifact-frame");
    iframe.style.cssText = this.opts.fill === true
      ? "display:block;width:100%;height:100%;border:0"
      : `display:block;width:100%;border:0;height:${this.opts.minHeight ?? 160}px`;

    this.pending?.resolve();
    this.pending?.bridge?.close();
    this.endBridge();
    const posted = new Promise<void>((resolve) => {
      this.pending = { html, resolve, bridge: opts.bridge };
    });
    iframe.src = url.href;

    this.iframe?.remove();
    this.iframe = iframe;
    this.nonce = nonce;
    this.element.appendChild(iframe);
    await posted;
  }

  focus(): void {
    this.iframe?.focus();
  }

  /** The current iframe (tests and embedding code; never script into it). */
  get frame(): HTMLIFrameElement | null {
    return this.iframe;
  }

  /** Ends the current frame's bridge: closes our port and the host's session. */
  private endBridge(): void {
    if (!this.bridge) return;
    this.bridge.port.close();
    this.bridge.session.close();
    this.bridge = null;
  }

  destroy(): void {
    window.removeEventListener("message", this.onMessage);
    this.pending?.resolve();
    this.pending?.bridge?.close();
    this.pending = null;
    this.endBridge();
    this.iframe?.remove();
    this.iframe = null;
    this.element.remove();
  }

  private handle(e: MessageEvent): void {
    const iframe = this.iframe;
    // The frame is sandboxed without allow-same-origin, so its messages always come from the
    // opaque origin "null"; anything else is not our frame.
    if (!iframe || e.source !== iframe.contentWindow || e.origin !== "null") return;
    const d = e.data as { channel?: unknown; type?: unknown } | null;
    if (d && d.channel === CHANNEL && d.type === "shell-ready") {
      // The shell asks for its content. Answer once per frame: a frame that navigated or
      // reloaded itself (and so lost its content) stays empty.
      const p = this.pending;
      this.pending = null;
      if (p) {
        // One port per frame, handed over with its content, once.
        const transfer: Transferable[] = [];
        if (p.bridge) {
          const ch = new MessageChannel();
          const session = p.bridge;
          ch.port1.onmessage = (m: MessageEvent) => {
            const req = parseBridgeRequest(m.data);
            if (!req) return;
            void session.call(req.method, req.params).then(
              (reply) => ch.port1.postMessage({ id: req.id, ...reply }),
              () => ch.port1.postMessage({ id: req.id, ok: false, error: { code: "failed", message: "The request failed" } }),
            );
          };
          this.bridge = { port: ch.port1, session };
          transfer.push(ch.port2);
        }
        iframe.contentWindow?.postMessage({ channel: CHANNEL, type: "render", html: p.html }, "*", transfer);
        p.resolve();
      }
      return;
    }
    if (d && d.channel === CHANNEL && d.type === "shell-refused") {
      // The shell found host objects it couldn't remove (see runtime/boot.ts) and won't run
      // artifact code. Nothing is sent to it; the view shows why.
      const p = this.pending;
      this.pending = null;
      if (p) {
        p.resolve();
        p.bridge?.close();
        this.opts.onIssue?.({ kind: "render", message: "This artifact can't be shown safely in this window." });
      }
      return;
    }
    const msg = parseFrameMessage(e.data, this.nonce);
    if (!msg) return;
    switch (msg.type) {
      case "ready":
        this.opts.onReady?.();
        break;
      case "size": {
        if (this.opts.autoHeight !== false && this.opts.fill !== true) {
          const min = this.opts.minHeight ?? 160;
          const max = this.opts.maxHeight ?? 2000;
          iframe.style.height = `${Math.min(max, Math.max(min, msg.height))}px`;
        }
        this.opts.onSize?.({ width: msg.width, height: msg.height });
        break;
      }
      case "issue":
        this.opts.onIssue?.(msg.issue);
        break;
      case "key":
        this.opts.onKey?.(msg.key);
        break;
      case "keys":
        this.opts.onKeys?.();
        break;
    }
  }
}

function randomNonce(): string {
  const b = new Uint8Array(16);
  crypto.getRandomValues(b);
  return Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
}
