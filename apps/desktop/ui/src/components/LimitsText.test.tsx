import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { ModelContext } from "../ipc/types";
import { ContextSize } from "./ContextSize";

// The words of the context-size field that the other tests don't read (its help, its unit, its
// buttons), pinned so they stay the same when the text moves into a catalogue.

afterEach(cleanup);

const api = (ctx: ModelContext) => ({ modelContext: async () => ctx }) as unknown as Api;

describe("the context-size field's text", () => {
  it("an unknown size: the badge, the label, the help, the unit and Save", async () => {
    const { container } = render(<ContextSize api={api({ tokens: null, source: null })} modelRef="r" name="m" provider="P" />);
    await screen.findByText("Context size needed");
    expect((screen.getByLabelText("Context size") as HTMLInputElement).tagName).toBe("INPUT");
    expect(
      screen.getByText("In tokens. Find it in the provider's documentation for this model. Almend uses it to fit long chats into what the model can read."),
    ).toBeTruthy();
    expect(container.querySelector(".context-size-unit")?.textContent).toBe("tokens");
    expect(screen.getByRole("button", { name: "Save" })).toBeTruthy();
  });

  it("a size the person set: Change, named for the model", async () => {
    render(<ContextSize api={api({ tokens: 4096, source: "user" })} modelRef="r" name="gpt-new" provider="P" />);
    await screen.findByText("Reads up to 4,096 tokens at once (you set this).");
    const change = screen.getByRole("button", { name: "Change context size for gpt-new" });
    expect(change.textContent).toBe("Change");
  });
});
