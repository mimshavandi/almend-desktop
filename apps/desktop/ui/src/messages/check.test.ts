import { describe, expect, it } from "vitest";
import { checkArea, checkCatalogues, pluralCategories, requiredPluralCategories, show, unlistedCatalogues } from "./check";

const EN = `
hello = Hello, { $name }.
open = Open
use = Select <strong>{ open }</strong> to start.
docs = Read the guide at https://example.org/guide for more.
files = { $count ->
    [one] One file in { $name }.
   *[other] { $count } files in { $name }.
}
box =
    .title = The box
    .waiting = Waiting for you.
`;

const DE = `
hello = Hallo, { $name }.
open = Öffnen
use = Wählen Sie <strong>{ open }</strong>, um zu beginnen.
docs = Lesen Sie die Anleitung unter https://example.org/guide.
files = { $count ->
    [one] Eine Datei in { $name }.
   *[other] { $count } Dateien in { $name }.
}
box =
    .title = Der Kasten
    .waiting = Wir warten auf Sie.
`;

const AR = `
hello = مرحبًا، { $name }.
open = فتح
use = اختر <strong>{ open }</strong> للبدء.
docs = اقرأ الدليل في https://example.org/guide.
files = { $count ->
    [zero] لا ملفات في { $name }.
    [one] ملف واحد في { $name }.
    [two] ملفان في { $name }.
    [few] { $count } ملفات في { $name }.
    [many] { $count } ملفًا في { $name }.
   *[other] { $count } ملف في { $name }.
}
box =
    .title = الصندوق
    .waiting = في انتظارك.
`;

/** What the checks say about `de` when its text is `de` with one thing changed. */
const withDe = (from: string, to: string) => {
  expect(DE).toContain(from);
  return checkArea("tour", { en: EN, de: DE.replace(from, to) }, ["en", "de"]).map(show);
};

describe("the checks on a catalogue", () => {
  it("find nothing in a translation that matches English, with the plural forms each language needs", () => {
    expect(checkArea("tour", { en: EN, de: DE, ar: AR }, ["en", "de", "ar"]).map(show)).toEqual([]);
  });

  it("need the plural forms of the language from the CLDR rules: Arabic six, English two", () => {
    expect(pluralCategories("ar")).toEqual(["few", "many", "one", "other", "two", "zero"].sort());
    expect(pluralCategories("en")).toEqual(["one", "other"]);
    expect(pluralCategories("fa")).toEqual(["one", "other"]);
    // Whole numbers: French, Spanish and Italian may leave `many` out (it is for millions); Arabic may not.
    expect(requiredPluralCategories("fr")).toEqual(["one", "other"]);
    expect(requiredPluralCategories("ar")).toEqual(["few", "many", "one", "other", "two", "zero"]);
  });

  it("flag a line Fluent can't read, with its line number", () => {
    expect(withDe("open = Öffnen", "open = Öffnen\nthis is not fluent")).toEqual([
      expect.stringMatching(/^tour\/de\.ftl: line \d+ can't be read as Fluent/),
    ]);
  });

  it("flag a message a language lacks, and one English doesn't have", () => {
    expect(withDe("open = Öffnen\n", "")).toEqual(["tour/de.ftl: open is missing", "tour/de.ftl: use refers to open, which isn't defined"]);
    expect(withDe("open = Öffnen\n", "open = Öffnen\nextra = Mehr\n")).toEqual(["tour/de.ftl: extra is not in English"]);
  });

  it("flag an attribute a language lacks or adds", () => {
    expect(withDe("    .waiting = Wir warten auf Sie.\n", "")).toEqual(["tour/de.ftl: box.waiting is missing"]);
    expect(withDe("    .title = Der Kasten", "    .title = Der Kasten\n    .extra = Mehr")).toEqual(["tour/de.ftl: box.extra is not in English"]);
  });

  it("flag a message defined twice and an empty one", () => {
    expect(withDe("open = Öffnen", "open = Öffnen\nopen = Öffnen")).toEqual(["tour/de.ftl: open is defined twice"]);
    expect(withDe("open = Öffnen", 'open = { "" }')).toEqual(["tour/de.ftl: open is empty"]);
  });

  it("flag a dropped or invented placeholder, and a dropped reference to another message", () => {
    expect(withDe("Hallo, { $name }.", "Hallo.")).toEqual(["tour/de.ftl: hello uses {none} where English uses {name}"]);
    expect(withDe("Hallo, { $name }.", "Hallo, { $name } { $surname }.")).toEqual(["tour/de.ftl: hello uses {name, surname} where English uses {name}"]);
    expect(withDe("<strong>{ open }</strong>, um", "<strong>Öffnen</strong>, um")).toEqual(["tour/de.ftl: use refers to none where English refers to open"]);
  });

  it("flag a plural that isn't one, or names forms the language doesn't use or lacks", () => {
    const plain = checkArea("tour", { en: EN, de: DE.replace(/files = [\s\S]*?\n}\n/, "files = { $name }: { $count }\n") }, ["en", "de"]).map(show);
    expect(plain).toEqual(["tour/de.ftl: files picks its plural form on none where English picks on count"]);
    const few = withDe("   *[other] { $count } Dateien", "    [few] { $count } Dateien\n   *[other] { $count } Dateien");
    expect(few).toEqual(["tour/de.ftl: files names the plural forms few, which de doesn't have"]);
    const ar = checkArea("tour", { en: EN, ar: AR.replace("    [many] { $count } ملفًا في { $name }.\n", "") }, ["en", "ar"]).map(show);
    expect(ar).toEqual(["tour/ar.ftl: files lacks the plural forms many, which ar uses"]);
  });

  it("don't ask French for the plural form only millions use, and read a link followed by Arabic punctuation", () => {
    expect(checkArea("tour", { en: EN, fr: DE }, ["en", "fr"]).map(show)).toEqual([]);
    expect(withDe("https://example.org/guide.", "https://example.org/guide،")).toEqual([]);
  });

  it("flag a link that changed", () => {
    expect(withDe("https://example.org/guide", "https://example.org/other")).toEqual([
      "tour/de.ftl: docs has the links https://example.org/other where English has https://example.org/guide",
    ]);
    expect(withDe("Lesen Sie die Anleitung unter https://example.org/guide.", "Lesen Sie die Anleitung.")).toEqual([
      "tour/de.ftl: docs has the links none where English has https://example.org/guide",
    ]);
  });

  it("flag markup the area doesn't allow, an unclosed tag and a stray bracket", () => {
    expect(withDe("<strong>{ open }</strong>", "<b>{ open }</b>")).toEqual(
      expect.arrayContaining([expect.stringContaining("use uses <b>, which this text may not"), expect.stringContaining("use has the tags b where English has strong")]),
    );
    expect(withDe("<strong>{ open }</strong>", "<strong>{ open }")).toContain("tour/de.ftl: use opens <strong> and never closes it");
    expect(withDe("<strong>{ open }</strong>", "{ open }</strong>")).toEqual(
      expect.arrayContaining(["tour/de.ftl: use has a </strong> with no <strong> before it"]),
    );
    expect(withDe("Hallo, { $name }.", "Hallo > { $name }.")).toEqual(["tour/de.ftl: hello has a stray < or >"]);
  });

  it("read the text of a { \"…\" } literal like any other, which is how a value starts with a space", () => {
    expect(withDe("Öffnen", '{ "→ " }Öffnen')).toEqual([]);
    expect(withDe("Hallo, { $name }.", 'Hallo { "<img src=x>" } { $name }.')).toEqual(["tour/de.ftl: hello has a stray < or >"]);
  });

  it("flag a tag with an attribute, which would be live in a coachmark", () => {
    expect(withDe("<strong>{ open }</strong>", '<strong onmouseover="x()">{ open }</strong>')).toEqual(
      expect.arrayContaining(["tour/de.ftl: use has a stray < or >"]),
    );
  });

  it("flag a tag or reference used less often in a sentence than in English", () => {
    const en = "m = Open <strong>{ a }</strong> and <strong>{ b }</strong>.\na = A\nb = B\n";
    const de = "m = Öffnen <strong>{ a }</strong> und { b }.\na = A\nb = B\n";
    expect(checkArea("tour", { en, de }, ["en", "de"]).map(show)).toEqual([
      "tour/de.ftl: m has other tags or references in a sentence than English has: each tag and each reference is used as often",
    ]);
  });

  it("flag a language with no catalogue, and a missing English", () => {
    expect(checkArea("tour", { en: EN }, ["en", "de"]).map(show)).toEqual([
      "tour/de.ftl: locales/tour/de.ftl is missing: a language is listed only when every message is translated",
    ]);
    expect(checkArea("tour", { de: DE }, ["de"]).map(show)).toEqual(["tour/en.ftl: locales/tour/en.ftl is missing: English is the source"]);
  });

  it("ask for a comment for the translator on every English message of the areas that need one", () => {
    const bare = "open = Open\n# The button that opens a file.\nsave = Save\nbox =\n    .title = The box\n";
    expect(checkArea("chat", { en: bare }, ["en"]).map(show)).toEqual([
      "chat/en.ftl: open has no comment for the translator (a line starting with # just above it)",
      "chat/en.ftl: box has no comment for the translator (a line starting with # just above it)",
    ]);
    // A group comment (##) is not a message's comment; the tour is not held to the rule.
    expect(checkArea("chat", { en: "## Group\nopen = Open\n" }, ["en"]).map(show)).toHaveLength(1);
    expect(checkArea("tour", { en: bare }, ["en"])).toEqual([]);
    // Only English carries them: a translation needs none.
    expect(checkArea("chat", { en: "# Opens it.\nopen = Open\n", de: "open = Öffnen\n" }, ["en", "de"])).toEqual([]);
  });

  it("flag a catalogue for a language the area doesn't list", () => {
    expect(unlistedCatalogues("chat", { en: "a = b", de: "a = b" }).map(show)).toEqual([
      "chat/de.ftl: locales/chat/de.ftl exists but AREA_LANGS doesn't list it: list it, or remove the file",
    ]);
    expect(unlistedCatalogues("tour", { en: "a = b", de: "a = b" })).toEqual([]);
  });

  it("flag a mistake in English itself, once", () => {
    expect(checkArea("tour", { en: EN.replace("<strong>{ open }</strong>", "<i>{ open }</i>") }, ["en"]).map(show)).toEqual([
      expect.stringContaining("use uses <i>, which this text may not"),
    ]);
  });
});

describe("the app's catalogues", () => {
  it("are complete and sound in every language the app lists", () => {
    expect(checkCatalogues().map(show)).toEqual([]);
  });
});
