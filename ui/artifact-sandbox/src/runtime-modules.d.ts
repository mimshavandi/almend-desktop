// sucrase's one call the app uses (React pages are compiled the same way in the frame, in the
// window's repair check, and in the eval). Declared here so a package that only reads these
// sources for types (the desktop UI) need not install it: the sandbox build bundles the library.
declare module "sucrase" {
  export function transform(
    code: string,
    options: { transforms: string[]; jsxRuntime?: "automatic" | "classic"; production?: boolean; filePath?: string; [k: string]: unknown },
  ): { code: string; [k: string]: unknown };
}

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
