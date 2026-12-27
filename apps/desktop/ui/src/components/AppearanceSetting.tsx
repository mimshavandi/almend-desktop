import { Check } from "lucide-react";
import { useEffect, useState } from "react";
import { applyAppearance, readAppearance, saveAppearance, systemIsDark, watchSystemTheme, type Appearance } from "../appearance";
import { InlineMessage } from "./primitives";

const CHOICES: { id: Appearance; name: string; help: string }[] = [
  { id: "system", name: "System", help: "Follows your computer." },
  { id: "light", name: "Light", help: "Light surfaces." },
  { id: "dark", name: "Dark", help: "Dark surfaces." },
];

function Thumb({ kind }: { kind: Appearance }) {
  const inner = (
    <>
      <i className="s" />
      <i>
        <span className="bar" />
        <span className="bar a" />
        <span className="bar" style={{ width: "70%" }} />
      </i>
    </>
  );
  if (kind === "system") {
    return (
      <span className="thumb sys" aria-hidden="true">
        <span className="half l">{inner}</span>
        <span className="half d">{inner}</span>
      </span>
    );
  }
  return (
    <span className={`thumb ${kind}`} aria-hidden="true">
      {inner}
    </span>
  );
}

/** Settings › General › Appearance: System, Light or Dark, applied at once and remembered. */
export function AppearanceSetting() {
  const [choice, setChoice] = useState<Appearance>(readAppearance);
  const [dark, setDark] = useState(systemIsDark);
  const [failed, setFailed] = useState(false);

  useEffect(() => watchSystemTheme(() => setDark(systemIsDark())), []);

  const pick = (next: Appearance) => {
    // Saved first: a choice that can't be remembered changes nothing (so an open artifact isn't reloaded for it).
    if (saveAppearance(next)) {
      applyAppearance(next);
      setFailed(false);
      setChoice(next);
    } else {
      setFailed(true);
    }
  };

  const now = dark ? "dark" : "light";
  return (
    <section className="card" aria-labelledby="appearance-h">
      <h2 id="appearance-h">Appearance</h2>
      <p className="dn-help">Choose how Almend looks. It changes at once and is remembered on this computer.</p>
      <fieldset className="appearance">
        <legend>Appearance</legend>
        {CHOICES.map((c) => (
          <label key={c.id} className="appearance-card">
            <input type="radio" name="appearance" value={c.id} checked={choice === c.id} onChange={() => pick(c.id)} />
            <Thumb kind={c.id} />
            <span className="appearance-name">
              {c.name}
              <span className="tick">
                <Check size={16} aria-hidden="true" />
              </span>
            </span>
            <span className="appearance-help">{c.help}</span>
          </label>
        ))}
      </fieldset>
      {failed && <InlineMessage tone="error">Couldn't save your choice. Try again.</InlineMessage>}
      <p className="dn-help" style={{ marginTop: "var(--dn-space-2)" }}>
        {choice === "system" ? `Your computer is set to ${now}, so Almend looks ${now} now. ` : ""}Artifacts you open follow this choice too.
      </p>
    </section>
  );
}
