import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { checkArea, show } from "../messages/check";
import { around, MARK } from "./SandboxPermission";

// The consent says which program the rule is for. The sentence that names it must never lose the
// path, whatever a translation does with the place where it goes.

afterEach(cleanup);

const path = <code className="sp-mono">/usr/bin/dn-sandbox-launch</code>;
const html = (text: string) => render(<p>{around(text, path)}</p>).container.innerHTML;

describe("the sentence that names the sandbox program", () => {
  it("puts the path where the message puts the mark", () => {
    expect(html(`Almend's program, ${MARK}, may create a network.`)).toBe(
      `<p>Almend's program, <code class="sp-mono">/usr/bin/dn-sandbox-launch</code>, may create a network.</p>`,
    );
  });

  it("adds the path after the sentence when the message has no mark", () => {
    expect(html("Almend's program may create a network.")).toBe(
      `<p>Almend's program may create a network. <code class="sp-mono">/usr/bin/dn-sandbox-launch</code></p>`,
    );
  });

  it("adds the path once, after the sentence, when the message has the mark more than once", () => {
    expect(html(`A ${MARK} and B ${MARK}.`)).toBe(`<p>A  and B . <code class="sp-mono">/usr/bin/dn-sandbox-launch</code></p>`);
  });

  it("never renders the mark itself", () => {
    for (const text of [`x ${MARK} y`, "x y", `${MARK}${MARK}`]) expect(html(text)).not.toContain(MARK);
  });
});

describe("the check on the sandbox catalogue", () => {
  const EN = Object.values(import.meta.glob<string>("../locales/sandbox/en.ftl", { query: "?raw", import: "default", eager: true }))[0] as string;

  it("accepts a translation that matches English", () => {
    expect(checkArea("sandbox", { en: EN, de: EN }, ["en", "de"]).map(show)).toEqual([]);
  });

  it("rejects a translation of the path sentence that drops the path", () => {
    const line = "sandbox-change-program = Almend's sandbox program, { $path }, may create a private network for each tool server.";
    expect(EN).toContain(line);
    const problems = checkArea("sandbox", { en: EN, de: EN.replace(line, "sandbox-change-program = Almends Sandbox-Programm darf ein privates Netzwerk anlegen.") }, ["en", "de"]).map(show);
    expect(problems).toEqual(["sandbox/de.ftl: sandbox-change-program uses {none} where English uses {path}"]);
  });
});
