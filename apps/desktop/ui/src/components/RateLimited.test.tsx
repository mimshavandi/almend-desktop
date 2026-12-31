import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { textOf } from "../messages/useT";
import { RateLimitedMessage, limitDetail, type RateLimit } from "./RateLimited";
import { TooltipProvider } from "./primitives";

const t = textOf("chat", "en");

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const limit = (over: Partial<RateLimit> = {}): RateLimit => ({
  action: "rate_limited",
  kind: "requests",
  window: null,
  used: 50,
  of: 50,
  resets_in_seconds: 60,
  ...over,
});

function show(l: RateLimit, onRetry = vi.fn(), onChooseModel = vi.fn()) {
  render(
    <TooltipProvider>
      <RateLimitedMessage
        message="groq is limiting requests."
        limit={l}
        receivedAt={Date.now()}
        canRetry
        onRetry={onRetry}
        onChooseModel={onChooseModel}
      />
    </TooltipProvider>,
  );
  return { onRetry, onChooseModel };
}

describe("RateLimitedMessage", () => {
  it("waits for the reset before Try again works, and never retries on its own", () => {
    vi.useFakeTimers();
    const { onRetry } = show(limit());
    expect(screen.getByText(/Used 50 of 50 requests\./)).toBeTruthy();
    const button = screen.getByRole("button", { name: /^Retry at / });
    expect((button as HTMLButtonElement).disabled).toBe(true);
    act(() => {
      vi.advanceTimersByTime(61_000);
    });
    expect(onRetry).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it("offers another model, and says when the reset isn't known", () => {
    const { onChooseModel } = show(limit({ kind: "unknown", used: null, of: null, resets_in_seconds: null }));
    expect(screen.getByText(/It doesn't say when it resets\./)).toBeTruthy();
    expect((screen.getByRole("button", { name: "Try again" }) as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Choose another model" }));
    expect(onChooseModel).toHaveBeenCalledTimes(1);
  });

  it("names the limit from the closed kind only", () => {
    // English digits and separators, whatever the computer's own locale is.
    expect(limitDetail(limit({ kind: "tokens", used: 6000, of: 6000 }), t)).toBe("Used 6,000 of 6,000 tokens.");
    expect(limitDetail(limit({ used: null, of: null }), t)).toBe("The request limit is reached.");
    expect(limitDetail(limit({ kind: "unknown" }), t)).toBeNull();
  });

  it("after the chat switched model, Send again works at once and nothing is sent by itself", () => {
    const onRetry = vi.fn();
    render(
      <TooltipProvider>
        <RateLimitedMessage
          message="groq is limiting requests."
          limit={limit()}
          receivedAt={Date.now()}
          canRetry
          onRetry={onRetry}
          onChooseModel={vi.fn()}
          switched
        />
      </TooltipProvider>,
    );
    expect(onRetry).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Choose another model" })).toBeNull();
    const again = screen.getByRole("button", { name: "Send again" }) as HTMLButtonElement;
    expect(again.disabled).toBe(false);
    fireEvent.click(again);
    expect(onRetry).toHaveBeenCalledTimes(1);
  });
});
