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
// An address that isn't this computer is refused: the text of the app never leaves it, and the
// model's licence is written into the file so the draft says where it came from. A draft is not
// listed for an area (`AREA_LANGS`) until it passes `messages/check.ts` and a person has read the
// wording that matters (consent, approvals, deletes); this script never changes that list.

import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { parse } from "@fluent/syntax";

const HERE = dirname(fileURLToPath(import.meta.url));
const DESKTOP = resolve(HERE, "..");
const REPO = resolve(DESKTOP, "..", "..");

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

const LOOPBACK = new Set(["localhost", "127.0.0.1", "[::1]", "::1"]);

/** The endpoint's base URL, or an error when it isn't a server on this computer. */
export function loopbackEndpoint(endpoint) {
  let url;
  try {
    url = new URL(endpoint);
  } catch {
    throw new Error(`--endpoint ${endpoint} is not a URL`);
  }
  if (url.protocol !== "http:" || !LOOPBACK.has(url.hostname)) {
    throw new Error(
      `--endpoint ${endpoint} is not a server on this computer. Drafts come from a model that runs here: use http://127.0.0.1:<port>/v1`,
    );
  }
  return url.toString().replace(/\/+$/, "");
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

/** The select expressions of a node, however deep. */
function selectsIn(node, found = []) {
  if (Array.isArray(node)) {
    for (const n of node) selectsIn(n, found);
  } else if (node !== null && typeof node === "object") {
    if (node.type === "SelectExpression") found.push(node);
    for (const [key, value] of Object.entries(node)) if (key !== "span") selectsIn(value, found);
  }
  return found;
}

/** The keys of a select expression's variants: plural categories (names) or exact numbers. */
const keysOf = (select) => select.variants.map((v) => (v.key.type === "NumberLiteral" ? v.key.value : v.key.name));

/**
 * The messages of an English catalogue: id, the translator's comment, the message's own source and
 * the variables and attributes it has.
 */
export function readMessages(source) {
  const messages = [];
  for (const entry of parse(source, {}).body) {
    if (entry.type === "Junk") throw new Error(`the English has a syntax error: ${entry.content.split("\n")[0]}`);
    if (entry.type !== "Message") continue;
    messages.push({
      id: entry.id.name,
      comment: entry.comment?.content ?? "",
      source: source.slice(entry.id.span.start, entry.span.end),
      variables: variablesIn(entry),
      attributes: entry.attributes.map((a) => a.id.name),
      selects: selectsIn(entry).map(keysOf),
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

/**
 * Checks a model's answer against the English message. Returns the message's text, or the reasons
 * it can't be used (each one is told to the model on the next try).
 */
export function validateDraft(english, reply, lang) {
  const text = cleanReply(reply);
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
    const vars = variablesIn(draft);
    for (const v of english.variables) if (!vars.has(v)) problems.push(`{ $${v} } is missing`);
    for (const v of vars) if (!english.variables.has(v)) problems.push(`{ $${v} } is not in the English`);
    const attrs = draft.attributes.map((a) => a.id.name);
    if (attrs.join() !== english.attributes.join()) problems.push(`the attributes must be ${english.attributes.join(", ") || "none"}`);
    const selects = selectsIn(draft);
    if (selects.length !== english.selects.length) {
      problems.push(`the message has ${english.selects.length} select expression(s), the reply has ${selects.length}`);
    } else {
      selects.forEach((select, i) => {
        const wanted = english.selects[i];
        const isPlural = wanted.every((k) => PLURAL.has(k));
        const keys = keysOf(select);
        if (isPlural) {
          const need = pluralCategories(lang);
          const missing = need.filter((c) => !keys.includes(c));
          const extra = keys.filter((k) => !need.includes(k));
          if (missing.length > 0) problems.push(`the plural forms of ${lang} are ${need.join(", ")}; ${missing.join(", ")} missing`);
          if (extra.length > 0) problems.push(`${extra.join(", ")} is not a plural form of ${lang}`);
        } else if (keys.join() !== wanted.join()) {
          problems.push(`the select keeps its keys: ${wanted.join(", ")}`);
        }
      });
    }
  }
  return problems.length > 0 ? { problems } : { text };
}

/** What the model is told, for one message. */
export function buildPrompt({ lang, header, message, before, after, guide }) {
  const name = LANGUAGE_NAMES[lang];
  const plural = message.selects.some((keys) => keys.every((k) => PLURAL.has(k)));
  const system = [
    `You translate the text of a desktop app's screens from English into ${name}.`,
    "Reply with exactly one Fluent message and nothing else: no code fence, no comment line, no explanation.",
    "- Keep the id. Keep every { $variable } as written and put it where the grammar of the language wants it.",
    '- Text inside { "…" } is a literal: keep it exactly, spaces included.',
    "- Keep the Fluent structure: the same attributes (.name = …) and the same select expressions.",
    plural ? `- A plural select has one variant for each plural form of ${name}: ${pluralCategories(lang).join(", ")}. The one marked * is the default.` : "",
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

/** One request to the model; the text of its answer. */
async function ask(endpoint, model, messages, fetchImpl) {
  const response = await fetchImpl(`${endpoint}/chat/completions`, {
    method: "POST",
    // A redirect could carry the text to another computer.
    redirect: "error",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ model, messages, temperature: 0, seed: 1, max_tokens: 1200, stream: false }),
  });
  if (!response.ok) throw new Error(`the model server answered ${response.status}: ${(await response.text()).slice(0, 200)}`);
  const body = await response.json();
  const content = body?.choices?.[0]?.message?.content;
  if (typeof content !== "string") throw new Error("the model server's answer has no text in choices[0].message.content");
  return content;
}

/** The text above the first message of a catalogue: what the area is. */
function headerOf(source) {
  return parse(source, {})
    .body.filter((e) => e.type === "ResourceComment")
    .map((e) => e.content)
    .join("\n");
}

/**
 * Drafts the messages of one area in one language. Returns the catalogue's text and the messages
 * that no try produced a usable answer for.
 */
export async function draftArea({ english, lang, guide, endpoint, model, licence, only, tries = 3, fetchImpl = fetch, today = new Date() }) {
  if (LANGUAGE_NAMES[lang] === undefined) throw new Error(`no language ${lang}: use ${Object.keys(LANGUAGE_NAMES).join(", ")}`);
  const base = loopbackEndpoint(endpoint);
  const messages = readMessages(english);
  const header = headerOf(english);
  const chosen = only === undefined ? messages : messages.filter((m) => only.includes(m.id));
  if (only !== undefined && chosen.length !== only.length) {
    const have = new Set(messages.map((m) => m.id));
    throw new Error(`no such message: ${only.filter((id) => !have.has(id)).join(", ")}`);
  }
  const drafted = [];
  const failed = [];
  for (const message of chosen) {
    const at = messages.indexOf(message);
    const prompt = buildPrompt({ lang, header, message, before: messages.slice(Math.max(0, at - 2), at), after: messages.slice(at + 1, at + 3), guide });
    let problems = [];
    let text;
    for (let attempt = 0; attempt < tries && text === undefined; attempt++) {
      const turns = problems.length === 0 ? prompt : [...prompt, { role: "user", content: `That can't be used: ${problems.join("; ")}. Reply again with the one corrected message.` }];
      const result = validateDraft(message, await ask(base, model, turns, fetchImpl), lang);
      if (result.text !== undefined) text = result.text;
      else problems = result.problems;
    }
    if (text === undefined) failed.push({ id: message.id, problems });
    else drafted.push(text);
  }
  const day = today.toISOString().slice(0, 10);
  const top = [
    `## ${LANGUAGE_NAMES[lang]} (${lang}), drafted by ${model} (${licence}) on ${day} from en.ftl with docs/localization/${lang}.md.`,
    "## A draft: no person has read it yet. It is not listed for the area until it passes the checks and the wording that matters has been read.",
  ];
  return { text: `${top.join("\n")}\n\n${drafted.join("\n\n")}\n`, drafted: drafted.length, failed };
}

async function main() {
  const { values } = parseArgs({
    options: {
      area: { type: "string" },
      lang: { type: "string" },
      endpoint: { type: "string" },
      model: { type: "string" },
      licence: { type: "string" },
      only: { type: "string" },
      out: { type: "string" },
    },
  });
  for (const key of ["area", "lang", "endpoint", "model", "licence"]) {
    if (values[key] === undefined) throw new Error(`--${key} is required`);
  }
  const englishPath = join(DESKTOP, "ui", "src", "locales", values.area, "en.ftl");
  const guidePath = join(REPO, "docs", "localization", `${values.lang}.md`);
  if (!existsSync(englishPath)) throw new Error(`no ${englishPath}`);
  if (!existsSync(guidePath)) throw new Error(`no style guide and glossary for ${values.lang}: write ${guidePath} first`);
  const result = await draftArea({
    english: readFileSync(englishPath, "utf8"),
    lang: values.lang,
    guide: readFileSync(guidePath, "utf8"),
    endpoint: values.endpoint,
    model: values.model,
    licence: values.licence,
    only: values.only?.split(","),
  });
  const out = values.out ?? join(DESKTOP, "ui", "src", "locales", values.area, `${values.lang}.ftl`);
  writeFileSync(out, result.text, "utf8");
  console.log(`${result.drafted} message(s) drafted into ${out}`);
  for (const f of result.failed) console.log(`  not drafted: ${f.id}: ${f.problems.join("; ")}`);
  if (result.failed.length > 0) process.exitCode = 1;
}

if (process.argv[1] !== undefined && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((e) => {
    console.error(e.message);
    process.exitCode = 2;
  });
}
