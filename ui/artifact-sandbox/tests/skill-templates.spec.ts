// The starter templates in the built-in artifact skills are real artifacts (ADR-0024 Amendment
// C.3): this renders the TSX block of each skill file in the demo host and drives it, so a
// change to the renderer or the bridge that breaks a template fails here, not in a person's chat.
import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import { frame, openDemo, show } from "./helpers";

const SKILLS = "../../skills/library/artifact-checklist";

// The template seeds its items when nothing is stored (`null`); a saved empty list stays empty.
// Tests that start from an empty list store one first.
async function startEmpty(page: Page): Promise<void> {
  await page.evaluate(() => {
    const seeded = new Map<string, string>([["checklist.v1", "[]"]]);
    window.dnDemo.bridge.state.stores.get = () => seeded;
  });
}

function template(file: string): string {
  const text = readFileSync(`${SKILLS}/${file}`, "utf8");
  const m = /```tsx\n([\s\S]*?)\n```/.exec(text);
  if (!m) throw new Error(`${file} has no tsx block`);
  return m[1] ?? "";
}

for (const file of ["SKILL.md", "SKILL.local.md"]) {
  test.describe(`artifact-checklist ${file}`, () => {
    const code = template(file);

    test("never shows stored text as HTML", () => {
      expect(code).not.toMatch(/dangerouslySetInnerHTML|innerHTML/);
    });

    test("an empty list says so, and a tick is saved and comes back", async ({ page }) => {
      await openDemo(page);
      await page.evaluate(() => {
        window.dnDemo.bridge.state.allow = true;
      });
      await startEmpty(page);
      await show(page, { kind: "react" }, code);
      const f = frame(page);
      await expect(f.getByText("No items yet")).toBeVisible();
      await expect(f.getByTestId("progress")).toHaveText("0 of 0 done");
      await f.getByLabel("New item").fill("Passport");
      await f.getByRole("button", { name: "Add" }).click();
      await f.getByLabel("New item").fill("Charger");
      await f.getByRole("button", { name: "Add" }).click();
      await expect(f.getByTestId("progress")).toHaveText("0 of 2 done");
      await f.getByRole("checkbox", { name: "Passport" }).check();
      await expect(f.getByTestId("progress")).toHaveText("1 of 2 done");
      const read = (): Promise<string[]> =>
        page.evaluate(() => [...window.dnDemo.bridge.state.stores.values()].map((s) => [...s.values()]).flat());
      await expect.poll(async () => ((await read())[0] ?? "").includes('"done":true')).toBe(true);
      const saved = await read();
      expect(saved).toHaveLength(1);
      const items = JSON.parse(saved[0] ?? "[]") as { text: string; done: boolean }[];
      expect(items.map((i) => [i.text, i.done])).toEqual([
        ["Passport", true],
        ["Charger", false],
      ]);

      // A new render of the same page, with what was saved: the tick is still there.
      await page.evaluate((json) => {
        const seeded = new Map<string, string>([["checklist.v1", json]]);
        window.dnDemo.bridge.state.stores.get = () => seeded;
      }, saved[0] ?? "[]");
      await show(page, { kind: "react" }, code);
      await expect(f.getByTestId("progress")).toHaveText("1 of 2 done");
      await expect(f.getByRole("checkbox", { name: "Passport" })).toBeChecked();
    });

    test("with nothing stored the page opens with the seed items", async ({ page }) => {
      await openDemo(page);
      await page.evaluate(() => {
        window.dnDemo.bridge.state.allow = true;
      });
      await show(page, { kind: "react" }, code);
      const f = frame(page);
      // The seed items, read from the template's own SEED array.
      const seed = /const SEED[^=]*=\s*\[([\s\S]*?)\n\];/.exec(code)?.[1] ?? "";
      const texts = [...seed.matchAll(/text:\s*"([^"]+)"/g)].map((m) => m[1] ?? "");
      expect(texts).toHaveLength(3);
      await expect(f.getByTestId("progress")).toHaveText("0 of 3 done");
      for (const t of texts) await expect(f.getByRole("checkbox", { name: t })).toBeVisible();
    });

    test("stored text is text, and wrong stored data starts an empty list", async ({ page }) => {
      await openDemo(page);
      await page.evaluate(() => {
        window.dnDemo.bridge.state.allow = true;
        const seeded = new Map<string, string>([
          ["checklist.v1", JSON.stringify([{ id: "a", text: "<img src=x onerror=document.title='pwned'>", done: false }])],
        ]);
        window.dnDemo.bridge.state.stores.get = () => seeded;
      });
      await show(page, { kind: "react" }, code);
      const f = frame(page);
      await expect(f.getByText("<img src=x onerror=document.title='pwned'>")).toBeVisible();
      await expect(f.locator("img")).toHaveCount(0);

      await page.evaluate(() => {
        const seeded = new Map<string, string>([["checklist.v1", "{not json"]]);
        window.dnDemo.bridge.state.stores.get = () => seeded;
      });
      await show(page, { kind: "react" }, code);
      await expect(f.getByText("No items yet")).toBeVisible();

      // Items of the wrong shape are dropped one by one: the page still renders, and keeps the good ones.
      await page.evaluate(() => {
        const seeded = new Map<string, string>([
          ["checklist.v1", JSON.stringify([{ text: {} }, 7, null, { id: "b", text: "Sunscreen", done: false }])],
        ]);
        window.dnDemo.bridge.state.stores.get = () => seeded;
      });
      await show(page, { kind: "react" }, code);
      await expect(f.getByTestId("progress")).toHaveText("0 of 1 done");
      await expect(f.getByRole("checkbox", { name: "Sunscreen" })).toBeVisible();
    });

    test("a failed save keeps the list on screen and says so", async ({ page }) => {
      await openDemo(page);
      await page.evaluate(() => {
        window.dnDemo.bridge.state.allow = true;
      });
      await startEmpty(page);
      await show(page, { kind: "react" }, code);
      const f = frame(page);
      await expect(f.getByText("No items yet")).toBeVisible();
      // Storage is refused from now on; the page already loaded.
      await page.evaluate(() => {
        window.dnDemo.bridge.state.allow = false;
      });
      await f.getByLabel("New item").fill("Passport");
      await f.getByRole("button", { name: "Add" }).click();
      await expect(f.getByRole("checkbox", { name: "Passport" })).toBeVisible();
      await expect(f.getByRole("alert")).toContainText("could not be saved");
    });

    test("when storage is refused it says so instead of an empty list", async ({ page }) => {
      await openDemo(page);
      await show(page, { kind: "react" }, code);
      await expect(frame(page).getByRole("alert")).toBeVisible();
    });
  });
}

test("the full checklist can edit, reorder, delete and clear done items from the keyboard's controls", async ({ page }) => {
  await openDemo(page);
  await page.evaluate(() => {
    window.dnDemo.bridge.state.allow = true;
  });
  await startEmpty(page);
  await show(page, { kind: "react" }, template("SKILL.md"));
  const f = frame(page);
  for (const t of ["One", "Two", "Three"]) {
    await f.getByLabel("New item").fill(t);
    await f.getByRole("button", { name: "Add" }).click();
  }
  await f.getByRole("button", { name: "Move Three up" }).click();
  await expect(f.getByRole("listitem").nth(1)).toContainText("Three");
  await f.getByRole("button", { name: "Edit One" }).click();
  await f.getByLabel("Edit One").fill("Uno");
  await f.getByRole("button", { name: "Save" }).click();
  await expect(f.getByRole("listitem").first()).toContainText("Uno");
  await f.getByRole("checkbox", { name: "Two" }).check();
  await f.getByRole("button", { name: "Clear done items" }).click();
  await expect(f.getByTestId("progress")).toHaveText("0 of 2 done");
  await f.getByRole("button", { name: "Delete Uno" }).click();
  await expect(f.getByTestId("progress")).toHaveText("0 of 1 done");
});
