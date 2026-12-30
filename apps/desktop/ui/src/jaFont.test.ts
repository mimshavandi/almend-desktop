import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const tokens = JSON.parse(readFileSync(join(here, "../../../../ui/design-tokens/tokens.json"), "utf8")) as { font: Record<string, string> };
const baseCss = readFileSync(join(here, "../../../../ui/design-tokens/base.css"), "utf8");
const tauri = JSON.parse(readFileSync(join(here, "../../tauri.conf.json"), "utf8")) as {
  bundle: { linux: { deb: { recommends?: string[] }; rpm: { recommends?: string[] } } };
};

describe("Japanese font", () => {
  const stack = tokens.font["sans-ja"]!.split(",").map((f) => f.trim().replace(/^"|"$/g, ""));

  it("puts the system's Japanese faces before Noto Sans CJK JP, so macOS and Windows keep their own", () => {
    const at = (name: string) => stack.indexOf(name);
    for (const system of ["Hiragino Sans", "Hiragino Kaku Gothic ProN", "Yu Gothic UI", "Yu Gothic", "Meiryo"]) {
      expect(at(system), system).toBeGreaterThan(-1);
      expect(at(system), system).toBeLessThan(at("Noto Sans CJK JP"));
    }
    expect(at("Noto Sans CJK JP")).toBeGreaterThan(-1);
    expect(stack[stack.length - 1]).toBe("sans-serif");
  });

  it("is applied to Japanese text and nothing else", () => {
    expect(baseCss).toMatch(/:lang\(ja\):not\(code, pre, kbd\)\s*\{\s*font-family:\s*var\(--dn-font-sans-ja\);\s*\}/);
    expect(tokens.font["sans"]).not.toMatch(/CJK/);
  });

  it("is recommended by the Linux packages, and no font is bundled", () => {
    expect(tauri.bundle.linux.deb.recommends).toEqual(["fonts-noto-cjk"]);
    expect(tauri.bundle.linux.rpm.recommends).toEqual(["google-noto-sans-cjk-ttc-fonts"]);
    expect(JSON.stringify(tauri)).not.toMatch(/\.(ttf|ttc|otf|woff2?)/i);
  });
});
