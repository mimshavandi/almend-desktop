import { expect, test } from "@playwright/test";
import { REPAIR_TRIES, checkReact, firstBlock, repairReact, spliceLines } from "../src/repair";

const BROKEN = ["export default function App() {", "  const a = 1;", "  return <div>{a</div>;", "}", ""].join("\n");
const GOOD = "  return <div>{1}</div>;";
const ERR = "Unexpected token (3:17)";

function deps(replies: (string | null)[], more = () => true) {
  const saved: [number, number, number, string, string][] = [];
  const asked: string[] = [];
  let i = 0;
  return {
    saved,
    asked,
    d: {
      ask: async (from: number, to: number, error: string, last: string | undefined) => { asked.push(`${from}-${to} ${error} ${last ?? ""}`); return replies[i++] ?? null; },
      save: async (b: number, f: number, t: number, o: string, n: string) => { saved.push([b, f, t, o, n]); },
      more,
    },
  };
}

test("a reply that compiles is saved against the version it was made from", async () => {
  const x = deps(["```tsx\n" + GOOD + "\n```"]);
  const r = await repairReact(4, BROKEN, ERR, x.d);
  expect(r).toEqual({ fixed: true, tries: 1 });
  expect(x.saved).toHaveLength(1);
  expect(x.saved[0]![0]).toBe(4);
  expect(x.saved[0]![4]).toBe(GOOD);
  expect(x.saved[0]![1]).toBeLessThanOrEqual(3);
  expect(x.saved[0]![2]).toBeGreaterThanOrEqual(3);
  expect(checkReact(BROKEN)).not.toBeNull();
});

test("a reply that does not compile saves nothing, and the second try is the widened region", async () => {
  const x = deps(["```\nreturn <div>{</div>;\n```", "```\nstill {{ broken\n```"]);
  const r = await repairReact(1, BROKEN, ERR, x.d);
  expect(r.fixed).toBe(false);
  expect(x.saved).toEqual([]);
  expect(x.asked).toHaveLength(REPAIR_TRIES);
  expect(x.asked[0]).not.toMatch(/\sx \{/);
  expect(x.asked[1]).toContain("Unexpected");
  expect(x.asked[1]!.trim().split(" ").length).toBeGreaterThan(3);
});

test("no code block, an empty one, or no answer is not a repair", async () => {
  const none = deps(["no code here", "```\n```"]);
  expect((await repairReact(1, BROKEN, ERR, none.d)).fixed).toBe(false);
  expect(none.saved).toEqual([]);
  const gone = deps([null]);
  expect(await repairReact(1, BROKEN, ERR, gone.d)).toMatchObject({ fixed: false, tries: 1 });
  const noLine = deps([]);
  expect(await repairReact(1, BROKEN, "it broke", noLine.d)).toMatchObject({ fixed: false, tries: 0 });
  expect(noLine.asked).toEqual([]);
});

test("a save the host refuses (the page moved) ends the repair and is not swallowed", async () => {
  const d = { ask: async (_f: number, _t: number, _e: string, _l: string | undefined) => "```\n" + GOOD + "\n```", save: async () => { throw new Error("moved"); }, more: () => true };
  await expect(repairReact(1, BROKEN, ERR, d)).rejects.toThrow("moved");
});

test("the budget caps the model turns", async () => {
  const x = deps(["```\nx {\n```", "```\nx {\n```", "```\nx {\n```"]);
  await repairReact(1, BROKEN, ERR, x.d, 1);
  expect(x.asked).toHaveLength(1);
});

test("helpers: first block, splice, duplicate names", async () => {
  expect(firstBlock("a\n```ts\nx\ny\n```\n```z```")).toBe("x\ny");
  expect(firstBlock("```\nopen")).toBeNull();
  expect(spliceLines("1\n2\n3\n4", 2, 3, "")).toBe("1\n4");
  expect(checkReact("function A(){}\nfunction A(){}")).toContain("more than once");
});

test("the widened retry needs the shared budget: without it the repair stops after one turn", async () => {
  const x = deps(["```\nx {\n```", "```\n" + GOOD + "\n```"], () => false);
  const r = await repairReact(1, BROKEN, ERR, x.d);
  expect(r.fixed).toBe(false);
  expect(x.asked).toHaveLength(1);
  expect(x.saved).toEqual([]);
});
