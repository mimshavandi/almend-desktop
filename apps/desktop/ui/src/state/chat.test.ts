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

  describe("saved messages read after an answer (#1562)", () => {
    const shown = (...ms: StoredMessage[]): ChatState => chatReducer(opened, { kind: "open", conversationId: "c1", messages: ms });
    const saved = (forId: string, ...messages: StoredMessage[]) =>
      ({ kind: "saved", conversationId: "c1", forId, messages }) as const;

    it("replaces what is shown while that answer is still the last and nothing is running", () => {
      const s = chatReducer(shown(msg("u1", "user", "hi"), msg("a1", "assistant", "He")), saved("a1", msg("u1", "user", "hi"), msg("a1", "assistant", "Hello")));
      expect(s.messages.map((m) => m.id)).toEqual(["u1", "a1"]);
      expect(JSON.stringify(s.messages[1]?.content)).toContain("Hello");
    });

    it("shows the tool rows stored after the answer, though the live list ends at the answer", () => {
      const tool = msg("t1", "tool", "result");
      const later = msg("a2", "assistant", "Done");
      const s = chatReducer(shown(msg("u1", "user", "hi"), msg("a1", "assistant", "Working")), saved("a1", msg("u1", "user", "hi"), msg("a1", "assistant", "Working"), tool, later));
      expect(s.messages.map((m) => m.id)).toEqual(["u1", "a1", "t1", "a2"]);
    });

    it("is dropped while an answer is streaming, even with no turn starting", () => {
      const base = shown(msg("u1", "user", "hi"), msg("a1", "assistant", "x", "streaming"));
      expect(base.streamingId).toBe("a1");
      expect(chatReducer(base, saved("a1", msg("u1", "user", "hi"), msg("a1", "assistant", "y")))).toBe(base);
    });

    it("is dropped when a retry has started since: the old read doesn't wipe the new answer", () => {
      let s = shown(msg("u1", "user", "hi"), msg("a1", "assistant", "failed", "error"));
      s = chatReducer(s, { kind: "sending" });
      s = chatReducer(s, {
        kind: "turn_started",
        conversationId: "c1",
        turn: { user_message: null, assistant_message: msg("a2", "assistant", "", "streaming"), title: null, skill: null, grants_reset: false },
        at: 10,
      } as never);
      s = chatReducer(s, { kind: "event", event: { type: "model_loading", message_id: "a2", model: "local:m" }, at: 11 });
      const after = chatReducer(s, saved("a1", msg("u1", "user", "hi"), msg("a1", "assistant", "failed", "error")));
      expect(after).toBe(s);
      expect(after.streamingId).toBe("a2");
      expect(after.activity?.loading).toBe("local:m");
    });

    it("is dropped while a turn is starting, for another chat, or for an answer no longer last", () => {
      const base = shown(msg("u1", "user", "hi"), msg("a1", "assistant", "x"));
      const reply = [msg("u1", "user", "hi"), msg("a1", "assistant", "y")];
      expect(chatReducer({ ...base, awaiting: true }, saved("a1", ...reply))).toEqual({ ...base, awaiting: true });
      expect(chatReducer(base, { kind: "saved", conversationId: "c2", forId: "a1", messages: reply })).toBe(base);
      expect(chatReducer(base, saved("a0", ...reply))).toBe(base);
    });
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
      expect(s.activity).toEqual({ id: "a1", since: 1000, lastAt: 1000, reasoning: 0, loading: null, writing: null });
      s = chatReducer(s, { kind: "event", event: reasoning("abcd"), at: 3000 });
      s = chatReducer(s, { kind: "event", event: reasoning("ef"), at: 4000 });
      expect(s.activity).toEqual({ id: "a1", since: 1000, lastAt: 4000, reasoning: 6, loading: null, writing: null });
      s = chatReducer(s, { kind: "event", event: delta("Hi", "a1", 0), at: 9000 });
      expect(s.activity).toEqual({ id: "a1", since: 1000, lastAt: 9000, reasoning: 6, loading: null, writing: null });
    });

    it("notes a tool call being written until it is complete or words arrive again (#1541)", () => {
      let s = started(1000);
      s = chatReducer(s, { kind: "event", event: delta("Here it is:", "a1", 0), at: 2000 });
      s = chatReducer(s, { kind: "event", event: { type: "tool_call_progress", message_id: "a1", name: "artifact_update", bytes: 2048 }, at: 5000 });
      expect(s.activity).toMatchObject({ lastAt: 5000, writing: { name: "artifact_update", bytes: 2048 } });
      s = chatReducer(s, { kind: "event", event: { type: "tool_call_progress", message_id: "a1", name: "artifact_update", bytes: 4096 }, at: 7000 });
      expect(s.activity?.writing).toEqual({ name: "artifact_update", bytes: 4096 });
      s = chatReducer(s, {
        kind: "event",
        event: { type: "tool_call_started", message_id: "a1", call_id: "c1", name: "artifact_update", arguments: {} },
        at: 9000,
      });
      expect(s.activity?.writing).toBeNull();
    });

    it("a call that is dropped before it starts leaves no stale note (#1541)", () => {
      const progress = (at: number): [ChatEvent, number] => [
        { type: "tool_call_progress", message_id: "a1", name: "artifact_update", bytes: 512 },
        at,
      ];
      for (const end of [
        { type: "tool_call_finished", message_id: "a1", call_id: "c1", is_error: true, summary: "" },
        { type: "model_loaded", message_id: "a1" },
        { type: "summarising", message_id: "a1" },
        { type: "summarised", message_id: "a1", summary: "s", first_verbatim: "m1" },
      ] as unknown as ChatEvent[]) {
        let s = started(1000);
        const [ev, at] = progress(2000);
        s = chatReducer(s, { kind: "event", event: ev, at });
        expect(s.activity?.writing).not.toBeNull();
        s = chatReducer(s, { kind: "event", event: end, at: 3000 });
        expect(s.activity?.writing, end.type).toBeNull();
      }
    });

    it("shows only a call name the engine's own rule allows, and ends with the answer however it ends", () => {
      let s = started(1000);
      s = chatReducer(s, {
        kind: "event",
        event: { type: "tool_call_progress", message_id: "a1", name: "x".repeat(65), bytes: 9 },
        at: 2000,
      });
      expect(s.activity?.writing).toBeNull();
      s = chatReducer(s, {
        kind: "event",
        event: { type: "tool_call_progress", message_id: "a1", name: "<b>no</b>", bytes: 9 },
        at: 2500,
      });
      expect(s.activity?.writing).toBeNull();
      for (const end of [
        { type: "done", message_id: "a1", finish_reason: "stop", usage: {} },
        { type: "done", message_id: "a1", finish_reason: "cancelled", usage: {} },
        { type: "error", message_id: "a1", message: "x" },
      ] as unknown as ChatEvent[]) {
        let t = started(1000);
        t = chatReducer(t, { kind: "event", event: { type: "tool_call_progress", message_id: "a1", name: "ok_name", bytes: 9 }, at: 2000 });
        expect(t.activity?.writing).toEqual({ name: "ok_name", bytes: 9 });
        t = chatReducer(t, { kind: "event", event: end, at: 3000 });
        expect(t.activity, end.type).toBeNull();
      }
    });

    it("a chat reopened while an answer streams counts from then, so the line comes back (#1541)", () => {
      const streaming = { id: "a9", status: "streaming" } as unknown as StoredMessage;
      const s = chatReducer(initialChat, { kind: "open", conversationId: "c1", messages: [streaming], at: 5000 });
      expect(s.streamingId).toBe("a9");
      expect(s.activity).toEqual({ id: "a9", since: 5000, lastAt: 5000, reasoning: 0, loading: null, writing: null });
      // Nothing is streaming, or no time was given: no activity.
      const idle = chatReducer(initialChat, { kind: "open", conversationId: "c1", messages: [{ id: "a1", status: "complete" } as unknown as StoredMessage], at: 5000 });
      expect(idle.activity).toBeNull();
    });

    it("words arriving again end a call that was being written (#1541)", () => {
      let s = started(1000);
      s = chatReducer(s, { kind: "event", event: { type: "tool_call_progress", message_id: "a1", name: "x", bytes: 300 }, at: 2000 });
      expect(s.activity?.writing).not.toBeNull();
      s = chatReducer(s, { kind: "event", event: delta("More words", "a1", 0), at: 3000 });
      expect(s.activity?.writing).toBeNull();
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
      expect(s.activity).toEqual({ id: "a2", since: 9000, lastAt: 9000, reasoning: 0, loading: null, writing: null });
      s = chatReducer(s, { kind: "event", event: reasoning("zzzz", "a1"), at: 9500 });
      expect(s.activity).toEqual({ id: "a2", since: 9000, lastAt: 9000, reasoning: 0, loading: null, writing: null });
    });

    it("says which model is loading until it is loaded, even when the event came before the turn's reply", () => {
      let s = started(1000);
      s = chatReducer(s, { kind: "event", event: { type: "model_loading", message_id: "a1", model: "local:big" }, at: 2000 });
      expect(s.activity?.loading).toBe("local:big");
      s = chatReducer(s, { kind: "event", event: { type: "model_loaded", message_id: "a1" }, at: 9000 });
      expect(s.activity).toEqual({ id: "a1", since: 1000, lastAt: 9000, reasoning: 0, loading: null, writing: null });
      // The same events, buffered while the send was in flight.
      let b = chatReducer(opened, { kind: "sending" });
      b = chatReducer(b, { kind: "event", event: { type: "model_loading", message_id: "a1", model: "local:big" }, at: 1500 });
      b = chatReducer(b, {
        kind: "turn_started",
        at: 2000,
        conversationId: "c1",
        turn: { user_message: msg("u1", "user", "q"), assistant_message: msg("a1", "assistant", "", "streaming"), title: "t", skill: null, grants_reset: false },
      });
      expect(b.activity?.loading).toBe("local:big");
    });

    it("a load that fails or is stopped ends with error or done and no model_loaded; nothing keeps saying Loading", () => {
      for (const end of [
        { type: "error", message_id: "a1", message: "couldn't be loaded", recovery: [] } as ChatEvent,
        done(),
      ]) {
        let s = started(1000);
        s = chatReducer(s, { kind: "event", event: { type: "model_loading", message_id: "a1", model: "local:big" }, at: 2000 });
        expect(s.activity?.loading).toBe("local:big");
        s = chatReducer(s, { kind: "event", event: end, at: 3000 });
        expect(s.activity).toBeNull();
        expect(s.streamingId).toBeNull();
      }
    });

    it("offers no retry while a send or retry is still starting", () => {
      const done1 = chatReducer(started(1000), { kind: "event", event: done(), at: 2000 });
      expect(canRegenerate(done1)).toBe(true);
      expect(canRegenerate(chatReducer(done1, { kind: "sending" }))).toBe(false);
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
