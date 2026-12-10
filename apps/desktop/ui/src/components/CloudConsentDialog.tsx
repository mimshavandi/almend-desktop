import { useEffect, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage } from "../ipc/types";
import { Dialog } from "./Dialog";
import { Button, InlineMessage } from "./primitives";
import { useToast } from "./toast";

/**
 * Whether what a connected service's tools read may go to the person's cloud chat model
 * (ADR-0022 §4, #478, design ConnectConsent). Asked once per service after connecting, and
 * again from the chat's refusal. Neither answer is preselected: Escape means Not now.
 */
export function CloudConsentDialog({
  api,
  serverId,
  service,
  open,
  onOpenChange,
  onAnswered,
}: {
  api: Api;
  serverId: string;
  service: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Called after an answer is saved. */
  onAnswered?: (allowed: boolean) => void;
}) {
  const toast = useToast();
  const [busy, setBusy] = useState<"allow" | "later" | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (open) setError(null);
  }, [open]);

  const answer = async (allowed: boolean) => {
    setBusy(allowed ? "allow" : "later");
    setError(null);
    try {
      await api.setCloudConsent(serverId, allowed);
    } catch (e) {
      // The previous answer stays: nothing is allowed until saving works.
      setError(`Couldn't save your answer. Try again. ${errorMessage(e)}`);
      setBusy(null);
      return;
    }
    setBusy(null);
    onOpenChange(false);
    if (allowed) {
      toast({
        tone: "info",
        title: `${service}'s content can go to your cloud chat model. You can change this in Settings › Tools.`,
      });
    }
    onAnswered?.(allowed);
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => {
        // Escape or the close button means Not now: the answer is stored, so it isn't asked again.
        if (!o && busy === null) void answer(false);
        else if (o) onOpenChange(o);
      }}
      title={`Can ${service}'s content go to your cloud chat model?`}
      size="medium"
      testId="cloud-consent"
    >
      <div className="cloud-consent">
        <p>
          {service}'s tools read your data. When you chat with a model on this computer, nothing leaves it. When you chat with
          a cloud model, what the tools read is sent to that model's provider with your message.
        </p>
        <p>The provider keeps requests under its own terms, including any caches and logs. Almend never asks it to keep them longer.</p>
        <p>In Almend, what came from {service} is kept 30 days, and removed when you disconnect {service}.</p>
        {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
        <div className="cloud-consent-actions">
          <Button variant="secondary" disabled={busy !== null} onClick={() => void answer(false)} autoFocus>
            Not now
          </Button>
          <Button variant="primary" loading={busy === "allow"} disabled={busy === "later"} onClick={() => void answer(true)}>
            Allow for cloud models
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
