// The artifact library set (ADR-0024 §3): each approved library becomes one ES module file
// under dist/lib/<name>@<version>/, served by the app from artifact://localhost/lib/ and found
// through the import map the document writes first. React, react/jsx-runtime, react-dom and
// react-dom/client stay external in every other file, so there is one React for all of them.
//
// Every output's SHA-256 is checked against lib.lock.json: a library changes only with a
// pinned bump in a PR (`node scripts/build.mjs --update-lib-lock`).
import { build } from "esbuild";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

/**
 * Bare name → [package, output file, how it's built]. The artifact tool's description names
 * them: `ARTIFACT_LIBRARIES` in crates/dn-artifacts/src/protocol.rs (a test checks they match).
 */
const LIBS = {
  react: ["react", "react.js", "cjs"],
  "react/jsx-runtime": ["react", "jsx-runtime.js", "cjs"],
  "react-dom": ["react-dom", "react-dom.js", "cjs"],
  "react-dom/client": ["react-dom", "client.js", "cjs"],
  recharts: ["recharts", "recharts.js", "esm"],
  "lucide-react": ["lucide-react", "lucide-react.js", "esm"],
  d3: ["d3", "d3.js", "esm"],
  three: ["three", "three.js", "esm"],
  papaparse: ["papaparse", "papaparse.js", "cjs"],
  xlsx: ["xlsx", "xlsx.js", "esm"],
  mathjs: ["mathjs", "mathjs.js", "esm"],
  "date-fns": ["date-fns", "date-fns.js", "esm"],
  // A side-effect import (`import "tailwindcss"`): the browser build generates CSS from class
  // names in the frame.
  tailwindcss: ["@tailwindcss/browser", "tailwind.js", "script"],
  // Our own kit (ADR-0040 §6): kit/index.tsx with its stylesheet, versioned by kit/package.json.
  "@almend/ui": ["@almend/ui", "ui.js", "local"],
};

/** The kit's files with `\r\n` read as `\n`, so the pinned hash is the same on every checkout. */
function lf() {
  return {
    name: "lf",
    setup(b) {
      b.onLoad({ filter: /[\\/]kit[\\/].*\.(tsx?|css)$/ }, async (a) => ({
        contents: (await readFile(a.path, "utf8")).replace(/\r\n/g, "\n"),
        loader: a.path.endsWith(".css") ? "text" : a.path.endsWith(".tsx") ? "tsx" : "ts",
      }));
    },
  };
}

/** The names every library shares instead of bundling its own copy. */
const SHARED = ["react", "react/jsx-runtime", "react-dom", "react-dom/client"];

const IDENT = /^[A-Za-z_$][\w$]*$/;

/** The module's export names, from loading its CommonJS build in Node. */
function cjsNames(require, spec) {
  const m = require(spec);
  return Object.keys(m).filter((k) => k !== "default" && k !== "__esModule" && IDENT.test(k));
}

/** `import x from "react"` inside a bundled library: the shared one, never a copy. */
function shared(require, self) {
  return {
    name: "shared-react",
    setup(b) {
      const filter = new RegExp(`^(${SHARED.map((s) => s.replace(/[/]/g, "\\/")).join("|")})$`);
      b.onResolve({ filter }, (a) => {
        if (a.path === self) return undefined;
        if (a.namespace === "shared") return { path: a.path, external: true };
        return { path: a.path, namespace: "shared" };
      });
      // A real ES module with every name listed, so CommonJS code that `require`s React (as
      // react-redux and use-sync-external-store do) gets its exports, not only `default`.
      b.onLoad({ filter: /.*/, namespace: "shared" }, (a) => ({
        contents: `export { default, ${cjsNames(require, a.path).join(", ")} } from ${JSON.stringify(a.path)};`,
        loader: "js",
      }));
    },
  };
}

function entry(require, spec, pkg, kind) {
  switch (kind) {
    case "cjs": {
      const names = cjsNames(require, spec);
      return `import m from ${JSON.stringify(spec)};\nexport default m;\nexport const { ${names.join(", ")} } = m;\n`;
    }
    case "esm":
      // `export *` leaves out `default`; xlsx is the one with a default export.
      return `export * from ${JSON.stringify(spec)};\n${spec === "xlsx" ? `export { default } from "xlsx";\n` : ""}`;
    case "script":
      return `import ${JSON.stringify(pkg)};\n`;
    case "local":
      return `export * from ${JSON.stringify(join(dirname(fileURLToPath(import.meta.url)), "..", "kit", "index.tsx"))};\n`;
  }
}

/**
 * Builds the set into `dist/lib/`, with `dist/lib/manifest.txt` for the app. Returns the import
 * map (bare name → `/lib/…`) and the files (`[{ path, sha256, bytes }]`).
 */
export async function buildLibs(root, dist, { updateLock = false } = {}) {
  const require = createRequire(join(root, "package.json"));
  // Read from node_modules directly: some packages (d3) don't export ./package.json.
  const pkgVersion = (pkg) => JSON.parse(readFileSync(join(root, "node_modules", pkg, "package.json"), "utf8")).version;
  const kitVersion = JSON.parse(readFileSync(join(root, "kit", "package.json"), "utf8")).version;
  const imports = {};
  const files = [];
  for (const [spec, [pkg, file, kind]] of Object.entries(LIBS)) {
    // The URL's folder: the bare name's package, without a scope (`/` can't be in it).
    const dir = `${spec.split("/")[0].replace(/^@/, "")}@${kind === "local" ? kitVersion : pkgVersion(pkg)}`;
    const path = `/lib/${dir}/${file}`;
    const r = await build({
      stdin: { contents: entry(require, spec, pkg, kind), resolveDir: root, loader: "js" },
      bundle: true,
      format: "esm",
      minify: true,
      target: ["es2022", "safari16"],
      platform: "browser",
      define: { "process.env.NODE_ENV": '"production"' },
      loader: { ".css": "text" },
      jsx: "automatic",
      legalComments: "eof",
      plugins: [lf(), shared(require, spec)],
      write: false,
      logLevel: "warning",
    });
    const code = r.outputFiles[0].contents;
    await mkdir(dirname(join(dist, path)), { recursive: true });
    await writeFile(join(dist, path), code);
    imports[spec] = path;
    files.push({ path, sha256: createHash("sha256").update(code).digest("hex"), bytes: code.length });
  }

  const lockFile = join(root, "lib.lock.json");
  const lock = Object.fromEntries(files.map((f) => [f.path, f.sha256]));
  if (updateLock) {
    await writeFile(lockFile, JSON.stringify(lock, null, 2) + "\n");
  } else {
    const pinned = JSON.parse(await readFile(lockFile, "utf8"));
    const changed = [...new Set([...Object.keys(pinned), ...Object.keys(lock)])].filter((p) => pinned[p] !== lock[p]);
    if (changed.length > 0) {
      throw new Error(
        `artifact libraries differ from lib.lock.json: ${changed.join(", ")}. A library changes only with a pinned bump (node scripts/build.mjs --update-lib-lock).`,
      );
    }
  }
  const total = files.reduce((n, f) => n + f.bytes, 0);
  // ADR-0024 §3: a set over 10 MB needs a new decision.
  if (total > 10 * 1024 * 1024) throw new Error(`artifact libraries are ${total} bytes, over the 10 MB budget`);
  // For the app's build script: one `<path> <sha256>` line per file.
  await writeFile(join(dist, "lib", "manifest.txt"), files.map((f) => `${f.path} ${f.sha256}\n`).join(""));
  return { imports, files, total };
}
