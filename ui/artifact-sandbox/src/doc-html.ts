// Draws a typed document (ADR-0024 Amendment A) as the body of a page. The text comes from data the
// host has already checked, and is still escaped here: every string reaches the page through
// `escapeHtml`, never as markup, and the output has no script, no style from the document, no
// `href` and no image bytes. Anything that isn't the shape the host stores is refused, not repaired.

import { escapeHtml } from "./escape";

/** Stored documents are at most 6 deep; a deeper one is refused here too. */
const MAX_DEPTH = 12;
const SCHEMA = "almend.doc/1";

type Json = unknown;
type Obj = Record<string, Json>;

function obj(v: Json): Obj {
  if (typeof v !== "object" || v === null || Array.isArray(v)) throw new Error("not a document");
  return v as Obj;
}
function arr(v: Json): Json[] {
  if (!Array.isArray(v)) throw new Error("not a document");
  return v;
}
function str(v: Json): string {
  if (typeof v !== "string") throw new Error("not a document");
  return v;
}

export interface DrawnDoc {
  /** Goes in `<html lang>`; escaped by the caller. */
  lang: string;
  title: string;
  /** The `<article>` body. */
  html: string;
}

export function drawDoc(content: string): DrawnDoc {
  let root: Obj;
  try {
    root = obj(JSON.parse(content));
  } catch {
    throw new Error("This document can't be shown.");
  }
  try {
    if (root.schema !== SCHEMA) throw new Error("newer");
    const sources = arr(root.sources ?? []).map(obj);
    const index = new Map<string, number>();
    sources.forEach((s, i) => index.set(str(s.id), i + 1));
    const ctx: Ctx = { index };
    const body = arr(root.blocks)
      .map((b) => block(obj(b), ctx, 1))
      .join("");
    const refs = sources.length
      ? `<section class="refs" aria-labelledby="refs-h"><h2 id="refs-h">Sources</h2><ol>${sources
          .map((s, i) => {
            const url = typeof s.url === "string" ? ` <span class="url">${escapeHtml(s.url)}</span>` : "";
            return `<li id="src-${i + 1}">${escapeHtml(str(s.title))}${url}</li>`;
          })
          .join("")}</ol></section>`
      : "";
    return { lang: str(root.lang), title: str(root.title), html: `${body}${refs}` };
  } catch {
    throw new Error("This document can't be shown. It may have been made with a newer version of Almend.");
  }
}

interface Ctx {
  index: Map<string, number>;
}

function inlines(list: Json, ctx: Ctx): string {
  return arr(list)
    .map((r) => {
      const run = obj(r);
      switch (run.type) {
        case "text": {
          let out = escapeHtml(str(run.text));
          // Marks nest in a fixed order, whatever order they were given in.
          const marks = arr(run.marks ?? []).map(obj);
          const has = (t: string) => marks.some((m) => m.type === t);
          for (const m of marks) if (!["bold", "italic", "code", "link"].includes(str(m.type))) throw new Error("mark");
          if (has("code")) out = `<code>${out}</code>`;
          if (has("italic")) out = `<em>${out}</em>`;
          if (has("bold")) out = `<strong>${out}</strong>`;
          const link = marks.find((m) => m.type === "link");
          // Not a real link: the frame never navigates, and a link's address is shown, not followed.
          if (link) out = `<span class="link" title="${escapeHtml(str(link.href))}">${out}</span>`;
          return out;
        }
        case "citation": {
          const n = ctx.index.get(str(run.source));
          return n === undefined ? "<sup>[?]</sup>" : `<sup class="cite">[${n}]</sup>`;
        }
        default:
          throw new Error("inline");
      }
    })
    .join("");
}

function blocks(list: Json, ctx: Ctx, depth: number): string {
  return arr(list)
    .map((b) => block(obj(b), ctx, depth))
    .join("");
}

function block(b: Obj, ctx: Ctx, depth: number): string {
  if (depth > MAX_DEPTH) throw new Error("deep");
  switch (b.type) {
    case "heading": {
      const level = b.level;
      if (typeof level !== "number" || !Number.isInteger(level) || level < 1 || level > 4) throw new Error("level");
      return `<h${level}>${inlines(b.content, ctx)}</h${level}>`;
    }
    case "paragraph":
      return `<p>${inlines(b.content, ctx)}</p>`;
    case "list": {
      const tag = b.ordered === true ? "ol" : "ul";
      const items = arr(b.items)
        .map((i) => `<li>${blocks(i, ctx, depth + 1)}</li>`)
        .join("");
      return `<${tag}>${items}</${tag}>`;
    }
    case "table": {
      const head = b.header_rows;
      if (typeof head !== "number" || !Number.isInteger(head) || head < 0) throw new Error("table");
      const rows = arr(b.rows).map((r) => arr(r));
      const cell = (tag: string, c: Json) =>
        `<${tag}${tag === "th" ? ' scope="col"' : ""}>${inlines(c, ctx)}</${tag}>`;
      const tr = (r: Json[], tag: string) => `<tr>${r.map((c) => cell(tag, c)).join("")}</tr>`;
      return (
        `<table><thead>${rows.slice(0, head).map((r) => tr(r, "th")).join("")}</thead>` +
        `<tbody>${rows.slice(head).map((r) => tr(r, "td")).join("")}</tbody></table>`
      );
    }
    case "image": {
      // Pictures are stored with the document but not sent into the frame yet: a labelled box
      // stands in, with the alt text a reader would get.
      const alt = b.decorative === true ? "" : typeof b.alt === "string" ? b.alt : "";
      const label = alt ? ` role="img" aria-label="${escapeHtml(alt)}"` : ' aria-hidden="true"';
      const cap = b.caption ? `<figcaption>${inlines(b.caption, ctx)}</figcaption>` : "";
      return `<figure><div class="image"${label}>Picture</div>${cap}</figure>`;
    }
    case "quote":
      return `<blockquote>${blocks(b.content, ctx, depth + 1)}</blockquote>`;
    case "code": {
      const lang = typeof b.language === "string" ? ` data-language="${escapeHtml(b.language)}"` : "";
      return `<pre${lang}><code>${escapeHtml(str(b.text))}</code></pre>`;
    }
    case "callout": {
      if (b.kind !== "info" && b.kind !== "warning") throw new Error("callout");
      const label = b.kind === "warning" ? "Warning" : "Note";
      return `<aside class="callout ${b.kind}" aria-label="${label}"><strong class="label">${label}</strong>${blocks(b.content, ctx, depth + 1)}</aside>`;
    }
    case "divider":
      return "<hr>";
    case "page_break":
      return '<div class="page-break" aria-hidden="true"></div>';
    default:
      throw new Error("block");
  }
}
