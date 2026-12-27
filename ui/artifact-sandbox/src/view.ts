// Artifact pane chrome (docs/design/design-system.md §4 "Artifact pane chrome"): one bar with the
// title, the "AI-generated" badge and the host's slot (where the app draws its "…" menu with the
// type, the versions and the permissions: Design System ArtifactHeader); the
// older-version banner with Back to latest and Restore; the sandboxed frame, and the states
// loading (render skeleton) · ready · runtime error (error bar + "Ask to fix") · network blocked
// (inline notice + per-artifact toggle). Framework-agnostic DOM; styled only with `--dn-*`
// tokens from ui/design-tokens (the host loads tokens.css). Styles go in through a constructable
// stylesheet, so the host CSP needs no 'unsafe-inline'.

import { buildFixPrompt, type FixMeta } from "./fix";
import { ArtifactFrame, type ArtifactFrameOptions, type BridgeSession, type FrameLike } from "./frame";
import type { KeyPress } from "./protocol";
import { checkDesign, designIssue } from "./design-check";
import { latest, type Artifact, type ArtifactVersion, type SandboxIssue } from "./types";

export interface FixRequest {
  artifactId: string;
  version: number;
  issues: SandboxIssue[];
  /** Message for the model: the issues as delimited, labelled, capped untrusted data (fix.ts). */
  prompt: string;
  /** The same message with the host's own marks (an automatic repair's count). */
  promptFor: (meta: FixMeta) => string;
  /** The content of the version these problems belong to. */
  content: string;
}

export interface ArtifactViewOptions {
  /** Frame shell URL on the artifact origin (see ArtifactFrameOptions.frameUrl). */
  frameUrl: string;
  /** "Restore vN" on the older-version banner: the host calls the store's rollback, then `setArtifact`. */
  onRestore?: (artifactId: string, n: number) => void;
  /** "Ask to fix": send the problems to the model. */
  onFix?: (req: FixRequest) => void;
  /**
   * The version on screen has reported problems and no more came for a moment: the host may
   * repair on its own (and say so). Not called for network notices.
   */
  onIssues?: (req: FixRequest) => void;
  /** Per-artifact network toggle (ADR-0004); off by default. */
  allowNetwork?: (artifactId: string) => boolean;
  /** The app's theme for the starter tokens (ADR-0010 Amendment A): `system` unless the person forced one. Read when each render starts. */
  theme?: () => "system" | "light" | "dark";
  /** The CSS compiled from a version's DESIGN.md (ADR-0040), or nothing for a version with no design. Read when each render starts. */
  designCss?: (artifact: Artifact, version: ArtifactVersion) => string | undefined;
  /** "Allow network for this artifact" in the blocked-network notice. The view re-renders after. */
  onAllowNetwork?: (artifactId: string) => void;
  /**
   * Who made a version (AI disclosure, T-STORE-09): the bar shows an "AI-generated" badge whose
   * tooltip says "AI-generated · Made by <name>"; `null` hides it (for example the user's own restore).
   */
  madeBy?: (v: ArtifactVersion) => string | null;
  /**
   * Content as rendered, e.g. with the host's machine-readable "AI-generated" marker added.
   * The stored versions are never changed; this only affects what the frame gets.
   */
  mark?: (artifact: Artifact, v: ArtifactVersion) => string;
  /** Escape or an app shortcut pressed inside the frame (untrusted: act only on an allowlist). */
  onKey?: (key: KeyPress) => void;
  /** The page listens for key presses; they reach it once the frame has focus. */
  onKeys?: () => void;
  /** Makes the frame (default: an `ArtifactFrame` iframe in this document). */
  createFrame?: (container: HTMLElement, opts: ArtifactFrameOptions) => FrameLike;
  /**
   * Opens the bridge of one render (ADR-0024 §4): the host's session for the frame's
   * `window.almend` requests. Without it, artifacts get no `window.almend` at all.
   */
  bridge?: (artifact: Artifact, v: ArtifactVersion) => Promise<BridgeSession>;
  /**
   * Run the design check (ADR-0040 §5.2) on html and react source before it is shown; its findings
   * join the issues the repair message carries. Off unless the host turns it on.
   */
  designCheck?: boolean;
  /** A version is about to be shown (the host's permissions follow the version on screen). */
  onShow?: (artifact: Artifact, v: ArtifactVersion) => void;
}

/** How long without a new problem before `onIssues` is called. */
const ISSUES_QUIET_MS = 600;

const CSS = `
.dn-av { display: flex; flex-direction: column; min-width: 0; border: 1px solid var(--dn-color-border); border-radius: var(--dn-radius-lg); overflow: hidden; background: var(--dn-color-surface); color: var(--dn-color-text); font-family: var(--dn-font-sans); font-size: var(--dn-text-base); line-height: var(--dn-leading-base); box-shadow: var(--dn-shadow-1); }
.dn-av-bar { display: flex; align-items: center; gap: var(--dn-space-2); padding: var(--dn-space-2) var(--dn-space-3); border-bottom: 1px solid var(--dn-color-border); flex-wrap: nowrap; min-width: 0; }
.dn-av-title { margin: 0; font-size: inherit; font-weight: var(--dn-weight-semibold); flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.dn-av-ai { flex: none; display: inline-flex; align-items: center; gap: var(--dn-space-1); font-size: var(--dn-text-xs); line-height: var(--dn-leading-xs); color: var(--dn-color-text-muted); background: var(--dn-color-surface-sunken); border-radius: var(--dn-radius-full); padding: 0 var(--dn-space-2); white-space: nowrap; }
.dn-av-ai svg { width: 12px; height: 12px; flex: none; }
.dn-av-gap { flex: 1 1 0; min-width: 0; }
.dn-av-bar > .dn-av-slot { flex: none; display: flex; align-items: center; gap: var(--dn-space-1); }
.dn-av-slot:empty { display: none; }
/* The host's slots (barSlot, noticeSlot) are drawn with the app's own buttons, not these. */
.dn-av button:not(.dn-av-slot *) { font: inherit; font-size: var(--dn-text-sm); min-height: var(--dn-hit-target); padding: 0 var(--dn-space-3); border-radius: var(--dn-radius-md); border: 1px solid var(--dn-color-border-strong); background: var(--dn-color-surface); color: var(--dn-color-text); cursor: pointer; transition: background var(--dn-motion-fast) var(--dn-motion-ease); }
.dn-av button:not(.dn-av-slot *):hover:not(:disabled) { background: var(--dn-color-surface-sunken); }
.dn-av button:not(.dn-av-slot *):disabled { color: var(--dn-color-text-subtle); cursor: default; }
.dn-av button:not(.dn-av-slot *):focus-visible { outline: 2px solid var(--dn-color-focus); outline-offset: 2px; }
.dn-av button.dn-av-primary { background: var(--dn-color-accent); border-color: var(--dn-color-accent); color: var(--dn-color-text-on-accent); }
.dn-av button.dn-av-primary:hover:not(:disabled) { background: var(--dn-color-accent-hover); }
.dn-av button.dn-av-danger { background: var(--dn-color-surface); border-color: var(--dn-color-danger); color: var(--dn-color-danger); font-weight: var(--dn-weight-semibold); }
.dn-av-notice { display: flex; gap: var(--dn-space-3); align-items: center; justify-content: space-between; flex-wrap: wrap; padding: var(--dn-space-2) var(--dn-space-3); font-size: var(--dn-text-sm); line-height: var(--dn-leading-sm); border-bottom: 1px solid var(--dn-color-border); }
.dn-av-old { background: var(--dn-color-accent-soft); color: var(--dn-color-accent-text); }
.dn-av-old-actions { display: flex; gap: var(--dn-space-2); flex-wrap: wrap; }
.dn-av-net { background: var(--dn-color-warning-soft); color: var(--dn-color-text); }
.dn-av-error { background: var(--dn-color-danger-soft); color: var(--dn-color-text); border-top: 1px solid var(--dn-color-border); border-bottom: 0; }
.dn-av-error-text { flex: 1 1 16em; min-width: 0; }
.dn-av-error-text strong { color: var(--dn-color-danger); font-weight: var(--dn-weight-semibold); }
.dn-av-error details { width: 100%; }
.dn-av-error summary { cursor: pointer; color: var(--dn-color-text-muted); }
.dn-av-error ul { margin: var(--dn-space-1) 0 0; padding-left: var(--dn-space-5); max-height: 8em; overflow: auto; font-family: var(--dn-font-mono); font-size: var(--dn-text-xs); line-height: var(--dn-leading-xs); }
.dn-av-body { position: relative; background: var(--dn-color-surface); }
.dn-av { flex: 1 1 auto; min-height: 0; }
.dn-av .dn-av-body { flex: 1 1 auto; min-height: 120px; }
.dn-av .dn-artifact-frame { position: absolute; inset: 0; }
.dn-av-skeleton { position: absolute; inset: 0; padding: var(--dn-space-4); display: grid; gap: var(--dn-space-3); align-content: start; background: var(--dn-color-surface); }
.dn-av-skeleton span { display: block; height: var(--dn-space-3); border-radius: var(--dn-radius-sm); background: var(--dn-color-surface-sunken); }
.dn-av-skeleton span:nth-child(2) { width: 80%; } .dn-av-skeleton span:nth-child(3) { width: 60%; }
.dn-av [hidden] { display: none !important; }
`;

/** How long "Allow network" stays disabled after the confirm step opens. */
export const CONFIRM_DELAY_MS = 500;

let sheetInstalled = false;
function installStyles(): void {
  if (sheetInstalled) return;
  sheetInstalled = true;
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(CSS);
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  if (text !== undefined) e.textContent = text;
  return e;
}

const SVG_NS = "http://www.w3.org/2000/svg";
/** The sparkles mark of the AI-generated badge (drawn here: the view has no icon library). */
function sparkles(): SVGSVGElement {
  const svg = document.createElementNS(SVG_NS, "svg");
  for (const [k, v] of Object.entries({ viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", "stroke-width": "1.5", "stroke-linecap": "round", "stroke-linejoin": "round", "aria-hidden": "true" })) svg.setAttribute(k, v);
  for (const d of ["M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9z", "M19 3v4", "M21 5h-4"]) {
    const path = document.createElementNS(SVG_NS, "path");
    path.setAttribute("d", d);
    svg.append(path);
  }
  return svg;
}

function timeOf(rfc3339: string): string {
  const d = new Date(rfc3339);
  return Number.isNaN(d.getTime()) ? "" : d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

/** "v3 — restored from v1 · you · 11:42" (design standard §4). */
export function versionLabel(v: ArtifactVersion): string {
  const restored = v.parent_n !== null && v.parent_n !== v.n - 1 ? ` — restored from v${v.parent_n}` : "";
  const who = v.author === "user" ? "you" : "model";
  const at = timeOf(v.created_at);
  return `v${v.n}${restored} · ${who}${at ? ` · ${at}` : ""}`;
}

export class ArtifactView {
  readonly element: HTMLElement;
  /**
   * Host-drawn parts, outside the frame (ADR-0024 §4): one in the bar (after the versions) and
   * one under it. The artifact can't reach either; the host fills them.
   */
  readonly barSlot: HTMLElement;
  readonly noticeSlot: HTMLElement;
  private artifact: Artifact | null = null;
  private shown = 0;
  private issues: SandboxIssue[] = [];
  private issuesTimer: number | undefined;
  private networkBlocked = false;
  private confirming = false;
  private confirmTimer = 0;
  private readonly frame: FrameLike;
  private readonly opts: ArtifactViewOptions;
  private readonly ui: {
    title: HTMLElement;
    by: HTMLElement;
    old: HTMLElement;
    oldText: HTMLElement;
    backToLatest: HTMLButtonElement;
    restore: HTMLButtonElement;
    net: HTMLElement;
    allowNet: HTMLButtonElement;
    netText: HTMLElement;
    confirmNet: HTMLButtonElement;
    cancelNet: HTMLButtonElement;
    skeleton: HTMLElement;
    error: HTMLElement;
    errorFirst: HTMLElement;
    errorMore: HTMLElement;
    issueList: HTMLUListElement;
    fix: HTMLButtonElement;
  };

  constructor(container: HTMLElement, opts: ArtifactViewOptions) {
    installStyles();
    this.opts = opts;
    this.element = el("section", { class: "dn-av", "aria-label": "Artifact" });

    // One row at every width: the title, the AI-generated badge, then the host's "…" menu.
    const bar = el("div", { class: "dn-av-bar" });
    const title = el("h2", { class: "dn-av-title", "data-testid": "artifact-title" });
    // The badge keeps the fact in view; the model's name is in its tooltip (and the host's menu).
    const by = el("span", { class: "dn-av-ai", "data-testid": "artifact-made-by" });
    by.append(sparkles(), el("span", { class: "dn-av-ai-text" }, "AI-generated"));
    by.hidden = true;
    this.barSlot = el("div", { class: "dn-av-slot", "data-testid": "artifact-bar-slot" });
    this.noticeSlot = el("div", { class: "dn-av-slot", "data-testid": "artifact-notice-slot" });
    bar.append(title, by, el("span", { class: "dn-av-gap" }), this.barSlot);

    const old = el("div", { class: "dn-av-notice dn-av-old", "data-testid": "old-version-banner" });
    const oldText = el("span");
    const oldActions = el("span", { class: "dn-av-old-actions" });
    const backToLatest = el("button", { type: "button", "data-testid": "version-latest" }, "Back to latest");
    const restore = el("button", { type: "button", "data-testid": "version-restore" }, "Restore");
    oldActions.append(backToLatest, restore);
    old.append(oldText, oldActions);
    old.hidden = true;

    const net = el("div", { class: "dn-av-notice dn-av-net", role: "status", "data-testid": "network-blocked" });
    // The notice can be triggered by artifact code (it can fake a blocked request), so turning the
    // network on always takes a second, explicit step that says what is at stake. None of this
    // text comes from the artifact.
    const netText = el("span", { "data-testid": "network-text" });
    const allowNet = el("button", { type: "button", "data-testid": "network-allow" }, "Allow network for this artifact…");
    const confirmNet = el("button", { type: "button", class: "dn-av-danger", "data-testid": "network-confirm" }, "Allow network");
    const cancelNet = el("button", { type: "button", "data-testid": "network-cancel" }, "Keep it off");
    net.append(netText, allowNet, confirmNet, cancelNet);
    net.hidden = true;

    const body = el("div", { class: "dn-av-body" });
    const skeleton = el("div", { class: "dn-av-skeleton", "aria-hidden": "true", "data-testid": "artifact-loading" });
    skeleton.append(el("span"), el("span"), el("span"));

    const error = el("div", { class: "dn-av-notice dn-av-error", role: "alert", "data-testid": "artifact-issues" });
    const errorText = el("div", { class: "dn-av-error-text" });
    const errorFirst = el("span");
    errorText.append(el("strong", {}, "Error "), errorFirst);
    const fix = el("button", { type: "button", class: "dn-av-primary", "data-testid": "artifact-fix" }, "Ask to fix");
    const details = el("details");
    const errorMore = el("summary");
    const issueList = el("ul");
    details.append(errorMore, issueList);
    error.append(errorText, fix, details);
    error.hidden = true;

    this.element.append(bar, this.noticeSlot, old, net, body, error);
    container.appendChild(this.element);

    const frameOpts: ArtifactFrameOptions = {
      frameUrl: opts.frameUrl,
      onIssue: (i) => this.addIssue(i),
      onReady: () => {
        skeleton.hidden = true;
        body.removeAttribute("aria-busy");
      },
      onKey: (k) => this.opts.onKey?.(k),
      onKeys: () => this.opts.onKeys?.(),
    };
    this.frame = opts.createFrame ? opts.createFrame(body, frameOpts) : new ArtifactFrame(body, frameOpts);
    body.appendChild(skeleton);
    this.ui = { title, by, old, oldText, backToLatest, restore, net, allowNet, netText, confirmNet, cancelNet, skeleton, error, errorFirst, errorMore, issueList, fix };

    backToLatest.addEventListener("click", () => {
      if (this.artifact) void this.show(latest(this.artifact).n);
    });
    restore.addEventListener("click", () => {
      if (this.artifact) this.opts.onRestore?.(this.artifact.id, this.shown);
    });
    fix.addEventListener("click", () => {
      const req = this.fixRequest();
      if (req) this.opts.onFix?.(req);
    });
    allowNet.addEventListener("click", () => {
      this.confirming = true;
      this.renderIssues();
      // Focus the safe choice, and keep the confirm button inert briefly, so a double-click or
      // Enter-Enter can't turn the network on.
      confirmNet.disabled = true;
      cancelNet.focus();
      window.clearTimeout(this.confirmTimer);
      this.confirmTimer = window.setTimeout(() => {
        confirmNet.disabled = false;
      }, CONFIRM_DELAY_MS);
    });
    cancelNet.addEventListener("click", () => {
      this.confirming = false;
      this.renderIssues();
      allowNet.focus();
    });
    confirmNet.addEventListener("click", () => {
      if (!this.artifact || !this.confirming || confirmNet.disabled) return;
      this.confirming = false;
      this.opts.onAllowNetwork?.(this.artifact.id);
      void this.show(this.shown);
    });
  }

  /** Show an artifact (or a newer copy of the same one); jumps to its latest version. */
  /** Gives the artifact's content the keyboard focus, so keys reach a page that listens for them. */
  focusContent(): void {
    this.frame.focus?.();
  }

  setArtifact(a: Artifact): Promise<void> {
    this.artifact = a;
    return this.show(latest(a).n);
  }

  /** Shows version `n` of the current artifact (the host's version menu and shortcuts). */
  showVersion(n: number): Promise<void> {
    return this.show(n);
  }

  /** Shows the same version again, with a new render (after the person changed a permission). */
  reload(): Promise<void> {
    return this.show(this.shown);
  }

  /** The iframe currently shown (for tests and the embedding shell). */
  get iframe(): HTMLIFrameElement | null {
    return this.frame.frame;
  }

  get shownVersion(): number {
    return this.shown;
  }

  destroy(): void {
    window.clearTimeout(this.issuesTimer);
    this.frame.destroy();
    this.element.remove();
  }

  private version(n: number): ArtifactVersion | undefined {
    return this.artifact?.versions.find((v) => v.n === n);
  }

  private async show(n: number): Promise<void> {
    const a = this.artifact;
    const v = this.version(n);
    if (!a || !v) return;
    this.shown = n;
    this.opts.onShow?.(a, v);
    const newest = latest(a).n;
    const t = a.artifact_type;
    this.ui.title.textContent = a.title;
    this.ui.title.title = a.title;
    const by = this.opts.madeBy?.(v) ?? null;
    this.ui.by.title = by === null ? "" : `AI-generated · Made by ${by}`;
    this.ui.by.hidden = by === null;
    this.ui.old.hidden = n === newest;
    this.ui.oldText.textContent = `Viewing v${n}. The latest is v${newest}.`;
    this.ui.restore.textContent = `Restore v${n}`;
    this.ui.restore.hidden = !this.opts.onRestore;
    this.issues = [];
    window.clearTimeout(this.issuesTimer);
    this.networkBlocked = false;
    this.confirming = false;
    this.renderIssues();
    if (this.opts.designCheck && (t.kind === "html" || t.kind === "react")) {
      const found = designIssue(checkDesign(v.files?.length ? v.files : [{ path: "index", content: v.content }]));
      if (found) this.addIssue(found);
    }
    this.ui.skeleton.hidden = false;
    this.ui.skeleton.parentElement?.setAttribute("aria-busy", "true");
    const bridge = await this.opts.bridge?.(a, v);
    await this.frame.render(t, this.opts.mark?.(a, v) ?? v.content, {
      title: a.title,
      allowNetwork: this.opts.allowNetwork?.(a.id) ?? false,
      files: v.files,
      theme: this.opts.theme?.() ?? "system",
      designCss: this.opts.designCss?.(a, v),
      bridge,
    });
  }

  private fixRequest(): FixRequest | null {
    const a = this.artifact;
    const v = a?.versions.find((x) => x.n === this.shown);
    if (!a || !v || this.issues.length === 0) return null;
    const issues = [...this.issues];
    const kind = a.artifact_type.kind;
    // The text the report's positions refer to: the page, or each text file of the artifact.
    const sources = v.files?.length
      ? v.files.flatMap((f) => (f.encoding === "text" ? [{ path: f.path, content: f.content }] : []))
      : [{ path: "the page", content: v.content }];
    return {
      artifactId: a.id,
      version: this.shown,
      issues,
      prompt: buildFixPrompt(a.id, a.title, this.shown, issues, { kind, sources }),
      promptFor: (meta) => buildFixPrompt(a.id, a.title, this.shown, issues, { kind, sources, ...meta }),
      content: v.content,
    };
  }

  private addIssue(i: SandboxIssue): void {
    if (i.kind === "network") {
      this.networkBlocked = true;
      this.renderIssues();
      return;
    }
    if (this.issues.length >= 50) return;
    this.issues.push(i);
    this.renderIssues();
    // Problems arrive one after another; tell the host once they stop.
    window.clearTimeout(this.issuesTimer);
    this.issuesTimer = window.setTimeout(() => {
      const req = this.fixRequest();
      if (req) this.opts.onIssues?.(req);
    }, ISSUES_QUIET_MS);
  }

  private renderIssues(): void {
    const n = this.issues.length;
    const allowed = this.artifact ? (this.opts.allowNetwork?.(this.artifact.id) ?? false) : false;
    this.ui.net.hidden = !this.networkBlocked || allowed;
    const canAllow = !!this.opts.onAllowNetwork;
    this.ui.allowNet.hidden = !canAllow || this.confirming;
    this.ui.confirmNet.hidden = !canAllow || !this.confirming;
    this.ui.cancelNet.hidden = !canAllow || !this.confirming;
    this.ui.netText.textContent = this.confirming
      ? "Allow network access for this artifact? It could send anything it shows, including text from this chat, to any website. Plain http and other artifacts stay blocked."
      : "This artifact tried to use the network, which is off for artifacts.";
    this.ui.error.hidden = n === 0;
    const firstIssue = this.issues[0];
    this.ui.errorFirst.textContent = firstIssue ? firstIssue.message : "";
    this.ui.errorMore.textContent = n === 1 ? "Details" : `Details (${n} problems)`;
    this.ui.fix.hidden = !this.opts.onFix;
    this.ui.issueList.replaceChildren(...this.issues.map((i) => el("li", {}, `${i.kind}: ${i.message}${i.detail ? `\n${i.detail}` : ""}`)));
  }
}
