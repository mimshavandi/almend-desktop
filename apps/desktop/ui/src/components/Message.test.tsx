import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { StoredMessage, ToolFailure } from "../ipc/types";
import { type ArtifactCardInfo, Message } from "./ChatView";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const A1: ArtifactCardInfo = {
  id: "a1",
  title: "Pomodoro timer",
  type: "html",
  version: 1,
} as unknown as ArtifactCardInfo;

function msg(
  extra: Partial<StoredMessage> = {},
  calls: StoredMessage["tool_calls"] = [],
): StoredMessage {
  return {
    id: "m1",
    conversation_id: "c1",
    role: "assistant",
    content: [],
    tool_calls: calls,
    tool_call_id: null,
    model: null,
    status: "complete",
    finish_reason: "stop",
    error: null,
    created_at: 0,
    updated_at: 0,
    ...extra,
  } as StoredMessage;
}

const call = (id: string, name = "artifact_create") =>
  ({ id, name, arguments: {} }) as StoredMessage["tool_calls"][number];

function show(
  m: StoredMessage,
  results: [string, { text: string; isError: boolean; failure?: ToolFailure }][] = [],
  artifacts: ArtifactCardInfo[] = [],
  isLast = false,
) {
  return render(
    <ToastProvider>
      <TooltipProvider>
        <Message
          m={m}
          catalog={null as never}
          streaming={false}
          isLast={isLast}
          canRetry={false}
          onRetry={() => {}}
          summarising={false}
          sizeSaved={[]}
          live={[]}
          results={new Map(results)}
          artifacts={artifacts}
          onOpenArtifact={() => {}}
          newChat={undefined}
        />
      </TooltipProvider>
    </ToastProvider>,
  );
}

const order = () =>
  [
    ...document.querySelectorAll(
      '[data-testid="tool-call-card"], [data-testid="artifact-card"]',
    ),
  ].map((e) => e.getAttribute("data-testid"));
const article = () =>
  document.querySelector("article.msg-assistant") as HTMLElement;

describe("an assistant message's cards", () => {
  it("shows the failed call that came first above the card of the call that worked", () => {
    const m = msg({}, [call("c1"), call("c2")]);
    show(
      m,
      [
        ["c1", { text: "missing content", isError: true }],
        [
          "c2",
          { text: JSON.stringify({ ok: true, id: "a1" }), isError: false },
        ],
      ],
      [A1],
    );
    expect(order()).toEqual(["tool-call-card", "artifact-card"]);
  });

  it("shows one card per artifact however many calls changed it", () => {
    const m = msg({}, [call("c1"), call("c2", "artifact_rewrite")]);
    const ok = { text: JSON.stringify({ ok: true, id: "a1" }), isError: false };
    show(
      m,
      [
        ["c1", ok],
        ["c2", ok],
      ],
      [A1],
    );
    expect(order()).toEqual(["artifact-card"]);
  });

  it("keeps a finished call's place while its artifact has not arrived, and the card takes it", () => {
    const m = msg({}, [
      call("c1"),
      call("c2", "artifact_rewrite"),
      call("c3", "web_search"),
    ]);
    const ok = { text: JSON.stringify({ ok: true, id: "a1" }), isError: false };
    const results: [string, { text: string; isError: boolean }][] = [
      ["c1", { text: "missing content", isError: true }],
      ["c2", ok],
      ["c3", { text: "x", isError: false }],
    ];
    const view = show(m, results, []);
    expect(order()).toEqual([
      "tool-call-card",
      "tool-call-card",
      "tool-call-card",
    ]);
    view.unmount();
    show(m, results, [A1]);
    expect(order()).toEqual([
      "tool-call-card",
      "artifact-card",
      "tool-call-card",
    ]);
  });
});

describe("a step with nothing to show", () => {
  it("leaves nothing in the article, which the stylesheet hides", async () => {
    show(msg());
    await waitFor(() => expect(article().childElementCount).toBe(0));
    expect(article().matches(":empty")).toBe(true);
  });

  it("still shows its text, its web sources, its search suggestions and its artifact card", () => {
    show(msg({ content: [{ type: "text", text: "Here you go." }] as never }));
    expect(article().matches(":empty")).toBe(false);
    cleanup();
    show(
      msg({
        web_citations: [{ url: "https://example.com/a", title: "A" }] as never,
      }),
    );
    expect(article().matches(":empty")).toBe(false);
    cleanup();
    show(msg({ has_search_suggestions: true }));
    expect(article().matches(":empty")).toBe(false);
    cleanup();
    show(
      msg({}, [call("c1")]),
      [["c1", { text: JSON.stringify({ id: "a1" }), isError: false }]],
      [A1],
    );
    expect(article().matches(":empty")).toBe(false);
    expect(screen.getByTestId("artifact-card")).toBeTruthy();
  });

  it("is hidden by the stylesheet only when empty", () => {
    const css = require("node:fs").readFileSync(
      require("node:path").join(__dirname, "../styles.css"),
      "utf8",
    ) as string;
    expect(css).toContain(".msg-assistant:empty { display: none; }");
  });
});

describe("tries of one call (ToolCallAttempts)", () => {
  it("shows a call the model retried until it worked as one card", () => {
    const m = msg({}, [call("c1", "web_search"), call("c2", "web_search"), call("c3", "web_search")]);
    show(m, [
      ["c1", { text: "bad query", isError: true }],
      ["c2", { text: "bad query", isError: true }],
      ["c3", { text: "results", isError: false }],
    ]);
    expect(order()).toEqual(["tool-call-card"]);
    expect(screen.getByRole("button", { name: "web_search, done after 3 tries" })).toBeTruthy();
  });

  it("keeps calls to another tool, and a call after one that worked, as their own cards", () => {
    const m = msg({}, [call("c1", "web_search"), call("c2", "fetch"), call("c3", "fetch"), call("c4", "fetch")]);
    show(m, [
      ["c1", { text: "bad query", isError: true }],
      ["c2", { text: "ok", isError: false }],
      ["c3", { text: "ok", isError: false }],
      ["c4", { text: "nope", isError: true }],
    ]);
    expect(order()).toEqual(["tool-call-card", "tool-call-card", "tool-call-card", "tool-call-card"]);
  });

  it("never folds a declined or refused call into tries: it keeps its card and ends the group", () => {
    const m = msg({}, [call("c1", "web_search"), call("c2", "web_search"), call("c3", "web_search"), call("c4", "web_search")]);
    show(m, [
      ["c1", { text: "You declined it.", isError: true, failure: "declined" }],
      ["c2", { text: "bad query", isError: true, failure: "failed" }],
      ["c3", { text: "It's turned off.", isError: true, failure: "refused" }],
      ["c4", { text: "results", isError: false }],
    ]);
    expect(order()).toEqual(["tool-call-card", "tool-call-card", "tool-call-card", "tool-call-card"]);
    expect([...document.querySelectorAll(".tool-status-error")].map((e) => e.textContent?.trim())).toEqual(["Not approved", "Failed", "Didn't run"]);
    expect(screen.queryByRole("button", { name: /after \d+ tries/ })).toBeNull();
  });

  it("keeps the earlier tries of an artifact call in one card above the artifact's", () => {
    const m = msg({}, [call("c1"), call("c2"), call("c3")]);
    show(
      m,
      [
        ["c1", { text: "missing content", isError: true }],
        ["c2", { text: "missing content", isError: true }],
        ["c3", { text: JSON.stringify({ ok: true, id: "a1" }), isError: false }],
      ],
      [A1],
    );
    expect(order()).toEqual(["tool-call-card", "artifact-card"]);
    expect(screen.getByRole("button", { name: "Create artifact, done after 3 tries" })).toBeTruthy();
  });

  it("while streaming, a retry joins the same card: it stays open and keeps its place", () => {
    const live = (calls: { id: string; status: "running" | "done" | "error"; summary?: string }[]) =>
      calls.map((c) => ({ call_id: c.id, name: "web_search", arguments: {}, status: c.status, summary: c.summary ?? "" }));
    const view = (calls: ReturnType<typeof live>) => (
      <ToastProvider>
        <TooltipProvider>
          <Message
            m={msg({ status: "streaming", finish_reason: null })}
            catalog={null as never}
            streaming
            isLast
            canRetry={false}
            onRetry={() => {}}
            summarising={false}
            sizeSaved={[]}
            live={calls}
            results={new Map()}
            artifacts={[]}
            onOpenArtifact={() => {}}
            newChat={undefined}
          />
        </TooltipProvider>
      </ToastProvider>
    );
    const { rerender } = render(view(live([{ id: "c1", status: "error", summary: "bad query" }])));
    const card = screen.getByTestId("tool-call-card");
    fireEvent.click(within(card).getByRole("button"));
    rerender(view(live([{ id: "c1", status: "error", summary: "bad query" }, { id: "c2", status: "running" }])));
    expect(screen.getByTestId("tool-call-card")).toBe(card);
    const head = screen.getByRole("button", { name: "web_search, running, try 2" });
    expect(head.getAttribute("aria-expanded")).toBe("true");
    rerender(view(live([{ id: "c1", status: "error", summary: "bad query" }, { id: "c2", status: "done", summary: "results" }])));
    expect(screen.getByTestId("tool-call-card")).toBe(card);
    expect(screen.getByTestId("tool-outcome").textContent).toBe("web_search, done after 2 tries");
  });

  it("while streaming, a call after a declined one gets its own card", () => {
    const calls = [
      { call_id: "c1", name: "web_search", arguments: {}, status: "error" as const, summary: "You declined it.", failure: "declined" as const },
      { call_id: "c2", name: "web_search", arguments: {}, status: "running" as const, summary: "" },
    ];
    render(
      <ToastProvider>
        <TooltipProvider>
          <Message
            m={msg({ status: "streaming", finish_reason: null })}
            catalog={null as never}
            streaming
            isLast
            canRetry={false}
            onRetry={() => {}}
            summarising={false}
            sizeSaved={[]}
            live={calls}
            results={new Map()}
            artifacts={[]}
            onOpenArtifact={() => {}}
            newChat={undefined}
          />
        </TooltipProvider>
      </ToastProvider>,
    );
    expect(screen.getAllByTestId("tool-call-card")).toHaveLength(2);
    expect([...document.querySelectorAll(".tool-status-error")].map((e) => e.textContent?.trim())).toEqual(["Not approved"]);
    expect(screen.queryByRole("button", { name: /try 2/ })).toBeNull();
  });
});

describe("an answer that hit the length limit", () => {
  it("tells the person why and what to do, from the run's own note", () => {
    show(
      msg({ finish_reason: "length", error: "The model ran out of room. Ask for a smaller piece." }),
      [],
      [],
      true,
    );
    expect(screen.getByText(/ask for a smaller piece/i)).toBeTruthy();
  });

  it("keeps the short line when the run left no note", () => {
    show(msg({ finish_reason: "length" }), [], [], true);
    expect(screen.getByText("The answer hit the length limit.")).toBeTruthy();
  });
});
