// The kit's stylesheet is imported as text (scripts/libs.mjs builds it with esbuild's `text` loader).
declare module "*.css" {
  const css: string;
  export default css;
}
