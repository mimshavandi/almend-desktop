// The app's text as Project Fluent catalogues (ADR-0048). One file per area and language, in
// `locales/<area>/<lang>.ftl`; English is the source and every other language is translated from
// it. An area's text is read through `messages(area, lang)`.
//
// Nothing here falls back: a language with no catalogue for an area, a message the catalogue
// doesn't have and a message that can't be formatted are all errors that name the message. What
// ships is decided by the checks in `check.ts` (every language has every message), not by a
// fallback at run time.
//
// Numbers the person reads are passed as text already written in the language's digits (`num()`
// in `i18n.ts`), so Arabic and Persian digits don't depend on the platform's number formatting.
// A message that picks a plural form is given a real number.

import { FluentBundle, FluentResource, type FluentVariable, type Message } from "@fluent/bundle";
import type { Lang } from "../i18n";

/** The parts of the app whose text is in Fluent. The rest is still in the code. */
export const AREAS = ["tour"] as const;
export type Area = (typeof AREAS)[number];

export type Args = Record<string, FluentVariable>;

const FILES = import.meta.glob<string>("../locales/*/*.ftl", { query: "?raw", import: "default", eager: true });

/** The Fluent source of an area in a language, or undefined when there is no such file. */
export function catalogueSource(area: Area, lang: Lang): string | undefined {
  return FILES[`../locales/${area}/${lang}.ftl`];
}

export interface Messages {
  /** The message's own text. */
  text(id: string, args?: Args): string;
  /** One of the message's attributes (`.title` of `step-tools`). */
  attr(id: string, name: string, args?: Args): string;
  /** Whether the message has that attribute. */
  hasAttr(id: string, name: string): boolean;
}

const cache = new Map<string, Messages>();

export function messages(area: Area, lang: Lang): Messages {
  const key = `${area}/${lang}`;
  let m = cache.get(key);
  if (m === undefined) {
    m = build(area, lang);
    cache.set(key, m);
  }
  return m;
}

function build(area: Area, lang: Lang): Messages {
  const source = catalogueSource(area, lang);
  if (source === undefined) throw new Error(`There is no ${area} text in ${lang}: locales/${area}/${lang}.ftl is missing`);
  return fromSource(lang, source, `${area}/${lang}.ftl`);
}

/** Messages read from Fluent text. `where` names the file in errors. */
export function fromSource(lang: Lang, source: string, where: string): Messages {
  // Isolation marks around every placeable would add invisible characters to text that is
  // compared, copied and set as HTML; a name inside a right-to-left sentence reads as it did
  // before, written in the catalogue.
  const bundle = new FluentBundle(lang, { useIsolating: false });
  const duplicates = bundle.addResource(new FluentResource(source));
  if (duplicates.length > 0) throw new Error(`${where}: ${duplicates.map((e) => e.message).join("; ")}`);

  const run = (what: string, pattern: Message["value"] | undefined, args?: Args): string => {
    if (pattern === null || pattern === undefined) throw new Error(`${where}: ${what} has no text`);
    const errors: Error[] = [];
    const out = bundle.formatPattern(pattern, args, errors);
    if (errors.length > 0) throw new Error(`${where}: ${what}: ${errors.map((e) => e.message).join("; ")}`);
    return out;
  };
  const message = (id: string) => {
    const msg = bundle.getMessage(id);
    if (msg === undefined) throw new Error(`${where}: no message ${id}`);
    return msg;
  };
  return {
    text: (id, args) => run(id, message(id).value, args),
    attr: (id, name, args) => {
      const pattern = message(id).attributes[name];
      if (pattern === undefined) throw new Error(`${where}: ${id} has no .${name}`);
      return run(`${id}.${name}`, pattern, args);
    },
    hasAttr: (id, name) => message(id).attributes[name] !== undefined,
  };
}
