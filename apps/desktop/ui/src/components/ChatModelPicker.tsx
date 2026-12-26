// The chat's own model, in the chat header (#878, Design System "ChatModelPicker"). Each
// model shows what its provider does with prompts (#873). Picking one changes this chat
// only; the New chats slot in Settings › Models stays the default for new chats, and "Use for
// new chats" sets it to this chat's model.

import * as RMenu from "@radix-ui/react-dropdown-menu";
import * as RTooltip from "@radix-ui/react-tooltip";
import { Check, ChevronDown } from "lucide-react";
import type { DataUse, FreePlanPreset, ModelCatalog } from "../ipc/types";
import { cachedName, describeModel, uploadLine } from "../models";
import { DataUseBadge, OPENROUTER_MODEL_USE, dataUseFor, hostsLine } from "./FreePlans";
import { ModelBadge } from "./ModelBadge";
import { NotOnListBadge } from "./NotOnList";
import { ICON } from "./primitives";

export interface PickerGroup {
  key: string;
  name: string;
  use: DataUse | null;
  options: PickerOption[];
}

export interface PickerOption {
  ref: string;
  label: string;
  available: boolean;
  /** Per model, where a provider's models differ (OpenRouter free models). */
  use: DataUse | null;
  note: string | null;
  /** Files found on this computer: whose upload it is ("From Qwen on Hugging Face"). */
  source: string | null;
  /** A model that isn't in Almend's list: the label says so (#1248). */
  unlisted: boolean;
  /** Why a model that can't be picked can't ("No longer offered by OpenAI"); `null`: it isn't set up. */
  offNote: string | null;
}

/**
 * This chat's provider model when the provider's list for the saved key doesn't have it: kept in view, marked,
 * never swapped for another. `undefined` when it's in the catalog, or isn't a provider model with a saved key.
 */
function missingProviderModel(catalog: ModelCatalog, ref: string): ModelCatalog["models"][number] | undefined {
  if (catalog.models.some((m) => m.model_ref === ref)) return undefined;
  const [scheme, providerId = "", ...rest] = ref.split(":");
  const p = catalog.providers.find((x) => x.id === providerId);
  if (scheme !== "byok" || p === undefined || p.key !== "saved") return undefined;
  const modelId = rest.join(":");
  const note = p.models_error ?? (p.models_listing ? `Still listing ${p.name}'s models` : `No longer offered by ${p.name}`);
  return { model_ref: ref, label: `${p.name} · ${modelId}`, source: "byok", capabilities: ["chat"], available: false, note, thinking_levels: [], thinking_always_on: false };
}

/** The chat models set up, grouped by where they run: this device, then each provider or server. */
export function pickerGroups(
  catalog: ModelCatalog,
  presets: FreePlanPreset[] | null,
  current: string | null = null,
): PickerGroup[] {
  const groups = new Map<string, PickerGroup>();
  const models = [...catalog.models];
  const missing = current === null ? undefined : missingProviderModel(catalog, current);
  if (missing !== undefined) models.push(missing);
  for (const m of models) {
    if (!m.capabilities.includes("chat")) continue;
    const [scheme, a = ""] = m.model_ref.split(":");
    let key = "local";
    let name = "On this device";
    let use: DataUse | null = null;
    let modelUse: DataUse | null = null;
    let note: string | null = null;
    let source: string | null = null;
    const local = catalog.local_models.find((r) => r.model_ref === m.model_ref);
    const unlisted = local !== undefined && !local.on_list;
    let label = describeModel(m.model_ref, catalog)?.text.split(" · ").slice(1).join(" · ") ?? m.label;
    const found = catalog.local_models.find((r) => r.origin === "hf_cache" && !r.on_list && r.model_ref === m.model_ref);
    if (found !== undefined) {
      // A file from the Hugging Face cache: named like the catalog's models, with whose upload it is (#1049).
      key = "found";
      name = "Found on this computer";
      label = found.quant === "" ? cachedName(found.repo) : `${cachedName(found.repo)} · ${found.quant}`;
      source = uploadLine(found.repo);
    } else if (scheme === "byok") {
      key = `byok:${a}`;
      name = catalog.providers.find((p) => p.id === a)?.name ?? a;
      if (a === "gemini") {
        const preset = presets?.find((p) => p.data_use.by === "region") ?? null;
        use = preset === null ? null : dataUseFor(preset, catalog.settings.gemini_region);
      }
    } else if (scheme === "remote") {
      const server = catalog.remote_servers.find((s) => s.id === a);
      key = `remote:${a}`;
      name = server?.name ?? a;
      const preset = presets?.find((p) => p.id === server?.preset) ?? null;
      if (preset !== null) use = dataUseFor(preset, undefined);
      if (server?.preset === "openrouter-free") {
        modelUse = OPENROUTER_MODEL_USE;
        note = hostsLine(server.models.find((x) => x.model_ref === m.model_ref)?.hosts);
      }
    }
    const g = groups.get(key) ?? { key, name, use, options: [] };
    const offNote = m.available || scheme !== "byok" ? null : m.note;
    g.options.push({ ref: m.model_ref, label: label || m.label, available: m.available, use: modelUse, note, source, unlisted, offNote });
    groups.set(key, g);
  }
  const all = [...groups.values()];
  const rest = all.filter((g) => g.key !== "local" && g.key !== "found");
  return [...all.filter((g) => g.key === "local"), ...all.filter((g) => g.key === "found"), ...rest];
}

export function ChatModelPicker({
  catalog,
  presets,
  model,
  defaultModel,
  streaming,
  limited,
  open,
  onOpenChange,
  onPick,
  onSetDefault,
  onSetUp,
}: {
  catalog: ModelCatalog | null;
  presets: FreePlanPreset[] | null;
  /** This chat's model. */
  model: string | null;
  /** The New chats slot's model: the default for new chats. */
  defaultModel: string | null;
  /** A reply is streaming: no switch until it ends. */
  streaming: boolean;
  /** Models at a provider's limit, with when it resets ("17:05"), from this chat's answers. */
  limited: Record<string, string>;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onPick: (ref: string) => void;
  /** Makes `ref` (named `label` in the picker) the New chats slot's model. */
  onSetDefault: (ref: string, label: string) => void;
  onSetUp: () => void;
}) {
  const info = describeModel(model, catalog);
  const groups = catalog === null ? [] : pickerGroups(catalog, presets, model);
  const current = groups.flatMap((g) => g.options.map((o) => ({ g, o }))).find((x) => x.o.ref === model);
  const use = current?.o.use ?? current?.g.use ?? null;
  const name = `Model for this chat: ${info?.text ?? "No model"}.${use !== null ? ` ${use.label}.` : ""}`;
  const trigger = (
    <button
      type="button"
      className="model-picker"
      aria-label={streaming ? `${name} Wait for the reply to finish, or stop it.` : name}
      aria-disabled={streaming || undefined}
      disabled={streaming}
    >
      <ModelBadge info={info} />
      <ChevronDown {...ICON} aria-hidden="true" />
    </button>
  );
  if (streaming) {
    return (
      <RTooltip.Root>
        <RTooltip.Trigger asChild>
          <span tabIndex={0}>{trigger}</span>
        </RTooltip.Trigger>
        <RTooltip.Portal>
          <RTooltip.Content className="dn-tooltip" sideOffset={6}>
            Wait for the reply to finish, or stop it
          </RTooltip.Content>
        </RTooltip.Portal>
      </RTooltip.Root>
    );
  }
  return (
    <RMenu.Root open={open} onOpenChange={onOpenChange}>
      <RMenu.Trigger asChild>{trigger}</RMenu.Trigger>
      <RMenu.Portal>
        <RMenu.Content className="dn-menu model-picker-menu" align="end" sideOffset={4}>
          <RMenu.RadioGroup value={model ?? ""} onValueChange={(ref) => ref !== model && onPick(ref)}>
            {groups.map((g, i) => (
              <RMenu.Group key={g.key}>
                {i > 0 && <RMenu.Separator className="dn-menu-sep" />}
                <RMenu.Label className="model-picker-group">
                  <span className="model-picker-name">{g.name}</span>
                  {g.use !== null && (
                    <span className="model-picker-use">
                      <DataUseBadge use={g.use} />
                      <span className="dn-help">{g.use.detail}</span>
                    </span>
                  )}
                </RMenu.Label>
                {g.options.map((o) => {
                  const reset = limited[o.ref];
                  return o.available ? (
                    <RMenu.RadioItem key={o.ref} value={o.ref} className="dn-menu-item model-picker-item">
                      <span className="dn-menu-check-slot">
                        <RMenu.ItemIndicator className="dn-menu-check">
                        <Check {...ICON} aria-hidden="true" />
                        </RMenu.ItemIndicator>
                      </span>
                      <span className="model-picker-label">
                        {o.label}
                        {o.ref === defaultModel && <span className="dn-menu-hint"> · Default for new chats</span>}
                        {o.source !== null && <span className="dn-help model-picker-source">{o.source}</span>}
                        {o.unlisted && <NotOnListBadge short />}
                        {o.use !== null && (
                          <span className="model-picker-use">
                            <DataUseBadge use={o.use} />
                            {o.note !== null && <span className="dn-help">{o.note}</span>}
                          </span>
                        )}
                        {reset !== undefined && <span className="dn-menu-hint">Limit reached · resets {reset}</span>}
                      </span>
                    </RMenu.RadioItem>
                  ) : o.offNote !== null ? (
                    <RMenu.Item
                      key={o.ref}
                      className="dn-menu-item model-picker-item"
                      aria-label={`${o.label}, ${o.offNote}. Can't be picked.`}
                      disabled
                    >
                      <span className="model-picker-off model-picker-label">
                        {o.label}
                        <span className="dn-help model-picker-source">{o.offNote}</span>
                      </span>
                    </RMenu.Item>
                  ) : (
                    <RMenu.Item
                      key={o.ref}
                      className="dn-menu-item model-picker-item"
                      aria-label={`${o.label}, not set up. Set up opens Settings › Models.`}
                      onSelect={onSetUp}
                    >
                      <span className="model-picker-off model-picker-label">
                        {o.label}
                        {o.source !== null && <span className="dn-help model-picker-source">{o.source}</span>}
                        {o.unlisted && <NotOnListBadge short />}
                      </span>
                      <span className="dn-menu-hint">Set up</span>
                    </RMenu.Item>
                  );
                })}
              </RMenu.Group>
            ))}
          </RMenu.RadioGroup>
          <RMenu.Separator className="dn-menu-sep" />
          {model !== null && model !== defaultModel && current?.o.available === true && (
            <RMenu.Item
              className="dn-menu-item"
              aria-label={`Use ${current.o.label} for new chats`}
              onSelect={() => onSetDefault(model, current.o.label)}
            >
              Use for new chats
            </RMenu.Item>
          )}
          <RMenu.Item className="dn-menu-item" onSelect={onSetUp}>
            Manage models…
          </RMenu.Item>
        </RMenu.Content>
      </RMenu.Portal>
    </RMenu.Root>
  );
}
