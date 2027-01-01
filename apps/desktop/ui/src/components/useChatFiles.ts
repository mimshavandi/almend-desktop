import { useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type AddedChatFiles, type ChatFile, type ChatFilesProgress, type Id } from "../ipc/types";
import type { Attachments } from "./ChatView";
import type { useToast } from "./toast";

/** How long a removed file can be brought back (design: ChatAttachments). */
export const UNDO_MS = 10_000;

/**
 * The chat's data files for the composer (#370): loads them with the chat, attaches
 * through the system picker, and removes with Undo. With no chat open, attaching creates
 * the chat only after a real pick, and `onCreated` opens it.
 */
export function useChatFiles({
  api,
  conversationId,
  projectId,
  model,
  provider,
  toast,
  onCreated,
  focusComposer,
}: {
  api: Api;
  conversationId: Id | null;
  /** The project a new chat would start in. */
  projectId: Id | null;
  /** The model picked for a new chat before it exists (#944), set when it is created. */
  model: string | null;
  provider: string | null;
  toast: ReturnType<typeof useToast>;
  onCreated: (id: Id) => Promise<void>;
  focusComposer: () => void;
}): Attachments {
  const [files, setFiles] = useState<ChatFile[]>([]);
  const [skipped, setSkipped] = useState<{ name: string; reason: string }[]>([]);
  const [notes, setNotes] = useState<{ name: string; note: string }[]>([]);
  const [busy, setBusy] = useState(false);
  // Names picked and still being copied: one chip each until the copies are made.
  const [copying, setCopying] = useState<string[]>([]);
  const [status, setStatus] = useState("");
  const openId = useRef(conversationId);
  openId.current = conversationId;
  // The chat an attach just created: switching to it keeps what that attach reported.
  const created = useRef<Id | null>(null);

  const load = useCallback(
    async (id: Id) => {
      try {
        const list = await api.listChatFiles(id);
        if (openId.current === id) setFiles(list);
      } catch (e) {
        if (openId.current === id) toast({ tone: "error", title: `Couldn't load this chat's files. ${errorMessage(e)}` });
      }
    },
    [api, toast],
  );

  useEffect(() => {
    if (conversationId === null || conversationId !== created.current) {
      setFiles([]);
      setSkipped([]);
      setNotes([]);
      setStatus("");
    }
    created.current = null;
    if (conversationId !== null) void load(conversationId);
  }, [conversationId, load]);

  // The picker's and a drop's attach: `run` adds the files, telling each one's progress.
  const attach = useCallback(
    (run: (onProgress: (p: ChatFilesProgress) => void) => Promise<AddedChatFiles>) => {
    void (async () => {
      setBusy(true);
      setSkipped([]);
      setNotes([]);
      try {
        const r = await run((p) => {
          if (p.state === "copying") {
            setCopying((names) => [...names, p.name]);
          } else if (p.state === "skipped") {
            // Gone at once; why is in the result. An attached file keeps its chip until then.
            setCopying((names) => names.filter((n) => n !== p.name));
          }
        });
        if (r.cancelled) return;
        if (conversationId === null && r.conversation_id !== null) {
          created.current = r.conversation_id;
          await onCreated(r.conversation_id);
        }
        setFiles((f) => [...f, ...r.added]);
        setSkipped(r.skipped);
        setNotes(r.notes);
        const [only] = r.added;
        setStatus(
          r.added.length === 0
            ? ""
            : r.added.length === 1 && only !== undefined
              ? `${only.name} attached`
              : `${r.added.length} files attached`,
        );
        focusComposer();
      } catch (e) {
        toast({ tone: "error", title: `Couldn't attach files. ${errorMessage(e)}` });
      } finally {
        setCopying([]);
        setBusy(false);
      }
    })();
    },
    [conversationId, onCreated, focusComposer, toast],
  );

  const onAttach = useCallback(
    () =>
      attach((p) =>
        api.addChatFiles(conversationId, conversationId === null ? projectId : null, conversationId === null ? model : null, p),
      ),
    [attach, api, conversationId, projectId, model],
  );

  const onDrop = useCallback(
    (token: number) =>
      attach((p) =>
        api.addDroppedFiles(token, conversationId, conversationId === null ? projectId : null, conversationId === null ? model : null, p),
      ),
    [attach, api, conversationId, projectId, model],
  );

  const onRemove = useCallback(
    (f: ChatFile) => {
      const id = f.conversation_id;
      setFiles((list) => list.filter((x) => x.id !== f.id));
      void api
        .removeChatFile(id, f.id)
        .then(() => {
          // The Toast is the announcement; the composer's status says only what attaching did.
          toast({
            tone: "info",
            title: `${f.name} removed`,
            duration: UNDO_MS,
            action: {
              label: "Undo",
              onAction: () => {
                void api
                  .restoreChatFile(id, f.id)
                  .then(() => {
                    if (openId.current === id) return load(id);
                    return undefined;
                  })
                  .catch((e: unknown) =>
                    toast({ tone: "error", title: `Couldn't bring ${f.name} back. ${errorMessage(e)}` }),
                  );
              },
            },
          });
        })
        .catch((e: unknown) => {
          // Nothing was removed: the chip comes back, with the reason.
          if (openId.current === id) void load(id);
          toast({ tone: "error", title: `Couldn't remove ${f.name}. ${errorMessage(e)}` });
        });
    },
    [api, load, toast],
  );

  return {
    files,
    skipped,
    notes,
    busy,
    copying,
    provider,
    // While copying, the status names the file in progress: a refused one drops out of it.
    status: copying.length > 0 ? `Adding ${copying[copying.length - 1] ?? ""}` : status,
    onAttach,
    watchDrags: api.watchFileDrags,
    onDrop,
    onRelease: (token: number) => {
      void api.releaseDroppedFiles(token).catch(() => {
        // Nothing to tell: the paths go anyway with the next drag or after 30 s.
      });
    },
    onRemove,
    onDismissSkipped: () => setSkipped([]),
    onDismissNotes: () => setNotes([]),
  };
}
