import { useEffect, useMemo, useRef, type DragEvent, type MouseEvent } from "react";
import { renderMarkdown } from "../markdown";

// Links in model output never navigate the app window. A click asks the backend to open it
// in the system browser; it confirms with the full URL in a native dialog first (T-SHELL-09).
// Code blocks get a Copy button (design-system §4, Message).
function makeOnClick(
  onOpenLink: ((href: string) => void) | undefined,
  onOpenArtifact: ((id: string) => void) | undefined,
) {
  return (e: MouseEvent<HTMLDivElement>) => {
    if (!(e.target instanceof Element)) return;
    // A link to an artifact of this chat was drawn as a button after sanitising (below).
    const chip = e.target.closest<HTMLButtonElement>("button.md-artifact");
    if (chip !== null) {
      const id = chip.dataset["artifact"];
      if (id !== undefined) onOpenArtifact?.(id);
      return;
    }
    const a = e.target.closest("a");
    if (a !== null) {
      e.preventDefault();
      // The raw attribute, not a.href: the page's base URL must not turn "/x" into a link.
      const href = a.getAttribute("href");
      if (href !== null && onOpenLink !== undefined) onOpenLink(href);
      return;
    }
    copyCode(e.target);
  };
}

// Middle-click and dragging a link would bypass the confirmation (a new window, or a drop
// into a browser): both are blocked. Ctrl/Cmd-click is an ordinary click and takes the same
// confirmed path.
function onAuxClick(e: MouseEvent<HTMLDivElement>) {
  if (e.target instanceof Element && e.target.closest("a") !== null) e.preventDefault();
}

function onDragStart(e: DragEvent<HTMLDivElement>) {
  if (e.target instanceof Element && e.target.closest("a") !== null) e.preventDefault();
}

function copyCode(target: Element) {
  const copy = target.closest<HTMLButtonElement>("button.code-copy");
  if (copy !== null) {
    const code = copy.closest("pre")?.querySelector("code")?.textContent ?? "";
    void navigator.clipboard?.writeText(code).then(() => {
      copy.textContent = "Copied";
      window.setTimeout(() => (copy.textContent = "Copy"), 1500);
    });
  }
}

const ARTIFACT_TARGET = /(!?)\[([^\]\n]*)\]\(\s*<?([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})>?\s*\)/gi;
// A reserved name (`.invalid` never resolves) so the sanitiser keeps the link; the component
// turns it into a button before anything can follow it.
const CHIP_HREF = "https://artifact.almend.invalid/";

/**
 * A reply that links or embeds an artifact by its id (`![drawing](<id>)`) points at nothing the
 * window can load. When the id is an artifact of this chat, the link becomes a link to a
 * reserved address that the component draws as a button that opens the page; an id that is not one of
 * this chat's is left as written.
 */
export function linkArtifacts(source: string, titles: ReadonlyMap<string, string>): string {
  if (titles.size === 0) return source;
  return source.replace(ARTIFACT_TARGET, (whole, _bang: string, text: string, id: string) =>
    titles.has(id.toLowerCase()) ? `[${text}](${CHIP_HREF}${id.toLowerCase()})` : whole,
  );
}

export function Markdown({
  source,
  onOpenLink,
  artifacts,
  onOpenArtifact,
}: {
  source: string;
  onOpenLink?: (href: string) => void;
  /** Artifact id (lower case) → title, for the ones this chat has. */
  artifacts?: ReadonlyMap<string, string>;
  onOpenArtifact?: (id: string) => void;
}) {
  const html = useMemo(
    () => renderMarkdown(artifacts === undefined ? source : linkArtifacts(source, artifacts)),
    [source, artifacts],
  );
  const ref = useRef<HTMLDivElement>(null);

  // Buttons are added after sanitising, so model output can never inject one.
  useEffect(() => {
    ref.current?.querySelectorAll("a").forEach((a) => a.setAttribute("draggable", "false"));
    // Built here, after sanitising, from the chat's own artifact title, never from the reply.
    ref.current?.querySelectorAll<HTMLAnchorElement>(`a[href^="${CHIP_HREF}"]`).forEach((a) => {
      const id = (a.getAttribute("href") ?? "").slice(CHIP_HREF.length);
      const title = artifacts?.get(id);
      if (title === undefined) return;
      const b = document.createElement("button");
      b.type = "button";
      b.className = "md-artifact dn-btn dn-btn-ghost dn-btn-sm";
      b.dataset["artifact"] = id;
      b.textContent = title;
      b.setAttribute("aria-label", `Open ${title}`);
      a.replaceWith(b);
    });
    // A table that scrolls sideways can be reached from the keyboard.
    ref.current?.querySelectorAll(".md-table").forEach((box) => {
      box.setAttribute("tabindex", "0");
    });
    ref.current?.querySelectorAll("pre.code").forEach((pre) => {
      if (pre.querySelector("button.code-copy") !== null) return;
      const b = document.createElement("button");
      b.type = "button";
      b.className = "code-copy dn-btn dn-btn-ghost dn-btn-sm";
      b.textContent = "Copy";
      b.setAttribute("aria-label", "Copy code");
      pre.prepend(b);
    });
  }, [html, artifacts]);

  // `html` is sanitised by DOMPurify in renderMarkdown.
  const onClick = useMemo(() => makeOnClick(onOpenLink, onOpenArtifact), [onOpenLink, onOpenArtifact]);
  return (
    <div
      ref={ref}
      className="md"
      onClick={onClick}
      onAuxClick={onAuxClick}
      onDragStart={onDragStart}
      dangerouslySetInnerHTML={{ __html: html }}
    />
  );
}
