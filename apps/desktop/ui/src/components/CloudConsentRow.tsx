import { useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage } from "../ipc/types";
import { InlineMessage, Switch } from "./primitives";

/**
 * A ruled service's switch for cloud chat models (design ConnectConsent §2). Turning it off
 * takes effect from the next message and has no confirm: it only withholds. Saving first,
 * so the switch shows what is in force.
 */
export function CloudConsentRow({
  api,
  serverId,
  service,
  allowed,
  asked,
  onChanged,
}: {
  api: Api;
  serverId: string;
  service: string;
  allowed: boolean;
  asked: boolean;
  onChanged: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const set = async (on: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await api.setCloudConsent(serverId, on);
      onChanged();
    } catch (e) {
      setError(`Couldn't save your answer. Try again. ${errorMessage(e)}`);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="mcp-cloud-consent" data-testid="cloud-consent-row">
      <Switch
        label={`Send ${service}'s content to cloud models`}
        description={
          allowed
            ? `On: what ${service}'s tools read goes to your cloud chat model with your messages.`
            : `Off: ${service}'s content stays out of chats with cloud models. Local models aren't affected.`
        }
        checked={allowed}
        disabled={busy}
        onCheckedChange={(on) => void set(on)}
      />
      {allowed || !asked ? null : (
        <p className="dn-help">What was already sent stays with the provider under its terms.</p>
      )}
      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
    </div>
  );
}
