// "Getting started" in the sidebar (design: FirstRunGuide): the checklist, always there while
// the tour is on, whether or not a coachmark is showing.

import { Check, ChevronDown, ChevronLeft, ChevronRight, Circle, Clock, Lock, X } from "lucide-react";
import { Button, ICON, IconButton } from "../components/primitives";
import { ESSENTIALS, type Item } from "./model";
import { useTourText } from "./text";
import { PLAN_NAME } from "../plan";
import { useTour } from "./TourProvider";

export function GettingStarted() {
  const t = useTour();
  const { t: text, lang, dir, n } = useTourText();
  if (t === null || t.tour === null || t.tour.status === "new" || t.tour.hidden) return null;
  const { tour, items, progress } = t;
  const essentials = items.filter((i) => ESSENTIALS.includes(i.id));
  const explore = items.filter((i) => !ESSENTIALS.includes(i.id));
  const allDone = progress.done === progress.of;
  // The arrow that points at what opens points the way the language reads.
  const Forward = dir === "rtl" ? ChevronLeft : ChevronRight;
  return (
    <section className="tour-card" aria-labelledby="tour-card-h" data-testid="tour-card" lang={lang} dir={dir}>
      <div className="tour-card-head">
        <h2 id="tour-card-h" className="group">
          {text.card.heading}
        </h2>
        <IconButton
          size="sm"
          label={tour.collapsed ? text.card.showChecklist : text.card.collapseChecklist}
          aria-expanded={!tour.collapsed}
          aria-controls="tour-list"
          onClick={t.toggleCollapsed}
        >
          {tour.collapsed ? <Forward {...ICON} aria-hidden="true" /> : <ChevronDown {...ICON} aria-hidden="true" />}
        </IconButton>
        <IconButton size="sm" label={text.card.hide} onClick={t.hide} data-testid="tour-hide">
          <X {...ICON} aria-hidden="true" />
        </IconButton>
      </div>
      <p className="dn-help" data-testid="tour-progress">
        {allDone ? text.card.allDone : text.card.progress(n(progress.done), n(progress.of))}
      </p>
      {!tour.collapsed && (
        <div id="tour-list">
          <List title={text.card.essentials} items={essentials} />
          <List title={text.card.explore} items={explore} />
          {tour.status !== "started" && (
            <Button size="sm" onClick={t.replay} data-testid="tour-resume">
              {text.card.startTour}
            </Button>
          )}
        </div>
      )}
    </section>
  );
}

function List({ title, items }: { title: string; items: Item[] }) {
  const t = useTour();
  const { t: text, n } = useTourText();
  if (t === null || items.length === 0) return null;
  return (
    <>
      <h3 className="tour-sub">{title}</h3>
      <ul className="tour-items">
        {items.map((i) => {
          const copy = text.steps[i.id];
          const s = i.state;
          const note =
            s.kind === "done"
              ? text.card.done
              : s.kind === "waiting"
                ? s.percent === null
                  ? text.card.downloading
                  : text.card.downloadingPercent(n(s.percent))
                : s.kind === "later"
                  ? text.card.later(text.card.reasons[s.reason])
                  : s.kind === "next"
                    ? text.card.next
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
                    {i.id === "node" && <span className="tour-plan">{` ${PLAN_NAME}`}</span>}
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
