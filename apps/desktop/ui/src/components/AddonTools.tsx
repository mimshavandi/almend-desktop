import { useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type AddonToolView } from "../ipc/types";
import { useT } from "../messages/useT";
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
  const t = useT("addons");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [stopAsking, setStopAsking] = useState<AddonToolView | null>(null);
  const trigger = useRef<HTMLElement | null>(null);

  const set = async (tool: AddonToolView, on: boolean) => {
    setBusy(tool.name);
    setError(null);
    try {
      await api.addonSetToolAlwaysAsk(id, tool.name, on);
    } catch (e) {
      setError(t("addons-tools-save-error", { reason: errorMessage(e) }));
    }
    setBusy(null);
    onChanged();
  };

  return (
    <section className="card" aria-labelledby="addon-tools-h">
      <h3 id="addon-tools-h">{t("addons-tools-title")}</h3>
      <p className="dn-help">{t("addons-tools-help", { name })}</p>
      {off && <p className="dn-help">{t("addons-tools-off", { name })}</p>}
      {error !== null && <InlineMessage tone="warning">{error}</InlineMessage>}
      <ul className="addon-tools">
        {tools.map((tool) => {
          const locked = tool.approval_required_by === "addon";
          return (
            <li key={tool.name} aria-label={tool.name}>
              <div>
                <span className="dn-mono">{tool.name}</span> <RiskBadge risk={tool.tier} />
                <p className="dn-help">{tool.description}</p>
              </div>
              <Switch
                label={t("addons-tools-ask-first")}
                ariaLabel={t("addons-tools-ask-first-aria", { tool: tool.name })}
                description={locked ? t("addons-tools-locked", { name }) : t("addons-tools-ask-help")}
                checked={tool.approval_required_by !== null}
                disabled={locked || busy === tool.name}
                onCheckedChange={(on) => {
                  if (on) void set(tool, true);
                  else {
                    trigger.current = document.activeElement as HTMLElement | null;
                    setStopAsking(tool);
                  }
                }}
              />
              {busy === tool.name && <span className="dn-help">{t("addons-tools-saving")}</span>}
            </li>
          );
        })}
      </ul>
      <ConfirmDialog
        open={stopAsking !== null}
        onOpenChange={(o) => {
          if (!o) setStopAsking(null);
        }}
        title={t("addons-tools-stop-title", { tool: stopAsking?.name ?? "" })}
        confirmLabel={t("addons-tools-stop")}
        cancelLabel={t("addons-tools-keep")}
        onConfirm={() => {
          const tool = stopAsking;
          setStopAsking(null);
          if (tool !== null) void set(tool, false);
        }}
        returnFocusTo={trigger}
      >
        <p>{t("addons-tools-stop-body")}</p>
      </ConfirmDialog>
    </section>
  );
}
