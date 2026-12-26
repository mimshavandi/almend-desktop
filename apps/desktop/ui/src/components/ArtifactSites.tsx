// The sites an artifact may reach (ADR-0024 Amendment E; Design System "ArtifactSites"). Drawn
// by the app in the artifact pane, outside the frame: the only thing from the page that shows is
// a host name the host itself checked.

import { useState } from "react";
import type { ArtifactSite } from "../ipc/types";
import { Button, EmptyState, TextField } from "./primitives";

/** The most sites one artifact can reach (`dn_artifacts::sites::MAX_SITES`). */
export const MAX_SITES = 10;

const dateOf = (iso: string) => {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? "" : d.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
};

export interface SitesPanelProps {
  sites: ArtifactSite[];
  /** The network answer is "Allow" and not paused: otherwise the list can't be changed. */
  active: boolean;
  /** The reason Add is off while paused. */
  paused: boolean;
  /** Hosts refused since the page opened. */
  blocked: string[];
  /** The field's own error from the last attempt, if any. */
  error: string | null;
  /** Add site…: the typed text; the second step follows. */
  onAsk: (typed: string) => void;
  onAskBlocked: (host: string) => void;
  onRemove: (host: string) => void;
  /** Clears the field's error as the person types again. */
  onEdit: () => void;
}

export function SitesPanel(p: SitesPanelProps) {
  const [typed, setTyped] = useState("");
  const full = p.sites.length >= MAX_SITES;
  const off = !p.active || full;
  const fieldError = full ? "That's the most an artifact can reach. Remove one to add another." : p.error;
  const listed = (h: string) => p.sites.some((s) => s.host === h);
  const blocked = p.blocked.filter((h) => !listed(h));
  return (
    <section className="ap-sites" aria-label="Sites it can reach" data-testid="artifact-sites">
      <h3 className="ap-sites-title">
        Sites it can reach <span className="dn-help">{p.sites.length} of {MAX_SITES}</span>
      </h3>
      {p.paused && <p className="dn-help">Paused until you keep its permissions.</p>}
      {p.sites.length === 0 ? (
        <EmptyState title="No sites allowed.">This artifact can&apos;t send data anywhere.</EmptyState>
      ) : (
        <ul className="ap-lines">
          {p.sites.map((s) => (
            <li key={s.host} className={`ap-line${p.active ? "" : " is-paused"}`} role="group" aria-label={s.host}>
              <span>
                <strong>{s.host}</strong>
                <span className="ap-sub">{p.active ? `Added ${dateOf(s.added_at)}` : "Paused"}</span>
              </span>
              <Button size="sm" disabled={!p.active} aria-label={`Remove ${s.host}`} onClick={() => p.onRemove(s.host)}>
                Remove
              </Button>
            </li>
          ))}
        </ul>
      )}
      <form
        className="ap-add"
        onSubmit={(e) => {
          e.preventDefault();
          if (typed.trim() === "") return p.onAsk("");
          p.onAsk(typed.trim());
        }}
      >
        <TextField
          label="Add a site"
          help="A site name such as api.example.com."
          value={typed}
          disabled={off}
          error={fieldError}
          role={fieldError ? "alert" : undefined}
          onChange={(e) => {
            setTyped(e.target.value);
            p.onEdit();
          }}
        />
        <Button type="submit" size="sm" disabled={off}>
          Add site…
        </Button>
      </form>
      {blocked.length > 0 && (
        <div data-testid="artifact-sites-blocked">
          <h3 className="ap-sites-title">Blocked since this page opened</h3>
          <ul className="ap-lines">
            {blocked.map((h) => (
              <li key={h} className="ap-line" role="group" aria-label={`Blocked: ${h}`}>
                <span>{h}</span>
                <Button size="sm" disabled={off} aria-label={`Add ${h}…`} onClick={() => p.onAskBlocked(h)}>
                  Add…
                </Button>
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}

/** The notice under the bar when the page asked for a site that isn't on the list. */
export function BlockedNotice(p: { hosts: string[]; onAdd: (host: string) => void; onKeep: () => void; onReview: () => void }) {
  const first = p.hosts[0];
  if (first === undefined) return null;
  const more = p.hosts.length - 1;
  return (
    <div className="ap-notice" role="region" aria-label="A site was blocked" data-testid="artifact-sites-notice">
      <p className="ap-title">
        This artifact tried to reach <code>{first}</code>
        {more > 0 ? ` and ${more} more` : ""}. It isn&apos;t on its list, so nothing was sent.
      </p>
      <div className="ap-actions">
        <button type="button" className="ap-link" onClick={p.onKeep}>
          Keep it blocked
        </button>
        {more > 0 && (
          <Button size="sm" onClick={p.onReview}>
            Review sites…
          </Button>
        )}
        <Button size="sm" variant="primary" onClick={() => p.onAdd(first)}>
          Add {first}…
        </Button>
      </div>
    </div>
  );
}
