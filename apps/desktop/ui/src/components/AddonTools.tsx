import { useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type AddonToolView } from "../ipc/types";
import { ConfirmDialog } from "./ConfirmDialog";
import { InlineMessage, Switch } from "./primitives";
import { RiskBadge } from "./ToolCards";

/** "Tools it adds": what an add-on gives models to call, with the person's "Always ask first" mark. */
export function AddonTools({
  api,
  id,
  name,
  tools,
  off,
  onChanged,
}: {
  api: Api;
  id: string;
  name: string;
  tools: AddonToolView[];
  /** The add-on is off: its tools aren't offered, and the marks stay. */
  off: boolean;
  onChanged: () => void;
}) {
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [stopAsking, setStopAsking] = useState<AddonToolView | null>(null);
  const trigger = useRef<HTMLElement | null>(null);

  const set = async (t: AddonToolView, on: boolean) => {
    setBusy(t.name);
    setError(null);
    try {
      await api.addonSetToolAlwaysAsk(id, t.name, on);
    } catch (e) {
      setError(`Couldn't save. Try again. ${errorMessage(e)}`);
    }
    setBusy(null);
    onChanged();
  };

  return (
    <section className="card" aria-labelledby="addon-tools-h">
      <h3 id="addon-tools-h">Tools it adds</h3>
      <p className="dn-help">
        What {name} gives your models to call. Each use follows the rules in Settings › Tools.
      </p>
      {off && (
        <p className="dn-help">{name} is off, so its tools aren't offered to models. Your marks stay.</p>
      )}
      {error !== null && <InlineMessage tone="warning">{error}</InlineMessage>}
      <ul className="addon-tools">
        {tools.map((t) => {
          const locked = t.approval_required_by === "addon";
          return (
            <li key={t.name} aria-label={t.name}>
              <div>
                <span className="dn-mono">{t.name}</span> <RiskBadge risk={t.tier} />
                <p className="dn-help">{t.description}</p>
              </div>
              <Switch
                label="Always ask first"
                ariaLabel={`Always ask first for ${t.name}`}
                description={
                  locked
                    ? `Set by ${name}. It can't be turned off here.`
                    : "For tools that send, answer or pay. Every use asks you and is recorded."
                }
                checked={t.approval_required_by !== null}
                disabled={locked || busy === t.name}
                onCheckedChange={(on) => {
                  if (on) void set(t, true);
                  else {
                    trigger.current = document.activeElement as HTMLElement | null;
                    setStopAsking(t);
                  }
                }}
              />
              {busy === t.name && <span className="dn-help">Saving…</span>}
            </li>
          );
        })}
      </ul>
      <ConfirmDialog
        open={stopAsking !== null}
        onOpenChange={(o) => {
          if (!o) setStopAsking(null);
        }}
        title={`Stop always asking for ${stopAsking?.name ?? ""}?`}
        confirmLabel="Stop always asking"
        cancelLabel="Keep asking"
        onConfirm={() => {
          const t = stopAsking;
          setStopAsking(null);
          if (t !== null) void set(t, false);
        }}
        returnFocusTo={trigger}
      >
        <p>
          After this it can ask once per chat or run without asking, and a job can use it without you. Each use is
          still recorded.
        </p>
      </ConfirmDialog>
    </section>
  );
}
