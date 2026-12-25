// Settings › Models › Providers: start from a provider's free plan (#854, Design System
// "FreePlanProviders"), in the Add provider dialog ("ProvidersList"). A preset fills in the address; the person pastes their own key, which
// goes to the system keychain. Each preset says what the provider does with prompts, from its
// own terms, before the key is pasted. Nothing switches provider or rotates keys.

import { ExternalLink, KeyRound } from "lucide-react";
import { useEffect, useId, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type DataUse, type FreePlanPreset, type ModelCatalog, type Region } from "../ipc/types";
import { Badge, Button, ICON, InlineMessage, TextField } from "./primitives";
import { useToast } from "./toast";

/** A preset's data use for the region the person gave; null while a region is needed. */
export function dataUseFor(p: FreePlanPreset, region: Region | undefined): DataUse | null {
  if (p.data_use.by === "fixed") return p.data_use.data_use;
  if (region === undefined) return null;
  return region === "eea_ch_uk" ? p.data_use.eea_ch_uk : p.data_use.elsewhere;
}

/** The free-plan list, loaded once per screen; null until it arrives or if it can't load. */
export function usePresets(api: Api): FreePlanPreset[] | null {
  const [presets, setPresets] = useState<FreePlanPreset[] | null>(null);
  useEffect(() => {
    api.freePlanPresets().then(setPresets, () => setPresets(null));
  }, [api]);
  return presets;
}

/** One OpenRouter free model: OpenRouter publishes no data-use policy per host. */
export const OPENROUTER_MODEL_USE: DataUse = {
  tone: "neutral",
  label: "Unclear",
  detail: "OpenRouter doesn't say what this model's host does with prompts.",
};

/** Where a free model runs, as OpenRouter names it. */
export function hostsLine(hosts: string[] | null | undefined): string {
  if (hosts === null || hosts === undefined) return "Host not known";
  if (hosts.length === 0) return "OpenRouter names no host";
  return `Hosted by ${hosts.join(", ")}`;
}

export function DataUseBadge({ use }: { use: DataUse }) {
  return <Badge tone={use.tone}>{use.label}</Badge>;
}

function checkedOn(iso: string): string {
  const d = new Date(`${iso}T00:00:00Z`);
  return d.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
}

/**
 * Under the Gemini key, once a region was given in the free-plan setup: what Google's terms
 * say for that region, and a way to change the answer.
 */
export function GeminiRegionRow({
  api,
  catalog,
  onCatalog,
}: {
  api: Api;
  catalog: ModelCatalog;
  onCatalog: (c: ModelCatalog) => void;
}) {
  const presets = usePresets(api);
  const toast = useToast();
  const region = catalog.settings.gemini_region;
  const preset = presets?.find((p) => p.data_use.by === "region") ?? null;
  const id = useId();
  if (region === undefined || preset === null) return null;
  const use = dataUseFor(preset, region);
  return (
    <div className="row">
      <div className="row-main">
        <label className="row-title" htmlFor={id}>
          Free tier: where you are
        </label>
        {use !== null && (
          <span className="free-plan-data">
            <DataUseBadge use={use} />
            <span className="dn-help">{use.detail}</span>
          </span>
        )}
      </div>
      <select
        id={id}
        className="dn-select"
        value={region}
        onChange={(e) => {
          api
            .setGeminiRegion(e.target.value as Region)
            .then(onCatalog, (err: unknown) => toast({ tone: "error", title: errorMessage(err) }));
        }}
      >
        <option value="eea_ch_uk">In the EEA, Switzerland or the UK</option>
        <option value="elsewhere">Elsewhere</option>
      </select>
    </div>
  );
}

/** Where the person is, for Gemini's free-tier terms, and what that means; never guessed. */
export function RegionFieldset({
  region,
  use,
  onChange,
}: {
  region: Region | undefined;
  use: DataUse | null;
  onChange: (r: Region) => void;
}) {
  const name = useId();
  return (
    <fieldset className="dn-field free-plan-region">
      <legend>Where are you?</legend>
      {(
        [
          ["eea_ch_uk", "In the EEA, Switzerland or the UK"],
          ["elsewhere", "Elsewhere"],
        ] as const
      ).map(([value, label]) => (
        <label key={value}>
          <input type="radio" name={name} checked={region === value} onChange={() => onChange(value)} /> {label}
        </label>
      ))}
      <span className="dn-help">Google's terms for free use differ by region. You can change this later.</span>
      {use !== null && (
        <span className="free-plan-data">
          <DataUseBadge use={use} />
          <span className="dn-help">{use.detail}</span>
        </span>
      )}
    </fieldset>
  );
}

/**
 * The free-plan chooser, shown in the Add provider dialog: each preset with what the provider
 * does with what you send, its terms and when that was checked; choosing one asks for the key.
 */
export function FreePlansChooser({
  api,
  catalog,
  onCatalog,
  onBusy,
}: {
  api: Api;
  catalog: ModelCatalog;
  onCatalog: (c: ModelCatalog) => void;
  /** While a key is being saved (the dialog then stays open). */
  onBusy?: (busy: boolean) => void;
}) {
  const [presets, setPresets] = useState<FreePlanPreset[] | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [chosen, setChosen] = useState<string | null>(null);
  const heading = useId();
  useEffect(() => {
    api.freePlanPresets().then(setPresets, (e: unknown) => setFailed(errorMessage(e)));
  }, [api]);
  if (failed !== null) return <InlineMessage tone="error">Couldn't load the free plans. {failed}</InlineMessage>;
  if (presets === null) return null;
  const preset = presets.find((p) => p.id === chosen) ?? null;
  return (
    <>
      <h3 id={heading} className="row-title">
        Start from a free plan
      </h3>
      <div className="free-plans" role="radiogroup" aria-labelledby={heading}>
        {presets.map((p) => (
          <PresetRow
            key={p.id}
            api={api}
            preset={p}
            region={catalog.settings.gemini_region}
            checked={chosen === p.id}
            onChoose={() => setChosen(p.id)}
          />
        ))}
      </div>
      {preset !== null && (
        <PresetSetup
          key={preset.id}
          api={api}
          preset={preset}
          catalog={catalog}
          onCatalog={onCatalog}
          onBusy={onBusy}
          onDone={() => setChosen(null)}
        />
      )}
    </>
  );
}

/** Each free-plan preset aimed at a provider key, by provider id: its data use and terms. */
export function presetFor(presets: FreePlanPreset[] | null, providerId: string): FreePlanPreset | null {
  return presets?.find((p) => p.target.kind === "provider" && p.target.provider_id === providerId) ?? null;
}

export { checkedOn };

function PresetRow({
  api,
  preset: p,
  region,
  checked,
  onChoose,
}: {
  api: Api;
  preset: FreePlanPreset;
  region: Region | undefined;
  checked: boolean;
  onChoose: () => void;
}) {
  const use = dataUseFor(p, region);
  const id = useId();
  return (
    <div className="free-plan">
      <label className="free-plan-main" htmlFor={id}>
        <input id={id} type="radio" name="free-plan" checked={checked} onChange={onChoose} />
        <span>
          <span className="row-title">{p.name}</span>
          <span className="dn-help">
            {p.summary} {p.limits}
          </span>
        </span>
      </label>
      <div className="free-plan-data">
        {use !== null ? (
          <>
            <DataUseBadge use={use} />
            <span className="dn-help">{use.detail}</span>
          </>
        ) : (
          <>
            <Badge tone="neutral">Depends on your region</Badge>
            <span className="dn-help">Used for training and read by people, unless you're in the EEA, Switzerland or the UK.</span>
          </>
        )}
        <Button
          variant="ghost"
          size="sm"
          aria-label={`${p.name}'s terms (opens in your browser)`}
          icon={<ExternalLink {...ICON} aria-hidden="true" />}
          onClick={() => void api.openLink(p.data_use_source).catch(() => undefined)}
        >
          Their terms
        </Button>
      </div>
      <span className="dn-help free-plan-checked">Checked {checkedOn(p.checked)}</span>
    </div>
  );
}

function PresetSetup({
  api,
  preset: p,
  catalog,
  onCatalog,
  onBusy,
  onDone,
}: {
  api: Api;
  preset: FreePlanPreset;
  catalog: ModelCatalog;
  onCatalog: (c: ModelCatalog) => void;
  onBusy?: ((busy: boolean) => void) | undefined;
  onDone: () => void;
}) {
  const toast = useToast();
  const byRegion = p.data_use.by === "region";
  const [region, setRegion] = useState<Region | undefined>(catalog.settings.gemini_region);
  const [key, setKey] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<string | null>(null);
  const use = dataUseFor(p, region);

  const save = async () => {
    if (byRegion && region === undefined) {
      setError("Say where you are first.");
      return;
    }
    if (key.trim() === "") {
      setError("Paste the key first.");
      return;
    }
    if (use?.tone === "warning" && !confirming) {
      setConfirming(true);
      return;
    }
    setBusy(true);
    onBusy?.(true);
    setError(null);
    try {
      let models: number;
      if (p.target.kind === "server") {
        const c = await api.addFreePlanServer(p.id, key);
        onCatalog(c);
        models = c.remote_servers.find((r) => r.preset === p.id)?.models.length ?? 0;
      } else {
        if (region !== undefined) onCatalog(await api.setGeminiRegion(region));
        onCatalog(await api.setProviderKey(p.target.provider_id, key));
        models = await api.checkProviderKey(p.target.provider_id);
      }
      setKey("");
      setResult(`Works: ${p.name} lists ${models} model${models === 1 ? "" : "s"}.`);
      toast({ tone: "success", title: `${p.name} is set up` });
    } catch (e) {
      setConfirming(false);
      setError(errorMessage(e));
    } finally {
      setBusy(false);
      onBusy?.(false);
    }
  };

  return (
    <form
      className="free-plan-setup"
      aria-label={`Set up ${p.name}`}
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      {byRegion && (
        <RegionFieldset
          region={region}
          use={use}
          onChange={(value) => {
            setRegion(value);
            setConfirming(false);
            if (error !== null) setError(null);
          }}
        />
      )}
      <div className="row row-form">
        <TextField
          className="row-main"
          label={`${p.name} API key`}
          type="password"
          autoComplete="off"
          spellCheck={false}
          placeholder="Paste API key"
          value={key}
          error={error}
          help="Saved in your system keychain. It isn't shown again."
          onChange={(e) => {
            setKey(e.target.value);
            setConfirming(false);
            if (error !== null) setError(null);
          }}
        />
        <div className="row-actions">
          <Button
            variant="ghost"
            aria-label={`Get a key from ${p.name} (opens in your browser)`}
            icon={<ExternalLink {...ICON} aria-hidden="true" />}
            onClick={() => void api.openLink(p.key_url).catch(() => undefined)}
          >
            Get a key
          </Button>
        </div>
      </div>
      {confirming && use !== null && (
        <InlineMessage tone="warning">{use.detail}</InlineMessage>
      )}
      <div className="row-actions free-plan-actions">
        <Button type="submit" variant="secondary" loading={busy} icon={<KeyRound {...ICON} aria-hidden="true" />}>
          {confirming ? "Use it anyway" : "Save and test"}
        </Button>
        <Button variant="ghost" onClick={confirming ? () => setConfirming(false) : onDone}>
          {confirming ? "Back" : "Cancel"}
        </Button>
      </div>
      {result !== null && (
        <div role="status">
          <InlineMessage tone="success">{result}</InlineMessage>
        </div>
      )}
    </form>
  );
}
