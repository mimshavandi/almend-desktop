---
name: artifact-checklist
description: "A to-do, packing or shopping list that remembers what is ticked: real checkboxes, saved on this computer."
allowed-tools:
  - artifact.*
license: Apache-2.0
---
A list the person ticks off (a failed save keeps the list on screen and says so): a `react` artifact with `capabilities: ["storage"]`. Required: real `<input type="checkbox">` in a `<label>`; every change saved at once as JSON through `window.almend.storage`; add and delete (edit and reorder if the page has room); "n of m done"; an empty state; a loading state; an error message; "Clear done items" when some are done. No `<form onSubmit>` (the sandbox blocks it): buttons with `onClick`, plus Enter on the input. Show item text as text. Put the items the brief asks for in `SEED` (not only in your reply): the page shows them when nothing is saved yet; a saved empty list stays empty; wrong JSON starts empty. Start from this template and change what the brief asks for:

```tsx
import { useEffect, useState } from "react";

type Item = { id: string; text: string; done: boolean };
const KEY = "checklist.v1";
// The items the person asked for. Replace these with the real ones for the brief (a dozen or so, specific to it).
// They are what the page shows when nothing is saved yet, so the page itself holds the list, not only your reply.
const SEED: Item[] = [
  { id: "s1", text: "First item for this request", done: false },
  { id: "s2", text: "Second item for this request", done: false },
  { id: "s3", text: "Third item for this request", done: false },
];

function parse(raw: string | null): Item[] {
  try {
    if (raw === null) return SEED;
    const v: unknown = JSON.parse(raw);
    if (!Array.isArray(v)) return [];
    return v.flatMap((x) =>
      x && typeof x.id === "string" && typeof x.text === "string" && typeof x.done === "boolean"
        ? [{ id: x.id, text: x.text, done: x.done }]
        : [],
    );
  } catch {
    return [];
  }
}

export default function Checklist() {
  const [items, setItems] = useState<Item[]>([]);
  const [ready, setReady] = useState(false);
  const [failed, setFailed] = useState(false);
  const [saveError, setSaveError] = useState(false);
  const [draft, setDraft] = useState("");

  useEffect(() => {
    window.almend.storage.get(KEY).then(
      (raw) => {
        setItems(parse(raw));
        setReady(true);
      },
      () => setFailed(true),
    );
  }, []);

  function change(next: Item[]) {
    setItems(next);
    window.almend.storage.set(KEY, JSON.stringify(next)).then(
      () => setSaveError(false),
      () => setSaveError(true),
    );
  }

  function add() {
    if (draft.trim()) change([...items, { id: String(Date.now()) + Math.random().toString(36).slice(2, 6), text: draft.trim(), done: false }]);
    setDraft("");
  }

  if (failed) return <p role="alert">The list could not be loaded. Allow the page to save on this computer, then reload it.</p>;
  if (!ready) return <p role="status">Loading your list…</p>;
  const done = items.filter((i) => i.done).length;

  return (
    <main style={{ colorScheme: "light dark", background: "Canvas", color: "CanvasText", font: "16px/1.5 system-ui", padding: 16 }}>
      <h1>My list</h1>
      <p role="status" data-testid="progress">{done} of {items.length} done</p>
      <div>
        <label htmlFor="new-item">New item </label>
        <input id="new-item" value={draft} onChange={(e) => setDraft(e.target.value)} onKeyDown={(e) => e.key === "Enter" && add()} />
        <button type="button" onClick={add}>Add</button>
      </div>
      {items.length === 0 && <p>No items yet. Add the first one above.</p>}
      <ul style={{ listStyle: "none", padding: 0 }}>
        {items.map((it) => (
          <li key={it.id}>
            <label>
              <input type="checkbox" checked={it.done} onChange={() => change(items.map((x) => (x.id === it.id ? { ...x, done: !x.done } : x)))} />
              {" "}{it.text}
            </label>
            <button type="button" aria-label={`Delete ${it.text}`} onClick={() => change(items.filter((x) => x.id !== it.id))}>Delete</button>
          </li>
        ))}
      </ul>
      {done > 0 && <button type="button" onClick={() => change(items.filter((x) => !x.done))}>Clear done items</button>}
      {saveError && <p role="alert">The last change could not be saved. It will be lost if you close this page.</p>}
    </main>
  );
}
```
