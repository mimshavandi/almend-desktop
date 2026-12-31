// The tour in each of the app's seven languages: the start card, the checklist, the toasts and a
// coachmark for every step, with the text in full and the direction it reads.

import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { TourState } from "../ipc/types";
import { ToastProvider } from "../components/toast";
import { TooltipProvider } from "../components/primitives";
import { LANGS, LangContext, dirOf, num, type Lang } from "../i18n";
import { GettingStarted } from "./GettingStarted";
import { ITEMS, type Facts, type ItemId } from "./model";
import { StartCard } from "./StartCard";
import { tourText } from "./text";
import { PLAN_NAME } from "../plan";
import { TourProvider } from "./TourProvider";

const none: Facts = {
  downloading: false,
  downloadPercent: null,
  hasModel: false,
  chatModelSet: false,
  hasAnswer: false,
  hasArtifact: false,
  artifactOpened: false,
  approvalSeen: false,
  hasDictation: true,
  hasNode: true,
};

/** What the person has seen and done by the time each step is the one the tour is on. */
const SCENES: { id: ItemId; facts: Partial<Facts>; control?: "button" | "menu" | "absent" }[] = [
  { id: "get-model", facts: {} },
  { id: "choose-model", facts: { hasModel: true }, control: "button" },
  { id: "choose-model", facts: { hasModel: true }, control: "menu" },
  { id: "choose-model", facts: { hasModel: true }, control: "absent" },
  { id: "first-message", facts: { hasModel: true, chatModelSet: true } },
  { id: "open-artifact", facts: { hasModel: true, chatModelSet: true, hasAnswer: true, hasArtifact: true } },
  { id: "projects", facts: {} },
  { id: "tools", facts: {} },
  { id: "memory", facts: {} },
  { id: "skills", facts: {} },
  { id: "dictate", facts: {} },
  { id: "node", facts: {} },
];

function mount(lang: Lang, tour: TourState, facts: Facts, control?: "button" | "menu" | "absent") {
  let saved = tour;
  const api = {
    getTour: async () => saved,
    setTour: async (t: TourState) => {
      saved = t;
      return t;
    },
  } as unknown as Api;
  return render(
    <LangContext.Provider value={lang}>
      <TooltipProvider>
        <ToastProvider>
          <TourProvider api={api} facts={facts} suppressed={false} screen="chat" refresh={() => {}} show={() => {}}>
            {ITEMS.filter((id) => id !== "choose-model" || control !== "absent").map((id) => (
              <button key={id} data-tour={id} {...(id === "choose-model" && control !== undefined ? { "data-tour-control": control } : {})}>
                {id}
              </button>
            ))}
            <GettingStarted />
          </TourProvider>
        </ToastProvider>
      </TooltipProvider>
    </LangContext.Provider>,
  );
}

const started: TourState = { status: "started", done: [], hidden: false, collapsed: false };
const popover = () => document.querySelector(".driver-popover");
const text = (el: Element | null | undefined) => el?.textContent ?? "";

afterEach(cleanup);

/** A few strings written out, so a catalogue that went wrong in the same way as its test is still caught. */
const GOLDEN: Record<Lang, { welcome: string; step: string; heading: string; progress: string; back: string; stopped: RegExp }> = {
  en: { welcome: "Welcome to Almend", step: "Step 1 of 10", heading: "Getting started", progress: "0 of 4 essentials done", back: "Back", stopped: /^Tour stopped\./ },
  de: { welcome: "Willkommen bei Almend", step: "Schritt 1 von 10", heading: "Erste Schritte", progress: "0 von 4 Grundlagen erledigt", back: "Zurück", stopped: /^Tour beendet\./ },
  fr: { welcome: "Bienvenue dans Almend", step: "Étape 1 sur 10", heading: "Pour commencer", progress: "0 essentiels sur 4 terminés", back: "Retour", stopped: /^Visite arrêtée\./ },
  es: { welcome: "Te damos la bienvenida a Almend", step: "Paso 1 de 10", heading: "Primeros pasos", progress: "0 de 4 esenciales hechos", back: "Atrás", stopped: /^Recorrido detenido\./ },
  it: { welcome: "Ti diamo il benvenuto in Almend", step: "Passaggio 1 di 10", heading: "Per iniziare", progress: "0 di 4 essenziali completati", back: "Indietro", stopped: /^Tour interrotto\./ },
  ar: { welcome: "مرحبًا بك في Almend", step: "الخطوة ١ من ١٠", heading: "البدء", progress: "٠ من ٤ أساسيات منجزة", back: "رجوع", stopped: /^توقفت الجولة\./ },
  fa: { welcome: "به Almend خوش آمدید", step: "مرحلهٔ ۱ از ۱۰", heading: "شروع کار", progress: "۰ از ۴ مورد اصلی انجام شده", back: "بازگشت", stopped: /^تور متوقف شد\./ },
  ja: { welcome: "Almendへようこそ", step: "ステップ1/10", heading: "はじめに", progress: "基本項目4件中0件が完了", back: "戻る", stopped: /^ツアーを中断しました。/ },
};

describe.each(LANGS)("the tour in %s", (lang) => {
  const t = tourText(lang);
  const dir = dirOf(lang);
  const n = (x: number) => num(x, lang);

  it("the first-run card has all its text, and reads " + dirOf(lang), () => {
    render(
      <LangContext.Provider value={lang}>
        <TooltipProvider>
          <StartCard onTour={() => {}} onSkip={() => {}} />
        </TooltipProvider>
      </LangContext.Provider>,
    );
    const card = screen.getByTestId("tour-start");
    expect(card.getAttribute("dir")).toBe(dir);
    expect(card.getAttribute("lang")).toBe(lang);
    expect(within(card).getByRole("heading", { name: GOLDEN[lang].welcome })).toBeTruthy();
    const paragraphs = Array.from(card.querySelectorAll("p, [role='status']")).map(text);
    expect(paragraphs).toEqual([t.start.body, t.start.tour, t.start.help]);
    expect(within(card).getByRole("button", { name: t.start.take })).toBeTruthy();
    expect(within(card).getByRole("button", { name: t.start.notNow })).toBeTruthy();
  });

  it("the checklist has every label and note, and reads " + dirOf(lang), async () => {
    mount(lang, started, none);
    const card = await screen.findByTestId("tour-card");
    expect(card.getAttribute("dir")).toBe(dir);
    expect(card.getAttribute("lang")).toBe(lang);
    expect(within(card).getByRole("heading", { name: GOLDEN[lang].heading })).toBeTruthy();
    expect(screen.getByTestId("tour-progress").textContent).toBe(GOLDEN[lang].progress);
    expect(screen.getByTestId("tour-progress").textContent).toBe(t.card.progress(n(0), n(4)));
    expect(within(card).getByRole("heading", { name: t.card.essentials })).toBeTruthy();
    expect(within(card).getByRole("heading", { name: t.card.explore })).toBeTruthy();
    expect(within(card).getByRole("button", { name: t.card.collapseChecklist })).toBeTruthy();
    expect(within(card).getByRole("button", { name: t.card.hide })).toBeTruthy();
    for (const id of ITEMS) {
      const row = screen.getByTestId(`tour-item-${id}`);
      expect(text(row.querySelector(".tour-item-label")).trim()).toBe(id === "node" ? `${t.steps.node.label} ${PLAN_NAME}` : t.steps[id].label);
    }
    const note = (id: ItemId) => text(screen.getByTestId(`tour-item-${id}`).querySelector(".dn-help"));
    expect(note("get-model")).toBe(t.card.next);
    expect(note("choose-model")).toBe(t.card.later(t.card.reasons.needsModel));
    expect(note("open-artifact")).toBe(t.card.later(t.card.reasons.needsArtifact));
    expect(note("approval")).toBe(t.card.later(t.card.reasons.whenToolAsks));
  });

  it("the checklist says how far a download is, with the digits of the language", async () => {
    mount(lang, started, { ...none, downloading: true, downloadPercent: 42.4 });
    expect(text(await screen.findByTestId("tour-item-get-model"))).toContain(t.card.downloadingPercent(n(42)));
    cleanup();
    mount(lang, started, { ...none, downloading: true, downloadPercent: null });
    expect(await screen.findByText(t.card.downloading)).toBeTruthy();
  });

  it("done items and a collapsed list say so", async () => {
    mount(lang, { ...started, done: ["get-model", "choose-model"], collapsed: true }, none);
    const card = await screen.findByTestId("tour-card");
    expect(within(card).getByRole("button", { name: t.card.showChecklist })).toBeTruthy();
    expect(screen.getByTestId("tour-progress").textContent).toBe(t.card.progress(n(2), n(4)));
    cleanup();
    mount(lang, { ...started, done: [...ITEMS] }, none);
    expect((await screen.findByTestId("tour-progress")).textContent).toBe(t.card.allDone);
    expect(await screen.findByText(t.steps["get-model"].label)).toBeTruthy();
    expect(screen.getAllByText(t.card.done).length).toBeGreaterThan(0);
  });

  it("hiding the checklist and stopping the tour say so in the language, and in its direction", async () => {
    mount(lang, started, none);
    await waitFor(() => expect(popover()).not.toBeNull());
    fireEvent.click(document.querySelector(".driver-popover-close-btn") as HTMLElement);
    const stopped = await screen.findByText(GOLDEN[lang].stopped);
    expect(stopped.textContent).toBe(t.toasts.stopped);
    const toast = stopped.closest(".dn-toast") as HTMLElement;
    expect(toast.getAttribute("dir")).toBe(dir);
    expect(toast.getAttribute("lang")).toBe(lang);
    expect(within(toast).getByRole("button", { name: t.toasts.undo })).toBeTruthy();
    fireEvent.click(await screen.findByTestId("tour-hide"));
    expect((await screen.findByText(t.toasts.hidden)).closest(".dn-toast")?.getAttribute("dir")).toBe(dir);
  });

  it("the checklist offers the tour again once it is stopped", async () => {
    mount(lang, { ...started, status: "stopped" }, none);
    expect(await screen.findByRole("button", { name: t.card.startTour })).toBeTruthy();
  });

  describe("coachmarks", () => {
    it.each(SCENES)("$id ($control): all its text, in the language's direction", async ({ id, facts, control }) => {
      const done = ITEMS.slice(0, ITEMS.indexOf(id)).filter((x) => x !== "approval");
      mount(lang, { ...started, done }, { ...none, ...facts }, control);
      await waitFor(() => expect(popover()).not.toBeNull());
      const p = popover() as HTMLElement;
      const step = t.steps[id];
      expect(p.getAttribute("dir")).toBe(dir);
      expect(p.getAttribute("lang")).toBe(lang);
      expect(text(p.querySelector(".driver-popover-title"))).toBe(step.title);

      const shown: ItemId[] = ITEMS.filter((x) => x !== "approval");
      expect(text(p.querySelector(".tour-count"))).toBe(t.coach.step(n(shown.indexOf(id) + 1), n(shown.length)));

      const description = p.querySelector(".driver-popover-description") as HTMLElement;
      const expected = id === "choose-model" && control === "button" ? t.chooseModel.button : id === "choose-model" && control === "menu" ? t.chooseModel.menu : step.text;
      // innerHTML writes a no-break space as an entity.
      expect(description.innerHTML.replaceAll("&nbsp;", "\u00a0")).toBe(expected);
      if (id === "choose-model" && control !== undefined && control !== "absent") {
        const bold = Array.from(description.querySelectorAll("strong"), text);
        expect(bold).toEqual(control === "button" ? [t.controls.useForChat] : [t.controls.setAsDefault, t.controls.chat]);
      } else {
        expect(description.querySelector("strong")).toBeNull();
      }

      const missing = id === "choose-model" && control === "absent";
      const action = ["get-model", "choose-model", "first-message", "open-artifact"].includes(id);
      expect(text(p.querySelector(".driver-popover-next-btn"))).toBe(missing ? step.where : action ? t.coach.skipForNow : t.coach.next);
      expect(text(p.querySelector(".driver-popover-prev-btn"))).toBe(t.coach.back);
      expect(p.querySelector(".driver-popover-close-btn")?.getAttribute("aria-label")).toBe(t.coach.skipTour);
      const waiting = p.querySelector(".driver-popover-instruction-text");
      if (action && !missing && step.waiting !== undefined) expect(text(waiting)).toBe(step.waiting);
      else expect(waiting === null || text(waiting) === "").toBe(true);
    });

    it("says which step it is, in the digits the language reads", async () => {
      mount(lang, started, none);
      await waitFor(() => expect(popover()).not.toBeNull());
      expect(text(popover()?.querySelector(".tour-count"))).toBe(GOLDEN[lang].step);
      expect(text(popover()?.querySelector(".driver-popover-prev-btn"))).toBe(GOLDEN[lang].back);
    });
  });
});

describe("only the tour's own surfaces change direction", () => {
  it("English leaves left to right, and the page under the tour is never given a direction", async () => {
    mount("en", started, none);
    await waitFor(() => expect(popover()).not.toBeNull());
    expect(popover()?.getAttribute("dir")).toBe("ltr");
    mount("ar", started, none);
    expect(document.documentElement.getAttribute("dir")).toBeNull();
    expect(document.body.getAttribute("dir")).toBeNull();
    // The controls the coachmark points at stay as the app draws them.
    for (const b of document.querySelectorAll<HTMLElement>("[data-tour]")) expect(b.closest("[dir='rtl']")).toBeNull();
  });
});
