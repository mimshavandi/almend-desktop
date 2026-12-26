// Message list state for the open conversation. Pure, so the streaming rules are unit
// tested without a webview. Channel events can arrive before the `send_message` reply
// that announces the assistant message; while a send is in flight those are buffered in
// `pending`. Events for messages of other (closed) conversations are dropped.

import type { ChatEvent, ChatSummary, Id, StoredMessage, ToolFailure, TurnStarted } from "../ipc/types";

/** A tool call seen on the stream (before the run's messages are stored). */
export interface LiveToolCall {
  call_id: string;
  name: string;
  arguments: unknown;
  status: "running" | "done" | "error";
  summary: string;
  /** Why it failed, once it has (see `ToolFailure`). */
  failure?: ToolFailure | undefined;
  /** It asked first because the chat had read outside content, and wasn't allowed. */
  afterRead?: boolean | undefined;
}

/**
 * What the stream has shown for the answer being written: when it started, when something
 * last arrived, and how much reasoning came through (the UI doesn't show it). The times
 * are the ones the actions carry (`at`, in ms).
 */
export interface RunActivity {
  id: Id;
  since: number;
  lastAt: number;
  /** Characters of reasoning received so far. */
  reasoning: number;
  /** The model whose weights are being loaded right now (its reference), or null. */
  loading: string | null;
  /** A tool call the model is writing that hasn't closed yet: its name and the size so far. */
  writing: { name: string; bytes: number } | null;
  /** The last thing that arrived was reasoning: the model is thinking, not writing the answer. */
  thinking: boolean;
  /** `since` is when the answer began; false for a chat opened mid-answer, where it is when it was opened. */
  startKnown: boolean;
}

/**
 * The text of the reasoning a model sent for one answer. Live only: it is kept in memory while
 * the chat is open and is never stored, sent or exported. Past `MAX_NOTES` characters the start
 * is dropped and `cut` says so.
 */
export interface Notes {
  text: string;
  cut: boolean;
}
export const MAX_NOTES = 100_000;
/** Notes may grow this far past `MAX_NOTES` before the start is cut off again. */
export const NOTES_SLACK = 20_000;

export interface ChatState {
  conversationId: Id | null;
  messages: StoredMessage[];
  /** Assistant message currently streaming, if any. */
  streamingId: Id | null;
  /** A send or regenerate is in flight; its events may arrive before the reply. */
  awaiting: boolean;
  pending: Record<Id, ChatEvent[]>;
  /** Live tool calls per assistant message id. */
  tools: Record<Id, LiveToolCall[]>;
  /** The running summary the model reads instead of the earlier messages (ADR-0020 §3). */
  summary: ChatSummary | null;
  /** The answer that is waiting while the earlier messages are summarised. */
  summarising: Id | null;
  /** The answer being written, for the progress line; null when none is. */
  activity: RunActivity | null;
  /** The reasoning text of answers seen in this window, by message id (live only, #1544). */
  notes: Record<Id, Notes>;
  /** How long answers seen finishing in this window took, in ms, by message id. */
  took: Record<Id, number>;
}

export type ChatAction =
  /** `at`: when the messages were read; an answer still streaming in them gets its progress line from then. */
  | { kind: "open"; conversationId: Id | null; messages: StoredMessage[]; summary?: ChatSummary | null; at?: number }
  /**
   * The saved messages, read again after answer `forId` ended (its tool calls and results are
   * stored by then). Shown only while that answer is still the last one and nothing newer has
   * started: the read is slow, and a Retry pressed meanwhile must not be replaced by it (#1562).
   */
  | { kind: "saved"; conversationId: Id; forId: Id; messages: StoredMessage[] }
  | { kind: "sending" }
  /** `edited`: the turn answers an edit of that message, which it replaces on screen with what followed it. */
  | { kind: "turn_started"; conversationId: Id; turn: TurnStarted; at: number; edited?: Id }
  /** Versions read again after an edit: each message's "n of m", by id. */
  | { kind: "versions"; conversationId: Id; messages: StoredMessage[] }
  | { kind: "event"; event: ChatEvent; at: number }
  | { kind: "turn_failed" };

export const initialChat: ChatState = {
  conversationId: null,
  messages: [],
  streamingId: null,
  awaiting: false,
  pending: {},
  tools: {},
  summary: null,
  summarising: null,
  activity: null,
  notes: {},
  took: {},
};

/**
 * The progress record after `ev` (arriving `at`). It is made when the turn starts and never
 * here: a chat opened while an answer is already streaming has no start time to show.
 */
/** The tool-call name the engine sends is checked again here before it is shown (as the engine does). */
const CALL_NAME = /^[A-Za-z0-9_.-]{1,64}$/;
/** Events after which no call is being written any more. */
const WRITING_ENDS: ReadonlySet<string> = new Set([
  "tool_call_started",
  "tool_call_finished",
  "text_delta",
  "reasoning_delta",
  "model_loaded",
  "summarising",
  "summarised",
]);
function writingCall(name: string, bytes: number): RunActivity["writing"] {
  return CALL_NAME.test(name) ? { name, bytes } : null;
}

function applyActivity(a: RunActivity, ev: ChatEvent, at: number): RunActivity | null {
  if (isTerminal(ev)) return null;
  return {
    ...a,
    lastAt: at,
    reasoning: ev.type === "reasoning_delta" ? a.reasoning + [...ev.text].length : a.reasoning,
    loading: ev.type === "model_loading" ? ev.model : ev.type === "model_loaded" ? null : a.loading,
    // A call is under way until it is complete or dropped, or the model moves on.
    writing: ev.type === "tool_call_progress" ? writingCall(ev.name, ev.bytes) : WRITING_ENDS.has(ev.type) ? null : a.writing,
    // Thinking lasts until the next thing that isn't reasoning.
    thinking: ev.type === "reasoning_delta",
  };
}

/** The notes and the time taken after `ev` (arriving `at`) for the answer it belongs to. */
function applyRecord(
  state: Pick<ChatState, "notes" | "took">,
  activity: RunActivity | null,
  ev: ChatEvent,
  at: number,
): Pick<ChatState, "notes" | "took"> {
  if (ev.type === "reasoning_delta") {
    // Notes first seen in a chat reopened mid-answer lack their start, and say so.
    const mine = activity !== null && activity.id === ev.message_id;
    const have = state.notes[ev.message_id] ?? { text: "", cut: mine && !activity.startKnown };
    // Reasoning of the next model step starts a new paragraph (anything but reasoning came between).
    const apart = have.text !== "" && mine && !activity.thinking ? "\n\n" : "";
    const joined = have.text + apart + ev.text;
    // Trimmed in steps, so a long run isn't copying 100,000 characters for every piece.
    const notes: Notes = joined.length > MAX_NOTES + NOTES_SLACK ? { text: tail(joined, MAX_NOTES), cut: true } : { text: joined, cut: have.cut };
    return { notes: { ...state.notes, [ev.message_id]: notes }, took: state.took };
  }
  if (isTerminal(ev) && activity !== null && activity.id === ev.message_id && activity.startKnown) {
    return { notes: state.notes, took: { ...state.took, [ev.message_id]: Math.max(0, at - activity.since) } };
  }
  return { notes: state.notes, took: state.took };
}

/** The last `n` code units of `s`, never starting between the halves of a surrogate pair. */
function tail(s: string, n: number): string {
  let from = s.length - n;
  const c = s.charCodeAt(from);
  if (c >= 0xdc00 && c <= 0xdfff) from += 1;
  return s.slice(from);
}

function applyEvent(m: StoredMessage, ev: ChatEvent): StoredMessage {
  switch (ev.type) {
    case "text_delta": {
      const first = m.content[0];
      const have = first?.type === "text" ? first.text : "";
      // Already have this chunk (the message was loaded mid-stream): skip it.
      if (have.length >= ev.offset + ev.text.length) return m;
      const text = have.slice(0, ev.offset) + ev.text;
      return { ...m, content: [{ type: "text", text }, ...m.content.slice(1)] };
    }
    case "reasoning_delta":
    case "tool_call_progress":
    case "tool_call_started":
    case "tool_call_finished":
      return m;
    case "done":
      return {
        ...m,
        status: ev.finish_reason === "cancelled" ? "cancelled" : "complete",
        finish_reason: ev.finish_reason,
      };
    case "error":
      return { ...m, status: "error", finish_reason: "error", error: ev.message };
    case "model_loading":
    case "model_loaded":
    case "artifact_changed":
    case "summarising":
    case "summarised":
    case "summary_cleared":
      return m;
  }
}

/** The summary and summarising state after `ev`. */
function applySummary(state: ChatState, ev: ChatEvent): Pick<ChatState, "summary" | "summarising"> {
  switch (ev.type) {
    case "summarising":
      return { summary: state.summary, summarising: ev.message_id };
    case "summarised":
      return { summary: { first_verbatim: ev.first_verbatim, text: ev.summary }, summarising: null };
    case "summary_cleared":
      return { summary: null, summarising: state.summarising };
    case "done":
    case "error":
      return { summary: state.summary, summarising: null };
    default:
      return { summary: state.summary, summarising: state.summarising };
  }
}

function applyTools(tools: Record<Id, LiveToolCall[]>, ev: ChatEvent): Record<Id, LiveToolCall[]> {
  if (ev.type === "tool_call_started") {
    const list = tools[ev.message_id] ?? [];
    const call: LiveToolCall = {
      call_id: ev.call_id,
      name: ev.name,
      arguments: ev.arguments,
      status: "running",
      summary: "",
    };
    return { ...tools, [ev.message_id]: [...list, call] };
  }
  if (ev.type === "tool_call_finished") {
    const list = (tools[ev.message_id] ?? []).map((c) =>
      c.call_id === ev.call_id
        ? {
            ...c,
            status: ev.is_error ? ("error" as const) : ("done" as const),
            summary: ev.summary,
            failure: ev.is_error ? (ev.failure ?? "failed") : undefined,
            afterRead: ev.after_read === true,
          }
        : c,
    );
    return { ...tools, [ev.message_id]: list };
  }
  return tools;
}

function isTerminal(ev: ChatEvent): boolean {
  return ev.type === "done" || ev.type === "error";
}

/** What was seen live, kept for the messages that are still in the chat. */
function keepRecord(state: Pick<ChatState, "notes" | "took">, messages: StoredMessage[]): Pick<ChatState, "notes" | "took"> {
  const ids = new Set(messages.map((m) => m.id));
  const keep = <T,>(from: Record<Id, T>): Record<Id, T> =>
    Object.fromEntries(Object.entries(from).filter(([id]) => ids.has(id)));
  return { notes: keep(state.notes), took: keep(state.took) };
}

export function chatReducer(state: ChatState, action: ChatAction): ChatState {
  switch (action.kind) {
    case "open": {
      const streaming = action.messages.find((m) => m.status === "streaming");
      return {
        conversationId: action.conversationId,
        messages: action.messages,
        streamingId: streaming?.id ?? null,
        awaiting: false,
        pending: {},
        tools: {},
        summary: action.summary ?? null,
        summarising: null,
        // Reading the same chat again keeps what was seen live; another chat starts empty.
        ...(action.conversationId === state.conversationId ? keepRecord(state, action.messages) : { notes: {}, took: {} }),
        // A chat reopened mid-answer counts from now: what came before isn't known.
        activity:
          streaming !== undefined && action.at !== undefined
            ? { id: streaming.id, since: action.at, lastAt: action.at, reasoning: 0, loading: null, writing: null, thinking: false, startKnown: false }
            : null,
      };
    }
    case "saved": {
      const last = state.messages[state.messages.length - 1];
      const current =
        state.conversationId === action.conversationId &&
        !state.awaiting &&
        state.streamingId === null &&
        last?.id === action.forId;
      return current ? chatReducer(state, { kind: "open", conversationId: action.conversationId, messages: action.messages }) : state;
    }
    case "sending":
      return { ...state, awaiting: true };
    case "turn_started": {
      if (action.conversationId !== state.conversationId) return state.awaiting ? { ...state, awaiting: false } : state;
      const { user_message, assistant_message } = action.turn;
      // Regenerate shows its new answer in place of the one after the last user message (with
      // versions on, the old one stays behind the arrows); an edit, the edited message and
      // everything after it (kept behind the arrows with versions on).
      let base = state.messages;
      const editedAt = action.edited === undefined ? -1 : base.findIndex((m) => m.id === action.edited);
      if (editedAt !== -1 && user_message !== null) {
        base = [...base.slice(0, editedAt), user_message];
      } else if (user_message === null) {
        const lastUser = base.map((m) => m.role).lastIndexOf("user");
        base = base.slice(0, lastUser + 1);
      } else {
        base = [...base, user_message];
      }
      let assistant = assistant_message;
      const buffered = state.pending[assistant.id] ?? [];
      let tools = state.tools;
      let sum: Pick<ChatState, "summary" | "summarising"> = state;
      let activity: RunActivity | null = { id: assistant.id, since: action.at, lastAt: action.at, reasoning: 0, loading: null, writing: null, thinking: false, startKnown: true };
      let record: Pick<ChatState, "notes" | "took"> = state;
      for (const ev of buffered) {
        assistant = applyEvent(assistant, ev);
        tools = applyTools(tools, ev);
        sum = applySummary({ ...state, ...sum }, ev);
        record = applyRecord(record, activity, ev, action.at);
        activity = activity === null ? null : applyActivity(activity, ev, action.at);
      }
      const { [assistant.id]: _drop, ...pending } = state.pending;
      const messages = [...base, assistant];
      // What a regenerated or edited-away answer wrote is gone with it.
      const kept = keepRecord(record, messages);
      return {
        ...state,
        messages,
        streamingId: buffered.some(isTerminal) ? null : assistant.id,
        awaiting: false,
        pending,
        tools,
        summary: sum.summary,
        summarising: sum.summarising,
        activity,
        notes: kept.notes,
        took: kept.took,
      };
    }
    case "event": {
      const ev = action.event;
      const idx = state.messages.findIndex((m) => m.id === ev.message_id);
      if (idx === -1) {
        if (!state.awaiting) return state;
        const list = state.pending[ev.message_id] ?? [];
        return { ...state, pending: { ...state.pending, [ev.message_id]: [...list, ev] } };
      }
      const messages = state.messages.slice();
      const current = messages[idx];
      if (current === undefined) return state;
      messages[idx] = applyEvent(current, ev);
      const streamingId =
        isTerminal(ev) && state.streamingId === ev.message_id ? null : state.streamingId;
      return {
        ...state,
        messages,
        streamingId,
        tools: applyTools(state.tools, ev),
        ...applySummary(state, ev),
        ...applyRecord(state, state.activity, ev, action.at),
        activity:
          state.activity !== null && state.activity.id === ev.message_id
            ? applyActivity(state.activity, ev, action.at)
            : state.activity,
      };
    }
    case "turn_failed":
      return { ...state, streamingId: null, awaiting: false, pending: {}, summarising: null, activity: null };
    case "versions": {
      if (action.conversationId !== state.conversationId) return state;
      const byId = new Map(action.messages.map((m) => [m.id, m.versions]));
      const messages = state.messages.map((m) => {
        if (!byId.has(m.id)) return m;
        const v = byId.get(m.id);
        if (v === undefined) {
          const { versions: _drop, ...rest } = m;
          return rest;
        }
        return { ...m, versions: v };
      });
      return { ...state, messages };
    }
  }
}

/** Regenerate is offered on the last message when it is a finished assistant answer. */
export function canRegenerate(state: ChatState): boolean {
  const last = state.messages[state.messages.length - 1];
  return state.streamingId === null && !state.awaiting && last !== undefined && last.role === "assistant";
}
