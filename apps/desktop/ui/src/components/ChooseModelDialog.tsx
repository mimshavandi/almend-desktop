// "Choose a background model" (design: ModelTasks, #1667): a pop-up for an add-on that needs a model
// for its background jobs, none is chosen or the chosen one is gone. It sets the same model as
// "Use for background jobs" in a chat's model menu, and says where the model sends what the jobs
// read. With the add-on set to "Local models only", cloud models are shown but can't be chosen.

import { useEffect, useId, useState } from "react";
import type { Api } from "../ipc/commands";
import type { SettingsRoute } from "./SettingsView";
import { errorMessage, type ModelCatalog } from "../ipc/types";
import { providerName } from "../models";
import { Dialog } from "./Dialog";
import { Button, InlineMessage } from "./primitives";
import { useToast } from "./toast";

type Task = "background" | "chat";

const WORDS: Record<
  Task,
  {
    title: string;
    intro: string;
    use: string;
    toast: string;
    slot: "fast" | "chat";
  }
> = {
  background: {
    title: "Choose a background model",
    intro:
      "Background jobs, such as an add-on's morning brief, use this model. It is separate from your chats.",
    use: "Use for background jobs",
    toast: "Now used for background jobs",
    slot: "fast",
  },
  chat: {
    title: "Choose a model for new chats",
    intro: "New chats start with this model. Each chat can change its own.",
    use: "Use for new chats",
    toast: "Now used for new chats",
    slot: "chat",
  },
};

export function ChooseModelDialog({
  api,
  task,
  localOnly,
  open,
  onClose,
  onSettings,
}: {
  api: Api;
  task: Task;
  /** The add-on is set to "Local models only": cloud models can't be chosen for it. */
  localOnly: boolean;
  open: boolean;
  /** `chosen`: a model was set (the caller moves focus back to the add-on's row). */
  onClose: (chosen: boolean) => void;
  /** Opens Settings (to download a model on this device). */
  onSettings?: (route: SettingsRoute) => void;
}) {
  const w = WORDS[task];
  const toast = useToast();
  const group = useId();
  const [catalog, setCatalog] = useState<ModelCatalog | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    let live = true;
    setPicked(null);
    setError(null);
    api
      .listModels()
      .then((c) => live && setCatalog(c))
      .catch((e: unknown) => live && setFailed(errorMessage(e)));
    return () => {
      live = false;
    };
  }, [api, open]);

  const usable = (catalog?.models ?? []).filter(
    (m) => m.available && m.capabilities.includes("chat"),
  );
  const local = usable.filter(
    (m) => providerName(m.model_ref, catalog) === null,
  );
  const providers = [
    ...new Set(
      usable
        .map((m) => providerName(m.model_ref, catalog))
        .filter((n): n is string => n !== null),
    ),
  ];

  const save = async () => {
    if (picked === null) return;
    setBusy(true);
    setError(null);
    try {
      // Start from the stored settings, not this render's copy (another screen may have saved).
      const current = await api.getSettings();
      await api.updateSettings({
        ...current,
        slots: { ...current.slots, [w.slot]: picked },
      });
      toast({ tone: "success", title: w.toast });
      onClose(true);
    } catch (e) {
      setError(`Couldn't save the choice. ${errorMessage(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const row = (m: (typeof usable)[number], cloud: string | null) => {
    const blocked = cloud !== null && localOnly;
    const id = `${group}-${m.model_ref}`;
    return (
      <label
        key={m.model_ref}
        className="choose-model-row"
        data-blocked={blocked || undefined}
      >
        <input
          type="radio"
          name={group}
          value={m.model_ref}
          checked={picked === m.model_ref}
          disabled={blocked}
          aria-describedby={cloud !== null ? `${id}-d` : undefined}
          onChange={() => setPicked(m.model_ref)}
        />{" "}
        {cloud === null ? m.label : m.label.replace(`${cloud} · `, "")}
        {cloud !== null && (
          <span id={`${id}-d`} className="dn-help choose-model-note">
            {blocked
              ? "Not allowed while Local models only is on"
              : `Sends what the jobs read to ${cloud}.`}
          </span>
        )}
      </label>
    );
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(o) => !o && onClose(false)}
      title={w.title}
      description={w.intro}
      size="medium"
    >
      {failed !== null ? (
        <InlineMessage tone="error">{`Couldn't list your models. ${failed}`}</InlineMessage>
      ) : catalog === null ? (
        <p className="dn-help" role="status">
          Loading models…
        </p>
      ) : usable.length === 0 ? (
        <p className="dn-help">
          No model is set up yet. Download one or add a provider's key under
          Settings › Models.
        </p>
      ) : (
        <>
          {localOnly && local.length === 0 && (
            <InlineMessage
              tone="warning"
              {...(onSettings !== undefined
                ? {
                    action: (
                      <Button
                        size="sm"
                        onClick={() => {
                          onClose(false);
                          onSettings({ section: "models", tab: "device" });
                        }}
                      >
                        Download a model
                      </Button>
                    ),
                  }
                : {})}
            >
              This add-on is set to Local models only, and no model is on this
              device yet, so none of these can be chosen.
            </InlineMessage>
          )}
          <fieldset className="choose-model-list">
            <legend className="dn-visually-hidden">{w.title}</legend>
            {local.length > 0 && (
              <div role="group" aria-label="On this device">
                <p className="row-title">On this device</p>
                {local.map((m) => row(m, null))}
              </div>
            )}
            {providers.map((name) => (
              <div key={name} role="group" aria-label={name}>
                <p className="row-title">{name}</p>
                {usable
                  .filter((m) => providerName(m.model_ref, catalog) === name)
                  .map((m) => row(m, name))}
              </div>
            ))}
          </fieldset>
        </>
      )}
      {error !== null && <InlineMessage tone="error">{error}</InlineMessage>}
      <div className="choose-model-actions">
        <Button
          variant="primary"
          disabled={picked === null}
          loading={busy}
          onClick={() => void save()}
        >
          {w.use}
        </Button>
        <Button onClick={() => onClose(false)}>Cancel</Button>
      </div>
    </Dialog>
  );
}
