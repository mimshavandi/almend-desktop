// React artifacts: one JSX/TSX file, transpiled here with sucrase. React and every library the
// artifact imports come from the library set (ADR-0024 §3): ES modules on the artifact origin's
// `/lib/`, found through the document's import map and loaded only when imported. Any other
// import is refused; there is no network.
import type * as ReactNS from "react";
import type * as ReactDOMClientNS from "react-dom/client";
import { transform } from "sucrase";
import type { ArtifactFile } from "../types";
import {
  BINARY_TYPES,
  CODE_EXTENSIONS,
  DATA_EXTENSIONS,
  ENTRY,
  extension,
  filesProblem,
  resolveImport,
  rewriteCssUrls,
} from "./files";
import { readSource, reportIssue, showError } from "./source";

const LIBS: readonly string[] = __DN_LIBS__;
/** What every React artifact needs, whatever it imports. */
const BASE = ["react", "react-dom/client", "react/jsx-runtime"];

/**
 * A module as the transpiled code's `require` returns it: its exports, flagged as an ES module
 * so `import X from "…"` gets the real default export (sucrase's interop reads `__esModule`).
 */
type Loaded = Record<string, unknown>;

async function load(name: string): Promise<Loaded> {
  // A bare name: the import map resolves it to its `/lib/` file.
  const ns = (await import(name)) as Record<string, unknown>;
  return Object.assign({ __esModule: true }, ns);
}

function unavailable(name: string): Error {
  return new Error(`"${name}" isn't available in artifacts. Use: ${LIBS.join(", ")}.`);
}

/**
 * The library names the code asks for, from sucrase's output (every import becomes
 * `require('name')`). Only names in the set are loaded; any other `require` fails when it runs.
 */
function wanted(code: string): string[] {
  const names = new Set(BASE);
  for (const m of code.matchAll(/\brequire\((['"])([^'"\\]+)\1\)/g)) {
    const name = m[2];
    if (name !== undefined && LIBS.includes(name)) names.add(name);
  }
  return [...names];
}

interface ModuleRecord {
  exports: Record<string, unknown>;
}

function pickComponent(mod: ModuleRecord): ReactNS.ComponentType | null {
  const ex = mod.exports;
  const candidates = [ex["default"], ...Object.values(ex)];
  for (const c of candidates) {
    if (typeof c === "function") return c as ReactNS.ComponentType;
  }
  return null;
}

/** A multi-file version's files (`dn-files`), or null for a single-file one. */
function readFiles(): ArtifactFile[] | null {
  const el = document.getElementById("dn-files");
  if (!el) return null;
  const parsed: unknown = JSON.parse(el.textContent ?? "null");
  return Array.isArray(parsed) ? (parsed as ArtifactFile[]) : [];
}

function decodeBase64(s: string): Uint8Array<ArrayBuffer> {
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

/** What a data import gives the code: `import x from "./f"` reads `default`. */
const data = (value: unknown): Loaded => ({ __esModule: true, default: value });

type Factory = (module: ModuleRecord, exports: Record<string, unknown>, require: (spec: string) => unknown) => void;

async function run(): Promise<void> {
  const files = readFiles();
  if (files) {
    const problem = filesProblem(files);
    if (problem) {
      showError("This artifact's files can't be shown", new Error(problem));
      return;
    }
  }
  // A single-file artifact is a table of one.
  const table: ArtifactFile[] = files ?? [{ path: "artifact.tsx", encoding: "text", content: readSource() }];
  const entry = files ? ENTRY : "artifact.tsx";
  const byPath = new Map(table.map((f) => [f.path, f]));
  const paths = new Set(byPath.keys());

  const code = new Map<string, string>();
  for (const f of table) {
    if (!(CODE_EXTENSIONS as readonly string[]).includes(extension(f.path))) continue;
    try {
      code.set(
        f.path,
        transform(f.content, {
          transforms: ["jsx", "typescript", "imports"],
          jsxRuntime: "automatic",
          production: true,
          filePath: f.path,
        }).code,
      );
    } catch (e) {
      showError(files ? `React artifact has a syntax error in ${f.path}` : "React artifact has a syntax error", e);
      return;
    }
  }

  const libraries = new Map<string, Loaded>();
  try {
    const names = new Set<string>();
    for (const c of code.values()) for (const n of wanted(c)) names.add(n);
    await Promise.all([...names].map(async (n) => libraries.set(n, await load(n))));
  } catch (e) {
    showError("A library didn't load", e);
    return;
  }

  // Each code file becomes a factory, defined by an inline script (allowed by the frame CSP's
  // 'unsafe-inline'; no eval) and called from here, so its errors are caught with their details
  // (WebKit reports uncaught errors in sandboxed frames as "Script error.").
  const factories = new Map<string, Factory>();
  const w = window as unknown as { __dnDefine: (path: string, f: Factory) => void };
  w.__dnDefine = (path, f) => {
    if (code.has(path) && !factories.has(path)) factories.set(path, f);
  };
  for (const [path, c] of code) {
    const s = document.createElement("script");
    s.textContent = `window.__dnDefine(${JSON.stringify(path)}, function (module, exports, require) {\n${c}\n});`;
    document.head.appendChild(s);
    s.remove();
  }

  const loaded = new Map<string, ModuleRecord>();
  const urls = new Map<string, string>();
  // A binary asset's URL, made once: images a blob: URL of the declared type, fonts a data: URL
  // (the frame CSP allows data: for fonts and blob: for images).
  const assetUrl = (path: string): string => {
    const f = byPath.get(path);
    const type = BINARY_TYPES[extension(path)];
    if (!f || type === undefined) throw new Error(`no asset ${path}`);
    let url = urls.get(path);
    if (url === undefined) {
      url = extension(path) === "woff2" ? `data:${type};base64,${f.content}` : URL.createObjectURL(new Blob([decodeBase64(f.content)], { type }));
      urls.set(path, url);
    }
    return url;
  };
  const fileModule = (path: string, raw: boolean): unknown => {
    const f = byPath.get(path);
    if (!f) throw new Error(`no file ${path}`);
    const ext = extension(path);
    if (raw && f.encoding === "text") return data(f.content);
    if (BINARY_TYPES[ext] !== undefined) return data(assetUrl(path));
    if (ext === "json") {
      try {
        return data(JSON.parse(f.content));
      } catch (e) {
        throw new Error(`${path} isn't valid JSON: ${e instanceof Error ? e.message : String(e)}`);
      }
    }
    if (ext === "css") {
      const style = document.createElement("style");
      style.textContent = rewriteCssUrls(f.content, path, paths, assetUrl);
      document.head.appendChild(style);
      return data(f.content);
    }
    if ((DATA_EXTENSIONS as readonly string[]).includes(ext)) return data(f.content);
    return runModule(path);
  };
  const requireFrom =
    (from: string) =>
    (spec: string): unknown => {
      if (spec.startsWith("./") || spec.startsWith("../")) {
        if (!files) throw new Error(`"${spec}": a single-file artifact has no other files to import`);
        const r = resolveImport(from, spec, paths);
        return fileModule(r.path, r.raw);
      }
      const lib = libraries.get(spec);
      if (lib === undefined) throw unavailable(spec);
      return lib;
    };
  const runModule = (path: string): unknown => {
    const done = loaded.get(path);
    if (done) return done.exports; // also a cycle: the exports so far, as CommonJS does
    const factory = factories.get(path);
    if (!factory) throw new Error(`${path} didn't load`);
    const record: ModuleRecord = { exports: {} };
    loaded.set(path, record);
    factory(record, record.exports, requireFrom(path));
    return record.exports;
  };

  const mod: ModuleRecord = { exports: {} };
  try {
    mod.exports = runModule(entry) as Record<string, unknown>;
  } catch (e) {
    showError("React artifact failed to load", e);
    return;
  }
  const React = libraries.get("react") as unknown as typeof ReactNS;
  const ReactDOMClient = libraries.get("react-dom/client") as unknown as typeof ReactDOMClientNS;

  const Component = pickComponent(mod);
  if (!Component) {
    showError("React artifact has no component", new Error("export a component with `export default function App() { … }`"));
    return;
  }

  class Boundary extends React.Component<{ children: ReactNS.ReactNode }, { error: Error | null }> {
    override state = { error: null as Error | null };
    static getDerivedStateFromError(error: Error): { error: Error } {
      return { error };
    }
    override componentDidCatch(error: Error, info: ReactNS.ErrorInfo): void {
      reportIssue({ kind: "render", message: `${error.name}: ${error.message}`, detail: info.componentStack ?? "" });
    }
    override render(): ReactNS.ReactNode {
      if (this.state.error) {
        return React.createElement("pre", { className: "dn-error" }, `Component crashed\n\n${this.state.error.message}`);
      }
      return this.props.children;
    }
  }

  const root = document.getElementById("root");
  if (!root) return;
  ReactDOMClient.createRoot(root).render(React.createElement(Boundary, null, React.createElement(Component)));
}

void run();
