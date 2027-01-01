// Why an answer stopped (#1163). dn-agent keeps the note in the message's `error` as
//
//   stop:<code>?<name>=<value>&<name>=<value>|<English sentence>
//
// (`dn_agent::StopNote::stored`). This is the one reader of that format. The app writes the
// sentence in the person's language from the code and the values (`stopNoteText.ts`); English
// shows the stored sentence, so dn-agent stays the one place that writes it.

/** Every code a note can have, as `dn_agent::stop_note::CODES` lists them (a test of the app keeps the two equal). */
export const STOP_CODES = ["time_limit", "token_limit", "length", "repeated_call", "repeated_create", "model_failed", "tool_errors", "tool_refused"] as const;

/** Which messages a note can be on: a stop that keeps the answer is complete, one that ends it is an error. */
const ON_STATUS: Record<(typeof STOP_CODES)[number], "complete" | "error"> = {
  time_limit: "error",
  token_limit: "complete",
  length: "complete",
  repeated_call: "error",
  repeated_create: "error",
  model_failed: "error",
  tool_errors: "error",
  tool_refused: "error",
};

export type StopNote =
  | { code: "time_limit"; minutes: number }
  | { code: "token_limit"; limit: number }
  | { code: "length" }
  | { code: "repeated_call"; tool: string; times: number }
  | { code: "repeated_create"; tool: string; times: number }
  | { code: "model_failed"; tries: number }
  | { code: "tool_errors"; tries: number; tool: string }
  | { code: "tool_refused"; tries: number; tool: string; why: string };

export interface ParsedStop {
  /** The note, when the text is a stored one whose code and values are known and well formed. */
  note: StopNote | null;
  /** What to show when there is no `note` or no text for the person's language: the stored English
   *  sentence, or the whole value when it is plain text (an error from a provider, an older row). */
  text: string;
}

const PREFIX = "stop:";

/** A non-negative whole number, written as digits only. */
function whole(v: string | undefined): number | null {
  return v !== undefined && /^\d{1,15}$/.test(v) ? Number(v) : null;
}

/** Control characters, and the ones that change the direction text reads in. */
const UNSEEN = /[\p{Cc}\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/gu;
/** The longest name a note shows (characters), as `dn_agent::StopNote` cuts it. */
const NAME_CHARS = 64;

/**
 * A name that was percent-encoded, as it is shown: one line, no direction controls, cut short, not
 * empty. A bad escape makes the note malformed. The engine does the same before it stores a name;
 * a row from elsewhere is held to it again here.
 */
function name(v: string | undefined): string | null {
  if (v === undefined) return null;
  try {
    const s = [...decodeURIComponent(v).replace(UNSEEN, "")].slice(0, NAME_CHARS).join("");
    return s === "" ? null : s;
  } catch {
    return null;
  }
}

/** The longest reason a note shows (characters), as `dn_agent::StopNote` cuts it. */
const WHY_CHARS = 200;

/** A tool's reason as it is shown: its first line, held to the same rules as a name. */
function why(v: string | undefined): string | null {
  if (v === undefined) return null;
  try {
    const line = decodeURIComponent(v)
      .split("\n")
      .map((l) => l.replace(UNSEEN, "").trim())
      .find((l) => l !== "");
    if (line === undefined) return null;
    // Without its final full stop: the sentence adds its own, in every language.
    const reason = [...line].slice(0, WHY_CHARS).join("").trim().replace(/\.+$/, "").trimEnd();
    return reason === "" ? null : reason;
  } catch {
    return null;
  }
}

function noteOf(code: string, p: Map<string, string>): StopNote | null {
  switch (code) {
    case "length":
      return { code };
    case "time_limit": {
      const minutes = whole(p.get("minutes"));
      return minutes === null ? null : { code, minutes };
    }
    case "token_limit": {
      const limit = whole(p.get("limit"));
      return limit === null ? null : { code, limit };
    }
    case "repeated_call":
    case "repeated_create": {
      const tool = name(p.get("tool"));
      const times = whole(p.get("times"));
      return tool === null || times === null ? null : { code, tool, times };
    }
    case "model_failed": {
      const tries = whole(p.get("tries"));
      return tries === null ? null : { code, tries };
    }
    case "tool_errors": {
      const tries = whole(p.get("tries"));
      const tool = name(p.get("tool"));
      return tries === null || tool === null ? null : { code, tries, tool };
    }
    case "tool_refused": {
      const tries = whole(p.get("tries"));
      const tool = name(p.get("tool"));
      const reason = why(p.get("why"));
      return tries === null || tool === null || reason === null ? null : { code, tries, tool, why: reason };
    }
    default:
      return null;
  }
}

/**
 * Reads a message's `error`. Never throws: whatever it is, there is text to show. A note is only
 * read on the kind of message it can be on (`status`); the same text on another is shown as written.
 */
export function parseStop(error: string, status: "complete" | "error" | string): ParsedStop {
  if (!error.startsWith(PREFIX)) return { note: null, text: error };
  // The sentence is everything after the first `|`: values are percent-encoded, so none holds one.
  const bar = error.indexOf("|");
  if (bar < 0) return { note: null, text: error };
  const head = error.slice(PREFIX.length, bar);
  const text = error.slice(bar + 1);
  const query = head.indexOf("?");
  const code = query < 0 ? head : head.slice(0, query);
  const params = new Map<string, string>();
  if (query >= 0) {
    for (const pair of head.slice(query + 1).split("&")) {
      const eq = pair.indexOf("=");
      if (eq > 0) params.set(pair.slice(0, eq), pair.slice(eq + 1));
    }
  }
  const note = noteOf(code, params);
  return note !== null && ON_STATUS[note.code] === status ? { note, text } : { note: null, text: note === null ? text : error };
}
