// How the whole app looks: System follows the computer, Light and Dark force one (#1686).
// The choice is kept in this window's storage, on this computer only, and put on the root as
// `data-theme`; System takes it off so `prefers-color-scheme` decides. The artifact pane watches
// that attribute (ADR-0010 Amendment A), so artifacts follow with no extra step.

export type Appearance = "system" | "light" | "dark";

const KEY = "dn.appearance";
const DARK_QUERY = "(prefers-color-scheme: dark)";

export function readAppearance(): Appearance {
  try {
    const v = localStorage.getItem(KEY);
    return v === "light" || v === "dark" ? v : "system";
  } catch {
    return "system";
  }
}

/** Puts the choice on the document at once. */
export function applyAppearance(a: Appearance, root: HTMLElement = document.documentElement): void {
  if (a === "system") delete root.dataset["theme"];
  else root.dataset["theme"] = a;
}

/** Remembers the choice; false when the window's storage refuses it. */
export function saveAppearance(a: Appearance): boolean {
  try {
    if (a === "system") localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, a);
    return true;
  } catch {
    return false;
  }
}

export function systemIsDark(): boolean {
  return typeof window.matchMedia === "function" && window.matchMedia(DARK_QUERY).matches;
}

/** Calls `onChange` when the computer's own setting changes; returns the stop function. */
export function watchSystemTheme(onChange: () => void): () => void {
  if (typeof window.matchMedia !== "function") return () => undefined;
  const q = window.matchMedia(DARK_QUERY);
  q.addEventListener("change", onChange);
  return () => q.removeEventListener("change", onChange);
}
