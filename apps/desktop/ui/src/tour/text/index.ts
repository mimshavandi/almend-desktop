// The tour's text in the language the person reads, read from the Fluent catalogues in
// `locales/tour`. `tourText(lang)` is the text as one object; `useTourText()` is what the tour's
// components use.

import { dirOf, num, useLang, type Lang } from "../../i18n";
import { messages } from "../../messages";
import { PLAN_NAME } from "../../plan";
import { ITEMS, type ItemId } from "../model";
import { ACTION } from "../steps";
import type { Controls, StepText, TourText } from "./types";

export type { Controls, StepText, TourText } from "./types";

const built = new Map<Lang, TourText>();

export function tourText(lang: Lang): TourText {
  let t = built.get(lang);
  if (t === undefined) {
    t = read(lang);
    built.set(lang, t);
  }
  return t;
}

function read(lang: Lang): TourText {
  const m = messages("tour", lang);
  // The plan's name is a name: the code owns it, every language keeps it as it is.
  const args = { plan: PLAN_NAME };
  const s = (id: string) => m.text(id, args);
  const step = (id: ItemId): StepText => {
    const a = (name: string) => m.attr(`step-${id}`, name, args);
    return {
      label: a("label"),
      title: a("title"),
      text: a("text"),
      // Only the steps the person does for real wait; a language that lacks it fails here, by name.
      ...(ACTION.has(id) ? { waiting: a("waiting") } : {}),
      where: a("where"),
    };
  };
  const controls: Controls = {
    downloadModel: s("control-download-model"),
    open: s("control-open"),
    useForChat: s("control-use-for-chat"),
    setAsDefault: s("control-set-as-default"),
    chat: s("control-chat"),
    settingsPath: s("control-settings-path"),
    skillSummarize: s("control-skill-summarize"),
    skillWriteEmail: s("control-skill-write-email"),
  };
  return {
    controls,
    steps: Object.fromEntries(ITEMS.map((id) => [id, step(id)])) as Record<ItemId, StepText>,
    chooseModel: { button: s("choose-model-button"), menu: s("choose-model-menu") },
    start: {
      title: s("start-title"),
      body: s("start-body"),
      tour: s("start-tour"),
      help: s("start-help"),
      take: s("start-take"),
      notNow: s("start-not-now"),
    },
    card: {
      heading: s("card-heading"),
      showChecklist: s("card-show-checklist"),
      collapseChecklist: s("card-collapse-checklist"),
      hide: s("card-hide"),
      progress: (done, of) => m.text("card-progress", { done, of }),
      allDone: s("card-all-done"),
      essentials: s("card-essentials"),
      explore: s("card-explore"),
      startTour: s("card-start-tour"),
      done: s("card-done"),
      next: s("card-next"),
      later: (reason) => m.text("card-later", { reason }),
      downloading: s("card-downloading"),
      downloadingPercent: (percent) => m.text("card-downloading-percent", { percent }),
      reasons: {
        needsModel: s("card-reason-needs-model"),
        needsArtifact: s("card-reason-needs-artifact"),
        whenToolAsks: s("card-reason-when-tool-asks"),
      },
    },
    coach: {
      step: (n, of) => m.text("coach-step", { n, of }),
      back: s("coach-back"),
      next: s("coach-next"),
      skipForNow: s("coach-skip-for-now"),
      skipTour: s("coach-skip-tour"),
    },
    toasts: {
      cantRead: s("toast-cant-read"),
      cantSave: s("toast-cant-save"),
      stopped: s("toast-stopped"),
      hidden: s("toast-hidden"),
      undo: s("toast-undo"),
    },
    settings: { take: s("settings-take"), replay: s("settings-replay"), about: s("settings-about") },
  };
}

/** The text, the language it is in, the direction it reads and the digits it writes numbers in. */
export function useTourText() {
  const lang = useLang();
  return { t: tourText(lang), lang, dir: dirOf(lang), n: (x: number) => num(x, lang) };
}
