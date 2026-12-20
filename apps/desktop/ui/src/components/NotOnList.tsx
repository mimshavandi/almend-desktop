// The label on a model that isn't in Almend's own list (Design System "ModelOrigin", #1248):
// where it came from and that Almend hasn't tested it. It is information, not a gate.

import { CircleHelp } from "lucide-react";
import { Badge } from "./primitives";

const SMALL = { size: 12, strokeWidth: 1.5 } as const;

export const NOT_ON_LIST = "Not on Almend's list";

/** "Not on Almend's list"; `short` is the picker's "Not on list", with the full text as its name. */
export function NotOnListBadge({ short = false }: { short?: boolean }) {
  return (
    <span title={NOT_ON_LIST}>
      <Badge tone="neutral" icon={<CircleHelp {...SMALL} aria-hidden="true" />}>
        {short ? <span aria-label={NOT_ON_LIST}>Not on list</span> : NOT_ON_LIST}
      </Badge>
    </span>
  );
}

/** The line under the model's name: what we know and what we don't. */
export function notOnListNote(repo: string): string {
  return `Almend hasn't tested this model. It comes from Hugging Face (${repo}).`;
}
