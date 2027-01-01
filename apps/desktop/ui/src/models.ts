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
  if (scheme === "remote") return { local: false, text: `${serverName(a, catalog)} · ${rest.join(":")}` };
  return { local: false, text: `${a} · ${rest.join(":")}` };
}

/** A model server's name as the person gave it, or its id when the catalog doesn't have it (any more). */
function serverName(id: string, catalog: ModelCatalog | null): string {
  return catalog?.remote_servers.find((s) => s.id === id)?.name ?? id;
}

/** The provider's name for a model that doesn't run on this device, or `null` for one that does. */
export function providerName(ref: string | null, catalog: ModelCatalog | null): string | null {
  const info = describeModel(ref, catalog);
  if (info === null || info.local) return null;
  return info.text.split(" · ")[0] ?? null;
}

/**
 * A readable name for a model that is gone, made from its id (the chat keeps only the id): the file name without its
 * folders and extension for a local model ("local:/models/Qwen3-8B-Q4_K_M.gguf" is "Qwen3-8B-Q4_K_M"), the server's or
 * provider's name and the model for the others. The full id is for a tooltip.
 */
export function goneModelName(ref: string, catalog: ModelCatalog | null): string {
  const [scheme = ""] = ref.split(":");
  if (scheme !== "local") return describeModel(ref, catalog)?.text ?? ref;
  const id = ref.slice(scheme.length + 1);
  const file = id.split(/[\\/]/).pop() ?? id;
  return file.replace(/\.gguf$/i, "") || id;
}

/** The model chat will use: the Chat slot's model, and only that (#219: an empty slot is
 * never filled by an automatic pick; the first suitable model fills it once). */
export function chatModel(catalog: ModelCatalog | null, _devFake: boolean): string | null {
  if (catalog !== null && catalog.chat_model !== null) return catalog.chat_model;
  const chosen = catalog?.settings.slots["chat"];
  return chosen !== undefined && chosen !== "" ? chosen : null;
}

/**
 * This chat's own model can't be found: it isn't in the catalog any more (its file was removed,
 * its server or provider no longer lists it). Not said while the catalog is still loading, a
 * provider is still listing its models, or a server hasn't listed any. A model that is listed but not usable is another state.
 */
export function chatModelNotFound(catalog: ModelCatalog | null, ref: string | null): boolean {
  if (catalog === null || ref === null || ref === "") return false;
  if (catalog.models.some((m) => m.model_ref === ref)) return false;
  const [scheme, id = ""] = ref.split(":");
  if (scheme === "byok") {
    const p = catalog.providers.find((x) => x.id === id);
    if (p === undefined || p.key !== "saved" || p.models_listing || p.models_error !== null) return false;
  }
  if (scheme === "remote") {
    // A server that lists no model at all hasn't answered yet (or can't): its models aren't known to be gone.
    const s = catalog.remote_servers.find((x) => x.id === id);
    if (s !== undefined && s.models.length === 0) return false;
  }
  return true;
}

/** Chat models that could answer, for "Choose a model for Chat" (several and none chosen). */
export function chatModelsAvailable(catalog: ModelCatalog | null): boolean {
  return catalog?.models.some((m) => m.available && m.capabilities.includes("chat")) ?? false;
}

/** A model that can answer now: its row is available; the development stand-in only where it is turned on. */
function modelUsable(catalog: ModelCatalog | null, ref: string, devFake: boolean): boolean {
  if (ref === "local:dev-fake") return devFake;
  return catalog?.models.some((m) => m.model_ref === ref && m.available) ?? false;
}

/**
 * Whether a message can be sent right now (composer "Connect a model" state otherwise): the model the chat has
 * of its own (`own`: the open chat's, or the pick for a chat not made yet), else the Chat slot's. A chat's own
 * model answers whatever the Chat slot holds.
 */
export function chatModelReady(catalog: ModelCatalog | null, devFake: boolean, own: string | null = null): boolean {
  if (own !== null && own !== "" && modelUsable(catalog, own, devFake)) return true;
  if (catalog !== null && catalog.chat_model !== null) return true;
  const ref = chatModel(catalog, devFake);
  return ref !== null && modelUsable(catalog, ref, devFake);
}

/** The Chat slot holds a model that is available now (so "Choose a model for Chat" has nothing to fix). */
export function chatSlotUsable(catalog: ModelCatalog | null): boolean {
  const slot = catalog?.settings.slots["chat"] ?? "";
  return slot !== "" && (catalog?.models.some((m) => m.model_ref === slot && m.available) ?? false);
}

/** A model's name for "Made by <model>": "Qwen3 8B", "claude-sonnet-5-5 (Anthropic)". */
export function modelName(ref: string, catalog: ModelCatalog | null): string {
  const [scheme, a = "", ...rest] = ref.split(":");
  if (scheme === "local") {
    return catalog?.models.find((m) => m.model_ref === ref)?.label.replace(/\s*\(.*\)$/, "") ?? a;
  }
  if (scheme === "byok") {
    const provider = catalog?.providers.find((p) => p.id === a)?.name ?? a;
    return `${rest.join(":")} (${provider})`;
  }
  if (scheme === "remote") return `${rest.join(":")} (${serverName(a, catalog)})`;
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

/** Organisations whose name an uploader puts before a model's name ("google_gemma-3-4b-it", "microsoft_Phi-4"). */
const ORG_PREFIXES = ["google", "microsoft", "mistralai", "meta-llama", "qwen", "deepseek-ai", "openai"];

/** The known organisation an uploader put before the model's name with "_", lower case, or `null`. */
function orgPrefix(name: string): string | null {
  const i = name.indexOf("_");
  if (i <= 0) return null;
  const org = name.slice(0, i).toLowerCase();
  return ORG_PREFIXES.includes(org) ? org : null;
}

/** "Qwen_Qwen3-30B-A3B" is "Qwen3-30B-A3B" and "google_gemma-3-4b-it" is "gemma-3-4b-it": a leading "Org_" from a
 * short list of organisations, or a known maker's name repeated at the start of the model's name, is dropped (some
 * uploaders add it). Any other name is kept as it is. */
export function dropMakerPrefix(name: string): string {
  if (orgPrefix(name) !== null) return name.slice(name.indexOf("_") + 1);
  const i = name.indexOf("_");
  if (i <= 0) return name;
  const maker = name.slice(0, i).toLowerCase();
  const rest = name.slice(i + 1);
  const known = maker in MAKER_ORGS || maker in MAKER_WORDS;
  return known && rest.toLowerCase().startsWith(maker) ? rest : name;
}

/**
 * A model's name everywhere it's shown (the picker's button and rows, the switch line), so they always match:
 * a file found in the Hugging Face cache is its repository's name (see `cachedName`, `dropMakerPrefix`) and quantization,
 * a catalogue model its catalogue name, a provider's or server's model its id.
 */
export function displayName(ref: string, catalog: ModelCatalog | null, withFormat = true): string {
  const [scheme, a = "", ...rest] = ref.split(":");
  if (scheme !== "local") return rest.join(":") || a;
  const row = catalog?.local_models.find((r) => r.model_ref === ref);
  // A cached file that is on Almend's list is a catalogue model and keeps its catalogue name.
  if (row !== undefined && row.origin === "hf_cache" && !row.on_list && row.repo !== "") {
    const name = dropMakerPrefix(cachedName(row.repo));
    return row.quant === "" || !withFormat ? name : `${name} · ${row.quant}`;
  }
  const label = catalog?.models.find((m) => m.model_ref === ref)?.label.replace(/\s*\(.*\)$/, "") ?? a;
  // A catalogue file's label ends with its format ("Qwen3 8B · Q4_K_M"); the menu names the model without it.
  const suffix = row !== undefined && row.quant !== "" ? ` · ${row.quant}` : "";
  return !withFormat && suffix !== "" && label.endsWith(suffix) ? label.slice(0, -suffix.length) : label;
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
  moonshotai: "Moonshot",
};

/** A model name's first word, and its maker. */
const MAKER_WORDS: Record<string, string> = {
  qwen: "Qwen",
  qwq: "Qwen",
  llama: "Llama",
  mistral: "Mistral",
  mixtral: "Mistral",
  ministral: "Mistral",
  devstral: "Mistral",
  codestral: "Mistral",
  magistral: "Mistral",
  gemma: "Google",
  gemini: "Google",
  phi: "Microsoft",
  deepseek: "DeepSeek",
  claude: "Anthropic",
  kimi: "Moonshot",
};

/** Makers named by a name's first two words. */
const MAKER_TWO_WORDS: Record<string, string> = { "meta llama": "Llama", "gpt oss": "OpenAI" };

/** A name's words, lower case: split on "-", "_", ".", "/", spaces, and where letters meet digits, so "qwen3" is
 * "qwen", "3" and "phi4" is "phi", "4" ("phind" stays one word). */
export function nameWords(name: string): string[] {
  return name
    .toLowerCase()
    .split(/[-_./\s]+|(?<=[a-z])(?=\d)/)
    .filter((w) => w !== "");
}

/** Each provider whose key is saved makes the models it lists. */
const PROVIDER_MAKERS: Record<string, string> = { anthropic: "Anthropic", openai: "OpenAI", gemini: "Google", moonshot: "Moonshot" };

/** When a model's maker isn't known. */
export const OTHER_MAKER = "Other models";

/**
 * Who made a model, from what the model already says and never guessed beyond it: a provider key's own models are
 * that provider's; otherwise the owner part of its id or repository if that's a known maker, else its name's first
 * word (or first two) matched against a short list, else "Other models". The catalogue has no maker field, so its
 * models follow the same rule.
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
  // An uploader's "google_…" names the model's own maker (the uploader never is).
  const prefixed = orgPrefix(name);
  if (prefixed !== null) return MAKER_ORGS[prefixed] ?? OTHER_MAKER;
  const words = nameWords(dropMakerPrefix(name));
  const two = words.slice(0, 2).join(" ");
  return MAKER_TWO_WORDS[two] ?? MAKER_WORDS[words[0] ?? ""] ?? OTHER_MAKER;
}
