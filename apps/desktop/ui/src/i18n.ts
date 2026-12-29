// The app's languages: the Almend website's eight (ADR-0029 names the first seven). Which text a part of the app
// shows is chosen here; the text itself is in Fluent catalogues, one file per area and language
// (`locales/<area>/<lang>.ftl`, read by `messages`; the first-run tour's is `locales/tour`). A
// language is complete when it has every message English has: `messages/check.ts` checks that.

import { createContext, useContext } from "react";

export const LANGS = ["en", "de", "fr", "es", "it", "ar", "fa", "ja"] as const;
export type Lang = (typeof LANGS)[number];

/** Arabic and Persian read right to left. */
const RTL: ReadonlySet<Lang> = new Set<Lang>(["ar", "fa"]);

export const dirOf = (lang: Lang): "ltr" | "rtl" => (RTL.has(lang) ? "rtl" : "ltr");

/** The language for a BCP 47 tag such as `de-AT`. A language the app has no text for shows English. */
export function resolveLang(tag: string | undefined): Lang {
  const primary = tag?.toLowerCase().split(/[-_]/)[0];
  return LANGS.find((l) => l === primary) ?? "en";
}

/** Set by a test, or by a language setting when there is one; otherwise the computer's language. */
export const LangContext = createContext<Lang | null>(null);

export function useLang(): Lang {
  return useContext(LangContext) ?? resolveLang(typeof navigator === "undefined" ? undefined : navigator.language);
}

const DIGITS: Partial<Record<Lang, string>> = {
  ar: "٠١٢٣٤٥٦٧٨٩",
  fa: "۰۱۲۳۴۵۶۷۸۹",
};

/** A whole number written in the digits the language reads: Arabic-Indic for Arabic, Persian for Persian. */
export function num(n: number, lang: Lang): string {
  const digits = DIGITS[lang];
  const s = String(Math.round(n));
  return digits === undefined ? s : s.replace(/\d/g, (d) => digits[Number(d)]!);
}
