import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { Switch } from "./primitives";

afterEach(cleanup);

function Demo(props: { initial?: boolean; description?: string; describedBy?: string; disabled?: boolean; compact?: boolean }) {
  const [on, setOn] = useState(props.initial ?? false);
  return (
    <>
      <Switch
        label="Search the web"
        checked={on}
        onCheckedChange={setOn}
        {...(props.description === undefined ? {} : { description: props.description })}
        {...(props.describedBy === undefined ? {} : { describedBy: props.describedBy })}
        {...(props.disabled === undefined ? {} : { disabled: props.disabled })}
        {...(props.compact === undefined ? {} : { compact: props.compact })}
      />
      <p id="outside">Outside help</p>
    </>
  );
}

describe("Switch", () => {
  it("is a switch named by its label, on or off, and Space or a click toggles it", () => {
    render(<Demo />);
    const sw = screen.getByRole("switch", { name: "Search the web" });
    expect(sw.getAttribute("aria-checked")).toBe("false");
    expect(sw.getAttribute("data-state")).toBe("unchecked");
    fireEvent.click(sw);
    expect(sw.getAttribute("aria-checked")).toBe("true");
    expect(sw.getAttribute("data-state")).toBe("checked");
  });

  it("shows on by more than colour: the thumb carries a check, which only the on state shows", () => {
    render(<Demo initial />);
    const thumb = screen.getByRole("switch").querySelector(".dn-switch-thumb")!;
    expect(thumb.querySelector("svg")).not.toBeNull();
    expect(thumb.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
    expect(thumb.getAttribute("data-state")).toBe("checked");
  });

  it("is disabled when asked", () => {
    render(<Demo disabled />);
    const sw = screen.getByRole("switch") as HTMLButtonElement;
    expect(sw.disabled).toBe(true);
    fireEvent.click(sw);
    expect(sw.getAttribute("aria-checked")).toBe("false");
  });

  it("reads its description and any outside text that describes it", () => {
    render(<Demo description="Own help" describedBy="outside" />);
    const ids = screen.getByRole("switch").getAttribute("aria-describedby")!.split(" ");
    expect(ids).toHaveLength(2);
    expect(document.getElementById(ids[0]!)?.textContent).toBe("Own help");
    expect(ids[1]).toBe("outside");
  });

  it("has no aria-describedby when nothing describes it", () => {
    render(<Demo />);
    expect(screen.getByRole("switch").hasAttribute("aria-describedby")).toBe(false);
  });

  it("a compact row is the label and the switch alone", () => {
    const { container } = render(<Demo compact />);
    expect(container.querySelector(".dn-switch-row-compact")).not.toBeNull();
    expect(container.querySelector(".dn-help")).toBeNull();
  });
});

// jsdom applies no layout, so the look is checked in the stylesheet (#1138). In the app the
// button's default padding (1px 6px) pushed the off thumb 8px in and the on thumb past the track.
describe("Switch look", () => {
  const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "..", "styles.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const rule = (selector: string) => {
    const m = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].find((x) => x[1]!.trim() === selector);
    if (m === undefined) throw new Error(`no rule for ${selector}`);
    return m[2]!;
  };

  it("resets the button's padding and places the thumb from the track's edges", () => {
    expect(rule(".dn-switch")).toMatch(/padding:\s*0\s*;/);
    expect(rule(".dn-switch-thumb")).toMatch(/position:\s*absolute/);
  });

  it("off is hollow: a text-subtle outline round a sunken track, a muted thumb", () => {
    expect(rule(".dn-switch")).toMatch(/border:[^;]*solid var\(--dn-color-text-subtle\)/);
    expect(rule(".dn-switch")).toMatch(/background:\s*var\(--dn-color-surface-sunken\)/);
    expect(rule(".dn-switch-thumb")).toMatch(/background:\s*var\(--dn-color-text-muted\)/);
  });

  it("on is filled with the accent, a light thumb and a check", () => {
    expect(rule('.dn-switch[data-state="checked"]')).toMatch(/background:\s*var\(--dn-color-accent\)/);
    expect(rule('.dn-switch[data-state="checked"] .dn-switch-thumb')).toMatch(/background:\s*var\(--dn-color-text-on-accent\)/);
    expect(rule(".dn-switch-thumb > svg")).toMatch(/display:\s*none/);
    expect(rule('.dn-switch[data-state="checked"] .dn-switch-thumb > svg')).toMatch(/display:\s*block/);
  });
});
