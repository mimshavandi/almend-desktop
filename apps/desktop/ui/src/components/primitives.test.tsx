import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { SearchField, TextField } from "./primitives";

afterEach(cleanup);

const off = (el: HTMLElement) => [el.getAttribute("autocomplete"), el.getAttribute("autocorrect"), el.getAttribute("autocapitalize"), el.getAttribute("spellcheck")];

describe("search fields", () => {
  it("turn off autocomplete, autocorrect, autocapitalise and spell check (#1720, #1738)", () => {
    render(
      <>
        <TextField label="Search packages" type="search" />
        <SearchField label="Search chats" />
        <TextField label="Name" />
      </>,
    );
    expect(off(screen.getByLabelText("Search packages"))).toEqual(["off", "off", "off", "false"]);
    expect(off(screen.getByLabelText("Search chats"))).toEqual(["off", "off", "off", "false"]);
    // Other fields keep the system's help.
    expect(off(screen.getByLabelText("Name"))).toEqual([null, null, null, null]);
  });
});

/** Every component's source, to check the search inputs written by hand. */
const sources = import.meta.glob<string>(["./*.tsx", "!./*.test.tsx"], { query: "?raw", import: "default", eager: true });

/** The raw `<input>` elements with `type="search"` that don't spread SEARCH_INPUT. */
function bareSearchInputs(): string[] {
  const out: string[] = [];
  for (const [file, src] of Object.entries(sources)) {
    let at = src.indexOf('type="search"');
    while (at >= 0) {
      const start = src.lastIndexOf("<", at);
      const end = src.indexOf("/>", at);
      const tag = src.slice(start, end);
      // TextField (and SearchField, which is one) applies it itself.
      if (tag.startsWith("<input") && !tag.includes("{...SEARCH_INPUT}")) out.push(`${file}: ${tag.split("\n")[0]}`);
      at = src.indexOf('type="search"', at + 1);
    }
  }
  return out;
}

describe("search inputs written by hand", () => {
  it("all spread SEARCH_INPUT (#1738)", () => {
    const found = Object.keys(sources).filter((f) => sources[f]?.includes('type="search"'));
    // The check sees the hand-written ones it is meant to cover.
    for (const f of ["./ArtifactsPage.tsx", "./DataDefinitions.tsx", "./ProjectsPage.tsx", "./SearchDialog.tsx"]) expect(found).toContain(f);
    expect(bareSearchInputs()).toEqual([]);
  });
});
