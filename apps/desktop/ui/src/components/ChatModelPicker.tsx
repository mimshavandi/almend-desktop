// The chat's own model, in the chat header (#878, Design System "ChatModelPicker"; the menu's layout is
// "ModelPickerByMaker": a search field, then one row per model maker with its models in a submenu). Each
// model shows what its provider does with prompts (#873). Picking one changes this chat
// only; the New chats slot in Settings › Models stays the default for new chats, and "Use for
// new chats" sets it to this chat's model, and "Use for background jobs" sets the model that
// jobs without a chat use (ModelTasks, #1667). A chat whose own model is gone says "Model not found".

import * as RMenu from "@radix-ui/react-dropdown-menu";
import * as RTooltip from "@radix-ui/react-tooltip";
import { Check, ChevronDown, ChevronLeft, ChevronRight, Search, X } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import type { DataUse, FreePlanPreset, ModelCatalog } from "../ipc/types";
import { OTHER_MAKER, chatModelNotFound, describeModel, displayName, goneModelName, modelMaker, providerName, uploadLine } from "../models";
import { compareSentence, fileDetails, idPart, plainLabels, type FileCopy, type FileDetails } from "../modelFiles";
import { FileTip } from "./FileTip";
import { DataUseBadge, OPENROUTER_MODEL_USE, dataUseFor, hostsLine } from "./FreePlans";
import { ModelBadge } from "./ModelBadge";
import { NotOnListBadge } from "./NotOnList";
import { Badge, ICON, InlineMessage } from "./primitives";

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
  /** A file on this computer (#1726): how it differs from the other copies of its model, and its details. */
  file: PickerFile | null;
}

/** What the menu says of a model file: a plain line (`null` for a model with one copy) and the details behind the ⓘ. */
export interface PickerFile {
  plain: string | null;
  details: FileDetails;
  quant: string;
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
  // The files on this computer that can be picked, compared with the other copies of the same model: what the menu
  // lists, nothing else.
  const fileOf = (m: ModelCatalog["models"][number]) =>
    m.capabilities.includes("chat") && m.available ? catalog.local_models.find((r) => r.model_ref === m.model_ref) : undefined;
  const copies: FileCopy[] = models.flatMap((m) => {
    const r = fileOf(m);
    return r === undefined ? [] : [{ id: m.model_ref, group: `${displayName(m.model_ref, catalog, false)}|${Math.round(r.params_b)}`, quant: r.quant, size: r.size }];
  });
  const plain = plainLabels(copies);
  for (const m of models) {
    if (!m.capabilities.includes("chat")) continue;
    // A model turned off isn't offered (#1964); the chat's own stays in view, marked "Turned off".
    if (m.off === true && m.model_ref !== current) continue;
    const [scheme, a = ""] = m.model_ref.split(":");
    let key = "local";
    let name = "On this device";
    let use: DataUse | null = null;
    let modelUse: DataUse | null = null;
    let note: string | null = null;
    let source: string | null = null;
    const local = catalog.local_models.find((r) => r.model_ref === m.model_ref);
    const unlisted = local !== undefined && !local.on_list;
    const row = fileOf(m);
    // A file is named without its format: how it differs from its other copies is the plain line, the format is in the ⓘ.
    const label = displayName(m.model_ref, catalog, row === undefined);
    const file: PickerFile | null =
      row === undefined
        ? null
        : {
            plain: plain.get(m.model_ref) ?? null,
            quant: row.quant,
            details: fileDetails({
              name: label,
              quant: row.quant,
              size: row.size,
              paramsB: row.params_b > 0 ? row.params_b : null,
              fit: row.fit,
              compute: catalog.compute,
              compare: compareSentence({ id: m.model_ref, group: `${label}|${Math.round(row.params_b)}`, quant: row.quant, size: row.size }, copies),
            }),
          };
    const found = catalog.local_models.find((r) => r.origin === "hf_cache" && !r.on_list && r.model_ref === m.model_ref);
    if (found !== undefined) {
      // A file from the Hugging Face cache: named like the catalog's models, with whose upload it is (#1049).
      key = "found";
      name = "Found on this computer";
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
    g.options.push({ ref: m.model_ref, label: label || m.label, available: m.available, use: modelUse, note, source, unlisted, offNote, file });
    groups.set(key, g);
  }
  const all = [...groups.values()];
  const rest = all.filter((g) => g.key !== "local" && g.key !== "found");
  return [...all.filter((g) => g.key === "local"), ...all.filter((g) => g.key === "found"), ...rest];
}

/** One model in the picker: its group (where it runs), its option and who made it. */
export interface PickerRow {
  g: PickerGroup;
  o: PickerOption;
  maker: string;
}

/** Every model in `groups` with its maker. */
export function pickerRows(groups: PickerGroup[], catalog: ModelCatalog): PickerRow[] {
  return groups.flatMap((g) => g.options.map((o) => ({ g, o, maker: modelMaker(o.ref, catalog) })));
}

/** The makers in `rows`, A to Z, with "Other models" last. */
export function makersOf(rows: PickerRow[]): string[] {
  const all = [...new Set(rows.map((r) => r.maker))].sort((a, b) => a.localeCompare(b));
  return [...all.filter((m) => m !== OTHER_MAKER), ...all.filter((m) => m === OTHER_MAKER)];
}

/** Where a model runs, as its row's second line says it. */
export function whereItRuns(r: PickerRow): string {
  if (r.g.key === "local") return "On this device";
  if (r.g.key === "found") return r.o.source ?? "On this device";
  if (r.g.key.startsWith("byok:")) return `${r.g.name}'s API`;
  return r.g.name;
}

/**
 * The models matching `query` across every model, flat: names that start with it, then names that contain it, then
 * matches on the maker or where it runs only. Case is ignored.
 */
export function searchModels(rows: PickerRow[], query: string): PickerRow[] {
  const q = query.trim().toLowerCase();
  if (q === "") return [];
  const rank = (r: PickerRow): number => {
    const name = r.o.label.toLowerCase();
    if (name.startsWith(q)) return 0;
    if (name.includes(q)) return 1;
    // A file's format and its plain line are in the name's place now: searching "Q4_K_M" or "smaller" still finds it.
    const rest = `${r.maker} ${r.g.name} ${whereItRuns(r)} ${r.o.file?.quant ?? ""} ${r.o.file?.plain ?? ""}`.toLowerCase();
    return rest.includes(q) ? 2 : -1;
  };
  return rows
    .map((r) => ({ r, k: rank(r) }))
    .filter((x) => x.k >= 0)
    .sort((a, b) => a.k - b.k)
    .map((x) => x.r);
}

/** Below this width there's no room for a submenu beside the menu: a maker's models replace the list instead. */
export const NARROW = 480;

function useNarrow(): boolean {
  const [narrow, setNarrow] = useState(() => typeof window !== "undefined" && window.innerWidth < NARROW);
  useEffect(() => {
    const on = () => setNarrow(window.innerWidth < NARROW);
    window.addEventListener("resize", on);
    return () => window.removeEventListener("resize", on);
  }, []);
  return narrow;
}

export function ChatModelPicker({
  catalog,
  presets,
  model,
  defaultModel,
  backgroundModel,
  streaming,
  limited,
  open,
  onOpenChange,
  onPick,
  onSetDefault,
  onSetBackground,
  onSetUp,
}: {
  catalog: ModelCatalog | null;
  presets: FreePlanPreset[] | null;
  /** This chat's model. */
  model: string | null;
  /** The New chats slot's model: the default for new chats. */
  defaultModel: string | null;
  /** The Background slot's model: what jobs without a chat use. */
  backgroundModel: string | null;
  /** A reply is streaming: no switch until it ends. */
  streaming: boolean;
  /** Models at a provider's limit, with when it resets ("17:05"), from this chat's answers. */
  limited: Record<string, string>;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onPick: (ref: string) => void;
  /** Makes `ref` (named `label` in the picker) the New chats slot's model. */
  onSetDefault: (ref: string, label: string) => void;
  /** Makes `ref` the Background slot's model. */
  onSetBackground: (ref: string, label: string) => void;
  onSetUp: () => void;
}) {
  const [query, setQuery] = useState("");
  const [openMaker, setOpenMaker] = useState<string | null>(null);
  const narrow = useNarrow();
  const search = useRef<HTMLInputElement>(null);
  const listId = useId();
  const info = describeModel(model, catalog);
  const groups = catalog === null ? [] : pickerGroups(catalog, presets, model);
  const rows = catalog === null ? [] : pickerRows(groups, catalog);
  const makers = makersOf(rows);
  const current = rows.find((r) => r.o.ref === model);
  const use = current?.o.use ?? current?.g.use ?? null;
  // This chat's own model is gone (removed, renamed, or its provider no longer offers it).
  const notFound = chatModelNotFound(catalog, model);
  const name = notFound
    ? "Model for this chat: not found."
    : `Model for this chat: ${info?.text ?? "No model"}.${use !== null ? ` ${use.label}.` : ""}`;
  const matches = searchModels(rows, query);
  const searching = query.trim() !== "";
  // A maker that's no longer there (its last model removed) shows the makers again, not an empty list.
  const shownMaker = openMaker !== null && makers.includes(openMaker) ? openMaker : null;
  // However the menu closes (its own Esc, or the parent), it opens fresh next time.
  useEffect(() => {
    if (open) return;
    setQuery("");
    setOpenMaker(null);
  }, [open]);
  // The menu opens with focus in the search field, after the menu has focused itself.
  useEffect(() => {
    if (!open) return;
    const t = window.setTimeout(() => search.current?.focus(), 0);
    return () => window.clearTimeout(t);
  }, [open]);

  /** While the person types in the search field, a pointer resting over a row doesn't take focus from it. */
  const keepTyping = (e: React.PointerEvent) => {
    if (searching && document.activeElement === search.current) e.preventDefault();
  };

  /** Keys on a row: Up on the first row goes back to the search field; Home and End go to the first and last row;
   * letters, digits and Backspace go to the field and filter, instead of the menu's type-ahead. Space and Enter
   * still pick. */
  const rowKeys = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const field = search.current;
    if (field === null || e.target === field || !(e.target instanceof HTMLElement)) return;
    // Submenus render in a portal but their events bubble here: each menu's keys stay within its own rows.
    const list = e.target.closest<HTMLElement>('[role="menu"]');
    if (list === null) return;
    const inSubmenu = list !== e.currentTarget;
    const rows = [...list.querySelectorAll<HTMLElement>('[role^="menuitem"]')].filter(
      (r) => r.closest('[role="menu"]') === list,
    );
    if (e.key === "ArrowUp" && !inSubmenu && rows[0] === e.target) {
      e.preventDefault();
      e.stopPropagation();
      field.focus();
      return;
    }
    if (e.key === "Home" || e.key === "End") {
      e.preventDefault();
      e.stopPropagation();
      (e.key === "Home" ? rows[0] : rows.at(-1))?.focus();
      return;
    }
    const printable = e.key.length === 1 && e.key !== " " && !e.ctrlKey && !e.metaKey && !e.altKey;
    if (printable || e.key === "Backspace") {
      e.preventDefault();
      e.stopPropagation();
      setQuery((q) => (printable ? q + e.key : q.slice(0, -1)));
      field.focus();
      // From a submenu, the search closes it; its closing must not take focus back to its maker row.
      if (inSubmenu) window.setTimeout(() => field.focus(), 0);
    }
  };

  const trigger = (
    <button
      type="button"
      className="model-picker"
      // The first-run guide's "Choose it for chat" points here while no model is the default for new chats.
      {...(defaultModel === null ? { "data-tour": "choose-model" } : {})}
      aria-label={streaming ? `${name} Wait for the reply to finish, or stop it.` : name}
      aria-disabled={streaming || undefined}
      disabled={streaming}
    >
      {notFound ? <Badge tone="warning">Model not found</Badge> : <ModelBadge info={info} />}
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

  /** One model row: a check column on every row, so names line up; a second line saying where it runs. */
  const option = (r: PickerRow, withMaker: boolean) => {
    const { o } = r;
    const reset = limited[o.ref];
    const where = withMaker ? `${r.maker} · ${whereItRuns(r)}` : whereItRuns(r);
    const groupUse = withMaker ? r.g.use : null;
    const shownUse = o.use ?? groupUse;
    // A provider's model that its list no longer has: it says why, and can't be picked or "set up".
    if (!o.available && o.offNote !== null) {
      return (
        <RMenu.Item
          key={o.ref}
          className="dn-menu-item model-picker-item"
          aria-label={`${o.label}, ${o.offNote}. Can't be picked.`}
          disabled
        >
          <span className="dn-menu-check-slot" aria-hidden="true" />
          <span className="model-picker-off model-picker-label">
            {o.label}
            <span className="dn-help model-picker-source">{o.offNote}</span>
          </span>
        </RMenu.Item>
      );
    }
    if (!o.available) {
      return (
        <RMenu.Item
          key={o.ref}
          className="dn-menu-item model-picker-item"
          aria-label={`${o.label}, ${where}, not set up. Set up opens Settings › Models.`}
          onSelect={onSetUp}
          onPointerMove={keepTyping}
        >
          <span className="dn-menu-check-slot" aria-hidden="true" />
          <span className="model-picker-off model-picker-label">
            {o.label}
            <span className="dn-help model-picker-source">{where}</span>
            {o.unlisted && <NotOnListBadge short />}
          </span>
          <span className="dn-menu-hint">Set up</span>
        </RMenu.Item>
      );
    }
    const spoken = [o.label, o.file?.plain, where, shownUse?.label, reset !== undefined ? `Limit reached, resets ${reset}` : undefined]
      .filter((x) => x !== undefined && x !== null)
      .join(", ");
    const tipId = `${listId}-file-${idPart(o.ref)}`;
    return (
      <RMenu.RadioItem
        key={o.ref}
        value={o.ref}
        className="dn-menu-item model-picker-item"
        aria-label={spoken}
        {...(o.file !== null ? { "aria-describedby": tipId } : {})}
        onPointerMove={keepTyping}
      >
        <span className="dn-menu-check-slot" aria-hidden="true">
          <RMenu.ItemIndicator className="dn-menu-check">
            <Check {...ICON} />
          </RMenu.ItemIndicator>
        </span>
        <span className="model-picker-label">
          {o.label}
          {o.file?.plain != null && <span className="dn-help mf-plain">{o.file.plain}</span>}
          {o.ref === defaultModel && <span className="dn-menu-hint"> · Default for new chats</span>}
          {o.ref === backgroundModel && (
            <span className="dn-menu-hint">
              {" · Used for background jobs"}
              {providerName(o.ref, catalog) !== null && ` · sends data to ${providerName(o.ref, catalog)}`}
            </span>
          )}
          <span className="dn-help model-picker-source">{where}</span>
          {o.unlisted && <NotOnListBadge short />}
          {shownUse !== null && (
            <span className="model-picker-use">
              <DataUseBadge use={shownUse} />
              {o.note !== null && <span className="dn-help">{o.note}</span>}
            </span>
          )}
          {reset !== undefined && <span className="dn-menu-hint">Limit reached · resets {reset}</span>}
        </span>
        {o.file !== null && <FileTip kind="menu" id={tipId} details={o.file.details} label="" />}
      </RMenu.RadioItem>
    );
  };

  /** A maker's models, grouped by where they run, each group with its data-use words. */
  const makerModels = (maker: string) =>
    groups
      .map((g) => ({ g, mine: rows.filter((r) => r.g === g && r.maker === maker) }))
      .filter((x) => x.mine.length > 0)
      .map(({ g, mine }, i) => (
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
          {mine.map((r) => option(r, false))}
        </RMenu.Group>
      ));

  const count = (maker: string) => rows.filter((r) => r.maker === maker).length;
  const holdsCurrent = (maker: string) => current?.maker === maker;
  const makerLabel = (maker: string) => {
    const n = count(maker);
    return `${maker}, ${n === 1 ? "1 model" : `${n} models`}${holdsCurrent(maker) ? ", has this chat's model" : ""}`;
  };
  const makerText = (maker: string) => (
    <span className="model-picker-label">
      {maker} <span className="dn-menu-hint">· {count(maker)}</span>
      {holdsCurrent(maker) && current !== undefined && (
        <span className="dn-help model-picker-source">This chat: {displayName(current.o.ref, catalog)}</span>
      )}
    </span>
  );

  let body;
  if (searching) {
    body =
      matches.length === 0 ? (
        <p className="model-picker-empty">No models match ‘{query.trim()}’.</p>
      ) : (
        matches.map((r) => option(r, true))
      );
  } else if (makers.length <= 1) {
    body = makers.map((m) => makerModels(m));
  } else if (narrow) {
    body =
      shownMaker === null ? (
        makers.map((m) => (
          <RMenu.Item
            key={m}
            className="dn-menu-item model-picker-item"
            aria-label={makerLabel(m)}
            onSelect={(e) => {
              e.preventDefault();
              setOpenMaker(m);
            }}
            onKeyDown={(e) => {
              if (e.key === "ArrowRight") {
                e.preventDefault();
                setOpenMaker(m);
              }
            }}
          >
            <span className="dn-menu-check-slot" aria-hidden="true" />
            {makerText(m)}
            <ChevronRight {...ICON} className="dn-menu-chevron" aria-hidden="true" />
          </RMenu.Item>
        ))
      ) : (
        <>
          <RMenu.Item
            className="dn-menu-item model-picker-item"
            aria-label="Back to makers"
            onSelect={(e) => {
              e.preventDefault();
              setOpenMaker(null);
            }}
            onKeyDown={(e) => {
              if (e.key === "ArrowLeft") {
                e.preventDefault();
                setOpenMaker(null);
              }
            }}
          >
            <span className="dn-menu-check-slot" aria-hidden="true">
              <ChevronLeft {...ICON} />
            </span>
            <span className="model-picker-label">Makers</span>
          </RMenu.Item>
          <RMenu.Separator className="dn-menu-sep" />
          {makerModels(shownMaker)}
        </>
      );
  } else {
    body = makers.map((m) => (
      <RMenu.Sub key={m}>
        <RMenu.SubTrigger className="dn-menu-item model-picker-item" aria-label={makerLabel(m)}>
          <span className="dn-menu-check-slot" aria-hidden="true" />
          {makerText(m)}
          <ChevronRight {...ICON} className="dn-menu-chevron" aria-hidden="true" />
        </RMenu.SubTrigger>
        <RMenu.Portal>
          <RMenu.SubContent className="dn-menu model-picker-menu" sideOffset={4} alignOffset={-4}>
            <RMenu.RadioGroup value={model ?? ""} onValueChange={(ref) => ref !== model && onPick(ref)}>
              {makerModels(m)}
            </RMenu.RadioGroup>
          </RMenu.SubContent>
        </RMenu.Portal>
      </RMenu.Sub>
    ));
  }

  const cloudProvider = model === null ? null : providerName(model, catalog);
  const cloudId = `${listId}-cloud`;
  /** "Use for <task>", or, when this chat's model already has it, a disabled-looking row that is still focusable. */
  const taskItem = (task: "new chats" | "background jobs", already: boolean, set: () => void, label: string) =>
    already ? (
      <RMenu.Item
        className="dn-menu-item"
        aria-disabled="true"
        aria-label={`This chat's model is already used for ${task}.`}
        onSelect={(e) => e.preventDefault()}
      >
        <span className="dn-menu-check-slot" aria-hidden="true">
          <Check {...ICON} />
        </span>
        Used for {task}
      </RMenu.Item>
    ) : (
      <RMenu.Item
        className="dn-menu-item"
        aria-label={`Use ${label} for ${task}`}
        {...(task === "background jobs" && cloudProvider !== null ? { "aria-describedby": cloudId } : {})}
        onSelect={set}
      >
        Use for {task}
      </RMenu.Item>
    );

  return (
    <RMenu.Root open={open} onOpenChange={onOpenChange}>
      <RMenu.Trigger asChild>{trigger}</RMenu.Trigger>
      <RMenu.Portal>
        <RMenu.Content
          className="dn-menu model-picker-menu"
          align="end"
          sideOffset={4}
          // The popup holds the search field, a status line and the menu: the field and the status sit outside
          // the menu, so screen readers reach them as a field and a live region, not as menu items.
          role="dialog"
          aria-label="Choose a model for this chat"
          onEscapeKeyDown={(e) => {
            // The menu hears Esc before the field does: with text in the search, Esc clears it and the menu stays.
            if (query !== "") {
              e.preventDefault();
              setQuery("");
              search.current?.focus();
            }
          }}
        >
          {rows.length > 1 && (
            <div className="model-picker-search">
              <Search {...ICON} aria-hidden="true" />
              <input
                ref={search}
                type="text"
                role="combobox"
                aria-expanded="true"
                aria-controls={listId}
                aria-autocomplete="list"
                aria-label="Search models"
                placeholder="Search models"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Escape" && query !== "") {
                    // Esc clears the search first; the next one closes the menu.
                    e.preventDefault();
                    e.stopPropagation();
                    setQuery("");
                    return;
                  }
                  if (e.key === "ArrowDown") {
                    // Into the rows below; Up on the first row comes back here.
                    e.preventDefault();
                    e.stopPropagation();
                    document.getElementById(listId)?.querySelector<HTMLElement>('[role^="menuitem"]')?.focus();
                    return;
                  }
                  // Letters go to the field, not to the menu's type-ahead.
                  if (e.key !== "Escape" && e.key !== "Tab") e.stopPropagation();
                }}
              />
              {query !== "" && (
                <button
                  type="button"
                  className="model-picker-clear"
                  aria-label="Clear search"
                  onClick={() => {
                    setQuery("");
                    search.current?.focus();
                  }}
                >
                  <X {...ICON} aria-hidden="true" />
                </button>
              )}
            </div>
          )}
          <span className="sr-only" role="status">
            {searching ? (matches.length === 1 ? "1 model" : `${matches.length} models`) : ""}
          </span>
          {notFound && (
            <InlineMessage tone="warning">
              {"This chat's model, "}
              {model !== null && (
                <span title={model}>{goneModelName(model, catalog)}</span>
              )}
              {model === null && "its model"}
              {", isn't available. Choose another to continue."}
            </InlineMessage>
          )}
          <div id={listId} role="menu" aria-label="Model for this chat" onKeyDown={rowKeys}>
            <RMenu.RadioGroup value={model ?? ""} onValueChange={(ref) => ref !== model && onPick(ref)}>
              {body}
            </RMenu.RadioGroup>
            <RMenu.Separator className="dn-menu-sep" />
            {model !== null && current?.o.available === true && !(searching && matches.length === 0) && (
              <>
                {taskItem("new chats", model === defaultModel, () => onSetDefault(model, displayName(model, catalog)), displayName(model, catalog))}
                {taskItem("background jobs", model === backgroundModel, () => onSetBackground(model, displayName(model, catalog)), displayName(model, catalog))}
                {cloudProvider !== null && model !== backgroundModel && (
                  <p id={cloudId} className="dn-help model-picker-note">
                    Background jobs would send what they read to {cloudProvider}.
                  </p>
                )}
              </>
            )}
            <RMenu.Item className="dn-menu-item" onSelect={onSetUp}>
              Manage models…
            </RMenu.Item>
          </div>
        </RMenu.Content>
      </RMenu.Portal>
    </RMenu.Root>
  );
}
