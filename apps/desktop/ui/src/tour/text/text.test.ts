import { describe, expect, it } from "vitest";
import { LANGS, type Lang } from "../../i18n";
import { ITEMS } from "../model";
import { ACTION } from "../steps";
import { textOf } from "../../messages/useT";
import { tourText } from "./index";

const en = tourText("en");
const OTHERS = LANGS.filter((l) => l !== "en");

/** Every string of a text, with the functions called on sample words (as the app calls them). */
function strings(t: ReturnType<typeof tourText>): string[] {
  const out: string[] = [];
  const walk = (v: unknown): void => {
    if (typeof v === "string") out.push(v);
    else if (typeof v === "function") out.push(String((v as (...a: string[]) => unknown)("1", "2")));
    else if (typeof v === "object" && v !== null) Object.values(v).forEach(walk);
  };
  walk(t);
  return out;
}

describe("the tour's text in every language", () => {
  it.each(LANGS)("%s: has every item, with a waiting line for the same items as English", (lang) => {
    const t = tourText(lang);
    expect(Object.keys(t.steps).sort()).toEqual([...ITEMS].sort());
    for (const id of ITEMS) {
      const s = t.steps[id];
      expect(s.label, `${lang} ${id} label`).not.toBe("");
      expect(s.title, `${lang} ${id} title`).not.toBe("");
      expect(s.text, `${lang} ${id} text`).not.toBe("");
      expect(s.where, `${lang} ${id} where`).not.toBe("");
      expect(s.waiting !== undefined, `${lang} ${id} waiting`).toBe(ACTION.has(id));
    }
  });

  it.each(LANGS)("%s: leaves no {name} unfilled and no empty string", (lang) => {
    for (const s of strings(tourText(lang))) {
      expect(s).not.toMatch(/[{}]/);
      expect(s.trim()).not.toBe("");
    }
  });

  it.each(LANGS)("%s: uses no HTML but <strong>, which driver.js sets as HTML", (lang) => {
    for (const s of strings(tourText(lang))) {
      expect(s.replace(/<\/?strong>/g, "")).not.toMatch(/[<>]/);
    }
  });

  it.each(LANGS)("%s: names the control in bold, exactly as the control is called", (lang) => {
    const t = tourText(lang);
    const bold = (s: string) => Array.from(s.matchAll(/<strong>(.*?)<\/strong>/g), (m) => m[1]);
    expect(bold(t.chooseModel.button)).toEqual([t.controls.useForChat]);
    expect(bold(t.chooseModel.menu)).toEqual([t.controls.setAsDefault, t.controls.chat]);
    // The text for a row with no control on screen names the task, in plain text.
    expect(t.steps["choose-model"].text).toContain(t.controls.chat);
    expect(t.steps["get-model"].text).toContain(t.controls.downloadModel);
    expect(t.steps["get-model"].waiting).toContain(t.controls.downloadModel);
    expect(t.steps["open-artifact"].text).toContain(t.controls.open);
    expect(t.steps.skills.text).toContain(t.controls.skillSummarize);
    expect(t.toasts.stopped).toContain(t.controls.settingsPath);
    expect(t.toasts.hidden).toContain(t.controls.settingsPath);
  });

  it("the controls are called what the app's own English labels say, in every language, until the controls are translated", () => {
    // SetDefault.tsx: "Use for Chat" and "Set as default"; Settings: "Settings › About › Help and legal".
    expect(en.controls).toEqual({
      downloadModel: "Download model",
      open: "Open",
      useForChat: "Use for new chats",
      setAsDefault: "Set as default",
      chat: "New chats",
      settingsPath: "Settings › About › Help and legal",
      skillSummarize: "Summarize",
      skillWriteEmail: "Write email",
    });
    for (const lang of OTHERS) expect(tourText(lang).controls).toEqual(en.controls);
  });

  it.each(OTHERS)("%s: is a translation: no string is the English one", (lang) => {
    // The control names are the app's own labels (below), so they are English by design.
    const words = (l: Lang) => strings({ ...tourText(l), controls: {} as never });
    const mine = words(lang);
    const english = new Set(words("en"));
    for (const s of mine) expect(english.has(s), `${lang}: ${s}`).toBe(false);
  });

  it("Arabic and Persian are written in their own script, with the digits and punctuation of the language", () => {
    const arabic = /[؀-ۿ]/;
    for (const lang of ["ar", "fa"] as const) {
      const t = tourText(lang);
      for (const id of ITEMS) {
        expect(t.steps[id].title, `${lang} ${id}`).toMatch(arabic);
        expect(t.steps[id].text, `${lang} ${id}`).toMatch(arabic);
      }
      // No Western digit inside a sentence: 14 days and the percent sign are written as the language does.
      expect(t.steps.node.text).not.toMatch(/\d/);
      expect(t.card.downloadingPercent("٤٢")).toContain("٪");
    }
    expect(tourText("ar").steps.node.text).toContain("١٤");
    expect(tourText("fa").steps.node.text).toContain("۱۴");
  });

  it("Persian joins its words with the zero-width non-joiner, as it is written", () => {
    const joined = strings(tourText("fa")).join(" ");
    expect(joined).toContain("می‌شود");
    expect(joined).toContain("مدل‌ها");
    expect(joined).not.toMatch(/(^|\s)(می|نمی) /);
  });

  it("Japanese is written in kana and kanji with full-width sentence stops, and in the polite form", () => {
    const t = tourText("ja");
    const all = strings(t);
    // The control names are the app's own English labels in every language.
    for (const s of all.filter((x) => !Object.values(t.controls).includes(x))) {
      expect(s, s).toMatch(/[぀-ヿ一-鿿]/);
      expect(s, s).not.toMatch(/[.!?] |[.!?]$/);
    }
    // Sentences end in です/ます (or a request in ください), never in the plain form of the verb.
    const polite = /(です|でした|ます|ません|ました|ください|でしょう|ましょう)$/;
    for (const s of all) for (const sentence of s.match(/[^。]+(?=。)/g) ?? []) expect(sentence, sentence).toMatch(polite);
  });

  it("French sets a no-break space before : ; ? ! and », and after «", () => {
    const t = tourText("fr");
    expect(t.steps["get-model"].text).toContain("exécute sur cet appareil : rien");
    expect(t.steps["get-model"].text).toContain("Hugging Face ; vos");
    expect(t.steps["first-message"].text).toContain("« Crée");
    expect(t.steps["first-message"].text).toContain("cocher. »");
    expect(t.card.later("x")).toBe("Plus tard : x");
    expect(t.card.downloadingPercent("42")).toBe("Téléchargement · 42 %");
    expect(strings(t).join(" ")).not.toMatch(/\S [:;?!»]/);
  });

  it("says the 14-day trial in every language, in its digits", () => {
    const trial = { en: "14", de: "14", fr: "14", es: "14", it: "14", ar: "١٤", fa: "۱۴", ja: "14" } as const;
    for (const lang of LANGS) expect(tourText(lang).steps.node.text, lang).toContain(trial[lang]);
  });

  it("start.help translates the AI notice as it is today: change the notice, change all six", () => {
    const notice = textOf("chat", "en")("ai-first-run-notice");
    expect(notice).toBe(
      "Almend lets you chat with AI models you choose: one running on this computer, or a provider you add a key for. Their answers can be wrong or made up, so check anything important.",
    );
    expect(tourText("en").start.help.startsWith(notice)).toBe(true);
  });

  it("English is the approved text, unchanged", () => {
    const t = tourText("en");
    expect(t.steps["get-model"].text).toBe(
      "Select Download model on the recommended model. It runs on this device: nothing you type leaves it. Downloading contacts Hugging Face; your chats are never sent there. Or add a provider key instead.",
    );
    expect(t.chooseModel.menu).toBe(
      "Your model is ready. Almend never picks one for you, so open <strong>Set as default</strong> and choose <strong>New chats</strong> to answer chats with it.",
    );
    expect(t.toasts.stopped).toBe("Tour stopped. Replay it in Settings › About › Help and legal. Your checklist is in the sidebar.");
    expect(t.card.progress("3", "4")).toBe("3 of 4 essentials done");
  });
});

// Not a translation test: the languages are exactly the catalogues.
it("has a catalogue for every language of the app", () => {
  const langs: Lang[] = [...LANGS];
  for (const l of langs) expect(tourText(l)).toBeDefined();
});
