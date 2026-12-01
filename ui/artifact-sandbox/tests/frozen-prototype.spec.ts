// The app freezes Object.prototype with its own init script, in top-level documents only
// (FREEZE_PROTOTYPE_SCRIPT in apps/desktop/src/lib.rs). WebView2 runs init scripts in every
// frame (threat model R8), so this injects it into every frame the same way: the host is frozen,
// the artifact frame isn't, and every library in the set works there.
import { expect, test } from "@playwright/test";
import { frame, openDemo } from "./helpers";

test.beforeEach(async ({ page }) => {
  // Like WebView2's init scripts: in every frame, before any of its own scripts.
  await page.addInitScript(() => {
    if (window === window.top) Object.freeze(Object.prototype);
  });
});

const LIBS: [string, string][] = [
  ["recharts", 'import { LineChart, Line } from "recharts"; const show = () => <LineChart width={120} height={60} data={[{ y: 1 }, { y: 2 }]}><Line dataKey="y" /></LineChart>;'],
  ["lucide-react", 'import { Heart } from "lucide-react"; const show = () => <Heart />;'],
  ["d3", 'import * as d3 from "d3"; const show = () => <span>{d3.sum([1, 2])}</span>;'],
  ["three", 'import * as THREE from "three"; const show = () => <span>{new THREE.Vector3(3, 4, 0).length()}</span>;'],
  ["papaparse", 'import Papa from "papaparse"; const show = () => <span>{Papa.parse("a,b").data.length}</span>;'],
  ["xlsx", 'import * as XLSX from "xlsx"; const show = () => <span>{XLSX.utils.sheet_to_csv(XLSX.utils.aoa_to_sheet([[1]])).trim()}</span>;'],
  ["mathjs", 'import { evaluate } from "mathjs"; const show = () => <span>{evaluate("2 + 3")}</span>;'],
  ["date-fns", 'import { addDays } from "date-fns"; const show = () => <span>{addDays(new Date(0), 1).getTime() > 0 ? "ok" : "no"}</span>;'],
  ["tailwindcss", 'import "tailwindcss"; const show = () => <span className="p-4">ok</span>;'],
];

for (const [name, code] of LIBS) {
  test(`${name} works in the frame while the host's Object.prototype is frozen`, async ({ page }) => {
    await openDemo(page);
    expect(await page.evaluate(() => Object.isFrozen(Object.prototype))).toBe(true);
    await page.evaluate(
      (src) => window.dnDemo.show({ kind: "react" }, src),
      `${code}\nexport default function App() { return <div data-testid="lib">{show()}</div>; }`,
    );
    await expect(frame(page).getByTestId("lib")).toBeVisible({ timeout: 15_000 });
    expect(await page.frames().find((f) => f.url().includes("/frame/"))?.evaluate(() => Object.isFrozen(Object.prototype))).toBe(false);
    await expect(page.getByTestId("artifact-issues")).toBeHidden();
  });
}
