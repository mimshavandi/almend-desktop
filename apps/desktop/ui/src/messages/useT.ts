// How a screen reads its text: `const t = useT("sidebar"); … t("new-chat")`. See
// docs/contributing/translating-screens.md.

import { localeOf, num, useLang, type Lang, type NumOptions } from "../i18n";
import { AREA_LANGS, messages, type Args, type Area } from "./index";

export interface T {
  /** The message's own text. */
  (id: string, args?: Args): string;
  /** One of the message's attributes. */
  attr(id: string, name: string, args?: Args): string;
  /**
   * A number in the digits the language reads, for a message that shows it: whole by default, or
   * with thousands separators (`{ group: true }`) or decimals (`{ decimals: 1 }`).
   */
  num(n: number, options?: NumOptions): string;
  /** Names joined the way the language does: "A, B and C". */
  list(items: readonly string[]): string;
  /** The language the text is in: the person's, or English where the area has no text in it yet. */
  lang: Lang;
}

/** The language an area is shown in: the person's, or English where the area doesn't list it yet. */
export function shownLang(area: Area, lang: Lang): Lang {
  return AREA_LANGS[area].includes(lang) ? lang : "en";
}

const cache = new Map<string, T>();

/** The text of an area in `lang`, as `useT` returns it. */
export function textOf(area: Area, lang: Lang): T {
  const shown = shownLang(area, lang);
  const key = `${area}/${shown}`;
  let t = cache.get(key);
  if (t === undefined) {
    const m = messages(area, shown);
    t = Object.assign((id: string, args?: Args) => m.text(id, args), {
      attr: (id: string, name: string, args?: Args) => m.attr(id, name, args),
      num: (n: number, options?: NumOptions) => num(n, shown, options),
      list: (items: readonly string[]) => new Intl.ListFormat(localeOf(shown), { style: "long", type: "conjunction" }).format(items),
      lang: shown,
    });
    cache.set(key, t);
  }
  return t;
}

export function useT(area: Area): T {
  return textOf(area, useLang());
}
