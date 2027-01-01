// The pictures a message was sent with (#2053): each one's thumbnail, made by the app from
// the copy it keeps (the page never reads a file).
import { Image as ImageIcon } from "lucide-react";
import { createContext, useContext, useEffect, useState } from "react";
import type { Id, StoredMessage } from "../ipc/types";
import { useT } from "../messages/useT";
import { ICON } from "./primitives";

/** Loads a sent picture's thumbnail as a `data:` URL; `null` when it can't be read any more. */
export type LoadPicture = (conversationId: Id, fileId: Id) => Promise<string | null>;

export const PictureLoader = createContext<LoadPicture | null>(null);

export function MessagePictures({ m }: { m: StoredMessage }) {
  const t = useT("chat");
  const load = useContext(PictureLoader);
  const ids = m.content.flatMap((p) => (p.type === "image" ? [p.attachment_id] : []));
  const key = ids.join(",");
  // Each picture's thumbnail once loaded; `null`: it can't be drawn, so the picture icon shows.
  const [urls, setUrls] = useState<Record<string, string | null>>({});
  useEffect(() => {
    if (load === null || key === "") return;
    let live = true;
    for (const id of key.split(",")) {
      load(m.conversation_id, id)
        .catch(() => null)
        .then((url) => {
          if (live) setUrls((u) => ({ ...u, [id]: url }));
        });
    }
    return () => {
      live = false;
    };
  }, [load, key, m.conversation_id]);
  if (ids.length === 0) return null;
  return (
    <ul className="msg-pictures" aria-label={t("message-pictures", { count: ids.length })}>
      {ids.map((id) => {
        const url = urls[id];
        return (
          <li key={id} className="msg-picture">
            {typeof url === "string" ? (
              <img src={url} alt={t("message-picture")} />
            ) : (
              <ImageIcon {...ICON} role="img" aria-label={t("message-picture")} />
            )}
          </li>
        );
      })}
    </ul>
  );
}
