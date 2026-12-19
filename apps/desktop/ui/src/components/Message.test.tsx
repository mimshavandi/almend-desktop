import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BlockAction, StoredMessage } from "../ipc/types";
import { type ArtifactCardInfo, Message } from "./ChatView";
import { configureBlocks } from "./InlineBlock";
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
  results: [string, { text: string; isError: boolean }][] = [],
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

describe("inline blocks in an answer (ADR-0034)", () => {
  const button = {
    id: "root",
    component: "ActionButton",
    label: "Summarise",
    action: { event: { name: "send_message" } },
  } as const;
  const showBlock = (id: string) =>
    ({ id, name: "show_block", arguments: { version: "1.0", createSurface: { components: [button] } } }) as StoredMessage["tool_calls"][number];

  function draw(m: StoredMessage, results: [string, { text: string; isError: boolean }][], onBlockAction?: (messageId: string, callId: string, action: BlockAction) => Promise<boolean>, sentBlocks?: { holder_id: string; call_id: string; values: Record<string, string> }[]) {
    configureBlocks(async () => ({ component: button, problems: [] }));
    return render(
      <ToastProvider>
        <TooltipProvider>
          <Message
            m={m}
            catalog={null as never}
            streaming={false}
            isLast={false}
            canRetry={false}
            onRetry={() => {}}
            summarising={false}
            sizeSaved={[]}
            live={[]}
            results={new Map(results)}
            artifacts={[]}
            onOpenArtifact={() => {}}
            newChat={undefined}
            {...(onBlockAction !== undefined ? { onBlockAction } : {})}
            {...(sentBlocks !== undefined ? { sentBlocks } : {})}
          />
        </TooltipProvider>
      </ToastProvider>,
    );
  }

  it("an accepted show_block call is drawn as its block, not as a tool card, and a click names the message and call", async () => {
    const onBlockAction = vi.fn(async () => true);
    const { container } = draw(msg({}, [showBlock("b1")]), [["b1", { text: "The block is shown.", isError: false }]], onBlockAction);
    fireEvent.click(await screen.findByRole("button", { name: "Summarise" }));
    expect(onBlockAction).toHaveBeenCalledWith("m1", "b1", { kind: "click" });
    expect(container.textContent).not.toContain("show_block");
  });

  it("a block the engine recorded as used shows Sent after a reload and cannot be clicked", async () => {
    const onBlockAction = vi.fn(async () => true);
    draw(msg({}, [showBlock("b1")]), [["b1", { text: "The block is shown.", isError: false }]], onBlockAction, [{ holder_id: "m1", call_id: "b1", values: {} }]);
    await screen.findByText("Sent");
    fireEvent.click(screen.getByRole("button", { name: "Summarise" }));
    expect(onBlockAction).not.toHaveBeenCalled();
  });

  it("a refused show_block call stays a tool card with its error, and draws no block", async () => {
    const { container } = draw(msg({}, [showBlock("b1")]), [["b1", { text: "The block was not shown.", isError: true }]]);
    await waitFor(() => expect(container.textContent).toContain("show_block"));
    expect(screen.queryByRole("button", { name: "Summarise" })).toBeNull();
  });

  it("an a2ui fence in the answer's text is only text", () => {
    const fence = "```a2ui\n" + JSON.stringify({ version: "1.0", createSurface: { components: [button] } }) + "\n```";
    draw(msg({ content: [{ type: "text", text: fence }] as StoredMessage["content"] }), []);
    expect(screen.queryByRole("button", { name: "Summarise" })).toBeNull();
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
