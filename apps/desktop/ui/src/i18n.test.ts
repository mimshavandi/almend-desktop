import { describe, expect, it } from "vitest";
import { LANGS, dirOf, num, resolveLang } from "./i18n";

describe("the app's languages", () => {
  it("are the seven of the website and Japanese, and Arabic and Persian read right to left", () => {
    expect([...LANGS]).toEqual(["en", "de", "fr", "es", "it", "ar", "fa", "ja"]);
    expect(LANGS.filter((l) => dirOf(l) === "rtl")).toEqual(["ar", "fa"]);
  });

  it("takes the language from a BCP 47 tag, and shows English for any other", () => {
    expect(resolveLang("de-AT")).toBe("de");
    expect(resolveLang("FA_IR")).toBe("fa");
    expect(resolveLang("ar")).toBe("ar");
    expect(resolveLang("ja-JP")).toBe("ja");
    expect(resolveLang("pt-BR")).toBe("en");
    expect(resolveLang("")).toBe("en");
    expect(resolveLang(undefined)).toBe("en");
  });

  it("writes numbers in the digits the language reads", () => {
    expect(num(42, "en")).toBe("42");
    expect(num(42, "de")).toBe("42");
    expect(num(10, "ar")).toBe("١٠");
    expect(num(42, "ja")).toBe("42");
    expect(num(42, "fa")).toBe("۴۲");
    expect(num(41.6, "fa")).toBe("۴۲");
  });
});
