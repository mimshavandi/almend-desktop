import { beforeEach, describe, expect, it } from "vitest";
import { toolFailureOf, type ChatEvent, type StoredMessage } from "../ipc/types";
import { canRegenerate, chatReducer, initialChat, type ChatState } from "./chat";

function msg(id: string, role: StoredMessage["role"], text: string, status: StoredMessage["status"] = "complete"): StoredMessage {
  return {
    id,
    conversation_id: "c1",
    role,
    content: text === "" ? [] : [{ type: "text", text }],
    tool_calls: [],
    tool_call_id: null,
    model: null,
    status,
    finish_reason: null,
    error: null,
    created_at: 0,
    updated_at: 0,
  };
}

const opened: ChatState = chatReducer(initialChat, { kind: "open", conversationId: "c1", messages: [] });
let off = 0;
const delta = (text: string, id = "a1", offset?: number): ChatEvent => {
  const ev: ChatEvent = { type: "text_delta", message_id: id, offset: offset ?? off, text };
  off = (offset ?? off) + text.length;
  return ev;
};
const done = (id = "a1"): ChatEvent => ({
  type: "done",
  message_id: id,
  finish_reason: "stop",
  usage: { input_tokens: 1, output_tokens: 2, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0 },
});

describe("chatReducer", () => {
  beforeEach(() => {
    off = 0;
  });

  it("appends deltas to the streaming message and ends on done", () => {
    let s = chatReducer(opened, {
      kind: "turn_started",
      at: 0,
      conversationId: "c1",
      turn: { user_message: msg("u1", "user", "hi"), assistant_message: msg("a1", "assistant", "", "streaming"), title: "hi", skill: null, grants_reset: false },
    });
    expect(s.streamingId).toBe("a1");
    expect(canRegenerate(s)).toBe(false);
    s = chatReducer(s, { kind: "event", event: delta("Hel"), at: 0 });
    s = chatReducer(s, { kind: "event", event: delta("lo"), at: 0 });
    expect(s.messages[1]?.content).toEqual([{ type: "text", text: "Hello" }]);
    s = chatReducer(s, { kind: "event", event: done(), at: 0 });
    expect(s.streamingId).toBeNull();
    expect(s.messages[1]?.status).toBe("complete");
    expect(canRegenerate(s)).toBe(true);
  });

  it("buffers events that arrive before the turn is announced", () => {
    let s = chatReducer(opened, { kind: "sending" });
    s = chatReducer(s, { kind: "event", event: delta("early "), at: 0 });
    s = chatReducer(s, { kind: "event", event: delta("bird"), at: 0 });
    expect(s.pending["a1"]).toHaveLength(2);
    s = chatReducer(s, {
      kind: "turn_started",
      at: 0,
      conversationId: "c1",
      turn: { user_message: msg("u1", "user", "x"), assistant_message: msg("a1", "assistant", "", "streaming"), title: null, skill: null, grants_reset: false },
    });
    expect(s.pending).toEqual({});
    expect(s.messages[1]?.content).toEqual([{ type: "text", text: "early bird" }]);
    expect(s.streamingId).toBe("a1");
  });

  it("a finished buffered stream is not left streaming", () => {
    let s = chatReducer(opened, { kind: "sending" });
    s = chatReducer(s, { kind: "event", event: delta("all"), at: 0 });
    s = chatReducer(s, { kind: "event", event: done(), at: 0 });
    s = chatReducer(s, {
      kind: "turn_started",
      at: 0,
      conversationId: "c1",
      turn: { user_message: msg("u1", "user", "x"), assistant_message: msg("a1", "assistant", "", "streaming"), title: null, skill: null, grants_reset: false },
    });
    expect(s.streamingId).toBeNull();
    expect(s.messages[1]?.status).toBe("complete");
  });

  it("regenerate replaces the answer after the last user message", () => {
    let s = chatReducer(initialChat, {
      kind: "open",
      conversationId: "c1",
      messages: [msg("u1", "user", "q"), msg("a1", "assistant", "old")],
    });
    s = chatReducer(s, {
      kind: "turn_started",
      at: 0,
      conversationId: "c1",
      turn: { user_message: null, assistant_message: msg("a2", "assistant", "", "streaming"), title: null, skill: null, grants_reset: false },
    });
    expect(s.messages.map((m) => m.id)).toEqual(["u1", "a2"]);
  });

  it("an edit replaces the edited message and what followed it, and takes its versions later", () => {
    let s = chatReducer(initialChat, {
      kind: "open",
      conversationId: "c1",
      messages: [msg("u1", "user", "q"), msg("a1", "assistant", "x"), msg("u2", "user", "q2"), msg("a2", "assistant", "y")],
    });
    s = chatReducer(s, {
      kind: "turn_started",
      at: 0,
      conversationId: "c1",
      edited: "u1",
      turn: { user_message: msg("u3", "user", "q again"), assistant_message: msg("a3", "assistant", "", "streaming"), title: null, skill: null, grants_reset: false },
    });
    expect(s.messages.map((m) => m.id)).toEqual(["u3", "a3"]);
    const v = { index: 2, count: 2, previous: "u1", next: null };
    s = chatReducer(s, { kind: "versions", conversationId: "c1", messages: [{ ...msg("u3", "user", "q again"), versions: v }, msg("a3", "assistant", "")] });
    expect(s.messages[0]?.versions).toEqual(v);
    expect(s.messages[1]?.content).toEqual([]);
    expect(s.streamingId).toBe("a3");
  });

  it("marks stopped and failed answers", () => {
    let s = chatReducer(initialChat, {
      kind: "open",
      conversationId: "c1",
      messages: [msg("u1", "user", "q"), msg("a1", "assistant", "part", "streaming"), msg("a2", "assistant", "", "streaming")],
    });
    expect(s.streamingId).toBe("a1");
    s = chatReducer(s, {
      kind: "event",
      event: { type: "done", message_id: "a1", finish_reason: "cancelled", usage: { input_tokens: 0, output_tokens: 0, cached_input_tokens: 0, cache_write_tokens: 0, draft_tokens: 0, draft_accepted_tokens: 0, reasoning_tokens: 0 } },
      at: 0,
    });
    expect(s.messages[1]?.status).toBe("cancelled");
    s = chatReducer(s, { kind: "event", event: { type: "error", message_id: "a2", message: "boom", recovery: [] }, at: 0 });
    expect(s.messages[2]?.status).toBe("error");
    expect(s.messages[2]?.error).toBe("boom");
  });

  it("ignores a turn for another conversation", () => {
    const s = chatReducer(opened, {
      kind: "turn_started",
      at: 0,
      conversationId: "other",
      turn: { user_message: msg("u1", "user", "x"), assistant_message: msg("a1", "assistant", ""), title: null, skill: null, grants_reset: false },
    });
    expect(s).toBe(opened);
  });

  it("drops events for messages of closed conversations", () => {
    const s = chatReducer(opened, { kind: "event", event: delta("stray", "other"), at: 0 });
    expect(s).toBe(opened);
  });

  it("skips chunks it already has after reopening mid-stream", () => {
    let s = chatReducer(initialChat, {
      kind: "open",
      conversationId: "c1",
      messages: [msg("u1", "user", "q"), msg("a1", "assistant", "Hello wor", "streaming")],
    });
    s = chatReducer(s, { kind: "event", event: delta("Hello ", "a1", 0), at: 0 });
    s = chatReducer(s, { kind: "event", event: delta("wor", "a1", 6), at: 0 });
    s = chatReducer(s, { kind: "event", event: delta("ld", "a1", 9), at: 0 });
    expect(s.messages[1]?.content).toEqual([{ type: "text", text: "Hello world" }]);
  });

  describe("activity", () => {
    const reasoning = (text: string, id = "a1"): ChatEvent => ({ type: "reasoning_delta", message_id: id, text });
    const started = (at: number): ChatState =>
      chatReducer(opened, {
        kind: "turn_started",
        at,
        conversationId: "c1",
        turn: {
          user_message: msg("u1", "user", "q"),
          assistant_message: msg("a1", "assistant", "", "streaming"),
          title: "t",
          skill: null,
          grants_reset: false,
        },
      });

    it("starts when the turn does, counts reasoning, and notes when anything last arrived", () => {
      let s = started(1000);
      expect(s.activity).toEqual({ id: "a1", since: 1000, lastAt: 1000, reasoning: 0, tool: null });
      s = chatReducer(s, { kind: "event", event: reasoning("abcd"), at: 3000 });
      s = chatReducer(s, { kind: "event", event: reasoning("ef"), at: 4000 });
      expect(s.activity).toEqual({ id: "a1", since: 1000, lastAt: 4000, reasoning: 6, tool: null });
      s = chatReducer(s, { kind: "event", event: delta("Hi", "a1", 0), at: 9000 });
      expect(s.activity).toEqual({ id: "a1", since: 1000, lastAt: 9000, reasoning: 6, tool: null });
    });

    it("follows the tool call being written, and lets go of it when the call starts", () => {
      const progress = (name: string, bytes: number, id = "a1"): ChatEvent => ({ type: "tool_call_progress", message_id: id, name, bytes });
      let s = started(1000);
      s = chatReducer(s, { kind: "event", event: progress("artifact_create", 4096), at: 2000 });
      expect(s.activity).toEqual({ id: "a1", since: 1000, lastAt: 2000, reasoning: 0, tool: { name: "artifact_create", bytes: 4096 } });
      s = chatReducer(s, { kind: "event", event: progress("artifact_create", 9000), at: 3000 });
      expect(s.activity?.tool).toEqual({ name: "artifact_create", bytes: 9000 });
      s = chatReducer(s, { kind: "event", event: reasoning("x"), at: 3500 });
      expect(s.activity?.tool).toEqual({ name: "artifact_create", bytes: 9000 });
      s = chatReducer(s, {
        kind: "event",
        event: { type: "tool_call_started", message_id: "a1", call_id: "c1", name: "artifact_create", arguments: {} },
        at: 4000,
      });
      expect(s.activity?.tool).toBeNull();
      expect(s.activity?.lastAt).toBe(4000);
    });

    it("takes a call's size as a sign of life only when it grows", () => {
      const progress = (bytes: number): ChatEvent => ({ type: "tool_call_progress", message_id: "a1", name: "artifact_create", bytes });
      let s = chatReducer(started(1000), { kind: "event", event: progress(4096), at: 2000 });
      s = chatReducer(s, { kind: "event", event: progress(4096), at: 9000 });
      s = chatReducer(s, { kind: "event", event: progress(100), at: 9500 });
      expect(s.activity?.lastAt).toBe(2000);
      expect(s.activity?.tool).toEqual({ name: "artifact_create", bytes: 4096 });
      s = chatReducer(s, { kind: "event", event: progress(8192), at: 12_000 });
      expect(s.activity?.lastAt).toBe(12_000);
      // Another call's name is a new call, whatever its size.
      const other: ChatEvent = { type: "tool_call_progress", message_id: "a1", name: "other", bytes: 10 };
      s = chatReducer(s, { kind: "event", event: other, at: 13_000 });
      expect(s.activity?.tool).toEqual({ name: "other", bytes: 10 });
    });

    it("lets go of the call line when the answer ends, fails, the turn fails or another chat opens", () => {
      const writing = (): ChatState =>
        chatReducer(started(1000), {
          kind: "event",
          event: { type: "tool_call_progress", message_id: "a1", name: "artifact_create", bytes: 4096 },
          at: 2000,
        });
      expect(writing().activity?.tool).not.toBeNull();
      expect(chatReducer(writing(), { kind: "event", event: done(), at: 3000 }).activity).toBeNull();
      expect(
        chatReducer(writing(), { kind: "event", event: { type: "error", message_id: "a1", message: "boom", recovery: [] }, at: 3000 }).activity,
      ).toBeNull();
      expect(chatReducer(writing(), { kind: "turn_failed" }).activity).toBeNull();
      expect(chatReducer(writing(), { kind: "open", conversationId: "c2", messages: [] }).activity).toBeNull();
    });

    it("ends with the answer, and when the turn fails", () => {
      const s = chatReducer(started(1000), { kind: "event", event: done(), at: 2000 });
      expect(s.activity).toBeNull();
      expect(chatReducer(started(1000), { kind: "turn_failed" }).activity).toBeNull();
    });

    it("shows nothing for a chat opened while its answer is already streaming, however long it goes on", () => {
      let s = chatReducer(opened, {
        kind: "open",
        conversationId: "c1",
        messages: [msg("u1", "user", "q"), msg("a1", "assistant", "", "streaming")],
      });
      expect(s.streamingId).toBe("a1");
      s = chatReducer(s, { kind: "event", event: reasoning("abc"), at: 5000 });
      expect(s.activity).toBeNull();
    });

    it("starts afresh for a regenerated answer, and leaves another answer's events out of it", () => {
      let s = started(1000);
      s = chatReducer(s, { kind: "event", event: reasoning("abc"), at: 2000 });
      s = chatReducer(s, { kind: "event", event: done(), at: 3000 });
      s = chatReducer(s, {
        kind: "turn_started",
        at: 9000,
        conversationId: "c1",
        turn: { user_message: null, assistant_message: msg("a2", "assistant", "", "streaming"), title: "t", skill: null, grants_reset: false },
      });
      expect(s.activity).toEqual({ id: "a2", since: 9000, lastAt: 9000, reasoning: 0, tool: null });
      s = chatReducer(s, { kind: "event", event: reasoning("zzzz", "a1"), at: 9500 });
      expect(s.activity).toEqual({ id: "a2", since: 9000, lastAt: 9000, reasoning: 0, tool: null });
    });

    it("counts characters, not UTF-16 units", () => {
      const s = chatReducer(started(0), { kind: "event", event: reasoning("a😀b"), at: 1 });
      expect(s.activity?.reasoning).toBe(3);
    });

    it("counts events that arrived before the turn's reply", () => {
      let s = chatReducer(opened, { kind: "sending" });
      s = chatReducer(s, { kind: "event", event: reasoning("abc"), at: 500 });
      s = chatReducer(s, {
        kind: "turn_started",
        at: 1000,
        conversationId: "c1",
        turn: {
          user_message: msg("u1", "user", "q"),
          assistant_message: msg("a1", "assistant", "", "streaming"),
          title: "t",
          skill: null,
          grants_reset: false,
        },
      });
      expect(s.activity?.reasoning).toBe(3);
    });
  });
});

describe("why a tool call failed", () => {
  it("keeps the reason a finished call sends, and reads one an older app leaves out as failed", () => {
    const start = (call_id: string): ChatEvent => ({ type: "tool_call_started", message_id: "m1", call_id, name: "t", arguments: {} });
    let s: ChatState = chatReducer(initialChat, { kind: "open", conversationId: "c1", messages: [msg("m1", "assistant", "", "streaming")] });
    for (const id of ["a", "b", "c"]) s = chatReducer(s, { kind: "event", event: start(id), at: 0 });
    s = chatReducer(s, { kind: "event", event: { type: "tool_call_finished", message_id: "m1", call_id: "a", is_error: true, failure: "declined", summary: "" }, at: 0 });
    s = chatReducer(s, { kind: "event", event: { type: "tool_call_finished", message_id: "m1", call_id: "b", is_error: true, summary: "" }, at: 0 });
    s = chatReducer(s, { kind: "event", event: { type: "tool_call_finished", message_id: "m1", call_id: "c", is_error: false, summary: "" }, at: 0 });
    expect(s.tools.m1?.map((c) => c.failure)).toEqual(["declined", "failed", undefined]);
  });

  it("reads only the prefixed codes from a stored row; free text or nothing is failed", () => {
    expect(toolFailureOf("tool_failure:declined")).toBe("declined");
    expect(toolFailureOf("tool_failure:refused")).toBe("refused");
    expect(toolFailureOf("tool_failure:unreachable")).toBe("unreachable");
    expect(toolFailureOf("tool_failure:failed")).toBe("failed");
    expect(toolFailureOf("declined")).toBe("failed");
    expect(toolFailureOf("tool_failure:something_new")).toBe("failed");
    expect(toolFailureOf(null)).toBe("failed");
  });
});
