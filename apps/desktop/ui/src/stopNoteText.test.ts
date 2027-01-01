import { describe, expect, it } from "vitest";
import { LANGS, dirOf } from "./i18n";
import type { StopNote } from "./stopNote";
import { stopSentence, stopView } from "./stopNoteText";

const NOTES: StopNote[] = [
  { code: "time_limit", minutes: 10 },
  { code: "time_limit", minutes: 1 },
  { code: "token_limit", limit: 200000 },
  { code: "length" },
  { code: "repeated_call", tool: "artifact_create", times: 3 },
  { code: "repeated_create", tool: "artifact_create", times: 4 },
  { code: "model_failed", tries: 3 },
  { code: "tool_errors", tries: 3, tool: "read_file" },
  { code: "tool_refused", tries: 3, tool: "artifact_create", why: "missing field `layout`" },
];

describe("the stop notes in the app's languages (#1163)", () => {
  it("English shows the sentence dn-agent stored; every other language has a sentence for every note", () => {
    for (const note of NOTES) {
      expect(stopSentence(note, "en")).toBeNull();
      for (const lang of LANGS.filter((l) => l !== "en")) {
        const s = stopSentence(note, lang);
        expect(s, `${lang} ${note.code}`).toBeTruthy();
        expect(s, `${lang} ${note.code}`).not.toMatch(/undefined|NaN|\[object|\{/);
      }
    }
  });

  it("writes numbers in the language's digits and separators", () => {
    expect(stopSentence({ code: "token_limit", limit: 200000 }, "de")).toContain("200.000");
    expect(stopSentence({ code: "token_limit", limit: 200000 }, "fr")).toContain("200 000");
    expect(stopSentence({ code: "token_limit", limit: 200000 }, "it")).toContain("200.000");
    expect(stopSentence({ code: "token_limit", limit: 200000 }, "ja")).toContain("200,000トークン");
    expect(stopSentence({ code: "time_limit", minutes: 10 }, "ja")).toContain("制限時間の10分");
    expect(stopSentence({ code: "tool_errors", tries: 3, tool: "read_file" }, "ja")).toContain("「⁨read_file⁩」");
    expect(stopSentence({ code: "token_limit", limit: 200000 }, "ar")).toContain("٢٠٠٬٠٠٠");
    expect(stopSentence({ code: "token_limit", limit: 200000 }, "fa")).toContain("۲۰۰٬۰۰۰");
    expect(stopSentence({ code: "token_limit", limit: 50 }, "es")).toContain("50 tokens");
    expect(stopSentence({ code: "time_limit", minutes: 10 }, "ar")).toContain("١٠ دقائق");
    expect(stopSentence({ code: "time_limit", minutes: 10 }, "fa")).toContain("۱۰ دقیقه");
    expect(stopSentence({ code: "time_limit", minutes: 1 }, "de")).toContain("1 Minute");
    expect(stopSentence({ code: "time_limit", minutes: 1 }, "ar")).toContain("دقيقة واحدة");
    expect(stopSentence({ code: "time_limit", minutes: 2 }, "ar")).toContain("دقيقتان");
    expect(stopSentence({ code: "time_limit", minutes: 11 }, "ar")).toContain("١١ دقيقة");
  });

  it("puts a tool name inside quotation marks, as its own direction, in a right-to-left sentence", () => {
    const s = stopSentence({ code: "tool_errors", tries: 3, tool: "read_file" }, "ar")!;
    expect(s).toContain("«⁨read_file⁩»");
    expect(stopSentence({ code: "repeated_call", tool: "x", times: 3 }, "de")).toContain("„⁨x⁩“");
  });

  it("shows the stored English for English, an unreadable note and plain text", () => {
    expect(stopView("stop:token_limit?limit=200000|This answer stopped.", "en", "complete")).toMatchObject({
      text: "This answer stopped.",
      lang: "en",
      dir: "ltr",
    });
    // A language reading German still gets a sentence the app can't write as English, in English.
    expect(stopView("stop:made_up?x=1|Something new.", "de", "error")).toMatchObject({ note: null, text: "Something new.", lang: "en", dir: "ltr" });
    expect(stopView("Connection lost.", "fa", "error")).toMatchObject({ note: null, text: "Connection lost.", dir: "ltr" });
  });

  it("reads right to left for Arabic and Persian and left to right for the others", () => {
    for (const lang of LANGS.filter((l) => l !== "en")) {
      const v = stopView("stop:length|The model hit its output limit.", lang, "complete");
      expect(v.lang).toBe(lang);
      expect(v.dir).toBe(dirOf(lang));
      expect(v.text).not.toBe("The model hit its output limit.");
    }
    expect(stopView("stop:length|x", "ar", "complete").dir).toBe("rtl");
    expect(stopView("stop:length|x", "fa", "complete").dir).toBe("rtl");
    expect(stopView("stop:length|x", "fr", "complete").dir).toBe("ltr");
  });

  it("uses a non-breaking space before French colons", () => {
    expect(stopSentence({ code: "model_failed", tries: 3 }, "fr")).toContain("mieux :");
    expect(stopSentence({ code: "time_limit", minutes: 2 }, "fr")).toContain("Arrêté :");
  });
});
