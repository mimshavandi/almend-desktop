// svg documents: the model's SVG in the diagram viewer. The viewer takes a page that is one <svg>
// and nothing else; anything more (several drawings, text around one, no <svg>) is left as it is,
// centred, so nothing the model wrote is dropped.
import { mountViewer } from "./viewer";

const root = document.getElementById("root");
const only = root !== null && root.children.length === 1 && root.firstElementChild instanceof SVGSVGElement && !Array.from(root.childNodes).some((n) => n.nodeType === Node.TEXT_NODE && (n.textContent ?? "").trim() !== "");
if (root && only) {
  const svg = root.firstElementChild as SVGSVGElement;
  const own = (tag: string): string => Array.from(svg.children).find((c) => c.tagName.toLowerCase() === tag)?.textContent?.trim() ?? "";
  const title = own("title");
  mountViewer(root, svg, title ? title.slice(0, 200) : "Drawing", own("desc").slice(0, 500));
}
