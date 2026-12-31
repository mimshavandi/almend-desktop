// The web pages a cloud model's own search cited (#369). Built on the Sources pattern (the
// closest approved design); the owner reviews it later. Titles and passages come from web
// pages: untrusted, shown as plain text only. A page opens only through the native
// "Open link?" confirmation (`open_link`), never from the webview.

import type { WebCitation } from "../ipc/types";
import { useT } from "../messages/useT";
import { Button } from "./primitives";

/** The host of `url` for a page without a title; the address itself if it can't be read. */
function host(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

export function WebSources({
  citations,
  onOpenLink,
}: {
  citations: WebCitation[];
  onOpenLink?: ((href: string) => void) | undefined;
}) {
  const t = useT("chat");
  if (citations.length === 0) return null;
  return (
    <section className="sources" aria-label={t("web-sources-label")} data-testid="web-sources">
      <ol className="sources-list">
        {citations.map((c, i) => (
          <li key={i} data-testid="web-source">
            <span className="sources-file">{c.title ?? host(c.url)}</span>{" "}
            {onOpenLink !== undefined && (
              <Button size="sm" variant="ghost" onClick={() => onOpenLink(c.url)} aria-label={t("web-source-open", { host: host(c.url) })}>
                {host(c.url)}
              </Button>
            )}
            {c.cited_text !== null && c.cited_text !== undefined && (
              <blockquote className="web-sources-quote">{c.cited_text}</blockquote>
            )}
          </li>
        ))}
      </ol>
    </section>
  );
}
