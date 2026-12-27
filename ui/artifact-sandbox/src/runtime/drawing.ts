// svg documents: the model's SVG in the diagram viewer. If the text holds no <svg> element it
// is left as it was.
import { mountViewer } from "./viewer";

const root = document.getElementById("root");
const el = root?.querySelector("svg");
if (root && el) {
  const title = el.querySelector("title")?.textContent?.trim();
  mountViewer(root, el as SVGSVGElement, title ? title.slice(0, 200) : "Drawing");
}
