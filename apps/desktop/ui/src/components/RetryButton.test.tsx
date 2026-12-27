import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { PickerGroup } from "./ChatModelPicker";
import { TooltipProvider } from "./primitives";
import { RetryButton } from "./RetryButton";

afterEach(cleanup);

const groups: PickerGroup[] = [
  {
    key: "remote:or",
    name: "OpenRouter",
    use: { tone: "warning", label: "Used for training", detail: "The provider may train on what you send." },
    options: [
      { ref: "remote:or:free", label: "Free model", available: true, use: { tone: "warning", label: "Free tier", detail: "" }, note: "Hosted by Acme", source: null, unlisted: false, offNote: null, file: null },
      { ref: "remote:or:odd", label: "Odd model", available: true, use: null, note: null, source: "Uploaded by someone", unlisted: true, offNote: null, file: null },
    ],
  },
];

async function menu(keepsOld: boolean | null) {
  render(
    <TooltipProvider>
      <RetryButton groups={groups} model={null} keepsOld={keepsOld} onRetry={() => undefined} onRetryWith={() => undefined} />
    </TooltipProvider>,
  );
  const arrow = screen.getByRole("button", { name: "Retry with another model" });
  arrow.focus();
  fireEvent.keyDown(arrow, { key: "Enter" });
  return screen.findByRole("menu");
}

describe("the Retry model menu", () => {
  it("tells where an answer goes and whether a model is on the list, as the model picker does", async () => {
    const m = await menu(true);
    expect(within(m).getByText("Used for training")).toBeTruthy();
    expect(within(m).getByText("The provider may train on what you send.")).toBeTruthy();
    expect(within(m).getByText("Free tier")).toBeTruthy();
    expect(within(m).getByText("Hosted by Acme")).toBeTruthy();
    expect(within(m).getByText("Uploaded by someone")).toBeTruthy();
    expect(within(m).getByText(/Not on list/)).toBeTruthy();
  });

  it("says what Retry does to the answer before it only once that is known", async () => {
    expect((await menu(true)).textContent).toContain("stays as an earlier version");
    cleanup();
    expect((await menu(false)).textContent).toContain("Replaces the answer");
    cleanup();
    const unknown = (await menu(null)).textContent ?? "";
    expect(unknown).not.toContain("Replaces the answer");
    expect(unknown).not.toContain("earlier version");
  });
});
