// The @font-face rules of a Fontsource stylesheet for the files that ship (ADR-0024 G.5a): each
// rule as the package wrote it (family, style, weights, unicode-range), its `url()` pointing at
// the file's bytes as a `data:` URL, which is all the frame's CSP allows for fonts.

/**
 * `css`: the package's stylesheets, as text (esbuild's `text` loader; the packages' own types
 * describe a CSS import that has no value, so they are checked here). `files`: file name → its
 * `data:` URL (esbuild's `dataurl` loader, the file unmodified).
 */
export function faces(css: unknown[], files: Record<string, string>): string {
  if (!css.every((c) => typeof c === "string")) throw new Error("a font stylesheet wasn't loaded as text");
  const rules = css.join("\n").match(/@font-face\s*\{[^}]*\}/g) ?? [];
  return Object.entries(files)
    .map(([name, url]) => {
      const src = `url(./files/${name})`;
      const hit = rules.filter((r) => r.includes(src));
      if (hit.length !== 1 || !url.startsWith("data:font/woff2;base64,")) throw new Error(`no single @font-face rule for ${name}`);
      return (hit[0] as string).replace(src, `url(${url})`);
    })
    .join("\n");
}
