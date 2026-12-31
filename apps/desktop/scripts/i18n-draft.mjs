// Drafts a screen's text in another language with a model that runs on this computer
// (ADR-0048 b; docs/contributing/translating-screens.md). It reads an area's English
// (`ui/src/locales/<area>/en.ftl`), asks the model for one message at a time with the style guide and
// glossary of the language (`docs/localization/<lang>.md`), checks each answer, and writes
// `ui/src/locales/<area>/<lang>.ftl`.
//
//   node scripts/i18n-draft.mjs --area chat --lang de --model qwen3-30b-a3b --licence Apache-2.0 \
//        --endpoint http://127.0.0.1:8080/v1
//
// The endpoint is any OpenAI-compatible server on this computer (llama-server, Ollama, LM Studio).
// What it guarantees:
//   - The request goes to this computer only: a non-loopback address is refused before any request,
//     the request is made with node:http and its own agent (so HTTP_PROXY / NODE_USE_ENV_PROXY don't
//     route it elsewhere) and a redirect is an error.
//   - An answer is used only if its message has the same placeables as the English (variables, term and
//     message references, function calls, literals), the same selects, and no markup, address or
//     invisible character the English doesn't have. The file is written from the parsed message, so
//     whatever else the model sent (a comment, odd whitespace) is not in it.
//   - A message a person has read (its comment starts with `reviewed`) is never replaced. Nothing is
//     written unless every message passed: a file is written whole, to a temporary file and renamed.
//   - Each drafted message carries a comment naming the model and licence as stated by the person who
//     ran the script. A draft is not listed for an area (`AREA_LANGS`) until it passes
//     `messages/check.ts` and a person has read the wording that matters (consent, approvals,
//     deletes); this script never changes that list.

import { closeSync, existsSync, lstatSync, openSync, readFileSync, readdirSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { Agent, request as httpRequest } from "node:http";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { Comment, Resource, parse, serialize } from "@fluent/syntax";

const HERE = dirname(fileURLToPath(import.meta.url));
const DESKTOP = resolve(HERE, "..");
const REPO = resolve(DESKTOP, "..", "..");
const LOCALES = join(DESKTOP, "ui", "src", "locales");

/** How each language is named to the model. */
export const LANGUAGE_NAMES = {
  de: "German",
  fr: "French",
  es: "Spanish",
  it: "Italian",
  ar: "Arabic",
  fa: "Persian (Farsi)",
  ja: "Japanese",
};

/** Whether the script has a name for the language (an own property: `constructor` is not one). */
const known = (lang) => Object.hasOwn(LANGUAGE_NAMES, lang);

/**
 * The languages whose text uses the zero-width non-joiner (U+200C) to shape words: Persian spells
 * some words with it. Everywhere else an invisible character in a draft is refused, and so is
 * the zero-width joiner (U+200D) everywhere.
 */
const JOINER_LANGUAGES = new Set(["fa"]);

/**
 * Characters nobody can see: control and format characters (bidirectional marks, zero-width spaces),
 * line and paragraph separators, anything Unicode says is ignored when displayed (variation selectors,
 * the combining grapheme joiner), and the blank letters (Hangul fillers, braille blank).
 */
const INVISIBLE = /[\p{C}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}\u2800\u3164\uFFA0\u115F\u1160]/u;

/** A text for the terminal with its control characters written out, so a model's reply can't drive the terminal. */
const shown = (text) => text.replace(/[\p{C}\p{Zl}\p{Zp}]/gu, (c) => (c === "\n" ? " " : `\\u{${c.codePointAt(0).toString(16)}}`));

// Only the literal loopback addresses: a name such as `localhost` is whatever the resolver says it is.
const LOOPBACK = new Set(["127.0.0.1", "[::1]"]);

/** The endpoint's base URL, or an error when it isn't a server on this computer. */
export function loopbackEndpoint(endpoint) {
  let url;
  try {
    url = new URL(endpoint);
  } catch {
    throw new Error(`--endpoint ${endpoint} is not a URL`);
  }
  if (url.protocol !== "http:" || !LOOPBACK.has(url.hostname) || url.username !== "" || url.password !== "") {
    throw new Error(
      `--endpoint ${endpoint} is not a server on this computer. Drafts come from a model that runs here: use http://127.0.0.1:<port>/v1 (or http://[::1]:<port>/v1); a name, even localhost, is not accepted`,
    );
  }
  return url.toString().replace(/\/+$/, "");
}

/** The two lines of a file's own header (as the text of its `###` comment). */
const headerLines = (lang) => [
  `${LANGUAGE_NAMES[lang]} (${lang}), drafted from en.ftl with docs/localization/${lang}.md by a model that ran on this computer.`,
  'A draft until a person has read it. A message a person has read gets a comment that starts with "reviewed" (who and when): the draft step never replaces it.',
];

/** A model name or licence for the file's comments: one short line of plain text. */
export function plainLine(label, value) {
  if (typeof value !== "string" || value.trim() === "" || value.length > 100 || INVISIBLE.test(value)) {
    throw new Error(`--${label} must be one short line of plain text (at most 100 characters, no control or invisible characters)`);
  }
  return value.trim();
}

// ---------------------------------------------------------------------------------------------
// What a message is made of

/** A short text for a placeable that says what it is, so two messages can be compared. */
function exprSig(e) {
  const args = (a) =>
    a === null || a === undefined
      ? ""
      : `(${[...a.positional.map(exprSig), ...a.named.map((n) => `${n.name.name}:${exprSig(n.value)}`).sort()].join(",")})`;
  switch (e.type) {
    case "VariableReference":
      return `$${e.id.name}`;
    case "MessageReference":
      return `${e.id.name}${e.attribute ? `.${e.attribute.name}` : ""}`;
    case "TermReference":
      return `-${e.id.name}${e.attribute ? `.${e.attribute.name}` : ""}${args(e.arguments)}`;
    case "FunctionReference":
      return `${e.id.name}${args(e.arguments)}`;
    case "StringLiteral":
      return JSON.stringify(e.value);
    case "NumberLiteral":
      return e.value;
    case "Placeable":
      return exprSig(e.expression);
    default:
      return e.type;
  }
}

/** Every `$variable` a node uses, however deep. */
function variablesIn(node, found = new Set()) {
  if (Array.isArray(node)) {
    for (const n of node) variablesIn(n, found);
  } else if (node !== null && typeof node === "object") {
    if (node.type === "VariableReference") found.add(node.id.name);
    for (const [key, value] of Object.entries(node)) if (key !== "span") variablesIn(value, found);
  }
  return found;
}

/** The key of a variant: a plural category or a name (text) or an exact number (written as text). */
const keyOf = (variant) => (variant.key.type === "NumberLiteral" ? variant.key.value : variant.key.name);

/**
 * The placeables of one pattern at its own level, sorted (so the order in the sentence doesn't
 * matter and a repeated one counts twice). A select expression counts as `select(<selector>)`; its
 * variants are recorded in `selects`, each with its own placeables.
 */
function levelOf(pattern, selects) {
  const top = [];
  const add = (e) => {
    if (e.type === "Placeable") return add(e.expression);
    if (e.type !== "SelectExpression") return void top.push(exprSig(e));
    const selector = exprSig(e.selector);
    top.push(`select(${selector})`);
    const entry = { selector, keys: e.variants.map(keyOf), default: keyOf(e.variants.find((v) => v.default) ?? e.variants[0]), variants: [] };
    selects.push(entry);
    for (const v of e.variants) entry.variants.push({ key: keyOf(v), top: levelOf(v.value, selects) });
  };
  for (const el of pattern.elements) if (el.type === "Placeable") add(el.expression);
  return top.sort();
}

/**
 * What a message is made of, without its text: whether it has a value of its own, its attributes,
 * and the placeables of the value, of each attribute and of every variant of every select.
 */
function shapeOf(entry) {
  const selects = [];
  const value = entry.value === null ? null : levelOf(entry.value, selects);
  const attrs = entry.attributes.map((a) => ({ name: a.id.name, top: levelOf(a.value, selects) }));
  return { value, attrs, selects };
}

function countsOf(list) {
  const counts = new Map();
  for (const x of list) counts.set(x, (counts.get(x) ?? 0) + 1);
  return counts;
}

/** Says which placeables are missing, added or used a different number of times. */
function diffTops(wanted, have, problems, where = "") {
  const w = countsOf(wanted);
  const h = countsOf(have);
  for (const [sig, n] of w) {
    const k = h.get(sig) ?? 0;
    if (k === 0) problems.push(`{ ${sig} } is missing${where}`);
    else if (k !== n) problems.push(`{ ${sig} } is used ${k} time(s)${where}, the English uses it ${n}`);
  }
  for (const sig of h.keys()) if (!w.has(sig)) problems.push(`{ ${sig} } is not in the English${where}; only the text may differ`);
}

/** The text elements of a node, joined. */
function textIn(node, found = []) {
  if (Array.isArray(node)) {
    for (const n of node) textIn(n, found);
  } else if (node !== null && typeof node === "object") {
    if (node.type === "TextElement") found.push(node.value);
    if (node.type === "Variant") return textIn(node.value, found);
    for (const [key, value] of Object.entries(node)) if (key !== "span" && key !== "comment") textIn(value, found);
  }
  return found;
}

/** Where a message's source starts: its comment, when it has one. */
const startOf = (entry) => Math.min(entry.span.start, entry.comment?.span.start ?? entry.span.start);

/**
 * The messages of an English catalogue: id, the translator's comment, the message's own source and
 * what it is made of (variables, other placeables, attributes, selects, text).
 */
export function readMessages(source) {
  const messages = [];
  for (const entry of parse(source, {}).body) {
    if (entry.type === "Junk") throw new Error(`the English has a syntax error: ${entry.content.split("\n")[0]}`);
    if (entry.type !== "Message") continue;
    const shape = shapeOf(entry);
    const placeables = new Set([...(shape.value ?? []), ...shape.attrs.flatMap((a) => a.top), ...shape.selects.flatMap((x) => [x.selector, ...x.variants.flatMap((v) => v.top)])]);
    messages.push({
      id: entry.id.name,
      comment: entry.comment?.content ?? "",
      source: source.slice(entry.id.span.start, entry.span.end),
      variables: variablesIn(entry),
      placeables,
      shape,
      attributes: entry.attributes.map((a) => a.id.name),
      selects: shape.selects.map((x) => x.keys),
      selectors: shape.selects.map((x) => x.selector),
      text: textIn(entry).join("\n"),
    });
  }
  return messages;
}

/** The plural categories a language's numbers use, from the platform's own rules. */
export const pluralCategories = (lang) => new Intl.PluralRules(lang).resolvedOptions().pluralCategories;

const PLURAL = new Set(["zero", "one", "two", "few", "many", "other"]);

/** What a model's answer may carry around the message: a fence, a reasoning block. */
export function cleanReply(reply) {
  let text = reply.replace(/<think>[\s\S]*?<\/think>/g, "").trim();
  const fence = text.match(/^```[a-z]*\n([\s\S]*?)\n```$/);
  if (fence !== null) text = fence[1].trim();
  return text;
}

const TAG = /<\/?[A-Za-z][^<>]*>/g;
// A scheme counts when something follows the colon at once (`file:///x`, `tel:+49`, `javascript:alert(1)`):
// "Data: 12.05." and "File: x" in Italian or English are words and a colon.
const ADDRESS = /(?:\b(?:https?|ftp|file|data|javascript|vbscript|mailto|tel|sms|blob):(?=\S)|\/\/|\bwww\.)[^\s)»”"']*/gi;
const EMAIL = /[\p{L}\p{N}._%+-]+@[\p{L}\p{N}-]+(?:\.[\p{L}\p{N}-]+)+/gu;
const BARE_DOMAIN = /(?<![\p{L}\p{N}-])(?:[\p{L}\p{N}-]+\.)+\p{L}{2,}(?![\p{L}\p{N}-])(?:\/[^\s)»”"']*)?/giu;
const IPV4 = /(?<![\d.])\d{1,3}(?:\.\d{1,3}){3}(?::\d+)?(?:\/[^\s)»”"']*)?/g;
const MARKDOWN_LINK = /\[[^\]\n]*\]\([^)\n]*\)/g;

/** Every web address, domain, e-mail address and Markdown link in a text, with the fullwidth forms written plainly. */
function addressesIn(text) {
  // An ideographic full stop between ASCII letters is a dot to a browser; in Japanese text it ends a sentence.
  const plain = text.normalize("NFKC").replace(/(?<=[A-Za-z0-9-])[\u3002\uFF61](?=[A-Za-z0-9-])/g, ".");
  const all = [ADDRESS, EMAIL, BARE_DOMAIN, IPV4, MARKDOWN_LINK].flatMap((re) => [...plain.matchAll(re)].map((m) => m[0].toLowerCase()));
  // A domain inside a longer address is the same address, said once.
  return new Set(all.filter((a) => !all.some((b) => b !== a && b.includes(a))));
}
const ENTITY = /&#?\w+;/g;

/** What the text of a draft may not have that the English doesn't: invisible characters, markup, addresses. */
function textProblems(english, text, lang) {
  const problems = [];
  const mine = new Set(english.text);
  const odd = [...new Set([...text])].filter(
    (ch) => INVISIBLE.test(ch) && ch !== "\n" && !mine.has(ch) && !(JOINER_LANGUAGES.has(lang) && ch === "\u200c"),
  );
  if (odd.length > 0) {
    problems.push(
      `it has invisible or control characters (${odd.map((c) => `U+${c.codePointAt(0).toString(16).toUpperCase().padStart(4, "0")}`).join(", ")}); write the text without them` +
        (JOINER_LANGUAGES.has(lang) ? " (U+200C is fine in this language)" : ""),
    );
  }
  const tags = (s) => (s.match(TAG) ?? []).slice().sort().join(" ");
  if (tags(text) !== tags(english.text)) problems.push(`the markup must be the English's: ${tags(english.text) || "none"}`);
  const rest = (s) => s.replace(TAG, "");
  if (/[<>]/.test(rest(text)) && !/[<>]/.test(rest(english.text))) problems.push("it has a stray < or >");
  const allowed = addressesIn(english.text);
  for (const a of addressesIn(text)) if (!allowed.has(a)) problems.push(`the address, domain or link ${a} is not in the English; write none that the English doesn't have`);
  const entities = new Set(english.text.match(ENTITY) ?? []);
  for (const e of text.match(ENTITY) ?? []) if (!entities.has(e)) problems.push(`${e} is HTML; write the character itself`);
  return problems;
}

/** The message as Fluent text, written from the parsed message: a comment the model sent is not in it. */
function written(message, comment) {
  message.comment = comment === null ? null : new Comment(comment);
  return serialize(new Resource([message]), {}).trim();
}

/** What differs in the structure of a reply: value, attributes, selects and the placeables of each variant. */
function shapeProblems(en, mine, lang) {
  const problems = [];
  if ((en.value === null) !== (mine.value === null)) {
    problems.push(en.value === null ? "the message has attributes only: give it no text of its own" : "the message has text of its own: write it");
  } else if (en.value !== null) {
    diffTops(en.value, mine.value, problems);
  }
  if (en.attrs.length === mine.attrs.length) {
    en.attrs.forEach((a, i) => {
      if (a.name === mine.attrs[i].name) diffTops(a.top, mine.attrs[i].top, problems, ` in .${a.name}`);
    });
  }
  if (mine.selects.length !== en.selects.length) {
    problems.push(`the message has ${en.selects.length} select expression(s), the reply has ${mine.selects.length}`);
    return problems;
  }
  mine.selects.forEach((select, i) => {
    const want = en.selects[i];
    if (select.selector !== want.selector) problems.push(`select expression ${i + 1} must pick on { ${want.selector} }, not { ${select.selector} }`);
    if (select.default !== want.default) problems.push(`the default variant (the one marked *) of select expression ${i + 1} must be [${want.default}], not [${select.default}]`);
    const isPlural = want.keys.every((k) => PLURAL.has(k));
    if (isPlural) {
      const need = pluralCategories(lang);
      const missing = need.filter((c) => !select.keys.includes(c));
      const extra = select.keys.filter((k) => !need.includes(k));
      if (missing.length > 0) problems.push(`the plural forms of ${lang} are ${need.join(", ")}; ${missing.join(", ")} missing`);
      if (extra.length > 0) problems.push(`${extra.join(", ")} is not a plural form of ${lang}`);
    } else if (select.keys.join() !== want.keys.join()) {
      problems.push(`the select keeps its keys: ${want.keys.join(", ")}`);
    }
    for (const v of select.variants) {
      const same = (x) => x.top.join("\u0000") === v.top.join("\u0000");
      const fits = isPlural ? want.variants.some(same) : want.variants.some((x) => x.key === v.key && same(x));
      if (!fits) problems.push(`in the variant [${v.key}] the placeables must be ${isPlural ? "those of one of the English variants" : `those of the English [${v.key}]`}`);
    }
  });
  return problems;
}

/**
 * Checks a model's answer against the English message. Returns the message as Fluent text (written
 * from the parsed message, with `comment` as its comment), or the reasons it can't be used (each one
 * is told to the model on the next try). `clean: false` takes the text as it is, with no fence or
 * reasoning block taken off first: for a message already in a file, which is checked as it will be written.
 */
export function validateDraft(english, reply, lang, comment = null, { clean = true } = {}) {
  const text = clean ? cleanReply(reply) : reply.trim();
  const problems = [];
  const parsed = parse(text, {});
  const messages = parsed.body.filter((e) => e.type === "Message");
  const junk = parsed.body.filter((e) => e.type === "Junk");
  if (junk.length > 0) problems.push(`the Fluent syntax is wrong near: ${junk[0].content.split("\n")[0]}`);
  if (messages.length !== 1) problems.push(`reply with exactly one message, not ${messages.length}`);
  if (parsed.body.some((e) => e.type !== "Message" && e.type !== "Junk")) problems.push("reply with the message only: no comment lines and no terms");
  const draft = messages[0];
  if (draft !== undefined) {
    if (draft.id.name !== english.id) problems.push(`the id must stay ${english.id}, not ${draft.id.name}`);
    const attrs = draft.attributes.map((a) => a.id.name);
    if (attrs.join() !== english.attributes.join()) problems.push(`the attributes must be ${english.attributes.join(", ") || "none"}`);
    // Only the text may differ: the same variables, references, function calls and literals, the
    // same number of times, in the same selects with the same default variant.
    problems.push(...shapeProblems(english.shape, shapeOf(draft), lang));
    problems.push(...textProblems(english, textIn(draft).join("\n"), lang));
  }
  return problems.length > 0 ? { problems } : { text: written(draft, comment) };
}

// ---------------------------------------------------------------------------------------------
// The model

/** What the model is told, for one message. */
export function buildPrompt({ lang, header, message, before, after, guide }) {
  const name = LANGUAGE_NAMES[lang];
  const plural = message.selects.some((keys) => keys.every((k) => PLURAL.has(k)));
  const system = [
    `You translate the text of a desktop app's screens from English into ${name}.`,
    "Reply with exactly one Fluent message and nothing else: no code fence, no comment line, no explanation.",
    "- Keep the id. Keep every { $variable }, { -term }, { message } and { FUNCTION(…) } as written and put it where the grammar of the language wants it. Add none.",
    '- Text inside { "…" } is a literal: keep it exactly, spaces included.',
    "- Keep the Fluent structure: the same attributes (.name = …) and the same select expressions.",
    plural ? `- A plural select has one variant for each plural form of ${name}: ${pluralCategories(lang).join(", ")}. The one marked * is the default.` : "",
    "- Plain text only: no HTML or markdown, and no web address or invisible character that the English doesn't have. Keep the English's <tags>.",
    "- Follow the style guide and use the glossary words. A word the glossary marks as kept stays in English.",
    "- It is interface text: keep it about as short as the English, and keep the kind of text the comment says (button, title, error).",
    "- Names stay as they are: Almend, model names, file names, keyboard keys.",
  ]
    .filter((line) => line !== "")
    .join("\n");
  const user = [
    `# Style guide and glossary for ${name}\n${guide.trim()}`,
    header !== "" ? `# The screen\n${header.trim()}` : "",
    before.length > 0 ? `# The messages just before it (for context only)\n${before.map((m) => m.source).join("\n")}` : "",
    after.length > 0 ? `# The messages just after it (for context only)\n${after.map((m) => m.source).join("\n")}` : "",
    `# Note for the translator\n${message.comment.trim()}`,
    `# Translate this message into ${name}\n${message.source}`,
  ]
    .filter((part) => part !== "")
    .join("\n\n");
  return [
    { role: "system", content: system },
    { role: "user", content: user },
  ];
}

/**
 * One POST to a server on this computer: node:http with an agent of its own, so a proxy setting in
 * the environment (HTTP_PROXY, NODE_USE_ENV_PROXY) doesn't route it, and no redirect is followed.
 */
export function postLocal(url, body) {
  return new Promise((done, fail) => {
    const u = new URL(url);
    const req = httpRequest(
      {
        hostname: u.hostname.replace(/^\[|\]$/g, ""),
        port: u.port,
        path: `${u.pathname}${u.search}`,
        method: "POST",
        agent: new Agent({ keepAlive: false }),
        headers: { "content-type": "application/json", "content-length": Buffer.byteLength(body) },
      },
      (res) => {
        const chunks = [];
        res.on("data", (c) => chunks.push(c));
        res.on("end", () => done({ status: res.statusCode ?? 0, text: Buffer.concat(chunks).toString("utf8") }));
        res.on("error", fail);
      },
    );
    req.setTimeout(10 * 60 * 1000, () => req.destroy(new Error("the model server took more than 10 minutes to answer")));
    req.on("error", fail);
    req.end(body);
  });
}

/** One request to the model; the text of its answer. */
async function ask(endpoint, model, messages, post) {
  const { status, text } = await post(`${endpoint}/chat/completions`, JSON.stringify({ model, messages, temperature: 0, seed: 1, max_tokens: 1200, stream: false }));
  if (status < 200 || status > 299) {
    throw new Error(`the model server answered ${status}${status >= 300 && status < 400 ? " (a redirect; none is followed)" : ""}: ${shown(text.slice(0, 200))}`);
  }
  let content;
  try {
    content = JSON.parse(text)?.choices?.[0]?.message?.content;
  } catch {
    content = undefined;
  }
  if (typeof content !== "string") throw new Error("the model server's answer has no text in choices[0].message.content");
  return content;
}

/** The text above the first message of a catalogue: what the area is. */
function headerOf(source) {
  return parse(source, {})
    .body.filter((e) => e.type === "ResourceComment" || e.type === "Comment")
    .map((e) => e.content)
    .join("\n");
}

// ---------------------------------------------------------------------------------------------
// A catalogue that exists already

const reviewed = (comment) => /^\s*reviewed\b/i.test(comment ?? "");

/**
 * The messages of the language's file as it is now: id, comment, source (with its comment) and
 * whether a person has read it. A rewrite keeps messages and the file's own header and nothing else,
 * so a file that has anything more (a term, a group or standalone comment, a note of a person's own at
 * the top, the same id twice) is refused instead of losing it.
 */
function readExisting(source, lang) {
  const found = new Map();
  const header = headerLines(lang).join("\n");
  let seen = false;
  const refuse = (what) => {
    throw new Error(`the existing file has ${what}, which a rewrite would drop: this step keeps messages and its own header only. Take it out of the file, or edit the file by hand; nothing is overwritten`);
  };
  for (const entry of parse(source, {}).body) {
    if (entry.type === "Junk") throw new Error(`the existing file has a syntax error near: ${entry.content.split("\n")[0]}. Fix it first; nothing is overwritten`);
    if (entry.type === "Term") refuse(`the term -${entry.id.name}`);
    if (entry.type === "GroupComment") refuse("a ## group comment");
    if (entry.type === "Comment") refuse("a # comment of its own");
    if (entry.type === "ResourceComment") {
      // Only the script's own header, once, exactly: a note a person added to it would be lost.
      if (entry.content !== header || seen) refuse("a ### note of its own");
      seen = true;
      continue;
    }
    if (entry.type !== "Message") continue;
    if (found.has(entry.id.name)) refuse(`the id ${entry.id.name} twice`);
    const comment = entry.comment?.content ?? null;
    found.set(entry.id.name, { source: source.slice(startOf(entry), entry.span.end).trim(), comment, reviewed: reviewed(comment) });
  }
  return found;
}

/**
 * Drafts the messages of one area in one language. `existing` is the language's file as it is now: a
 * message a person has read (its comment starts with `reviewed`) is kept as it is, and so is every
 * other message already there unless `redraft` asks for it again. `only` limits it to some ids.
 * Returns the catalogue's text, which is `null` when any message failed, so nothing partial is written.
 */
export async function draftArea({ english, existing, lang, guide, endpoint, model, licence, only, redraft = false, tries = 3, post = postLocal, today = new Date() }) {
  if (!known(lang)) throw new Error(`no language ${lang}: use ${Object.keys(LANGUAGE_NAMES).join(", ")}`);
  const base = loopbackEndpoint(endpoint);
  const by = `${plainLine("model", model)} (${plainLine("licence", licence)})`;
  const messages = readMessages(english);
  const header = headerOf(english);
  const old = existing === undefined ? new Map() : readExisting(existing, lang);
  if (only !== undefined) {
    const have = new Set(messages.map((m) => m.id));
    if (only.some((id) => !have.has(id))) throw new Error(`no such message: ${only.filter((id) => !have.has(id)).join(", ")}`);
    const read = only.filter((id) => old.get(id)?.reviewed);
    if (read.length > 0) throw new Error(`${read.join(", ")} is marked reviewed: a person has read it. Take the mark off first if it should be drafted again`);
  }
  const wanted = (m) => (only !== undefined ? only.includes(m.id) : !old.has(m.id) || (redraft && !old.get(m.id).reviewed));
  const day = today.toISOString().slice(0, 10);
  const provenance = `drafted by ${by}, as stated by the person who ran it, on ${day}`;

  const drafted = new Map();
  const failed = [];
  for (const message of messages.filter(wanted)) {
    const at = messages.indexOf(message);
    const prompt = buildPrompt({ lang, header, message, before: messages.slice(Math.max(0, at - 2), at), after: messages.slice(at + 1, at + 3), guide });
    let problems = [];
    let rejected = "";
    let text;
    for (let attempt = 0; attempt < tries && text === undefined; attempt++) {
      // The answer that was turned down goes between the two user turns: a chat template that insists on
      // user, assistant, user, ... (Mistral's) refuses two user turns in a row, and the model sees what it said.
      // An empty answer is sent back as a short placeholder: a strict server refuses an empty turn.
      const said = rejected.trim() === "" ? "(no reply)" : rejected;
      const turns =
        problems.length === 0
          ? prompt
          : [...prompt, { role: "assistant", content: said }, { role: "user", content: `That can't be used: ${problems.join("; ")}. Reply again with the one corrected message.` }];
      let answer;
      try {
        answer = await ask(base, model, turns, post);
      } catch (e) {
        throw new Error(`${message.id}: ${e.message}`);
      }
      const result = validateDraft(message, answer, lang, provenance);
      if (result.text !== undefined) text = result.text;
      else {
        problems = result.problems;
        rejected = answer;
      }
    }
    if (text === undefined) failed.push({ id: message.id, problems });
    else drafted.set(message.id, text);
  }

  // What stays: each message already there that was not drafted again, if it still fits the English.
  const stale = [];
  const parts = [];
  let kept = 0;
  for (const message of messages) {
    const fresh = drafted.get(message.id);
    if (fresh !== undefined) {
      parts.push(fresh);
      continue;
    }
    const was = old.get(message.id);
    if (was === undefined) continue;
    // The message is checked as it is in the file and written from what was parsed, with its comment.
    const check = validateDraft(message, was.source, lang, was.comment, { clean: false });
    const hidden = was.comment !== null && INVISIBLE.test(was.comment.replace(/\n/g, "")) ? ["its comment has invisible or control characters"] : [];
    if (check.problems !== undefined || hidden.length > 0) {
      stale.push({ id: message.id, reviewed: was.reviewed, problems: [...(check.problems ?? []), ...hidden] });
    } else {
      parts.push(check.text);
      kept += 1;
    }
  }
  const ids = new Set(messages.map((m) => m.id));
  const orphans = [...old.keys()].filter((id) => !ids.has(id)).map((id) => ({ id, reviewed: old.get(id).reviewed }));

  const clean = failed.length === 0 && stale.length === 0 && !orphans.some((o) => o.reviewed);
  const top = headerLines(lang).map((line) => `### ${line}`);
  return {
    text: clean ? `${top.join("\n")}\n\n${parts.join("\n\n")}\n` : null,
    drafted: drafted.size,
    kept,
    failed,
    stale,
    orphans,
  };
}

// ---------------------------------------------------------------------------------------------
// Files

/** The areas there are: the folders of the locales folder that hold an en.ftl. */
export function areasIn(localesDir) {
  return readdirSync(localesDir, { withFileTypes: true })
    .filter((d) => d.isDirectory() && existsSync(join(localesDir, d.name, "en.ftl")))
    .map((d) => d.name)
    .sort();
}

/** The file to write, once `--area`, `--lang` and `--out` are checked; every write stays in the locales folder. */
export function resolveOutput({ localesDir, area, lang, out }) {
  const areas = areasIn(localesDir);
  if (!areas.includes(area)) throw new Error(`--area ${area} is not an area: use ${areas.join(", ")}`);
  if (!known(lang)) throw new Error(`--lang ${lang} is not a language to draft: use ${Object.keys(LANGUAGE_NAMES).join(", ")}`);
  const target = out === undefined ? join(localesDir, area, `${lang}.ftl`) : resolve(out);
  const root = realpathSync(localesDir);
  let dir;
  try {
    dir = realpathSync(dirname(target));
  } catch {
    throw new Error(`--out ${target}: its folder doesn't exist`);
  }
  const inside = relative(root, dir);
  if (inside === "" || inside.startsWith("..") || isAbsolute(inside)) throw new Error(`--out ${target} is outside ${localesDir}; drafts are written there only`);
  if (!basename(target).toLowerCase().endsWith(".ftl") || basename(target).toLowerCase() === "en.ftl") throw new Error(`--out ${target} must be a .ftl file other than en.ftl`);
  if (existsSync(target) && lstatSync(target).isSymbolicLink()) throw new Error(`--out ${target} is a link; write the file itself`);
  return join(dir, basename(target));
}

/**
 * Writes the whole file or none of it: to a temporary file next to it, then a rename. `expected` is
 * the file's text when the run read it (`null` when there was none): it is read again just before
 * the rename, and a file that changed in the meantime (a person marked a message reviewed) is not
 * replaced.
 */
export function writeWhole(path, text, { expected } = {}) {
  const temporary = `${path}.${process.pid}.tmp`;
  // Fails with EEXIST, and touches nothing, when something else already has this name.
  const fd = openSync(temporary, "wx");
  try {
    writeFileSync(fd, text, "utf8");
    closeSync(fd);
  } catch (e) {
    try {
      closeSync(fd);
    } catch {
      // already closed
    }
    rmSync(temporary, { force: true });
    throw e;
  }
  try {
    if (expected !== undefined) {
      const now = existsSync(path) ? readFileSync(path, "utf8") : null;
      if (now !== expected) throw new Error(`${path} changed while the model was drafting (a person may have marked a message reviewed); nothing was written. Run it again`);
    }
    renameSync(temporary, path);
  } catch (e) {
    rmSync(temporary, { force: true });
    throw e;
  }
}

/** The command. Returns the exit code: 0 written, 1 nothing written (messages failed). */
export async function runCli(argv, { localesDir = LOCALES, repoDir = REPO, log = console.log, post } = {}) {
  const { values } = parseArgs({
    args: argv,
    options: {
      area: { type: "string" },
      lang: { type: "string" },
      endpoint: { type: "string" },
      model: { type: "string" },
      licence: { type: "string" },
      only: { type: "string" },
      out: { type: "string" },
      redraft: { type: "boolean" },
    },
  });
  for (const key of ["area", "lang", "endpoint", "model", "licence"]) {
    if (values[key] === undefined) throw new Error(`--${key} is required`);
  }
  const target = resolveOutput({ localesDir, area: values.area, lang: values.lang, out: values.out });
  const guidePath = join(repoDir, "docs", "localization", `${values.lang}.md`);
  if (!existsSync(guidePath)) throw new Error(`no style guide and glossary for ${values.lang}: write ${guidePath} first`);
  // The file as it is now; it is read again just before it is replaced.
  const before = existsSync(target) ? readFileSync(target, "utf8") : null;
  const result = await draftArea({
    english: readFileSync(join(localesDir, values.area, "en.ftl"), "utf8"),
    existing: before ?? undefined,
    lang: values.lang,
    guide: readFileSync(guidePath, "utf8"),
    endpoint: values.endpoint,
    model: values.model,
    licence: values.licence,
    only: values.only?.split(","),
    redraft: values.redraft === true,
    ...(post === undefined ? {} : { post }),
  });
  for (const f of result.failed) log(`  not drafted: ${f.id}: ${shown(f.problems.join("; "))}`);
  for (const s of result.stale) {
    log(`  ${s.reviewed ? "reviewed, but no longer fits the English" : "no longer fits the English (draft it again with --redraft)"}: ${s.id}: ${shown(s.problems.join("; "))}`);
  }
  for (const o of result.orphans) log(`  ${o.reviewed ? "reviewed, but no longer in the English (remove it yourself)" : "no longer in the English, dropped"}: ${o.id}`);
  if (result.text === null) {
    log(`nothing written: ${target} is as it was`);
    return 1;
  }
  writeWhole(target, result.text, { expected: before });
  log(`${result.drafted} message(s) drafted, ${result.kept} kept, in ${target}`);
  return 0;
}

if (process.argv[1] !== undefined && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  runCli(process.argv.slice(2)).then(
    (code) => {
      process.exitCode = code;
    },
    (e) => {
      console.error(e.message);
      process.exitCode = 2;
    },
  );
}
