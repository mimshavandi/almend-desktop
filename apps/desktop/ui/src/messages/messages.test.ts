import { describe, expect, it } from "vitest";
import { LANGS, num, type Lang } from "../i18n";
import { AREAS, catalogueSource, fromSource, messages } from "./index";

const SOURCE = `
hello = Hello, { $name }.
box =
    .title = The box
    .text = { $count ->
        [one] One file in the box.
       *[other] { $count } files in the box.
    }
`;

describe("reading a Fluent catalogue", () => {
  it("formats a message and an attribute, with the variables it is given", () => {
    const m = fromSource("en", SOURCE, "test.ftl");
    expect(m.text("hello", { name: "Maya" })).toBe("Hello, Maya.");
    expect(m.attr("box", "title")).toBe("The box");
    expect(m.hasAttr("box", "title")).toBe(true);
    expect(m.hasAttr("box", "nothing")).toBe(false);
  });

  it("puts no invisible isolation marks around a name, so the text is exactly what the catalogue says", () => {
    expect(fromSource("ar", "hi = مرحبًا { $name }", "t.ftl").text("hi", { name: "Almend" })).toBe("مرحبًا Almend");
  });

  it("picks the plural form the language uses for a number", () => {
    const m = fromSource("en", SOURCE, "test.ftl");
    expect(m.attr("box", "text", { count: 1 })).toBe("One file in the box.");
    expect(m.attr("box", "text", { count: 3 })).toBe("3 files in the box.");
    const ar = fromSource("ar", "n = { $c ->\n    [zero] صفر\n    [one] واحد\n    [two] اثنان\n    [few] قليل\n    [many] كثير\n   *[other] آخر\n }", "t.ftl");
    expect([0, 1, 2, 5, 11, 100].map((c) => ar.text("n", { c }))).toEqual(["صفر", "واحد", "اثنان", "قليل", "كثير", "آخر"]);
  });

  it("writes the digits it is given: Arabic-Indic for Arabic, Persian for Persian", () => {
    const text = (lang: Lang) => fromSource(lang, "of = { $n } / { $of }", "t.ftl").text("of", { n: num(3, lang), of: num(10, lang) });
    expect(text("ar")).toBe("٣ / ١٠");
    expect(text("fa")).toBe("۳ / ۱۰");
    expect(text("en")).toBe("3 / 10");
  });

  it("fails by naming the problem: no silent English, no blank", () => {
    const m = fromSource("en", SOURCE, "test.ftl");
    expect(() => m.text("nothing")).toThrow("test.ftl: no message nothing");
    expect(() => m.attr("box", "nothing")).toThrow("test.ftl: box has no .nothing");
    expect(() => m.text("box")).toThrow("test.ftl: box has no text");
    expect(() => m.text("hello")).toThrow(/test\.ftl: hello: .*\$name/);
    expect(() => messages("tour", "xx" as Lang)).toThrow("locales/tour/xx.ftl is missing");
    expect(() => fromSource("en", "a = 1\na = 2", "dup.ftl")).toThrow(/dup\.ftl: .*"a"/);
  });

  it("skips a line it can't read without a word, which is why a check reads every catalogue strictly", () => {
    const m = fromSource("en", "good = fine\nthis line is not Fluent\nalso = fine", "t.ftl");
    expect(m.text("good")).toBe("fine");
    expect(m.text("also")).toBe("fine");
  });
});

describe("the catalogues", () => {
  it("has a catalogue for every area in every language the app lists", () => {
    for (const area of AREAS) for (const lang of LANGS) expect(catalogueSource(area, lang), `${area}/${lang}`).toBeTypeOf("string");
  });

  it("holds no catalogue for a language the app doesn't list", () => {
    const files = Object.keys(import.meta.glob("../locales/*/*.ftl")).map((f) => f.replace("../locales/", ""));
    const listed = new Set(AREAS.flatMap((a) => LANGS.map((l) => `${a}/${l}.ftl`)));
    expect(files.filter((f) => !listed.has(f))).toEqual([]);
  });
});
