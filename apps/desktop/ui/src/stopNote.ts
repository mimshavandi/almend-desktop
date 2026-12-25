// Why an answer stopped (#1163). dn-agent keeps the note in the message's `error` as
//
//   stop:<code>?<name>=<value>&<name>=<value>|<English sentence>
//
// (`dn_agent::StopNote::stored`). This is the one reader of that format. The app writes the
// sentence in the person's language from the code and the values (`stopNoteText.ts`); English
// shows the stored sentence, so dn-agent stays the one place that writes it.

export type StopNote =
  | { code: "time_limit"; minutes: number }
  | { code: "token_limit"; limit: number }
  | { code: "length" }
  | { code: "repeated_call"; tool: string; times: number }
  | { code: "repeated_create"; tool: string; times: number }
  | { code: "model_failed"; tries: number }
  | { code: "tool_errors"; tries: number; tool: string };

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

/** A name that was percent-encoded: any text, not empty. A bad escape makes the note malformed. */
function name(v: string | undefined): string | null {
  if (v === undefined) return null;
  try {
    const s = decodeURIComponent(v);
    return s === "" ? null : s;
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
    default:
      return null;
  }
}

/** Reads a message's `error`. Never throws: whatever it is, there is text to show. */
export function parseStop(error: string): ParsedStop {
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
  return { note: noteOf(code, params), text };
}
