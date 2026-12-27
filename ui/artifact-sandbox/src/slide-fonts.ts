// The bundled font families of the slide themes (ADR-0024 G.5a), each its own lazy chunk, so a
// deck loads only its theme's two and the host's main bundle carries none.
import type { SlideFamily } from "./slides-html";

function load(f: SlideFamily): Promise<{ default: string }> {
  switch (f) {
    case "inter":
      return import("./fonts/inter");
    case "source-serif-4":
      return import("./fonts/source-serif-4");
    case "ibm-plex-sans":
      return import("./fonts/ibm-plex-sans");
    case "ibm-plex-serif":
      return import("./fonts/ibm-plex-serif");
    case "fraunces":
      return import("./fonts/fraunces");
    case "space-grotesk":
      return import("./fonts/space-grotesk");
    case "atkinson-hyperlegible-next":
      return import("./fonts/atkinson-hyperlegible-next");
    case "jetbrains-mono":
      return import("./fonts/jetbrains-mono");
  }
}

/** The @font-face rules of the families given, as one stylesheet. */
export async function slideFontCss(families: SlideFamily[]): Promise<string> {
  return (await Promise.all(families.map(load))).map((m) => m.default).join("\n");
}
