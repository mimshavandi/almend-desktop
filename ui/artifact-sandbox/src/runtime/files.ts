// Multi-file React artifacts (ADR-0024 §2), in the frame: the same rules dn-artifacts checks
// on write (crates/dn-artifacts/src/files.rs), checked again before anything renders, and how
// an import between the artifact's own files is resolved. Pure functions, no DOM.
import type { ArtifactFile } from "../types";

export const MAX_FILES = 64;
/** Decoded bytes of all files together. */
export const MAX_FILES_BYTES = 5 * 1024 * 1024;
export const MAX_PATH_BYTES = 200;
export const MAX_PATH_DEPTH = 8;
export const ENTRY = "index.tsx";

export const CODE_EXTENSIONS = ["tsx", "ts", "jsx", "js"] as const;
/** Text files imported as data: their text (`.json`: the parsed value). */
export const DATA_EXTENSIONS = ["json", "csv", "txt", "md"] as const;
export const TEXT_EXTENSIONS = [...CODE_EXTENSIONS, "css", ...DATA_EXTENSIONS] as const;
/** Binary assets and the type their URL carries. */
export const BINARY_TYPES: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  woff2: "font/woff2",
};

/**
 * Where `./x` may resolve, in this order and nothing else: the exact path, then these suffixes.
 * (Documented in the artifact tool's description and the threat model.)
 */
export const RESOLVE_SUFFIXES = ["", ".tsx", ".ts", ".jsx", ".js", "/index.tsx", "/index.ts"] as const;

export function extension(path: string): string {
  const i = path.lastIndexOf(".");
  return i < 0 ? "" : path.slice(i + 1);
}

/** Why a path breaks the rules, or null. */
export function pathProblem(path: string): string | null {
  if (path.length === 0 || path.length > MAX_PATH_BYTES) return `must be 1 to ${MAX_PATH_BYTES} characters`;
  if (!/^[A-Za-z0-9._/-]+$/.test(path)) return "may use only letters, digits, `.`, `-`, `_` and `/`";
  const parts = path.split("/");
  if (parts.length > MAX_PATH_DEPTH) return `is more than ${MAX_PATH_DEPTH} folders deep`;
  if (parts.some((p) => p === "" || p.startsWith("."))) return "must be relative, with no empty part and no part starting with `.`";
  const ext = extension(path);
  if (!(TEXT_EXTENSIONS as readonly string[]).includes(ext) && !(ext in BINARY_TYPES)) return "has an extension artifacts can't use";
  return null;
}

/** Decoded size of standard padded Base64, or null. */
export function base64DecodedLength(s: string): number | null {
  if (s.length % 4 !== 0 || !/^[A-Za-z0-9+/]*={0,2}$/.test(s)) return null;
  const pad = s.endsWith("==") ? 2 : s.endsWith("=") ? 1 : 0;
  return (s.length / 4) * 3 - pad;
}

/** Why a file table can't be rendered, or null: refused, never cut down. */
export function filesProblem(files: readonly ArtifactFile[]): string | null {
  if (files.length > MAX_FILES) return `${files.length} files; at most ${MAX_FILES}`;
  const seen = new Set<string>();
  let total = 0;
  for (const f of files) {
    if (typeof f?.path !== "string" || typeof f.content !== "string") return "a file without a path or content";
    const why = pathProblem(f.path);
    if (why) return `file "${f.path}" ${why}`;
    const key = f.path.toLowerCase();
    if (seen.has(key)) return `file "${f.path}" is listed twice`;
    seen.add(key);
    const binary = extension(f.path) in BINARY_TYPES;
    if (binary !== (f.encoding === "base64")) return `file "${f.path}" has the wrong encoding`;
    const size = binary ? base64DecodedLength(f.content) : new TextEncoder().encode(f.content).length;
    if (size === null) return `file "${f.path}" isn't valid Base64`;
    total += size;
  }
  if (!seen.has(ENTRY)) return `there is no ${ENTRY}`;
  if (total > MAX_FILES_BYTES) return `the files are ${total} bytes; at most ${MAX_FILES_BYTES}`;
  return null;
}

/** `spec` relative to the file `from`, normalised; null if it climbs above the root. */
export function joinRelative(from: string, spec: string): string | null {
  const parts = from.split("/").slice(0, -1);
  for (const p of spec.split("/")) {
    if (p === "" || p === ".") continue;
    if (p === "..") {
      if (parts.length === 0) return null;
      parts.pop();
    } else parts.push(p);
  }
  return parts.join("/");
}

export interface Resolved {
  path: string;
  /** `?raw`: the file's text, whatever its type. */
  raw: boolean;
}

/**
 * A relative import (`./x`, `../y`, with `?raw` allowed) to one of `paths`, trying only
 * [`RESOLVE_SUFFIXES`] in order. Throws a clear error for anything else.
 */
export function resolveImport(from: string, spec: string, paths: ReadonlySet<string>): Resolved {
  const [bare, query, ...more] = spec.split("?");
  if (more.length > 0 || (query !== undefined && query !== "raw")) {
    throw new Error(`"${spec}" (in ${from}): the only import option is "?raw"`);
  }
  if (bare === undefined || !(bare.startsWith("./") || bare.startsWith("../"))) {
    throw new Error(`"${spec}" (in ${from}) isn't a relative path like "./chart"`);
  }
  const joined = joinRelative(from, bare);
  if (joined !== null) {
    for (const suffix of RESOLVE_SUFFIXES) {
      const p = joined + suffix;
      if (paths.has(p)) return { path: p, raw: query === "raw" };
    }
  }
  throw new Error(`"${spec}" (in ${from}) isn't a file of this artifact. Its files: ${[...paths].join(", ")}.`);
}
