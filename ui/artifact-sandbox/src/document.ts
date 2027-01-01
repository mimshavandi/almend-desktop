// Builds the artifact document the frame shell writes into itself. The host never parses or
// executes artifact content; it only places it into this document, escaped where it is data.

import importMap from "runtime:importmap";
import { ARTIFACT_BASE } from "../../design-tokens/artifact-base";
import { ARTIFACT_STYLE, SCROLLBAR_STYLE, type ArtifactTheme } from "../../design-tokens/artifact-tokens";
import paperTokens from "runtime:tokens";
import type { ArtifactFile, ArtifactType } from "./types";
import { drawDoc } from "./doc-html";
import { drawSlides } from "./slides-html";
import { escapeHtml } from "./escape";

/**
 * Where the library set is served (ADR-0024 §3): the artifact origin's `/lib/`, as
 * `artifact://localhost` (macOS, Linux) and `http://artifact.localhost` (Windows).
 */
export const APP_LIB_SOURCES = "artifact://localhost/lib/ http://artifact.localhost/lib/";

export interface DocumentOptions {
  /** Per-render token echoed by the bridge so stale frames' messages are dropped. */
  nonce: string;
  /**
   * ADR-0004 per-artifact toggle. Off by default. The enforcing policy is the frame shell's
   * response header (chosen by the server from `?net=1`); this meta copy can only narrow it.
   */
  allowNetwork?: boolean;
  /** CSP source of the library set; the app's by default ([`APP_LIB_SOURCES`]). */
  libSources?: string;
  /** A multi-file React version's files (ADR-0024 §2), delivered with the document. */
  files?: ArtifactFile[];
  /** The app's theme when it builds the document (ADR-0010 Amendment A): following the system, or forced. */
  theme?: ArtifactTheme;
  /**
   * The CSS the host compiled from the artifact's DESIGN.md (ADR-0040), built by the host from
   * validated values: html and react only, as `<style id="dn-design">` after the starter tokens.
   * Refused when it is too long or holds a `<`.
   */
  designCss?: string;
  /** A slides deck's theme fonts as `@font-face` rules with `data:` URLs (frame.ts loads them); required for slides. */
  fonts?: string;
}

/** The most CSS the frame takes from the host for a design. The host's own cap is lower. */
export const DESIGN_CSS_MAX = 16384;

function designStyle(css: string | undefined): string {
  if (css === undefined) return "";
  if (css.length > DESIGN_CSS_MAX || css.includes("<")) throw new Error("the design's CSS was refused");
  return `<style id="dn-design">${css}</style>`;
}

/** Inline runtime scripts, loaded lazily per artifact type (see runtimes.ts). */
export interface Runtimes {
  bridge: string;
  renderer?: string;
}

/**
 * Content-Security-Policy of every artifact document. No network: nothing may be fetched from
 * anywhere; only inline script/style, data:/blob: media, and scripts from the library set's
 * `/lib/` (which serves only the approved libraries' built files).
 */
export function artifactCsp(allowNetwork = false, libSources = APP_LIB_SOURCES): string {
  const net = allowNetwork ? " https:" : "";
  return [
    "default-src 'none'",
    `script-src 'unsafe-inline' ${libSources}`,
    `style-src 'unsafe-inline'${net}`,
    `img-src data: blob:${net}`,
    `font-src data:${net}`,
    `media-src data: blob:${net}`,
    `connect-src${allowNetwork ? " https:" : " 'none'"}`,
    "frame-src 'none'",
    "child-src 'none'",
    "worker-src 'none'",
    "object-src 'none'",
    "manifest-src 'none'",
    "form-action 'none'",
    "base-uri 'none'",
  ].join("; ");
}

/** JSON that is safe inside any HTML context (no `</script>`, `<!--`, or U+2028/9 surprises). */
export function jsonForHtml(value: unknown): string {
  return JSON.stringify(value)
    .replace(/</g, "\\u003c")
    .replace(/>/g, "\\u003e")
    .replace(/&/g, "\\u0026")
    .replace(/\u2028/g, "\\u2028")
    .replace(/\u2029/g, "\\u2029");
}

export { escapeHtml };

/** Inline `<script>` text must not contain `</script` (built runtimes are checked at build time). */
function inlineScript(code: string, attrs = ""): string {
  if (/<\/script/i.test(code)) throw new Error("runtime contains </script>");
  return `<script${attrs}>${code}</script>`;
}

// Artifact content gets no app CSS (ADR-0010): html, svg and react documents only get the error
// box style. RENDERED_CSS applies only to output our own renderers produce (markdown, code, mermaid).
const ERROR_CSS = `
.dn-error { margin: 0; padding: 16px; white-space: pre-wrap; font: 13px/1.5 ui-monospace, SFMono-Regular, Menlo, monospace; color: #b42318; background: #fef3f2; }
`;

const RENDERED_CSS = `
:root { color-scheme: light dark; }
body { margin: 0; background: Canvas; color: CanvasText; font: 15px/1.55 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; }
`;

// A typed document, and Markdown, is always a light paper page, whatever the app's theme (A.3); its look comes
// from the design tokens (light values), never from the document.
const PAPER_CSS = `
body { margin: 0; padding: var(--dn-space-6) var(--dn-space-4); background: var(--dn-color-bg); color: var(--dn-color-text); font: var(--dn-text-md)/1.6 var(--dn-font-sans); }
article { box-sizing: border-box; max-width: 760px; margin: 0 auto; padding: var(--dn-space-12) var(--dn-space-12); background: var(--dn-color-surface); border-radius: var(--dn-radius-md); box-shadow: var(--dn-shadow-1); overflow-wrap: anywhere; }
h1 { font-size: var(--dn-text-2xl); line-height: 1.25; margin: 0 0 .6em; } h2 { font-size: var(--dn-text-xl); margin: 1.4em 0 .5em; } h3 { font-size: var(--dn-text-lg); margin: 1.2em 0 .4em; } h4 { font-size: var(--dn-text-md); margin: 1.1em 0 .3em; }
p { margin: 0 0 .9em; } ul, ol { margin: 0 0 .9em; padding-left: 1.5em; }
table { border-collapse: collapse; width: 100%; margin: 0 0 1em; } th, td { border: 1px solid var(--dn-color-border); padding: var(--dn-space-2) var(--dn-space-3); text-align: left; vertical-align: top; } th { background: var(--dn-color-surface-sunken); }
blockquote { margin: 0 0 .9em; padding-left: 1em; border-left: 3px solid var(--dn-color-border-strong); color: var(--dn-color-text-muted); }
pre { overflow: auto; margin: 0 0 1em; padding: var(--dn-space-3); border-radius: var(--dn-radius-md); background: var(--dn-color-code-bg); font: var(--dn-text-sm)/1.5 var(--dn-font-mono); } code { font: .9em var(--dn-font-mono); } pre code { font-size: var(--dn-text-sm); }
.callout { margin: 0 0 1em; padding: var(--dn-space-3) var(--dn-space-4); border-radius: var(--dn-radius-md); border: 1px solid var(--dn-color-accent); background: var(--dn-color-accent-soft); } .callout.warning { border-color: var(--dn-color-warning); background: var(--dn-color-warning-soft); } .callout .label { display: block; margin-bottom: var(--dn-space-1); }
.link, .cite { color: var(--dn-color-accent-text); } .link { text-decoration: underline; } .refs ol { padding-left: 1.5em; } .refs .url { color: var(--dn-color-text-subtle); }
.image { display: flex; align-items: center; justify-content: center; height: 120px; margin: 0 0 .5em; background: var(--dn-color-surface-sunken); color: var(--dn-color-text-subtle); border-radius: var(--dn-radius-md); } figure { margin: 0 0 1em; }
hr { border: 0; border-top: 1px solid var(--dn-color-border); margin: 1.5em 0; } .page-break { border-top: 1px dashed var(--dn-color-border-strong); margin: 1.5em 0; break-after: page; }
@media print { body { background: var(--dn-color-surface); padding: 0; } article { box-shadow: none; max-width: none; padding: 0; } }
`;

// Markdown is drawn on the same paper page as a typed document (the approved document design),
// plus what only Markdown has: links, images, h5 and h6, and nested lists.
const MARKDOWN_CSS = `
a { color: var(--dn-color-accent-text); } img { max-width: 100%; height: auto; } h5, h6 { font-size: var(--dn-text-md); margin: 1em 0 .3em; }
li > ul, li > ol { margin-bottom: 0; } li { margin-bottom: .25em; }
`;

const CODE_CSS = `
body { padding: 0; }
.dn-code { margin: 0; padding: 12px 0; counter-reset: line; font: 13px/1.55 ui-monospace, SFMono-Regular, Menlo, monospace; tab-size: 4; }
.dn-code span { display: block; padding: 0 16px 0 0; white-space: pre; }
.dn-code span::before { counter-increment: line; content: counter(line); display: inline-block; width: 3.5em; padding-right: 1em; text-align: right; color: rgba(127,127,127,.8); user-select: none; }
`;

// An svg document the viewer does not take (more than one drawing, or text around it) stays a centred page.
const SVG_CSS = `#root { display: flex; flex-direction: column; align-items: center; padding: var(--dn-space-4); } #root > svg { max-width: 100%; height: auto; }`;

const CENTER_CSS = `body { display: flex; justify-content: center; align-items: flex-start; padding: 16px; }`;

/**
 * Declarative shadow DOM (`<template shadowrootmode>`) builds closed shadow roots that the
 * frame's nested-frame guard cannot see into. Artifacts don't need it; rename the attribute.
 */
export function neutraliseDeclarativeShadow(html: string): string {
  return html.replace(/shadowrootmode/gi, "data-dn-blocked");
}

/** Which inline renderer (if any) a type needs. */
export type RendererName = "markdown" | "mermaid" | "drawing" | "react";

export function rendererFor(t: ArtifactType): RendererName | null {
  switch (t.kind) {
    case "markdown":
      return "markdown";
    case "mermaid":
      return "mermaid";
    case "svg":
      return "drawing";
    case "react":
      return "react";
    default:
      return null;
  }
}

export function buildDocument(type: ArtifactType, content: string, rt: Runtimes, opts: DocumentOptions): string {
  const head = [
    "<!doctype html>",
    '<html><head><meta charset="utf-8">',
    `<meta http-equiv="Content-Security-Policy" content="${escapeHtml(artifactCsp(opts.allowNetwork ?? false, opts.libSources))}">`,
    // The library set's import map (ADR-0024 §3), React artifacts only, before any script.
    type.kind === "react" ? `<script type="importmap">${jsonForHtml({ imports: importMap })}</script>` : "",
    '<meta name="referrer" content="no-referrer">',
    '<meta name="viewport" content="width=device-width, initial-scale=1">',
    `<style>${ERROR_CSS}</style>`,
    // The scroll bar colour (token color.scrollbar); the page's own CSS comes later. A typed
    // document is always a light paper page, so it gets the light bar whatever the app's theme.
    // A deck's page around its slides follows the app's theme too (Amendment G, G.3).
    `<style id="dn-scrollbar">${SCROLLBAR_STYLE[type.kind === "html" || type.kind === "react" || type.kind === "slides" ? (opts.theme ?? "system") : "light"]}</style>`,
    // The starter tokens (ADR-0010 Amendment A): html and react only, variables and nothing else.
    type.kind === "html" || type.kind === "react"
      ? `<style id="dn-starter">${ARTIFACT_STYLE[opts.theme ?? "system"]}</style>` +
        // The artifact's design (ADR-0040): the starter variables set again from its DESIGN.md.
        designStyle(opts.designCss) +
        // The base layer (ADR-0024 Amendment D): after the tokens it reads, before any page CSS.
        `<style id="dn-base">${ARTIFACT_BASE}</style>`
      : "",
    inlineScript(rt.bridge, ` data-nonce="${escapeHtml(opts.nonce)}"`),
  ].join("");

  const data = (): string => `<script type="application/json" id="dn-src">${jsonForHtml(content)}</script>`;
  const files = (): string =>
    opts.files && opts.files.length > 0
      ? `<script type="application/json" id="dn-files">${jsonForHtml(opts.files)}</script>`
      : "";
  const renderer = (): string => {
    if (!rt.renderer) throw new Error(`missing renderer for ${type.kind}`);
    return inlineScript(rt.renderer);
  };

  switch (type.kind) {
    case "html":
      // The artifact's own document follows our head; the parser folds its <html>/<head> into ours.
      return `${head}${neutraliseDeclarativeShadow(content)}`;
    case "svg":
      // In the diagram viewer (a light paper page, like the other typed documents); without an
      // <svg> element in the text it is shown as it is.
      return `${head}<style>${paperTokens}</style><style>${SVG_CSS}</style></head><body><div id="root">${neutraliseDeclarativeShadow(content)}</div>${renderer()}</body></html>`;
    case "code": {
      const lines = content.replace(/\r\n?/g, "\n").split("\n");
      const body = lines.map((l) => `<span>${escapeHtml(l)}</span>`).join("");
      return `${head}<style>${RENDERED_CSS}${CODE_CSS}</style></head><body><pre class="dn-code" data-language="${escapeHtml(type.language)}">${body}</pre></body></html>`;
    }
    case "markdown":
      return `${head}<style>${paperTokens}${PAPER_CSS}${MARKDOWN_CSS}</style></head><body><article id="root"></article>${data()}${renderer()}</body></html>`;
    case "mermaid":
      // The app's tokens for its theme (mermaid reads them), then the diagram viewer.
      return `${head}<style id="dn-vars">${ARTIFACT_STYLE[opts.theme ?? "system"]}</style><style>${RENDERED_CSS}${CENTER_CSS}</style></head><body><div id="root"></div>${data()}${renderer()}</body></html>`;
    case "react":
      return `${head}</head><body><div id="root"></div>${data()}${files()}${renderer()}</body></html>`;
    case "doc": {
      // A typed document is drawn from checked data by our own code (ADR-0024 Amendment A): no
      // artifact script runs, and the text is escaped on the way in. A malformed one throws.
      const d = drawDoc(content);
      return `${head.replace("<html>", `<html lang="${escapeHtml(d.lang)}">`)}<title>${escapeHtml(d.title)}</title><style>${paperTokens}${PAPER_CSS}</style></head><body><article>${d.html}</article></body></html>`;
    }
    case "slides": {
      // A deck is drawn like a typed document (Amendment G, G.3): our code, no artifact script.
      // The slides wear the deck's theme; the page around them follows the app's.
      if (opts.fonts === undefined || opts.fonts.includes("<")) throw new Error("missing fonts for slides");
      const d = drawSlides(content);
      return `${head.replace("<html>", `<html lang="${escapeHtml(d.lang)}">`)}<title>${escapeHtml(d.title)}</title><style>${ARTIFACT_STYLE[opts.theme ?? "system"]}</style><style id="dn-fonts">${opts.fonts}</style><style>${d.css}</style></head><body><main>${d.html}</main></body></html>`;
    }
    case "sheet":
      // A workbook is drawn by its own viewer (ADR-0024 Amendment A, A.4a), never as a page.
      throw new Error("a sheet isn't drawn as a page");
  }
}
