// Settings › Plan: waiting for a purchase made in the browser (ADR-0041 §4.3, #1981), and a
// purchase the licence service refused because this Node already has the plan (§4.7). The
// service's own words are shown as they come; this file's words are in `locales/plan`.

import { useT } from "../messages/useT";
import { Button, InlineMessage } from "./primitives";

/** Where the wait stands: the checkout is open, it is taking long, or almend.ai can't be reached. */
export type Wait = "waiting" | "slow" | "offline";

export function PurchaseWait({
  wait,
  notYet,
  busy,
  onCheck,
  onStop,
}: {
  wait: Wait;
  notYet: boolean;
  busy: boolean;
  onCheck: () => void;
  onStop: () => void;
}) {
  const t = useT("plan");
  if (wait === "waiting") {
    return (
      <InlineMessage tone="info" action={<Button size="sm" onClick={onStop}>{t("wait-cancel")}</Button>}>
        {t("wait-in-browser")}
      </InlineMessage>
    );
  }
  const text = wait === "offline" ? t("wait-offline") : notYet ? t("wait-slow-not-yet") : t("wait-slow");
  return (
    <InlineMessage
      tone={wait === "offline" ? "warning" : "info"}
      action={
        <>
          <Button size="sm" loading={busy} disabled={busy} onClick={onCheck}>
            {t("check-now")}
          </Button>{" "}
          <Button size="sm" variant="ghost" disabled={busy} onClick={onStop}>
            {t("stop-waiting")}
          </Button>
        </>
      }
    >
      {text}
    </InlineMessage>
  );
}

/** The licence service's refusal of a purchase for this Node, in its own words, with the ways on. */
export function PurchaseRefused({
  message,
  busy,
  onCheck,
  onRestore,
  onClose,
}: {
  message: string;
  busy: boolean;
  onCheck: () => void;
  onRestore: () => void;
  onClose: () => void;
}) {
  const t = useT("plan");
  return (
    <InlineMessage
      tone="info"
      action={
        <>
          <Button size="sm" loading={busy} disabled={busy} onClick={onCheck}>
            {t("refused-check")}
          </Button>{" "}
          <Button size="sm" variant="ghost" onClick={onRestore}>
            {t("refused-restore")}
          </Button>{" "}
          <Button size="sm" variant="ghost" onClick={onClose}>
            {t("refused-close")}
          </Button>
        </>
      }
    >
      {message}
    </InlineMessage>
  );
}
