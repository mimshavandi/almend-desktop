// The tour's text in the language the person reads. `tourText(lang)` is the catalogue with the
// control names filled in; `useTourText()` is what the tour's components use.

import { dirOf, num, useLang, type Lang } from "../../i18n";
import { ar } from "./ar";
import { de } from "./de";
import { en } from "./en";
import { es } from "./es";
import { fa } from "./fa";
import { fr } from "./fr";
import { it } from "./it";
import type { Controls, TourText } from "./types";

export type { Controls, StepText, TourText } from "./types";

const RAW: Record<Lang, TourText> = { en, de, fr, es, it, ar, fa };

/** `{name}` becomes that control's name. A name the catalogue doesn't have is a mistake, not a blank. */
export function fill(s: string, controls: Controls, lang: Lang): string {
  return s.replace(/\{(\w+)\}/g, (_m, key: string) => {
    if (!Object.hasOwn(controls, key)) throw new Error(`The tour text (${lang}) names an unknown control: {${key}}`);
    return controls[key as keyof Controls];
  });
}

/** French sets a no-break space before : ; ? ! and » and after «. */
const french = (s: string) => s.replace(/ ([:;?!»])/g, " $1").replace(/« /g, "« ");

/** The same shape with every string (and every function's string) passed through `f`. */
function map<T>(value: T, f: (s: string) => string): T {
  if (typeof value === "string") return f(value) as T;
  if (typeof value === "function") return ((...args: unknown[]) => map((value as (...a: unknown[]) => unknown)(...args), f)) as T;
  if (typeof value === "object" && value !== null) {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, map(v, f)])) as T;
  }
  return value;
}

const built = new Map<Lang, TourText>();

export function tourText(lang: Lang): TourText {
  let t = built.get(lang);
  if (t === undefined) {
    const raw = RAW[lang];
    const { controls, ...rest } = raw;
    const filled = map(rest, (s) => (lang === "fr" ? french(fill(s, controls, lang)) : fill(s, controls, lang)));
    t = { controls, ...filled };
    built.set(lang, t);
  }
  return t;
}

/** The text, the language it is in, the direction it reads and the digits it writes numbers in. */
export function useTourText() {
  const lang = useLang();
  return { t: tourText(lang), lang, dir: dirOf(lang), n: (x: number) => num(x, lang) };
}
