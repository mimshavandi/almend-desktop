import { describe, expect, it } from "vitest";
import { findHardcoded, messageCalls, textDeclarations, usedMessageIds } from "./hardcoded";

const find = (source: string) => findHardcoded(source, "x.tsx").map((f) => `${f.where}: ${f.text}`);

describe("finding words written in the code", () => {
  it("finds text between tags", () => {
    expect(find("const a = <button>Save changes</button>;")).toEqual(["text: Save changes"]);
    expect(find("const a = <p>Hello <b>there</b>, {name}</p>;")).toEqual(["text: Hello", "text: there"]);
  });

  it("finds a string given to a prop that is shown or spoken", () => {
    expect(find('const a = <input aria-label="Chat name" placeholder="Type here" className="row wide" data-testid="chat-name" />;')).toEqual([
      "prop aria-label: Chat name",
      "prop placeholder: Type here",
    ]);
    expect(find("const a = <Menu label={`More actions for ${title}`} title={ok ? 'Pin' : 'Unpin'} />;")).toEqual([
      "prop label: More actions for …",
      "prop title: Pin",
      "prop title: Unpin",
    ]);
  });

  it("finds a string a child expression picks, and a property that names a shown text", () => {
    expect(find('const a = <p>{ok ? "Saved" : "Not saved"}{busy && "Please wait"}</p>;')).toEqual([
      "child: Saved",
      "child: Not saved",
      "child: Please wait",
    ]);
    expect(find('const e = { kind: "item", label: "Rename", failure: "x" };')).toEqual(["property label: Rename"]);
  });

  it("finds a string given to a toast", () => {
    expect(find('toast("Copied it"); toast.error("Nope"); other("not shown here");')).toEqual(["call toast: Copied it", "call toast: Nope"]);
  });

  it("finds a sentence wherever it is, once", () => {
    expect(find('const m = "Couldn\'t save the chat."; const n = `Couldn\'t open ${x}`; const k = "new-chat";')).toEqual([
      "sentence: Couldn't save the chat.",
      "sentence: Couldn't open",
    ]);
    expect(find('const a = <p title="Couldn\'t save it" />;')).toEqual(["prop title: Couldn't save it"]);
  });

  it("leaves keys, symbols, names and catalogue lookups alone", () => {
    expect(find("const a = <kbd>{mod}N</kbd>;")).toEqual([]);
    expect(find('const a = <i title={t("pin")}>{t("new-chat")} · {count}</i>;')).toEqual([]);
    expect(find('const a = <a className="conv active" href="https://example.org/a b" data-tour="projects" />;')).toEqual([]);
  });

  it("lets a line keep an English word on purpose, with the reason", () => {
    expect(find('const a = (\n  // i18n-ok: the product name\n  <b>Almend</b>\n);')).toEqual([]);
    expect(find('const a = <b>Almend</b>; // i18n-ok: the product name')).toEqual([]);
    expect(find("const a = (\n  <div>\n    {/* i18n-ok: a code the engine returns */}\n    Invalid\n  </div>\n);")).toEqual([]);
    expect(find('const a = (\n  // i18n-ok:\n  <b>Almend</b>\n);')).toEqual(["text: Almend"]);
    expect(find('const a = (\n  // i18n-ok\n  <b>Almend</b>\n);')).toEqual(["text: Almend"]);
  });

  it("finds one word in the props menus and dialogs read their text from", () => {
    expect(find('const a = <Menu groupLabel="Skill" triggerNote="Busy" confirmLabel="Delete" help="Okay" />;')).toEqual([
      "prop groupLabel: Skill",
      "prop triggerNote: Busy",
      "prop confirmLabel: Delete",
      "prop help: Okay",
    ]);
    expect(find('const e = { kind: "radio", failure: "Failed", text: "Done" };')).toEqual(["property failure: Failed", "property text: Done"]);
  });

  it("finds one capitalised word kept in a constant or returned, and not a code", () => {
    expect(find('const LABEL = "Cancel"; function f() { return "Close"; } const g = () => "Open"; const h = ok ? "Save" : "Skip";')).toEqual([
      "constant: Cancel",
      "return: Close",
      "return: Open",
      "constant: Save",
      "constant: Skip",
    ]);
    expect(find('const a = "cancel"; const b = "POST"; const c = "new-chat"; const d = "X";')).toEqual([]);
  });

  it("reports the line", () => {
    expect(findHardcoded("const a = 1;\nconst b = <b>Hi there</b>;\n", "x.tsx")[0]?.line).toBe(2);
  });
});

describe("finding the messages a file asks for", () => {
  it("reads the ids given to the text function, its attributes and both arms of a choice", () => {
    expect(
      usedMessageIds('const a = t("new-chat"); const b = tc(ok ? "saved" : "failed"); const c = t.attr("step", "title"); other("nope"); tab("nope");', "x.ts"),
    ).toEqual(["failed", "new-chat", "saved", "step"]);
  });
});

describe("finding which text function asks for what", () => {
  it("names the function, and says when an id isn't written out in full", () => {
    const calls = messageCalls('const a = t("one"); const b = tc(id); const c = t(`x-${k}`); const d = t(ok ? "yes" : "no"); t.attr("s", "title");', "x.ts");
    expect(calls.map((c) => [c.name, c.ids, c.dynamic])).toEqual([
      ["t", ["one"], false],
      ["tc", [], true],
      ["t", ["x-…"], true],
      ["t", ["yes", "no"], false],
      ["t", ["s"], false],
    ]);
  });

  it("reads which area each text function is declared with", () => {
    expect(textDeclarations('const t = useT("chat"); const tc = textOf("sidebar", lang); const u = useT(area); const x = other("chat");', "x.tsx").map((d) => [d.name, d.area])).toEqual([
      ["t", "chat"],
      ["tc", "sidebar"],
      ["u", null],
    ]);
  });
});
