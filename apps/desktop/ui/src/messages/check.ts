// The checks every catalogue passes in CI (ADR-0048 c, f). Plain code, no model: each language is
// compared with English, the source, message by message.
//
// - Syntax: a line Fluent can't read is an error. (The runtime parser skips such a line silently.)
// - Complete: every language an area lists (`AREA_LANGS`) has a catalogue for it, with every
//   message and attribute English has, and none it hasn't; a catalogue for a language the area
//   doesn't list is an error too, so a draft can't sit in the tree unchecked.
// - Commented: in the areas that require it, every English message has a `#` comment for the
//   translator.
// - Placeholders: the same variables and the same references to other messages as English, so
//   a translation can't drop a number, a name or a control's name, or invent one.
// - Plurals: where English picks a plural form, so does the translation, with the forms the
//   language uses for whole numbers (CLDR, from `Intl.PluralRules`: Arabic's six, English's two)
//   and none it doesn't have.
// - Links: the same addresses as English.
// - Markup: only the tags the area allows (the tour's coachmarks are HTML: `<strong>`, with no
//   attributes), the same tags and references as English in each sentence, each opened and closed,
//   and no stray `<` or `>`, in a literal `{ "…" }` too.
//
// `checkCatalogues()` runs them over the files in `locales`; `checkArea()` runs them over any text,
// which is how the tests show each check catching its mistake. A language is listed in `LANGS`
// only when this finds no problem for it (ADR-0048 f).

import { lineOffset, parse, type Expression, type Message, type Pattern, type Term } from "@fluent/syntax";
import { LANGS, type Lang } from "../i18n";
import { AREA_LANGS, AREAS, catalogueSource, type Area } from "./index";

export interface Problem {
  area: Area;
  lang: Lang;
  /** The message (`step-tools.title`), or the line of a syntax error. */
  where: string;
  problem: string;
}

/** The HTML an area's text may carry. */
const TAGS: Record<Area, ReadonlySet<string>> = {
  tour: new Set(["strong"]),
  sidebar: new Set(),
  chat: new Set(),
  common: new Set(),
  dictation: new Set(),
  plan: new Set(),
  limits: new Set(),
  tools: new Set(),
  sandbox: new Set(),
  devices: new Set(),
  projects: new Set(),
  addons: new Set(),
  shell: new Set(),
  settings: new Set(),
};

/**
 * The areas whose English messages each carry a comment for the translator (who sees it, where, how
 * long it may be, what a placeholder is). The tour was written before this rule.
 */
const COMMENTED: ReadonlySet<Area> = new Set<Area>(["sidebar", "chat", "common", "dictation", "plan", "limits", "tools", "sandbox", "devices", "projects", "addons", "shell", "settings"]);

const CATEGORIES: ReadonlySet<string> = new Set(["zero", "one", "two", "few", "many", "other"]);
const LINK = /\b(?:https?:\/\/|mailto:)[^\s<>"'{}]+/g;
/** A tag with no attributes: the coachmarks are set as HTML, so an attribute (an event handler) is never allowed. */
const TAG = /<\/?([A-Za-z][A-Za-z0-9-]*)>/g;

/** What one message's text (its value or one attribute) uses. */
interface Unit {
  vars: Set<string>;
  refs: Set<string>;
  /** Variables whose plural form it picks. */
  pluralOn: Set<string>;
  links: Set<string>;
  tags: Set<string>;
  /** What each sentence (the value, an attribute, a variant) holds: its tags and references, counted. */
  bodies: Set<string>;
  hasText: boolean;
}

interface Parsed {
  units: Map<string, Unit>;
  /** The messages and terms the catalogue defines (`open`, `-brand`). */
  defined: Set<string>;
  /** Plural selects: where, and the categories their variants name. */
  plurals: { where: string; keys: string[] }[];
  problems: { where: string; problem: string }[];
}

function parseCatalogue(source: string, area: Area, needsComment = false): Parsed {
  const out: Parsed = { units: new Map(), defined: new Set(), plurals: [], problems: [] };
  const allowed = TAGS[area];
  const resource = parse(source, { withSpans: true });
  const seen = new Set<string>();

  const unit = (key: string): Unit => {
    const u: Unit = { vars: new Set(), refs: new Set(), pluralOn: new Set(), links: new Set(), tags: new Set(), bodies: new Set(), hasText: false };
    if (seen.has(key)) out.problems.push({ where: key, problem: "is defined twice" });
    seen.add(key);
    out.units.set(key, u);
    return u;
  };

  const scanText = (u: Unit, where: string, text: string) => {
    if (text.trim() !== "") u.hasText = true;
    for (const m of text.matchAll(LINK)) u.links.add(m[0].replace(/[.,;:!?)»”،؛؟。、]+$/, ""));
    for (const m of text.matchAll(TAG)) {
      const name = m[1]!.toLowerCase();
      if (!allowed.has(name) && !u.tags.has(name)) {
        out.problems.push({ where, problem: `uses <${name}>, which this text may not (allowed: ${[...allowed].map((t) => `<${t}>`).join(", ")})` });
      }
      u.tags.add(name);
    }
    if (/[<>]/.test(text.replace(TAG, ""))) out.problems.push({ where, problem: "has a stray < or >" });
  };

  const scanPattern = (u: Unit, where: string, pattern: Pattern) => {
    // Tags are balanced within one body: the text between placeables, outside any variant.
    let flat = "";
    const refs: string[] = [];
    for (const el of pattern.elements) {
      if (el.type === "TextElement") {
        scanText(u, where, el.value);
        flat += el.value;
      } else {
        flat += "\u0000";
        scanExpression(u, where, el.expression);
        let inner: Expression = el.expression;
        while (inner.type === "Placeable") inner = inner.expression;
        if (inner.type === "MessageReference") refs.push(inner.id.name);
        else if (inner.type === "TermReference") refs.push(`-${inner.id.name}`);
      }
    }
    u.bodies.add([...[...flat.matchAll(TAG)].map((m) => m[0].toLowerCase()), ...refs].sort().join(" "));
    const open: string[] = [];
    for (const m of flat.matchAll(TAG)) {
      const name = m[1]!.toLowerCase();
      if (m[0].startsWith("</")) {
        if (open.pop() !== name) out.problems.push({ where, problem: `has a </${name}> with no <${name}> before it` });
      } else open.push(name);
    }
    for (const name of open) out.problems.push({ where, problem: `opens <${name}> and never closes it` });
  };

  function scanExpression(u: Unit, where: string, e: Expression): void {
    switch (e.type) {
      case "VariableReference":
        u.vars.add(e.id.name);
        return;
      case "MessageReference":
        u.refs.add(e.attribute === null ? e.id.name : `${e.id.name}.${e.attribute.name}`);
        return;
      case "TermReference":
        u.refs.add(e.attribute === null ? `-${e.id.name}` : `-${e.id.name}.${e.attribute.name}`);
        e.arguments?.positional.forEach((a) => scanExpression(u, where, a));
        return;
      case "FunctionReference":
        e.arguments.positional.forEach((a) => scanExpression(u, where, a));
        return;
      case "Placeable":
        scanExpression(u, where, e.expression);
        return;
      case "SelectExpression": {
        scanExpression(u, where, e.selector);
        const keys = e.variants.map((v) => (v.key.type === "Identifier" ? v.key.name : ""));
        if (keys.some((k) => CATEGORIES.has(k))) {
          out.plurals.push({ where, keys: keys.filter((k) => CATEGORIES.has(k)) });
          const sel = e.selector;
          if (sel.type === "VariableReference") u.pluralOn.add(sel.id.name);
          else if (sel.type === "FunctionReference") sel.arguments.positional.forEach((a) => a.type === "VariableReference" && u.pluralOn.add(a.id.name));
        }
        for (const v of e.variants) scanPattern(u, where, v.value);
        return;
      }
      case "StringLiteral":
        // `{ "…" }` writes text as it is; it is checked like any other text.
        scanText(u, where, e.parse().value);
        return;
      default:
        return; // a number
    }
  }

  const entry = (kind: "" | "-", node: Message | Term) => {
    const id = `${kind}${node.id.name}`;
    out.defined.add(id);
    if (needsComment && kind === "" && (node.comment === null || node.comment.content.trim() === "")) {
      out.problems.push({ where: id, problem: "has no comment for the translator (a line starting with # just above it)" });
    }
    if (node.value === null && node.attributes.length === 0) return;
    if (node.value !== null) scanPattern(unit(id), id, node.value);
    for (const a of node.attributes) scanPattern(unit(`${id}.${a.id.name}`), `${id}.${a.id.name}`, a.value);
  };

  for (const node of resource.body) {
    if (node.type === "Message") entry("", node);
    else if (node.type === "Term") entry("-", node);
    else if (node.type === "Junk") {
      const line = lineOffset(source, node.span?.start ?? 0) + 1;
      const first = node.annotations[0];
      out.problems.push({
        where: `line ${line}`,
        problem: `can't be read as Fluent${first === undefined ? "" : `: ${first.message}`} (${node.content.trim().slice(0, 40)}…)`,
      });
    }
  }
  for (const [key, u] of out.units) if (!u.hasText && u.vars.size === 0 && u.refs.size === 0) out.problems.push({ where: key, problem: "is empty" });
  return out;
}

const same = (a: ReadonlySet<string>, b: ReadonlySet<string>) => a.size === b.size && [...a].every((x) => b.has(x));
const list = (s: Iterable<string>) => [...s].sort().join(", ") || "none";

/** The plural categories a language has in CLDR (what `Intl.PluralRules` of this Node reports). */
export function pluralCategories(lang: Lang): string[] {
  return new Intl.PluralRules(lang).resolvedOptions().pluralCategories.slice().sort();
}

/**
 * The ones a whole number can pick (0 to 1000): a message must have them. French, Spanish and
 * Italian have `many` too, but only for millions written compactly, so a translator may leave it
 * out; which languages have it also depends on the ICU data of the Node that runs the tests.
 */
export function requiredPluralCategories(lang: Lang): string[] {
  const rules = new Intl.PluralRules(lang);
  return [...new Set(Array.from({ length: 1001 }, (_, n) => rules.select(n)))].sort();
}

/**
 * Checks every language of `langs` in one area against English. `sources` maps a language to its
 * Fluent text; a language missing from it is a problem (the gate: no language is listed without
 * its catalogue).
 */
export function checkArea(area: Area, sources: Partial<Record<Lang, string>>, langs: readonly Lang[] = AREA_LANGS[area]): Problem[] {
  const problems: Problem[] = [];
  const add = (lang: Lang, where: string, problem: string) => problems.push({ area, lang, where, problem });
  const en = sources.en;
  if (en === undefined) return [{ area, lang: "en", where: `locales/${area}/en.ftl`, problem: "is missing: English is the source" }];
  const source = parseCatalogue(en, area, COMMENTED.has(area));
  for (const p of source.problems) add("en", p.where, p.problem);

  for (const lang of langs) {
    const text = sources[lang];
    if (text === undefined) {
      add(lang, `locales/${area}/${lang}.ftl`, "is missing: a language is listed only when every message is translated");
      continue;
    }
    const mine = lang === "en" ? source : parseCatalogue(text, area);
    if (lang !== "en") for (const p of mine.problems) add(lang, p.where, p.problem);

    for (const [key, theirs] of source.units) {
      const u = mine.units.get(key);
      if (u === undefined) {
        add(lang, key, "is missing");
        continue;
      }
      if (!same(theirs.vars, u.vars)) add(lang, key, `uses {${list(u.vars)}} where English uses {${list(theirs.vars)}}`);
      if (!same(theirs.refs, u.refs)) add(lang, key, `refers to ${list(u.refs)} where English refers to ${list(theirs.refs)}`);
      if (!same(theirs.pluralOn, u.pluralOn)) add(lang, key, `picks its plural form on ${list(u.pluralOn)} where English picks on ${list(theirs.pluralOn)}`);
      if (!same(theirs.links, u.links)) add(lang, key, `has the links ${list(u.links)} where English has ${list(theirs.links)}`);
      if (!same(theirs.tags, u.tags)) add(lang, key, `has the tags ${list(u.tags)} where English has ${list(theirs.tags)}`);
      else if (same(theirs.refs, u.refs) && !same(theirs.bodies, u.bodies)) add(lang, key, "has other tags or references in a sentence than English has: each tag and each reference is used as often");
    }
    for (const key of mine.units.keys()) if (!source.units.has(key)) add(lang, key, "is not in English");
    for (const [key, u] of mine.units) {
      for (const ref of u.refs) if (!mine.defined.has(ref.split(".")[0]!)) add(lang, key, `refers to ${ref.split(".")[0]}, which isn't defined`);
    }

    const has = pluralCategories(lang);
    const needed = requiredPluralCategories(lang);
    for (const p of mine.plurals) {
      const named = new Set(p.keys);
      const missing = needed.filter((c) => !named.has(c));
      const unused = [...named].filter((c) => !has.includes(c)).sort();
      if (missing.length > 0) add(lang, p.where, `lacks the plural forms ${missing.join(", ")}, which ${lang} uses`);
      if (unused.length > 0) add(lang, p.where, `names the plural forms ${unused.join(", ")}, which ${lang} doesn't have`);
    }
  }
  return problems;
}

/** The checks over the catalogues in `locales`. Empty when every language is complete and sound. */
export function checkCatalogues(): Problem[] {
  return AREAS.flatMap((area) => {
    const sources: Partial<Record<Lang, string>> = {};
    for (const lang of LANGS) {
      const s = catalogueSource(area, lang);
      if (s !== undefined) sources[lang] = s;
    }
    return [...checkArea(area, sources), ...unlistedCatalogues(area, sources)];
  });
}

/**
 * A catalogue for a language the area doesn't list is a draft: it ships only once the area lists it
 * and the checks pass, so it can't sit unchecked in the tree.
 */
export function unlistedCatalogues(area: Area, sources: Partial<Record<Lang, string>>): Problem[] {
  return LANGS.filter((l) => sources[l] !== undefined && !AREA_LANGS[area].includes(l)).map(
    (lang): Problem => ({ area, lang, where: `locales/${area}/${lang}.ftl`, problem: "exists but AREA_LANGS doesn't list it: list it, or remove the file" }),
  );
}

/** One line for a failing test: `tour/ar.ftl: step-tools.text uses {…} where English uses {…}`. */
export const show = (p: Problem) => `${p.area}/${p.lang}.ftl: ${p.where} ${p.problem}`;
