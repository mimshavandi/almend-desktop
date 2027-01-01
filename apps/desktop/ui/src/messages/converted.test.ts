// The ratchet for translated screens (ADR-0048, docs/contributing/translating-screens.md).
//
// A file whose words have moved to a catalogue is listed here, and from then on it may not
// contain a word written in the code (`findHardcoded`), may only ask for messages the catalogue has,
// and its catalogue may not hold a message nobody uses. Files are added to the list as their
// screens are converted; none is taken off it.
//
// A file says which area each of its text functions reads: `t` is its own, `tc` a second one. Every
// `const t = useT("area")` in the file has to say the same, and every `t("id")` is checked against the
// area of that name, so an id from the wrong area fails here instead of at run time.

import { parse } from "@fluent/syntax";
import { describe, expect, it } from "vitest";
import { AREAS, catalogueSource, type Area } from "./index";
import { findHardcoded, messageCalls, textDeclarations } from "./hardcoded";

type Names = Partial<Record<"t" | "tc", Area>>;

/** The converted files (under `ui/src`) and the area each of their text functions reads. */
const CONVERTED: Record<string, Names> = {
  "components/Sidebar.tsx": { t: "sidebar", tc: "chat" },
  "components/ArtifactResultLine.tsx": { t: "chat" },
  "components/ChatView.tsx": { t: "chat" },
  "components/ChatTitle.tsx": { t: "chat" },
  "components/chatMenu.tsx": { t: "chat" },
  "components/UserMessage.tsx": { t: "chat" },
  "components/AnswerVersions.tsx": { t: "chat" },
  "components/AnswerSteps.tsx": { t: "chat", tc: "tools" },
  "components/RunProgress.tsx": { t: "chat", tc: "tools" },
  "components/RateLimited.tsx": { t: "chat" },
  "components/PurchaseWait.tsx": { t: "plan" },
  "components/PlanCheck.tsx": { t: "plan" },
  "components/Sources.tsx": { t: "chat" },
  "components/WebSources.tsx": { t: "chat" },
  "components/SearchSuggestions.tsx": { t: "chat" },
  "components/FileCard.tsx": { t: "chat" },
  "components/InlineBlock.tsx": { t: "chat" },
  "components/ChatAttachments.tsx": { t: "chat" },
  "components/FileDrop.tsx": { t: "chat" },
  "components/MessagePictures.tsx": { t: "chat" },
  "components/RetryButton.tsx": { t: "chat" },
  "components/Dialog.tsx": { t: "common" },
  "components/ConfirmDialog.tsx": { t: "common" },
  "components/toast.tsx": { tc: "common" },
  "components/StopEverything.tsx": { t: "common" },
  "components/Dictation.tsx": { t: "dictation" },
  "components/AnswerLimit.tsx": { t: "limits" },
  "components/ContextSize.tsx": { t: "limits" },
  "components/ToolCards.tsx": { t: "tools" },
  "components/SandboxPermission.tsx": { t: "sandbox" },
  "components/PairDeviceDialog.tsx": { t: "devices" },
  "components/NodeSettings.tsx": { t: "devices" },
  "components/NodeRole.tsx": { t: "devices" },
  "components/NodeAddons.tsx": { t: "devices" },
  "components/ConnectOnNode.tsx": { t: "devices" },
  "components/ProjectsPage.tsx": { t: "projects" },
  "components/ProjectView.tsx": { t: "projects" },
  "components/ProjectHome.tsx": { t: "projects" },
  "components/App.tsx": { t: "shell" },
  "components/projectText.ts": { t: "projects" },
  "components/Addons.tsx": { t: "addons" },
  "components/AddonConsent.tsx": { t: "addons" },
  "components/AddonTools.tsx": { t: "addons" },
  "components/AddonView.tsx": { t: "addons" },
  "components/addonText.ts": { t: "addons" },
  "components/SettingsView.tsx": { t: "settings" },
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

const files = Object.keys(CONVERTED);

describe("the translated screens", () => {
  it.each(files)("%s has no word written in the code", (file) => {
    const found = findHardcoded(source(file), file).map((f) => `${file}:${f.line} ${f.where}: ${f.text}`);
    expect(found, "Move the text to the area's en.ftl, or say why it stays with // i18n-ok: <reason>").toEqual([]);
  });

  it.each(files)("%s names its text functions the way CONVERTED says", (file) => {
    const names = CONVERTED[file] ?? {};
    const problems = textDeclarations(source(file), file).flatMap((d) => {
      if (d.area === null) return [`${file}:${d.line} ${d.name} reads an area that isn't written out as a string`];
      if (d.name !== "t" && d.name !== "tc") return [`${file}:${d.line} the text function is called ${d.name}; use t, or tc for a second area`];
      return names[d.name] === d.area ? [] : [`${file}:${d.line} ${d.name} reads ${d.area}, but CONVERTED says ${names[d.name] ?? "nothing"}`];
    });
    expect(problems).toEqual([]);
  });

  it.each(files)("%s asks each text function only for the messages of its own area", (file) => {
    const names = CONVERTED[file] ?? {};
    const problems = messageCalls(source(file), file).flatMap((c) => {
      const area = names[c.name as "t" | "tc"];
      if (area === undefined) return [`${file}:${c.line} calls ${c.name}, which CONVERTED doesn't give an area`];
      const have = new Set(idsOf(area));
      return c.ids.filter((id) => !have.has(id)).map((id) => `${file}:${c.line} ${c.name}("${id}") is not in the ${area} area`);
    });
    expect(problems).toEqual([]);
  });

  it.each(files)("%s writes every message id out in full", (file) => {
    const dynamic = messageCalls(source(file), file).filter((c) => c.dynamic).map((c) => `${file}:${c.line} ${c.name}(…) builds its id at run time`);
    expect(dynamic, "Write the ids out (t(ok ? \"saved\" : \"failed\")), so they can be checked").toEqual([]);
  });

  it("has no message that no converted file asks for", () => {
    const asked = new Map<Area, Set<string>>();
    for (const [file, names] of Object.entries(CONVERTED)) {
      for (const c of messageCalls(source(file), file)) {
        const area = names[c.name as "t" | "tc"];
        if (area !== undefined) asked.set(area, new Set([...(asked.get(area) ?? []), ...c.ids]));
      }
    }
    const areas = new Set(Object.values(CONVERTED).flatMap((n) => Object.values(n)));
    for (const area of areas) expect(idsOf(area).filter((id) => !asked.get(area)?.has(id)), `locales/${area}/en.ftl`).toEqual([]);
  });

  it("lists every file that reads the text of an area, so none escapes the check", () => {
    const readers = Object.entries(SOURCES)
      .filter(([f]) => !f.startsWith("./") && !f.startsWith("../messages/") && !/\.test\.tsx?$/.test(f))
      .filter(([, text]) => /\b(?:useT|textOf)\(/.test(text))
      .map(([f]) => f.slice("../".length));
    expect(readers.filter((f) => !(f in CONVERTED))).toEqual([]);
  });

  it("only names areas that exist", () => {
    for (const names of Object.values(CONVERTED)) for (const area of Object.values(names)) expect(AREAS).toContain(area);
  });
});
