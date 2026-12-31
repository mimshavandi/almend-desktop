// The ratchet for translated screens (ADR-0048, docs/contributing/translating-screens.md).
//
// A file whose words have moved to a catalogue is listed here, and from then on it may not
// contain a word written in the code (`findHardcoded`), may only ask for messages the catalogue has,
// and its catalogue may not hold a message nobody uses. Files are added to the list as their
// screens are converted; none is taken off it.

import { parse } from "@fluent/syntax";
import { describe, expect, it } from "vitest";
import { AREAS, catalogueSource, type Area } from "./index";
import { findHardcoded, usedMessageIds } from "./hardcoded";

/** The converted files (under `ui/src`) and the areas they read. */
const CONVERTED: Record<string, readonly Area[]> = {
  "components/Sidebar.tsx": ["sidebar", "chat"],
  "components/ChatView.tsx": ["chat"],
  "components/ChatTitle.tsx": ["chat"],
  "components/chatMenu.tsx": ["chat"],
  "components/UserMessage.tsx": ["chat"],
  "components/AnswerVersions.tsx": ["chat"],
  "components/AnswerSteps.tsx": ["chat"],
  "components/RunProgress.tsx": ["chat"],
  "components/RateLimited.tsx": ["chat"],
};

const SOURCES = import.meta.glob<string>("../**/*.{ts,tsx}", { query: "?raw", import: "default", eager: true });
const source = (file: string): string => {
  const text = SOURCES[`../${file}`];
  if (text === undefined) throw new Error(`${file} is listed in CONVERTED but is not in ui/src`);
  return text;
};

/** The ids of the English messages of an area (not its terms). */
function idsOf(area: Area): string[] {
  const en = catalogueSource(area, "en");
  if (en === undefined) throw new Error(`locales/${area}/en.ftl is missing`);
  return parse(en, {}).body.flatMap((e) => (e.type === "Message" ? [e.id.name] : []));
}

describe("the translated screens", () => {
  it.each(Object.keys(CONVERTED))("%s has no word written in the code", (file) => {
    const found = findHardcoded(source(file), file).map((f) => `${file}:${f.line} ${f.where}: ${f.text}`);
    expect(found, "Move the text to the area's en.ftl, or say why it stays with // i18n-ok: <reason>").toEqual([]);
  });

  it.each(Object.keys(CONVERTED))("%s asks only for messages its areas have", (file) => {
    const have = new Set((CONVERTED[file] ?? []).flatMap(idsOf));
    expect(usedMessageIds(source(file), file).filter((id) => !have.has(id))).toEqual([]);
  });

  it("has no message that no converted file asks for", () => {
    const asked = new Set(Object.keys(CONVERTED).flatMap((f) => usedMessageIds(source(f), f)));
    const areas = new Set(Object.values(CONVERTED).flat());
    for (const area of areas) expect(idsOf(area).filter((id) => !asked.has(id)), `locales/${area}/en.ftl`).toEqual([]);
  });

  it("lists every file that reads the text of an area, so none escapes the check", () => {
    const readers = Object.entries(SOURCES)
      .filter(([f]) => !f.startsWith("./") && !f.startsWith("../messages/") && !/\.test\.tsx?$/.test(f))
      .filter(([, text]) => /\buseT\(/.test(text))
      .map(([f]) => f.slice("../".length));
    expect(readers.filter((f) => !(f in CONVERTED))).toEqual([]);
  });

  it("only names areas that exist", () => {
    for (const areas of Object.values(CONVERTED)) for (const area of areas) expect(AREAS).toContain(area);
  });
});
