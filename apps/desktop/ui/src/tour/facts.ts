// What the app tells the tour (see model.ts `Facts`), read from state the app already holds.

import type { ModelCatalog, StoredMessage } from "../ipc/types";
import type { Facts } from "./model";

/** A chat model is on this computer, or a provider's key is saved: something can be chosen for chat. */
export function hasChatModel(catalog: ModelCatalog | null): boolean {
  if (catalog === null) return false;
  const local = catalog.local_models.some((r) => r.state.state === "ready" && r.capabilities.includes("chat"));
  return local || catalog.providers.some((p) => p.key === "saved");
}

export function downloadFacts(catalog: ModelCatalog | null): Pick<Facts, "downloading" | "downloadPercent"> {
  const active = catalog?.local_models.find(
    (r) => r.capabilities.includes("chat") && ["queued", "downloading", "verifying"].includes(r.state.state),
  );
  if (active === undefined) return { downloading: false, downloadPercent: null };
  const s = active.state;
  const percent = s.state === "downloading" && s.total > 0 ? (s.done / s.total) * 100 : null;
  return { downloading: true, downloadPercent: percent };
}

/** An assistant answer finished in this chat. */
export function hasAnswer(messages: StoredMessage[]): boolean {
  return messages.some((m) => m.role === "assistant" && m.status === "complete");
}
