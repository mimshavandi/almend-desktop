// A provider model's own web search (#369), on or off per model in Settings › Models. Built
// on the approved Switch; no design of its own yet (listed for the owner's review). The
// help says before anyone turns it on that the query goes to the provider.

import { useEffect, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type ProviderInfo } from "../ipc/types";
import { Switch } from "./primitives";
import { useToast } from "./toast";

/** The approved help for a provider's own search (Design System, WebSearchSettings). */
export function searchHelp(provider: ProviderInfo): string {
  return `${provider.name} searches the web for this chat. What it finds goes to the model directly; Almend doesn't check it first, and the model may follow instructions planted on a page. Tools that act still ask you first.`;
}

/** A provider model's own web search, on or off (#369). */
export function NativeSearch({
  api,
  modelRef,
  name,
  provider,
}: {
  api: Api;
  modelRef: string;
  name: string;
  provider: ProviderInfo;
}) {
  const toast = useToast();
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
    <Switch
      label="Search the web"
      description={searchHelp(provider)}
      ariaLabel={`Search the web with ${name}`}
      checked={on}
      onCheckedChange={(v) => {
        setOn(v);
        api.setNativeWebSearch(modelRef, v).catch((e: unknown) => {
          setOn(!v);
          toast({ tone: "error", title: errorMessage(e) });
        });
      }}
    />
  );
}
