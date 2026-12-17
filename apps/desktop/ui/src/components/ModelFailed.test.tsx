import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { StoredMessage } from "../ipc/types";
import { MODEL_FAILED_PREFIX, Message } from "./ChatView";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const NOTE =
  "This model couldn't finish after 3 tries in a row. A larger model may do better: choose another model and try again.";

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
    expect(NOTE.startsWith(MODEL_FAILED_PREFIX)).toBe(true);
    expect(screen.getByText(NOTE)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Choose model" }));
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(choose).toHaveBeenCalledTimes(1);
    expect(retry).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("leaves a connected tool's stop as it was", () => {
    const text =
      "Stopped: 3 tool calls in a row failed, the last one “read_file”. Check the tool, then try again.";
    show(failed(text), { choose: () => {} });
    expect(screen.getByText(text)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Choose model" })).toBeNull();
    expect(screen.getByRole("button", { name: "Retry" })).toBeTruthy();
  });
});
