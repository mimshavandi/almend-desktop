// Retry on the last answer, with a small arrow beside it: "Retry with another model". Retry
// answers again with the chat's model; the arrow's menu lists the models the chat can use (the
// same list and grouping as the model picker) and answers once with the one chosen: the chat keeps
// its own model. With message versions on, the answer before stays behind the arrows; with them
// off, the answer is replaced and has nowhere to keep its model, so the chat switches to it, and
// the menu says so.

import * as RMenu from "@radix-ui/react-dropdown-menu";
import { ChevronDown, RotateCcw } from "lucide-react";
import type { PickerGroup } from "./ChatModelPicker";
import { DataUseBadge } from "./FreePlans";
import { NotOnListBadge } from "./NotOnList";
import { ICON, IconButton } from "./primitives";

export function RetryButton({
  groups,
  model,
  keepsOld,
  onRetry,
  onRetryWith,
}: {
  /** The models the chat can use, as the picker lists them; none: no arrow. */
  groups: PickerGroup[];
  /** The model of this answer. */
  model: string | null;
  /** Message versions are on: the answer before is kept. `null`: not known yet, nothing is said. */
  keepsOld: boolean | null;
  onRetry: () => void;
  onRetryWith: (ref: string) => void;
}) {
  const usable = groups.map((g) => ({ ...g, options: g.options.filter((o) => o.available) })).filter((g) => g.options.length > 0);
  return (
    <span className="retry-split">
      <IconButton size="sm" label="Retry" onClick={onRetry}>
        <RotateCcw {...ICON} aria-hidden="true" />
      </IconButton>
      {usable.length > 0 && (
        <RMenu.Root>
          <RMenu.Trigger asChild>
            <IconButton size="sm" label="Retry with another model">
              <ChevronDown {...ICON} aria-hidden="true" />
            </IconButton>
          </RMenu.Trigger>
          <RMenu.Portal>
            <RMenu.Content className="dn-menu model-picker-menu" align="start" side="top" sideOffset={4}>
              <RMenu.Label className="model-picker-group">
                <span className="model-picker-name">Retry with</span>
                {keepsOld !== null && (
                  <span className="dn-help">
                    {keepsOld
                      ? "The answer before stays as an earlier version. The chat keeps its own model."
                      : "Replaces the answer. This chat switches to the model you choose."}
                  </span>
                )}
              </RMenu.Label>
              {usable.map((g) => (
                <RMenu.Group key={g.key}>
                  <RMenu.Separator className="dn-menu-sep" />
                  <RMenu.Label className="model-picker-group">
                    <span className="model-picker-name">{g.name}</span>
                    {g.use !== null && (
                      <span className="model-picker-use">
                        <DataUseBadge use={g.use} />
                        <span className="dn-help">{g.use.detail}</span>
                      </span>
                    )}
                  </RMenu.Label>
                  {g.options.map((o) => (
                    <RMenu.Item
                      key={o.ref}
                      className="dn-menu-item model-picker-item"
                      onSelect={() => onRetryWith(o.ref)}
                    >
                      <span className="model-picker-label">
                        {o.label}
                        {o.ref === model && <span className="dn-menu-hint"> · This answer's model</span>}
                        {o.source !== null && <span className="dn-help model-picker-source">{o.source}</span>}
                        {o.unlisted && <NotOnListBadge short />}
                        {o.use !== null && (
                          <span className="model-picker-use">
                            <DataUseBadge use={o.use} />
                            {o.note !== null && <span className="dn-help">{o.note}</span>}
                          </span>
                        )}
                      </span>
                    </RMenu.Item>
                  ))}
                </RMenu.Group>
              ))}
            </RMenu.Content>
          </RMenu.Portal>
        </RMenu.Root>
      )}
    </span>
  );
}
