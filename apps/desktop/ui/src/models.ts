import type { ModelCatalog } from "./ipc/types";

export interface ModelBadgeInfo {
  /** True when the model runs on this device (mint badge). */
  local: boolean;
  text: string;
}

/** "On this device · Qwen3 8B" or "Anthropic · claude-sonnet-5-5" (design-system §4 Model badge). */
export function describeModel(ref: string | null, catalog: ModelCatalog | null): ModelBadgeInfo | null {
  if (ref === null || ref === "") return null;
  const [scheme, a = "", ...rest] = ref.split(":");
  if (scheme === "local") {
    return { local: true, text: `On this device · ${displayName(ref, catalog)}` };
  }
  if (scheme === "byok") {
    const provider = catalog?.providers.find((p) => p.id === a)?.name ?? a;
    return { local: false, text: `${provider} · ${rest.join(":")}` };
  }
  return { local: false, text: `${a} · ${rest.join(":")}` };
}

/** The provider's name for a model that doesn't run on this device, or `null` for one that does. */
export function providerName(ref: string | null, catalog: ModelCatalog | null): string | null {
  const info = describeModel(ref, catalog);
  if (info === null || info.local) return null;
  return info.text.split(" · ")[0] ?? null;
}

/** The model chat will use: the Chat slot's model, and only that (#219: an empty slot is
 * never filled by an automatic pick; the first suitable model fills it once). */
export function chatModel(catalog: ModelCatalog | null, _devFake: boolean): string | null {
  if (catalog !== null && catalog.chat_model !== null) return catalog.chat_model;
  const chosen = catalog?.settings.slots["chat"];
  return chosen !== undefined && chosen !== "" ? chosen : null;
}

/** Chat models that could answer, for "Choose a model for Chat" (several and none chosen). */
export function chatModelsAvailable(catalog: ModelCatalog | null): boolean {
  return catalog?.models.some((m) => m.available && m.capabilities.includes("chat")) ?? false;
}

/** Whether a message can be sent right now (composer "Connect a model" state otherwise). */
export function chatModelReady(catalog: ModelCatalog | null, devFake: boolean): boolean {
  if (catalog !== null && catalog.chat_model !== null) return true;
  const ref = chatModel(catalog, devFake);
  if (ref === null) return false;
  if (ref === "local:dev-fake") return devFake;
  return catalog?.models.some((m) => m.model_ref === ref && m.available) ?? false;
}

/** A model's name for "Made by <model>": "Qwen3 8B", "claude-sonnet-5-5 (Anthropic)". */
export function modelName(ref: string, catalog: ModelCatalog | null): string {
  const [scheme, a = "", ...rest] = ref.split(":");
  if (scheme === "local") {
    return catalog?.models.find((m) => m.model_ref === ref)?.label.replace(/\s*\(.*\)$/, "") ?? a;
  }
  if (scheme === "byok" || scheme === "remote") {
    const provider = catalog?.providers.find((p) => p.id === a)?.name ?? a;
    return `${rest.join(":")} (${provider})`;
  }
  return ref;
}

/** A Hugging Face repository id's name without "-GGUF": "Qwen/Qwen3-30B-A3B-GGUF" is "Qwen3-30B-A3B".
 * Nothing else is rewritten, so the name still searches on the Hub (#1049). */
export function cachedName(repo: string): string {
  return (repo.split("/").pop() ?? repo).replace(/-gguf$/i, "");
}

/** Whose upload a Hugging Face repository is: "Qwen/Qwen3-30B-A3B-GGUF" is "Qwen". */
export function cachedOwner(repo: string): string | null {
  const [owner, name] = repo.split("/");
  return name !== undefined && owner !== "" ? (owner ?? null) : null;
}

/** "From Qwen on Hugging Face"; "From a file on this computer" when the owner is unknown. */
export function uploadLine(repo: string): string {
  const owner = cachedOwner(repo);
  return owner === null ? "From a file on this computer" : `From ${owner} on Hugging Face`;
}

/** "Qwen_Qwen3-30B-A3B" is "Qwen3-30B-A3B": a leading "Maker_" that repeats the start of the model's name is dropped
 * (some uploaders add it). Any other name is kept as it is. */
export function dropMakerPrefix(name: string): string {
  const i = name.indexOf("_");
  if (i <= 0) return name;
  const maker = name.slice(0, i).toLowerCase();
  const rest = name.slice(i + 1);
  return rest.toLowerCase().startsWith(maker) ? rest : name;
}

/**
 * A model's name everywhere it's shown (the picker's button and rows, the switch line), so they always match:
 * a file found in the Hugging Face cache is its repository's name (see `cachedName`, `dropMakerPrefix`) and quantization,
 * a catalogue model its catalogue name, a provider's or server's model its id.
 */
export function displayName(ref: string, catalog: ModelCatalog | null): string {
  const [scheme, a = "", ...rest] = ref.split(":");
  if (scheme !== "local") return rest.join(":") || a;
  const row = catalog?.local_models.find((r) => r.model_ref === ref);
  if (row !== undefined && row.origin === "hf_cache" && row.repo !== "") {
    const name = dropMakerPrefix(cachedName(row.repo));
    return row.quant === "" ? name : `${name} · ${row.quant}`;
  }
  return catalog?.models.find((m) => m.model_ref === ref)?.label.replace(/\s*\(.*\)$/, "") ?? a;
}

/** Organisations that publish models, by their Hugging Face or model-id owner name. Uploaders who repackage other
 * people's models (bartowski, unsloth…) aren't here: they never count as the maker. */
const MAKER_ORGS: Record<string, string> = {
  qwen: "Qwen",
  "meta-llama": "Llama",
  mistralai: "Mistral",
  google: "Google",
  microsoft: "Microsoft",
  "deepseek-ai": "DeepSeek",
  deepseek: "DeepSeek",
  openai: "OpenAI",
  anthropic: "Anthropic",
};

/** The start of a model's own name, and its maker. */
const MAKER_NAMES: [string, string][] = [
  ["qwen", "Qwen"],
  ["qwq", "Qwen"],
  ["llama", "Llama"],
  ["meta-llama", "Llama"],
  ["mistral", "Mistral"],
  ["mixtral", "Mistral"],
  ["ministral", "Mistral"],
  ["devstral", "Mistral"],
  ["codestral", "Mistral"],
  ["magistral", "Mistral"],
  ["gemma", "Google"],
  ["gemini", "Google"],
  ["phi", "Microsoft"],
  ["deepseek", "DeepSeek"],
  ["gpt-oss", "OpenAI"],
  ["claude", "Anthropic"],
];

/** Each provider whose key is saved makes the models it lists. */
const PROVIDER_MAKERS: Record<string, string> = { anthropic: "Anthropic", openai: "OpenAI", gemini: "Google" };

/** When a model's maker isn't known. */
export const OTHER_MAKER = "Other models";

/**
 * Who made a model, from what the model already says and never guessed beyond it: a provider key's own models are
 * that provider's; otherwise the owner part of its id or repository if that's a known maker, else the start of its
 * name matched against a short list, else "Other models".
 */
export function modelMaker(ref: string, catalog: ModelCatalog | null): string {
  const [scheme, a = "", ...rest] = ref.split(":");
  if (scheme === "byok") return PROVIDER_MAKERS[a] ?? OTHER_MAKER;
  let owner: string | null = null;
  let name: string;
  if (scheme === "local") {
    const row = catalog?.local_models.find((r) => r.model_ref === ref);
    const repo = row?.repo ?? "";
    owner = cachedOwner(repo);
    name = repo !== "" ? cachedName(repo) : displayName(ref, catalog);
  } else {
    const id = rest.join(":");
    const slash = id.indexOf("/");
    owner = slash > 0 ? id.slice(0, slash) : null;
    name = slash > 0 ? id.slice(slash + 1) : id;
  }
  const org = owner === null ? undefined : MAKER_ORGS[owner.toLowerCase()];
  if (org !== undefined) return org;
  const lower = dropMakerPrefix(name).toLowerCase();
  return MAKER_NAMES.find(([start]) => lower.startsWith(start))?.[1] ?? OTHER_MAKER;
}
