// The artifact kit, `@almend/ui` (ADR-0040 §6): every part renders and works by keyboard in a
// real artifact frame, sits below any page CSS, and its stylesheet uses only starter tokens.
import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import { frame, openDemo } from "./helpers";

const KIT = `
import { useState } from "react";
import { AppLayout, Badge, Button, Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle, Dialog, DialogClose, DialogContent, DialogFooter, DialogTrigger, Field, Input, Segmented, Select, Slider, StatTile, Stats, Switch, Table, TableBody, TableCell, TableHead, TableHeader, TableRow, Tabs, TabsContent, TabsList, TabsTrigger, Textarea, Toolbar } from "@almend/ui";
export default function App() {
  const [level, setLevel] = useState("medium");
  const [on, setOn] = useState(false);
  const [plan, setPlan] = useState("small");
  const [vol, setVol] = useState([40]);
  return (
    <AppLayout toolbar={<Toolbar title="Kit"><Segmented aria-label="Difficulty" value={level} onValueChange={setLevel} options={[{ value: "easy", label: "Easy" }, { value: "medium", label: "Medium" }, { value: "hard", label: "Hard" }]} /></Toolbar>}>
      <Stats><StatTile label="Revenue" value="$12k" change="+8%" trend="up" /><StatTile label="Refunds" value="23" change="+9%" trend="down" /></Stats>
      <Card>
        <CardHeader><CardTitle>Profile</CardTitle><CardDescription>How you appear.</CardDescription></CardHeader>
        <CardContent>
          <Field label="Name" hint="Shown on your profile."><Input defaultValue="Ada" /></Field>
          <Field label="Email" error="Enter a full address."><Input defaultValue="ada@" /></Field>
          <Field label="Bio"><Textarea defaultValue="Maths." /></Field>
          <Field label="Plan"><Select value={plan} onValueChange={setPlan} options={[{ value: "small", label: "Small" }, { value: "large", label: "Large" }]} /></Field>
          <Field label="Volume" hint="0 to 100."><Slider value={vol} onValueChange={setVol} max={100} /></Field>
          <Field label="Weekly email" hint="Sent on Mondays."><Switch checked={on} onCheckedChange={setOn} /></Field>
          <p data-testid="state">{level}|{plan}|{vol[0]}|{String(on)}</p>
        </CardContent>
        <CardFooter><Button variant="outline">Cancel</Button><Button>Save</Button><Button variant="danger" disabled>Delete</Button></CardFooter>
      </Card>
      <Tabs defaultValue="orders"><TabsList><TabsTrigger value="orders">Orders</TabsTrigger><TabsTrigger value="products">Products</TabsTrigger></TabsList><TabsContent value="orders"><p>Order list</p></TabsContent><TabsContent value="products"><p>Product list</p></TabsContent></Tabs>
      <Card><Table><TableHeader><TableRow><TableHead>Order</TableHead><TableHead numeric>Total</TableHead></TableRow></TableHeader><TableBody><TableRow><TableCell>#1042</TableCell><TableCell numeric>$120.00</TableCell></TableRow></TableBody></Table></Card>
      <Badge variant="success">Paid</Badge>
      <Dialog><DialogTrigger asChild><Button>Open</Button></DialogTrigger><DialogContent title="Discard changes?" description="Your edits will be lost."><DialogFooter><DialogClose asChild><Button variant="outline">Keep editing</Button></DialogClose><Button variant="danger">Discard</Button></DialogFooter></DialogContent></Dialog>
    </AppLayout>
  );
}`;

test("every part renders in a React artifact, with no issue shown", async ({ page }) => {
  await openDemo(page);
  await page.evaluate((src) => window.dnDemo.show({ kind: "react" }, src), KIT);
  const f = frame(page);
  await expect(f.getByRole("heading", { name: "Profile" })).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("artifact-issues")).toBeHidden();
  // The kit's one style element comes first in the head.
  expect(await f.locator("head > style").first().getAttribute("id")).toBe("dn-kit");
  // A label names its control; a set error marks it invalid and is announced.
  await expect(f.getByLabel("Name", { exact: true })).toHaveValue("Ada");
  await expect(f.getByLabel("Email", { exact: true })).toHaveAttribute("aria-invalid", "true");
  await expect(f.getByLabel("Name", { exact: true })).toHaveAttribute("aria-describedby", /.+/);
  await expect(f.getByRole("alert")).toHaveText("Enter a full address.");
  // Slider and switch are named by their Field's label and described by its hint.
  await expect(f.getByRole("slider", { name: "Volume" })).toHaveAccessibleDescription("0 to 100.");
  await expect(f.getByRole("switch", { name: "Weekly email" })).toHaveAccessibleDescription("Sent on Mondays.");
  // The disabled button is flat grey (the sunken surface) and can't be pressed.
  const del = f.getByRole("button", { name: "Delete" });
  await expect(del).toBeDisabled();
  await expect(del).toHaveCSS("cursor", "not-allowed");
  const sunken = await f.locator("body").evaluate((b) => {
    const p = document.createElement("i");
    p.style.background = "var(--dn-color-surface-sunken)";
    b.append(p);
    const c = getComputedStyle(p).backgroundColor;
    p.remove();
    return c;
  });
  await expect(del).toHaveCSS("background-color", sunken);
  // A change with a trend carries an arrow and a word, not only a colour.
  await expect(f.getByText("+8%")).toContainText("Up");
  await expect(f.getByText("+9%")).toContainText("Down");
  // Table: numbers on the right.
  await expect(f.getByRole("cell", { name: "$120.00" })).toHaveCSS("text-align", "end");
  // Stat tiles: up in the success colour, down in the danger one (they differ).
  const up = await f.getByText("+8%").evaluate((e) => getComputedStyle(e).color);
  const down = await f.getByText("+9%").evaluate((e) => getComputedStyle(e).color);
  expect(up).not.toBe(down);
});

test("the parts work by keyboard and mouse", async ({ page }) => {
  await openDemo(page);
  await page.evaluate((src) => window.dnDemo.show({ kind: "react" }, src), KIT);
  const f = frame(page);
  const state = f.getByTestId("state");
  await expect(state).toHaveText("medium|small|40|false", { timeout: 15_000 });
  // Segmented: one pressed at a time.
  await f.getByRole("button", { name: "Hard" }).click();
  await expect(f.getByRole("button", { name: "Hard" })).toHaveAttribute("aria-pressed", "true");
  await expect(f.getByRole("button", { name: "Medium" })).toHaveAttribute("aria-pressed", "false");
  // Switch.
  await f.getByRole("switch").click();
  await expect(f.getByRole("switch")).toHaveAttribute("aria-checked", "true");
  // Slider by arrow key.
  await f.getByRole("slider", { name: "Volume" }).focus();
  await page.keyboard.press("ArrowRight");
  // Select: open, choose.
  await f.getByRole("combobox").click();
  await f.getByRole("option", { name: "Large" }).click();
  await expect(state).toHaveText("hard|large|41|true");
  // Tabs: the second panel replaces the first.
  await expect(f.getByText("Order list")).toBeVisible();
  await f.getByRole("tab", { name: "Products" }).click();
  await expect(f.getByText("Product list")).toBeVisible();
  await expect(f.getByText("Order list")).toBeHidden();
  // Dialog: opens as a labelled dialog, Esc closes it and focus goes back to the button.
  await f.getByRole("button", { name: "Open" }).click();
  const dialog = f.getByRole("dialog", { name: "Discard changes?" });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText("Your edits will be lost.");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(f.getByRole("button", { name: "Open" })).toBeFocused();
});

test("a control's height follows the density, and a page's own CSS and Tailwind win over the kit", async ({ page }) => {
  await openDemo(page);
  await page.evaluate(() =>
    window.dnDemo.show(
      { kind: "react" },
      [
        'import "tailwindcss";',
        'import { Button } from "@almend/ui";',
        "export default () => (<div>",
        "<style>{`:root{--dn-space-8:40px} .mine{background:rgb(1, 2, 3)}`}</style>",
        '<Button data-testid="plain">Plain</Button>',
        '<Button data-testid="mine" className="mine">Mine</Button>',
        '<Button data-testid="tw" className="bg-red-500">Tailwind</Button>',
        "</div>);",
      ].join("\n"),
    ),
  );
  const f = frame(page);
  await expect(f.getByTestId("plain")).toBeVisible({ timeout: 15_000 });
  // `--dn-space-8` is the control height (roomy density: 40px).
  await expect(f.getByTestId("plain")).toHaveCSS("height", "40px");
  await expect(f.getByTestId("mine")).toHaveCSS("background-color", "rgb(1, 2, 3)");
  const bg = (id: string) => f.getByTestId(id).evaluate((e) => getComputedStyle(e).backgroundColor);
  expect(await bg("tw")).not.toBe(await bg("plain"));
  // Tailwind's preflight (its `base` layer) must not strip the kit: the plain button keeps its fill, border and padding.
  expect(await bg("plain")).not.toBe("rgba(0, 0, 0, 0)");
  await expect(f.getByTestId("plain")).toHaveCSS("border-top-width", "1px");
  await expect(f.getByTestId("plain")).not.toHaveCSS("padding-left", "0px");
  // The layer order is the first thing the kit's style says, Tailwind's layers included.
  const css = (await f.locator("style#dn-kit").textContent()) ?? "";
  expect(css.startsWith("/*") ? css.replace(/^\/\*[\s\S]*?\*\/\s*/, "") : css).toMatch(/^@layer theme, base, dn-base, components, dn-kit, utilities;/);
});

test("the kit's stylesheet uses only starter tokens and no raw colours", () => {
  const css = readFileSync(new URL("../kit/kit.css", import.meta.url), "utf8");
  const allowed = new Set(
    readFileSync(new URL("../../design-tokens/artifact-tokens.allowlist", import.meta.url), "utf8")
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => l && !l.startsWith("#")),
  );
  const used = [...css.matchAll(/var\((--[\w-]+)/g)].map((m) => m[1] as string);
  // Radix hands the select its measurements through its own variables.
  const foreign = used.filter((n) => !allowed.has(n) && !n.startsWith("--radix-"));
  expect(foreign).toEqual([]);
  const bare = css.replace(/\/\*[\s\S]*?\*\//g, "");
  expect(bare.match(/#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|oklch|hwb)\(/g)).toBeNull();
  // Every class the components use has a rule (the names are `dnk-`: the frame's own `dn-` ones are taken).
  const tsx = readFileSync(new URL("../kit/index.tsx", import.meta.url), "utf8");
  const selectors = new Set((bare.match(/\.dnk-[\w-]+/g) ?? []).map((c) => c.slice(1)));
  const classes = new Set(tsx.match(/dnk-[\w-]+/g));
  expect([...classes].filter((c) => !selectors.has(c))).toEqual([]);
  // Nothing outside the one layer.
  expect(bare).not.toMatch(/!important|@import|url\(/);
});
