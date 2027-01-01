// Google's Search Suggestions under an answer Gemini grounded with Google Search (#707,
// ADR-0020 §7). Google's terms require showing them, unchanged, with the answer, so the app
// doesn't draw them: the artifact origin serves Google's markup as its own document
// (search_suggestions.rs), with no network, only the app's click script, and an opaque
// origin. This frame only listens for that script's two messages: an https link to open
// through the link confirmation, and the height.

import { useEffect, useRef, useState } from "react";
import { useT } from "../messages/useT";
import { InlineMessage } from "./primitives";

/** Where the artifact origin serves a message's suggestions. */
export function suggestionsUrl(messageId: string): string {
  const windows = typeof navigator !== "undefined" && /Windows/i.test(navigator.userAgent);
  return `${windows ? "http://artifact.localhost" : "artifact://localhost"}/suggestions/${messageId}`;
}

const MAX_HEIGHT = 400;

export function SearchSuggestions({
  messageId,
  onOpenLink,
}: {
  messageId: string;
  onOpenLink?: ((href: string) => void) | undefined;
}) {
  const t = useT("chat");
  const frame = useRef<HTMLIFrameElement>(null);
  const [height, setHeight] = useState(60);
  // Loads of the frame: after the first, it has navigated away from Google's document
  // (a meta refresh, say), and nothing it says is listened to.
  const loads = useRef(0);
  useEffect(() => {
    const on = (e: MessageEvent) => {
      // Only this frame's own window; its origin is opaque ("null"), so the source is the check.
      if (frame.current === null || e.source !== frame.current.contentWindow || loads.current > 1) return;
      const d: unknown = e.data;
      if (typeof d !== "object" || d === null) return;
      const link = (d as { almendSuggestionLink?: unknown }).almendSuggestionLink;
      if (typeof link === "string") {
        let u: URL;
        try {
          u = new URL(link);
        } catch {
          return;
        }
        if (u.protocol === "https:") onOpenLink?.(u.href);
        return;
      }
      const h = (d as { almendSuggestionHeight?: unknown }).almendSuggestionHeight;
      if (typeof h === "number" && Number.isFinite(h)) setHeight(Math.min(Math.max(h, 20), MAX_HEIGHT));
    };
    window.addEventListener("message", on);
    return () => window.removeEventListener("message", on);
  }, [onOpenLink]);
  return (
    <section className="search-suggestions" aria-label={t("search-suggestions-label")} data-testid="search-suggestions">
      <iframe
        ref={frame}
        title={t("search-suggestions-label")}
        src={suggestionsUrl(messageId)}
        sandbox="allow-scripts"
        referrerPolicy="no-referrer"
        onLoad={() => {
          loads.current += 1;
        }}
        style={{ width: "100%", height, border: 0 }}
      />
    </section>
  );
}

/** A grounded Gemini answer whose suggestions Google didn't send: said, not hidden. */
export function NoSearchSuggestions() {
  const t = useT("chat");
  return <InlineMessage tone="info">{t("search-suggestions-none")}</InlineMessage>;
}
