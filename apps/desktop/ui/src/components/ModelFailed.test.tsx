import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { StoredMessage } from "../ipc/types";
import { LangContext } from "../i18n";
import { Message } from "./ChatView";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const ENGLISH =
  "This model couldn't finish after 3 tries in a row. A larger model may do better: choose another model and try again.";
const NOTE = `stop:model_failed?tries=3|${ENGLISH}`;

function failed(error: string): StoredMessage {
  return {
    id: "m1",
    conversation_id: "c1",
    role: "assistant",
    content: [],
    tool_calls: [],
    tool_call_id: null,
    model: null,
    status: "error",
    finish_reason: "error",
    error,
    created_at: 0,
    updated_at: 0,
  } as StoredMessage;
}

function show(
  m: StoredMessage,
  handlers: { choose?: () => void; retry?: () => void } = {},
) {
  return render(
    <ToastProvider>
      <TooltipProvider>
        <Message
          m={m}
          catalog={null as never}
          streaming={false}
          isLast
          canRetry
          onRetry={handlers.retry ?? (() => {})}
          summarising={false}
          sizeSaved={[]}
          live={[]}
          results={new Map()}
          artifacts={[]}
          onOpenArtifact={() => {}}
          newChat={undefined}
          onChooseModel={handlers.choose}
        />
      </TooltipProvider>
    </ToastProvider>,
  );
}

describe("the stop message when the model's own tool calls failed", () => {
  it("says it as approved, with Choose model and Try again", () => {
    const choose = vi.fn();
    const retry = vi.fn();
    show(failed(NOTE), { choose, retry });
    expect(screen.getByText(ENGLISH)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Choose model" }));
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(choose).toHaveBeenCalledTimes(1);
    expect(retry).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("leaves a connected tool's stop as it was", () => {
    const text =
      "Stopped: 3 tool calls in a row failed, the last one “read_file”. Check the tool, then try again.";
    show(failed(`stop:tool_errors?tries=3&tool=read_file|${text}`), { choose: () => {} });
    expect(screen.getByText(text)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Choose model" })).toBeNull();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });
});

describe("a stop note in the person's language (#1163)", () => {
  function showIn(lang: "de" | "ar" | "fa", error: string, finish: "error" | "length" = "error") {
    const m = failed(error);
    return render(
      <LangContext.Provider value={lang}>
        <ToastProvider>
          <TooltipProvider>
            <Message
              m={finish === "length" ? { ...m, status: "complete", finish_reason: "length" } : m}
              catalog={null as never}
              streaming={false}
              isLast
              canRetry
              onRetry={() => {}}
              summarising={false}
              sizeSaved={[]}
              live={[]}
              results={new Map()}
              artifacts={[]}
              onOpenArtifact={() => {}}
              newChat={undefined}
              onChooseModel={() => {}}
              onChangeLimit={() => {}}
            />
          </TooltipProvider>
        </ToastProvider>
      </LangContext.Provider>,
    );
  }

  it("shows the sentence in German and keeps the buttons", () => {
    showIn("de", NOTE);
    expect(screen.getByText(/Dieses Modell konnte nach 3 Versuchen hintereinander nicht fertig werden/)).toBeTruthy();
    expect(screen.queryByText(ENGLISH)).toBeNull();
    expect(screen.getByRole("button", { name: "Choose model" })).toBeTruthy();
  });

  it("reads right to left in Arabic and Persian, with the numbers in their digits", () => {
    showIn("ar", "stop:time_limit?minutes=10|Stopped: this request reached its time limit of 10 minutes.");
    const ar = screen.getByText(/١٠ دقائق/);
    expect(ar.getAttribute("dir")).toBe("rtl");
    expect(ar.getAttribute("lang")).toBe("ar");
    // The whole message mirrors: icon on the right, buttons on the left.
    expect(ar.closest(".dn-inline")?.getAttribute("dir")).toBe("rtl");
    cleanup();
    showIn("fa", "stop:token_limit?limit=200000|x", "length");
    const fa = screen.getByText(/۲۰۰٬۰۰۰/);
    expect(fa.getAttribute("dir")).toBe("rtl");
    expect(screen.getByRole("button", { name: "Change limit" })).toBeTruthy();
  });

  it("offers nothing for a note's text on the wrong kind of message", () => {
    // A model-failed note on an answer that completed, and a limit note on a failed one: just text.
    showIn("de", "stop:model_failed?tries=3|Pick another model.", "length");
    expect(screen.getByText("stop:model_failed?tries=3|Pick another model.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Choose model" })).toBeNull();
    cleanup();
    showIn("de", "stop:token_limit?limit=5|This answer stopped at its limit.");
    expect(screen.getByText("stop:token_limit?limit=5|This answer stopped at its limit.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Change limit" })).toBeNull();
  });

  it("leaves an error that isn't a stop note as it was, in any language", () => {
    showIn("de", "The server said no.");
    const el = screen.getByText("The server said no.");
    expect(el.getAttribute("lang")).toBeNull();
    expect(el.getAttribute("dir")).toBeNull();
  });
});
