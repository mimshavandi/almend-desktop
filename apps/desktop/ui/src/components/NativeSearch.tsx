// A provider model's own web search (#369), on or off per model in Settings › Models. Built
// on the approved Switch; no design of its own yet (listed for the owner's review). The
// help says before anyone turns it on that the query goes to the provider.

import { useEffect, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type ProviderInfo } from "../ipc/types";
import { Switch } from "./primitives";
import { useToast } from "./toast";

/** What each provider's own search needs, said before anyone turns it on (#369). */
export function searchHelp(provider: ProviderInfo): string {
  const sent = `What it searches for goes to ${provider.name}, which runs the search.`;
  if (provider.id === "gemini")
    return `${sent} Google's search suggestions are shown under each answer that searched, as Google's terms require. Gemini's page links go through Google: opening one tells Google, and the links stop working after a while.`;
  return sent;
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
