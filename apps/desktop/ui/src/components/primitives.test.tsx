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
