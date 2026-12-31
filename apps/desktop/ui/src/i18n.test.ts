import { describe, expect, it } from "vitest";
import { LANGS, dirOf, num, resolveLang } from "./i18n";

describe("the app's languages", () => {
  it("are the website's eight, and Arabic and Persian read right to left", () => {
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

  it("separates thousands and keeps decimals only when asked", () => {
    expect(num(1840, "en", { group: true })).toBe("1,840");
    expect(num(1840, "en", {})).toBe("1840");
    expect(num(1_464_800, "en", { decimals: 1 })).toBe("1464800.0");
    expect(num(4300 / 1024, "en", { decimals: 1 })).toBe("4.2");
    expect(num(1840, "fa", { group: true })).toBe("۱٬۸۴۰");
    expect(num(4.2, "ar", { decimals: 1 })).toBe("٤٫٢");
    expect(num(1840, "de", { group: true })).toBe("1.840");
  });
});
