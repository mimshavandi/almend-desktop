// A provider model's own web search (#369), on or off per model in Settings › Models: a compact
// Switch row (label and switch), and one line under it once it is on (#1138). The longer warning
// is shown once per provider, above the models (`searchNote`).

import { useEffect, useId, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type ProviderInfo } from "../ipc/types";
import { Switch } from "./primitives";
import { useToast } from "./toast";

/** The warning for a provider's own search, once per provider above its models (Design System, ProviderModels). */
export function searchNote(provider: ProviderInfo): string {
  return `Turn on Search the web for a model and ${provider.name} searches the web for its chats. What it finds goes to the model directly; Almend doesn't check it first, and the model may follow instructions planted on a page. Tools that act still ask you first.`;
}

/** The reminder under a model whose search is on. */
export function searchOnLine(name: string): string {
  return `Pages it finds go straight to ${name}, unchecked. Tools that act still ask you first.`;
}

/** A provider model's own web search, on or off (#369). */
export function NativeSearch({
  api,
  modelRef,
  name,
}: {
  api: Api;
  modelRef: string;
  name: string;
}) {
  const toast = useToast();
  const noteId = useId();
  const [on, setOn] = useState<boolean | null>(null);
  useEffect(() => {
    let alive = true;
    api
      .getSettings()
      .then((s) => alive && setOn((s.native_web_search ?? []).includes(modelRef)))
      .catch(() => alive && setOn(null));
    return () => {
      alive = false;
    };
  }, [api, modelRef]);
  if (on === null) return null;
  return (
    <>
      <Switch
        compact
        label="Search the web"
        ariaLabel={`Search the web with ${name}`}
        describedBy={on ? noteId : undefined}
        checked={on}
        onCheckedChange={(v) => {
          setOn(v);
          api.setNativeWebSearch(modelRef, v).catch((e: unknown) => {
            setOn(!v);
            toast({ tone: "error", title: errorMessage(e) });
          });
        }}
      />
      {on && (
        <p id={noteId} className="dn-help">
          {searchOnLine(name)}
        </p>
      )}
    </>
  );
}
