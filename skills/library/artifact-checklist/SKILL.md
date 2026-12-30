---
name: artifact-checklist
description: "A to-do, packing or shopping list that remembers what is ticked: real checkboxes, saved on this computer."
allowed-tools:
  - artifact.*
license: Apache-2.0
---
Call `artifact_guide("artifact-design")` too if you have not read it.

Use this for a to-do, packing, shopping or any other list the person ticks off. It must be a `react` artifact that asks for `capabilities: ["storage"]`.

**What the list must do.**
- Real checkboxes: `<input type="checkbox">` inside a `<label>` with the item's text. A tick is saved at once through `window.almend.storage` (JSON text under one key) and is there after a reload.
- Add, edit, delete and reorder items. The sandbox blocks form submission, so use buttons with `onClick` and an Enter key handler, never `<form onSubmit>`. Reorder with Up and Down buttons, which work from the keyboard.
- Show "n of m done". Show an empty state when there are no items. Offer "Clear done items" only when something is done.
- Show a loading state until storage answers (never flash the empty state first), and say so when loading or saving fails.
- Items are text: show them as `{it.text}`, never as HTML. Nothing stored yet (`null`) starts with the seed items; a saved empty list stays empty; stored JSON of the wrong shape starts empty.

**The items belong in the page.** When the brief names a topic (a fishing trip, a sailing course), the page must open with that list already in it. Writing the items only in your reply leaves the page empty. Keep what the person saved: seed only when nothing is stored.

**How to start.** Copy the template below, then change what the brief asks for: the title, the key, the starting items (`SEED`: put the items the person asked for there, specific and complete, because the page must show them when nothing is stored yet; an empty `SEED` is only right when they asked for a blank list), the groups, the wording. Keep the checkboxes, the saving, the states and the labels. Do not remove them to make the page shorter. For a list in groups (days, rooms, categories), keep one `items` array with a `group` field and show a heading per group.

```tsx
import { useEffect, useRef, useState } from "react";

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
  if (raw === null) return SEED;
  try {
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
  const [state, setState] = useState<"loading" | "ready" | "error">("loading");
  const [saveError, setSaveError] = useState(false);
  const [draft, setDraft] = useState("");
  const [editing, setEditing] = useState<string | null>(null);
  const [editText, setEditText] = useState("");
  const [note, setNote] = useState("");
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    window.almend.storage.get(KEY).then(
      (raw) => {
        setItems(parse(raw));
        setState("ready");
      },
      () => setState("error"),
    );
  }, []);

  function change(next: Item[], message = "") {
    setItems(next);
    setNote(message);
    window.almend.storage.set(KEY, JSON.stringify(next)).then(
      () => setSaveError(false),
      () => setSaveError(true),
    );
  }

  function add() {
    const text = draft.trim();
    if (!text) return;
    change([...items, { id: String(Date.now()) + Math.random().toString(36).slice(2, 6), text, done: false }], `Added ${text}`);
    setDraft("");
    input.current?.focus();
  }

  function saveEdit(id: string) {
    const text = editText.trim();
    if (text) change(items.map((x) => (x.id === id ? { ...x, text } : x)), `Renamed to ${text}`);
    setEditing(null);
  }

  function move(i: number, by: number) {
    const j = i + by;
    if (j < 0 || j >= items.length) return;
    const next = items.slice();
    [next[i], next[j]] = [next[j], next[i]];
    change(next, `Moved ${items[i].text} to place ${j + 1}`);
  }

  const done = items.filter((i) => i.done).length;

  if (state === "loading") return <p role="status">Loading your list…</p>;
  if (state === "error")
    return <p role="alert">Your list could not be loaded. Allow the page to save on this computer, then reload it.</p>;

  return (
    <main style={{ colorScheme: "light dark", background: "Canvas", color: "CanvasText", font: "16px/1.5 system-ui, sans-serif", maxWidth: 560, margin: "0 auto", padding: 16 }}>
      <h1 style={{ fontSize: 24, margin: "0 0 4px" }}>My list</h1>
      <p data-testid="progress" style={{ margin: "0 0 16px" }}>{done} of {items.length} done</p>

      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginBottom: 16 }}>
        <label htmlFor="new-item" style={{ flexBasis: "100%" }}>New item</label>
        <input id="new-item" ref={input} value={draft} onChange={(e) => setDraft(e.target.value)} onKeyDown={(e) => e.key === "Enter" && add()} style={{ flex: 1, minWidth: 160, minHeight: 44, font: "inherit", padding: "0 8px" }} />
        <button type="button" onClick={add} style={{ minHeight: 44, minWidth: 44, font: "inherit", padding: "0 16px", fontWeight: 600 }}>Add</button>
      </div>

      {items.length === 0 ? (
        <p>No items yet. Add the first one above.</p>
      ) : (
        <ul style={{ listStyle: "none", margin: 0, padding: 0 }}>
          {items.map((it, i) => (
            <li key={it.id} style={{ display: "flex", alignItems: "center", gap: 8, minHeight: 44, borderBottom: "1px solid GrayText" }}>
              {editing === it.id ? (
                <div style={{ display: "flex", gap: 8, flex: 1 }}>
                  <label htmlFor={`edit-${it.id}`} style={{ position: "absolute", left: -9999 }}>Edit {it.text}</label>
                  <input id={`edit-${it.id}`} autoFocus value={editText} onChange={(e) => setEditText(e.target.value)} onKeyDown={(e) => e.key === "Enter" && saveEdit(it.id)} style={{ flex: 1, minHeight: 44, font: "inherit", padding: "0 8px" }} />
                  <button type="button" onClick={() => saveEdit(it.id)} style={{ minHeight: 44, font: "inherit" }}>Save</button>
                  <button type="button" onClick={() => setEditing(null)} style={{ minHeight: 44, font: "inherit" }}>Cancel</button>
                </div>
              ) : (
                <>
                  <label style={{ display: "flex", alignItems: "center", gap: 8, flex: 1, minHeight: 44 }}>
                    <input type="checkbox" checked={it.done} onChange={() => change(items.map((x) => (x.id === it.id ? { ...x, done: !x.done } : x)), it.done ? `${it.text} not done` : `${it.text} done`)} style={{ width: 24, height: 24 }} />
                    <span style={{ textDecoration: it.done ? "line-through" : "none", opacity: it.done ? 0.7 : 1, overflowWrap: "anywhere" }}>{it.text}</span>
                  </label>
                  <button type="button" aria-label={`Move ${it.text} up`} disabled={i === 0} onClick={() => move(i, -1)} style={{ minWidth: 44, minHeight: 44 }}>↑</button>
                  <button type="button" aria-label={`Move ${it.text} down`} disabled={i === items.length - 1} onClick={() => move(i, 1)} style={{ minWidth: 44, minHeight: 44 }}>↓</button>
                  <button type="button" aria-label={`Edit ${it.text}`} onClick={() => { setEditing(it.id); setEditText(it.text); }} style={{ minWidth: 44, minHeight: 44 }}>Edit</button>
                  <button type="button" aria-label={`Delete ${it.text}`} onClick={() => { change(items.filter((x) => x.id !== it.id), `Deleted ${it.text}`); input.current?.focus(); }} style={{ minWidth: 44, minHeight: 44 }}>Delete</button>
                </>
              )}
            </li>
          ))}
        </ul>
      )}

      {done > 0 && (
        <p style={{ marginTop: 16 }}>
          <button type="button" onClick={() => { change(items.filter((x) => !x.done), "Cleared the done items"); input.current?.focus(); }} style={{ minHeight: 44, font: "inherit", padding: "0 16px" }}>Clear done items</button>
        </p>
      )}
      {saveError && <p role="alert">The last change could not be saved. It will be lost if you close this page.</p>}
      <p role="status" style={{ position: "absolute", left: -9999 }}>{note}</p>
    </main>
  );
}
```
