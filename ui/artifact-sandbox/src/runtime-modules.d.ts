// Built in-frame runtimes, inlined as text by scripts/build.mjs.
declare module "runtime:*" {
  const code: string;
  export default code;
}

// The design tokens' light `:root` block (scripts/build.mjs).
declare module "runtime:tokens" {
  const css: string;
  export default css;
}

// The library set's import map (bare name → `/lib/…`), written by scripts/libs.mjs.
declare module "runtime:importmap" {
  const imports: Record<string, string>;
  export default imports;
}

// Its bare names, for the React runtime (a build-time constant).
declare const __DN_LIBS__: readonly string[];

// A font file as a `data:` URL (esbuild's `dataurl` loader, scripts/build.mjs).
declare module "*.woff2" {
  const url: string;
  export default url;
}
