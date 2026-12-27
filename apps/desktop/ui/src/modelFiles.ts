// What a model's files are called when a person picks one (#1726): a plain line that says how a
// copy differs from the other copies of the same model, and the details behind an info icon.
// Nothing here is written per model: the lines come from the real sizes and formats of the copies
// being compared on the screen where they are shown.

import type { FitView, LocalCompute } from "./ipc/types";

/** One file of a model, as a list shows it. `group` names the model: files with the same group are copies of it. */
export interface FileCopy {
  /** Anything that tells the files apart within a list. */
  id: string;
  group: string;
  /** "Q4_K_M", "IQ4_XS"…; "" when unknown. */
  quant: string;
  /** Bytes. */
  size: number;
}

/** The formats from the most exact to the least, as people rank them. Equal sizes are ordered by it. */
const LADDER = [
  "F32", "BF16", "F16", "Q8_0", "Q6_K", "Q5_K_M", "Q5_K_S", "Q5_1", "Q5_0", "Q4_K_M", "Q4_K_S", "Q4_1", "Q4_0",
  "IQ4_NL", "IQ4_XS", "Q3_K_L", "Q3_K_M", "Q3_K_S", "IQ3_M", "IQ3_S", "IQ3_XS", "IQ3_XXS", "Q2_K", "IQ2_M",
  "IQ2_S", "IQ2_XS", "IQ2_XXS", "IQ1_M", "IQ1_S",
];

function rank(quant: string): number {
  const i = LADDER.indexOf(quant.toUpperCase());
  return i < 0 ? LADDER.length : i;
}

const GB = 1e9;
/** Copies closer in size than this read "About the same size". */
const SAME = 0.5 * GB;

/** "2", "2.5" or "14": to the nearest half GB under 5 GB, a whole GB above; never less than half a GB. */
function gigabytes(bytes: number): string {
  const g = bytes / GB;
  const n = g < 5 ? Math.max(0.5, Math.round(g * 2) / 2) : Math.round(g);
  return Number.isInteger(n) ? String(n) : n.toFixed(1);
}

/**
 * The plain line of each file that has copies, by id: "Best quality" for the largest copy, "Smaller · uses about 2 GB
 * less memory" for the others ("Smallest · …" for the smallest of three or more), "About the same size" for a copy
 * under half a GB from the best one. A model with one copy has no line (nothing to compare), so it isn't in the map.
 * Copies are compared with each other only, never with another model's files.
 */
export function plainLabels(files: FileCopy[]): Map<string, string> {
  const out = new Map<string, string>();
  const groups = new Map<string, FileCopy[]>();
  // A size that isn't known (0) is not a size: such a file is left out of the comparison.
  for (const f of files.filter((x) => x.size > 0)) groups.set(f.group, [...(groups.get(f.group) ?? []), f]);
  for (const copies of groups.values()) {
    if (copies.length < 2) continue;
    const sorted = [...copies].sort((a, b) => b.size - a.size || rank(a.quant) - rank(b.quant) || a.id.localeCompare(b.id));
    const best = sorted[0]!;
    // The same format at the same size (one file from two uploaders) is one choice, not two: nothing to tell apart.
    if (sorted.every((c) => c.quant === best.quant && best.size - c.size < SAME)) continue;
    out.set(best.id, "Best quality");
    sorted.slice(1).forEach((c, i, rest) => {
      const less = best.size - c.size;
      if (less < SAME) {
        out.set(c.id, "About the same size");
        return;
      }
      const word = rest.length >= 2 && i === rest.length - 1 ? "Smallest" : "Smaller";
      out.set(c.id, `${word} · uses about ${gigabytes(less)} GB less memory`);
    });
  }
  return out;
}

/** The size of a file against the largest copy of its model, for the sentence that ends the details; `null` for a lone copy. */
export function compareSentence(file: FileCopy, files: FileCopy[]): string | null {
  if (file.size <= 0) return null;
  const copies = files.filter((f) => f.group === file.group && f.size > 0);
  if (copies.length < 2) return null;
  const best = [...copies].sort((a, b) => b.size - a.size || rank(a.quant) - rank(b.quant) || a.id.localeCompare(b.id))[0]!;
  if (best.id === file.id) return "The largest copy of this model here.";
  const less = best.size - file.size;
  if (less < SAME) return "About the same size as the largest copy of this model here.";
  return `A smaller copy of the same model: a little less exact, about ${gigabytes(less)} GB lighter.`;
}

/** What a format name stands for, in words: "4-bit, medium"; `null` when the name isn't one of the usual formats. */
export function describeQuant(quant: string): string | null {
  const q = quant.toUpperCase();
  const plain = /^(F|BF)(16|32)$/.exec(q);
  if (plain !== null) return `${plain[2]}-bit`;
  const k = /^Q(\d)_K_(S|M|L)$/.exec(q);
  if (k !== null) return `${k[1]}-bit, ${{ S: "small", M: "medium", L: "large" }[k[2] as "S" | "M" | "L"]}`;
  const i = /^IQ(\d)_(XXS|XS|S|M|NL)$/.exec(q);
  if (i !== null) {
    const size = { XXS: "extra extra small", XS: "extra small", S: "small", M: "medium", NL: "" }[i[2] as "XXS" | "XS" | "S" | "M" | "NL"];
    return size === "" ? `${i[1]}-bit` : `${i[1]}-bit, ${size}`;
  }
  const o = /^Q(\d)(_K|_[01])$/.exec(q);
  return o === null ? null : `${o[1]}-bit`;
}

/** Where a model runs, in the details: the compute line's facts in a few words. */
export function runsOn(compute: LocalCompute | null, split: boolean): string | null {
  if (compute === null) return null;
  const where =
    compute.mode === "gpu"
      ? `Graphics card, ${compute.name}`
      : compute.mode === "shared_gpu"
        ? `Graphics, ${compute.name} (shared memory)`
        : "Processor";
  return split && compute.mode !== "cpu" ? `${where}, part on the processor` : where;
}

/** One line of the details: its name and its value. */
export type DetailLine = readonly [name: string, value: string];

export interface FileDetails {
  /** The model and its format: "Qwen3 30B A3B · Q4_K_M". */
  title: string;
  lines: DetailLine[];
  /** The last sentence, comparing the file with its other copies; `null` for a lone copy. */
  compare: string | null;
}

/** An amount of memory: whole GB from 10 GB, else one decimal. */
function memoryGB(bytes: number): string {
  return `${(bytes / GB).toFixed(bytes >= 10 * GB ? 0 : 1)} GB`;
}

/**
 * The details of one file: format, bits per weight (size × 8 ÷ parameters), size, the memory it needs for a chat and
 * where it runs. A line whose number isn't known is left out, not guessed.
 */
export function fileDetails(o: {
  name: string;
  quant: string;
  size: number;
  /** Parameters in billions; `null` when not known. */
  paramsB: number | null;
  fit: FitView | null;
  compute: LocalCompute | null;
  compare: string | null;
}): FileDetails {
  const lines: DetailLine[] = [];
  if (o.quant !== "") {
    const words = describeQuant(o.quant);
    lines.push(["Format", `GGUF · ${o.quant}${words === null ? "" : ` (${words})`}`]);
  }
  if (o.size > 0 && o.paramsB !== null && o.paramsB > 0) lines.push(["Bits per weight", ((o.size * 8) / (o.paramsB * GB)).toFixed(1)]);
  if (o.size > 0) lines.push(["File size", `${(o.size / GB).toFixed(1)} GB`]);
  if (o.fit !== null && o.fit.need_bytes > 0) {
    lines.push(["Memory needed", `about ${memoryGB(o.fit.need_bytes)} (with a ${o.fit.n_ctx.toLocaleString("en-US")}-token chat)`]);
  }
  const where = runsOn(o.compute, o.fit?.split ?? false);
  if (where !== null) lines.push(["Runs on", where]);
  return { title: o.quant === "" ? o.name : `${o.name} · ${o.quant}`, lines, compare: o.compare };
}

/** The details as one sentence, for a screen reader: "Format GGUF · Q4_K_M. File size 18.6 GB. …". */
export function detailsText(d: FileDetails): string {
  return [...d.lines.map(([k, v]) => `${k} ${v}.`), ...(d.compare === null ? [] : [d.compare])].join(" ");
}

/** A string as a part of an element id: letters and digits stay, every other character becomes `_` and its code, so two
 * different strings never share an id and a space can't split an `aria-describedby` in two. */
export function idPart(s: string): string {
  return Array.from(s, (c) => (/^[a-zA-Z0-9]$/.test(c) ? c : `_${c.codePointAt(0)!.toString(16)}_`)).join("");
}
