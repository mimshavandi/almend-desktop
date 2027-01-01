// Every string of the first-run tour, in one shape. The text is in the Fluent catalogues
// `locales/tour/<lang>.ftl`, and `tourText(lang)` reads one into a `TourText`. A message a
// language lacks is an error that names it, and the checks in `messages/check.ts` fail the tests
// before it gets that far.
//
// A sentence names a control with `{ control-… }` (see `Controls`): the name is filled in from the
// same catalogue, so a sentence can never say a button is called something it isn't. A coachmark's
// text is set as HTML by driver.js, so these are fixed strings with `<strong>` only.

import type { ItemId } from "../model";

/**
 * What the controls the tour points at are called on screen. The rest of the app is not translated
 * yet, so these are the app's own labels in every language; the day a control is translated, its
 * name changes here and in the control, and every sentence follows.
 */
export interface Controls {
  /** The button on the recommended model's row. */
  downloadModel: string;
  /** The button on an artifact's card. */
  open: string;
  /** The button that sets Chat when Chat is the only task left. */
  useForChat: string;
  /** The menu that lists the tasks when there is more than one. */
  setAsDefault: string;
  /** The task, and its entry in that menu. */
  chat: string;
  /** Where Settings keeps the tour. */
  settingsPath: string;
  /** Two of the built-in skills, named as the Skills list shows them. */
  skillSummarize: string;
  skillWriteEmail: string;
}

export interface StepText {
  /** Checklist label. */
  label: string;
  /** Coachmark title. */
  title: string;
  /** Coachmark text. */
  text: string;
  /** "Waiting for you to …": set for steps the person does for real; look steps leave it out. */
  waiting?: string;
  /** The coachmark's button when the control isn't on screen: "Show …". */
  where: string;
}

export interface TourText {
  controls: Controls;
  steps: Record<ItemId, StepText>;
  /** "Choose it for chat", for the control that is really there. */
  chooseModel: { button: string; menu: string };
  start: {
    title: string;
    body: string;
    tour: string;
    /** The first-run AI notice, then what the tour remembers. */
    help: string;
    take: string;
    notNow: string;
  };
  card: {
    heading: string;
    showChecklist: string;
    collapseChecklist: string;
    hide: string;
    /** "3 of 4 essentials done", from the numbers as the language writes them. */
    progress: (done: string, of: string) => string;
    allDone: string;
    essentials: string;
    explore: string;
    startTour: string;
    done: string;
    next: string;
    later: (reason: string) => string;
    /** "Downloading", then "Downloading · 42%" with the percent as the language writes it. */
    downloading: string;
    downloadingPercent: (percent: string) => string;
    /** Why an item is Later. */
    reasons: { needsModel: string; needsArtifact: string; whenToolAsks: string };
  };
  coach: {
    /** "Step 1 of 10". */
    step: (n: string, of: string) => string;
    back: string;
    next: string;
    skipForNow: string;
    skipTour: string;
  };
  toasts: {
    /** Followed by the app's own reason. */
    cantRead: string;
    /** Followed by the app's own reason. */
    cantSave: string;
    stopped: string;
    hidden: string;
    undo: string;
  };
  /** In Settings › About › Help and legal. */
  settings: { take: string; replay: string; about: string };
}
