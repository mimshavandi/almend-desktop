/**
 * The app's repair of a React page that does not build (one tool-free model turn per try).
 * The app picks the part of the page the error is about (region.ts), the model answers with the
 * corrected text of those lines only, the app puts it into a working copy, compiles that copy,
 * and only a copy that compiles is saved, as a new version bound to the version it was made
 * from. Everything here is pure: the model, the compile check and the save are passed in.
 *
 * The page's text and the model's answer are untrusted. The answer only ever goes into the
 * working copy; nothing it says is run, and nothing is saved unless the copy compiles. That
 * "it compiles" comes from this window, so it is a gate for the person, not a security boundary.
 */
import { transform } from "sucrase";
import { duplicatedNames } from "./fix";
import { errorLine, pickRegion } from "./region";

/** Tries per repair: the region, then the region widened by one unit each side. */
export const REPAIR_TRIES = 2;

/** The first problem the page has when built the way the sandbox builds it, or null. */
export function checkReact(content: string): string | null {
  try {
    transform(content, { transforms: ["jsx", "typescript", "imports"], jsxRuntime: "automatic", production: true, filePath: "artifact.tsx" });
  } catch (e) {
    return String(e instanceof Error ? e.message : e);
  }
  const dup = duplicatedNames(content);
  return dup.length > 0 ? `\`${dup[0]!.name}\` is defined more than once` : null;
}

/** The first fenced code block of a model's answer, or null when there is none (or it is open). */
export function firstBlock(text: string): string | null {
  const m = /```[^\n]*\n([\s\S]*?)\n?```/.exec(text);
  return m ? m[1]! : null;
}

/** `content` with lines `from`..`to` (1-based, inclusive) replaced by `block`. */
export function spliceLines(content: string, from: number, to: number, block: string): string {
  const lines = content.split("\n");
  const head = lines.slice(0, from - 1);
  const tail = lines.slice(to);
  return [...head, ...(block === "" ? [] : block.split("\n")), ...tail].join("\n");
}

export interface RepairDeps {
  /** One model turn for lines `from`..`to` of the page (the app builds the request from the stored page, with no tools and none of the chat); the answer's text, or null when it did not come. */
  ask: (from: number, to: number, error: string, last: string | undefined) => Promise<string | null>;
  /** Saves `newText` over lines `from`..`to` (which read `oldText`) as a new version made from `base`; rejects when the page moved. */
  save: (base: number, from: number, to: number, oldText: string, newText: string) => Promise<void>;
  /** Asks to spend one more model turn from the shared budget (autoRepair.ts); false when it is spent. */
  more: () => boolean;
}

export type RepairOutcome =
  | { fixed: true; tries: number }
  | { fixed: false; tries: number; why: string };

/**
 * Repairs `content` (version `base`), which failed with `error`. At most [`REPAIR_TRIES`] model
 * turns; nothing is saved unless the working copy compiles.
 */
export async function repairReact(base: number, content: string, error: string, deps: RepairDeps, budget = REPAIR_TRIES): Promise<RepairOutcome> {
  const line = errorLine(error);
  if (line === undefined) return { fixed: false, tries: 0, why: "the error names no line to repair" };
  const lines = content.split("\n");
  let last: string | undefined;
  let tries = 0;
  for (let widen = 0; widen < budget; widen++) {
    if (widen > 0 && !deps.more()) return { fixed: false, tries, why: last ?? "the automatic repairs are used up" };
    const r = pickRegion(content, line, widen);
    tries++;
    const reply = await deps.ask(r.from, r.to, error, last);
    if (reply === null) return { fixed: false, tries, why: "the model gave no answer" };
    const block = firstBlock(reply);
    if (block === null || block.trim() === "") {
      last = "it had no code, or an empty code block";
      continue;
    }
    const working = spliceLines(content, r.from, r.to, block);
    if (working === content) {
      last = "it changed nothing";
      continue;
    }
    const problem = checkReact(working);
    if (problem !== null) {
      last = problem.split("\n")[0]!.slice(0, 200);
      continue;
    }
    await deps.save(base, r.from, r.to, lines.slice(r.from - 1, r.to).join("\n"), block);
    return { fixed: true, tries };
  }
  return { fixed: false, tries, why: last ?? "it did not work" };
}
