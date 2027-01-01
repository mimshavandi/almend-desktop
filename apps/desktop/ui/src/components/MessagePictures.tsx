// The pictures a message was sent with (#2053): each one's thumbnail, made by the app from
// the copy it keeps (the page never reads a file), named by its file name.
import { Image as ImageIcon } from "lucide-react";
import { createContext, useContext, useEffect, useState } from "react";
import type { Id, SentPicture, StoredMessage } from "../ipc/types";
import { useT } from "../messages/useT";
import { ICON } from "./primitives";

/** Loads a sent picture's name and thumbnail; `null` when it is no longer kept. */
export type LoadPicture = (conversationId: Id, fileId: Id) => Promise<SentPicture | null>;

export const PictureLoader = createContext<LoadPicture | null>(null);

export function MessagePictures({ m }: { m: StoredMessage }) {
  const t = useT("chat");
  const load = useContext(PictureLoader);
  const ids = m.content.flatMap((p) => (p.type === "image" ? [p.attachment_id] : []));
  const key = ids.join(",");
  // Each picture once loaded; `null`: it is gone, so the picture icon shows with no name.
  const [pics, setPics] = useState<Record<string, SentPicture | null>>({});
  useEffect(() => {
    if (load === null || key === "") return;
    let live = true;
    for (const id of key.split(",")) {
      load(m.conversation_id, id)
        .catch(() => null)
        .then((pic) => {
          if (live) setPics((u) => ({ ...u, [id]: pic }));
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
        const pic = pics[id];
        const name = pic ? pic.name : t("message-picture");
        return (
          <li key={id} className="msg-picture" title={pic?.name}>
            {typeof pic?.thumbnail === "string" ? (
              <img src={pic.thumbnail} alt={name} />
            ) : (
              <ImageIcon {...ICON} role="img" aria-label={name} />
            )}
          </li>
        );
      })}
    </ul>
  );
}
