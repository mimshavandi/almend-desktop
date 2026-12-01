// React artifacts: one JSX/TSX file, transpiled here with sucrase. React and every library the
// artifact imports come from the library set (ADR-0024 §3): ES modules on the artifact origin's
// `/lib/`, found through the document's import map and loaded only when imported. Any other
// import is refused; there is no network.
import type * as ReactNS from "react";
import type * as ReactDOMClientNS from "react-dom/client";
import { transform } from "sucrase";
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

async function run(): Promise<void> {
  let code: string;
  try {
    code = transform(readSource(), {
      transforms: ["jsx", "typescript", "imports"],
      jsxRuntime: "automatic",
      production: true,
      filePath: "artifact.tsx",
    }).code;
  } catch (e) {
    showError("React artifact has a syntax error", e);
    return;
  }

  const modules = new Map<string, Loaded>();
  try {
    await Promise.all(wanted(code).map(async (n) => modules.set(n, await load(n))));
  } catch (e) {
    showError("A library didn't load", e);
    return;
  }
  const requireModule = (name: string): unknown => {
    const m = modules.get(name);
    if (m === undefined) throw unavailable(name);
    return m;
  };
  const React = modules.get("react") as unknown as typeof ReactNS;
  const ReactDOMClient = modules.get("react-dom/client") as unknown as typeof ReactDOMClientNS;

  const mod: ModuleRecord = { exports: {} };
  const w = window as unknown as { __dnModule: ModuleRecord; __dnRequire: typeof requireModule };
  w.__dnModule = mod;
  w.__dnRequire = requireModule;
  // Run as an inline script (allowed by the frame CSP's 'unsafe-inline'; no eval needed).
  // Errors thrown here surface through the bridge's window "error" listener.
  const s = document.createElement("script");
  // try/catch here (not only the window "error" event): WebKit reports uncaught errors in
  // sandboxed frames as "Script error." without details.
  s.textContent = `try { (function (module, exports, require) {\n${code}\n})(window.__dnModule, window.__dnModule.exports, window.__dnRequire); } catch (e) { window.__dnModuleError = e; }`;
  document.head.appendChild(s);
  s.remove();
  const moduleError = (window as unknown as { __dnModuleError?: unknown }).__dnModuleError;
  if (moduleError !== undefined) {
    showError("React artifact failed to load", moduleError);
    return;
  }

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
