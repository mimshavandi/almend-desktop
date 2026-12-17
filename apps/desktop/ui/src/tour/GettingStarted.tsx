// "Getting started" in the sidebar (design: FirstRunGuide): the checklist, always there while
// the tour is on, whether or not a coachmark is showing.

import { Check, ChevronDown, ChevronRight, Circle, Clock, Lock, X } from "lucide-react";
import { Button, ICON, IconButton } from "../components/primitives";
import { COPY } from "./steps";
import { ESSENTIALS, type Item } from "./model";
import { useTour } from "./TourProvider";

export function GettingStarted() {
  const t = useTour();
  if (t === null || t.tour === null || t.tour.status === "new" || t.tour.hidden) return null;
  const { tour, items, progress } = t;
  const essentials = items.filter((i) => ESSENTIALS.includes(i.id));
  const explore = items.filter((i) => !ESSENTIALS.includes(i.id));
  const allDone = progress.done === progress.of;
  return (
    <section className="tour-card" aria-labelledby="tour-card-h" data-testid="tour-card">
      <div className="tour-card-head">
        <h2 id="tour-card-h" className="group">
          Getting started
        </h2>
        <IconButton
          size="sm"
          label={tour.collapsed ? "Show checklist" : "Collapse checklist"}
          aria-expanded={!tour.collapsed}
          aria-controls="tour-list"
          onClick={t.toggleCollapsed}
        >
          {tour.collapsed ? <ChevronRight {...ICON} aria-hidden="true" /> : <ChevronDown {...ICON} aria-hidden="true" />}
        </IconButton>
        <IconButton size="sm" label="Hide Getting started" onClick={t.hide} data-testid="tour-hide">
          <X {...ICON} aria-hidden="true" />
        </IconButton>
      </div>
      <p className="dn-help" data-testid="tour-progress">
        {allDone ? "The essentials are done." : `${progress.done} of ${progress.of} essentials done`}
      </p>
      {!tour.collapsed && (
        <div id="tour-list">
          <List title="Essentials" items={essentials} />
          <List title="Explore" items={explore} />
          {tour.status !== "started" && (
            <Button size="sm" onClick={t.replay} data-testid="tour-resume">
              Start the tour
            </Button>
          )}
        </div>
      )}
    </section>
  );
}

function List({ title, items }: { title: string; items: Item[] }) {
  const t = useTour();
  if (t === null || items.length === 0) return null;
  return (
    <>
      <h3 className="tour-sub">{title}</h3>
      <ul className="tour-items">
        {items.map((i) => {
          const copy = COPY[i.id];
          const s = i.state;
          const note =
            s.kind === "done"
              ? "Done"
              : s.kind === "waiting"
                ? s.text
                : s.kind === "later"
                  ? `Later: ${s.reason}`
                  : s.kind === "next"
                    ? "Next up"
                    : null;
          const Icon = s.kind === "done" ? Check : s.kind === "waiting" ? Clock : s.kind === "later" ? Lock : Circle;
          return (
            <li key={i.id} className={`tour-item tour-${s.kind}${t.active === i.id ? " is-active" : ""}`}>
              <button
                type="button"
                className="tour-item-button"
                data-testid={`tour-item-${i.id}`}
                aria-current={t.active === i.id ? "step" : undefined}
                disabled={s.kind === "later"}
                onClick={() => t.go(i.id)}
              >
                <Icon {...ICON} aria-hidden="true" />
                <span className="tour-item-text">
                  <span className="tour-item-label">
                    {copy.label}
                    {i.id === "node" && <span className="tour-pro"> Pro</span>}
                  </span>
                  {note !== null && <span className="dn-help">{note}</span>}
                </span>
              </button>
            </li>
          );
        })}
      </ul>
    </>
  );
}
