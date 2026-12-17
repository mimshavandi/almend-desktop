// The first-run tour (design: FirstRunGuide): what was saved, what the app reports, the
// checklist they make, and one coachmark (driver.js draws it) on the real control the tour is
// on. The tour never picks a model, sends a message or starts a download: the person does each
// step, and the app's own state says it happened.

import { driver, type Driver } from "driver.js";
import "driver.js/dist/driver.css";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { Api } from "../ipc/commands";
import { errorMessage, type TourState } from "../ipc/types";
import { useToast } from "../components/toast";
import type { Lang } from "../i18n";
import { ACTION, coachText, target } from "./steps";
import { useTourText, type TourText } from "./text";
import { checklist, essentialsDone, itemsFor, withDerived, type Facts, type Item, type ItemId } from "./model";

export interface TourApi {
  /** Null until the saved state is read, or when it can't be read. */
  tour: TourState | null;
  /** The saved state couldn't be read: there is no tour, and the first-run notice shows as before. */
  unavailable: boolean;
  items: Item[];
  /** "3 of 4 done". */
  progress: { done: number; of: number };
  /** The item the coachmark is on, if one is showing. */
  active: ItemId | null;
  start: () => void;
  skip: () => void;
  replay: () => void;
  hide: () => void;
  toggleCollapsed: () => void;
  /** The checklist item was activated: go to it (and show its coachmark). */
  go: (id: ItemId) => void;
}

const Ctx = createContext<TourApi | null>(null);

export function useTour(): TourApi | null {
  return useContext(Ctx);
}

interface Props {
  api: Api;
  facts: Facts;
  /** An approval is waiting: the coachmark hides until it's answered. */
  suppressed: boolean;
  /** Which screen is showing; the coachmark looks for its control again when it changes. */
  screen: string;
  /** Reads the model list again (a download's progress). */
  refresh: () => void;
  /** Takes the person to where an item's control is (Settings › Models, the sidebar, …). */
  show: (id: ItemId) => void;
  children: ReactNode;
}

export function TourProvider({ api, facts, suppressed, screen, refresh, show, children }: Props) {
  const toast = useToast();
  const { t: text, lang, dir, n } = useTourText();
  const [tour, setTour] = useState<TourState | null>(null);
  const [unavailable, setUnavailable] = useState(false);
  const dialogOpen = useDialogOpen();
  /** Items the person moved past this session without finishing: they stay open in the list. */
  const [passed, setPassed] = useState<ItemId[]>([]);
  const [chosen, setChosen] = useState<ItemId | null>(null);
  const saving = useRef<TourState | null>(null);

  useEffect(() => {
    let alive = true;
    api
      .getTour()
      .then((t) => alive && setTour(t))
      // Without its saved state there is no tour (and no coachmark): nothing is guessed.
      .catch((e: unknown) => {
        if (!alive) return;
        setUnavailable(true);
        toast({ tone: "error", title: `${text.toasts.cantRead} ${errorMessage(e)}`, lang, dir });
      });
    return () => {
      alive = false;
    };
  }, [api, toast, text, lang, dir]);

  const save = useCallback(
    async (next: TourState) => {
      const before = saving.current;
      saving.current = next;
      setTour(next);
      try {
        await api.setTour(next);
      } catch (e) {
        saving.current = before;
        toast({ tone: "error", title: `${text.toasts.cantSave} ${errorMessage(e)}`, lang, dir });
      }
    },
    [api, toast, text, lang, dir],
  );

  // What the app saw happen (a model is ready, an answer finished) is kept.
  useEffect(() => {
    if (tour === null) return;
    const next = withDerived(tour, facts);
    if (next !== tour) void save(next);
  }, [tour, facts, save]);

  const items = useMemo(() => (tour === null ? [] : checklist(tour, facts)), [tour, facts]);
  const progress = useMemo(() => essentialsDone(items), [items]);

  const running = tour?.status === "started" && !tour.hidden && !suppressed && !dialogOpen;
  const open = items.filter((i) => i.state.kind === "next" || i.state.kind === "todo").map((i) => i.id);
  const fallback = open.find((id) => !passed.includes(id)) ?? null;
  const active = !running ? null : chosen !== null && items.some((i) => i.id === chosen && i.state.kind !== "done") ? chosen : fallback;
  // "See an approval" shows when a tool asks, not as a step of its own.
  const steps: ItemId[] = itemsFor(facts).filter((id) => id !== "approval");
  const total = steps.length;

  const set = useCallback((patch: Partial<TourState>) => tour !== null && void save({ ...tour, ...patch }), [tour, save]);

  const skip = useCallback(() => {
    if (tour === null) return;
    const before = tour;
    void save({ ...tour, status: "stopped" });
    toast({
      tone: "info",
      title: text.toasts.stopped,
      lang,
      dir,
      action: { label: text.toasts.undo, onAction: () => void save(before) },
    });
  }, [tour, save, toast, text, lang, dir]);

  // Progress of a download that runs while Settings is closed: read the list again until a model is there.
  const waitingOnModel = tour?.status === "started" && !facts.hasModel;
  useEffect(() => {
    if (!waitingOnModel) return;
    const t = window.setInterval(refresh, 3000);
    return () => window.clearInterval(t);
  }, [waitingOnModel, refresh]);

  // Everything done: the tour is finished (the checklist stays until it's hidden).
  useEffect(() => {
    if (tour?.status === "started" && items.length > 0 && items.every((i) => i.state.kind === "done")) {
      void save({ ...tour, status: "finished" });
    }
  }, [tour, items, save]);

  const api_: TourApi = {
    tour,
    unavailable,
    items,
    progress,
    active,
    start: () => tour !== null && void save({ ...tour, status: "started", hidden: false }),
    skip,
    replay: () => {
      setPassed([]);
      setChosen(null);
      set({ status: "started", hidden: false });
    },
    hide: () => {
      if (tour === null) return;
      const before = tour;
      void save({ ...tour, hidden: true });
      toast({
        tone: "info",
        title: text.toasts.hidden,
        lang,
        dir,
        action: { label: text.toasts.undo, onAction: () => void save(before) },
      });
    },
    toggleCollapsed: () => tour !== null && set({ collapsed: !tour.collapsed }),
    go: (id) => {
      if (tour === null) return;
      setChosen(id);
      setPassed((p) => p.filter((x) => x !== id));
      if (tour.status !== "started") void save({ ...tour, status: "started", hidden: false });
      show(id);
    },
  };

  useCoachmark({
    text,
    lang,
    dir,
    n,
    screen,
    active,
    number: active === null ? 0 : steps.indexOf(active) + 1,
    total,
    waiting: active !== null && items.find((i) => i.id === active)?.state.kind === "waiting",
    onNext: () => {
      if (active === null || tour === null) return;
      setChosen(null);
      if (ACTION.has(active)) setPassed((p) => [...p, active]);
      else {
        setPassed((p) => [...p, active]);
        if (!tour.done.includes(active)) void save({ ...tour, done: [...tour.done, active] });
      }
    },
    onBack: () => {
      const last = passed[passed.length - 1];
      if (last === undefined) return;
      setPassed((p) => p.slice(0, -1));
      setChosen(last);
    },
    onSkip: skip,
    onShow: show,
    canBack: passed.length > 0,
  });

  return <Ctx.Provider value={api_}>{children}</Ctx.Provider>;
}

interface Coachmark {
  text: TourText;
  lang: Lang;
  dir: "ltr" | "rtl";
  /** A number in the digits the language reads. */
  n: (x: number) => string;
  screen: string;
  active: ItemId | null;
  number: number;
  total: number;
  waiting: boolean;
  canBack: boolean;
  onNext: () => void;
  onBack: () => void;
  onSkip: () => void;
  onShow: (id: ItemId) => void;
}

/** One coachmark on the real control, or centred with "Show …" when the control isn't on screen. */
function useCoachmark(c: Coachmark) {
  const latest = useRef(c);
  latest.current = c;
  const drv = useRef<Driver | null>(null);
  const stopDescribing = useRef<() => void>(() => {});

  useEffect(() => {
    const id = c.active;
    if (id === null) return;
    // A long wait (a download): no dim and no coachmark; the checklist shows the progress.
    if (c.waiting) return;
    let retired = false;
    let timer: number | undefined;

    const draw = () => {
      if (retired) return;
      const el = document.querySelector(target(id));
      const { text, lang, dir, n } = latest.current;
      const copy = text.steps[id];
      const action = ACTION.has(id);
      // driver.js leaves the lit control without the coachmark's text as its description: add it
      // (next to any description the control already has) and put the control back as it was.
      let lit: { el: Element; before: string | null } | null = null;
      const restore = () => {
        if (lit === null) return;
        if (lit.before === null) lit.el.removeAttribute("aria-describedby");
        else lit.el.setAttribute("aria-describedby", lit.before);
        lit = null;
      };
      stopDescribing.current = restore;
      const d = driver({
        animate: false,
        onHighlighted: (e) => {
          if (e === undefined) return;
          const before = e.getAttribute("aria-describedby");
          lit = { el: e, before };
          e.setAttribute("aria-describedby", [before, "driver-popover-description"].filter(Boolean).join(" "));
        },
        onDestroyed: restore,
        smoothScroll: false,
        overlayOpacity: 0.5,
        // The background stays inert while a step waits for a real action; Skip tour is always there.
        overlayClickBehavior: "none",
        allowClose: true,
        showProgress: false,
        focus: "popover",
        popoverClass: "tour-coachmark",
        closeBtnLabel: text.coach.skipTour,
        onDestroyStarted: (_el, _step, o) => {
          // Our own redraws and clean-ups are not the person leaving.
          if (o.reason === "close" || o.reason === "escape") latest.current.onSkip();
          if (!retired) d.destroy();
        },
      });
      drv.current = d;
      const missing = el === null;
      d.highlight({
        ...(missing ? {} : { element: el }),
        popover: {
          title: copy.title,
          description: coachText(text, id, el),
          side: "bottom",
          align: "start",
          showButtons: ["previous", "next", "close"],
          disableButtons: latest.current.canBack ? [] : ["previous"],
          prevBtnText: text.coach.back,
          nextBtnText: missing ? copy.where : action ? text.coach.skipForNow : text.coach.next,
          ...(!missing && action && copy.waiting !== undefined ? { instruction: copy.waiting } : {}),
          onPrevClick: () => latest.current.onBack(),
          onNextClick: () => {
            if (missing) latest.current.onShow(id);
            else latest.current.onNext();
          },
          onPopoverRender: (p) => {
            // The coachmark reads in the tour's language, and only it: the page under it keeps its own direction.
            p.wrapper.setAttribute("lang", lang);
            p.wrapper.setAttribute("dir", dir);
            const count = document.createElement("div");
            count.className = "tour-count dn-help";
            count.textContent = text.coach.step(n(latest.current.number), n(latest.current.total));
            p.title.before(count);
          },
        },
      });
    };

    // The control may appear a moment after the screen changes.
    timer = window.setTimeout(draw, 60);
    // The page can move under the coachmark (a list loads, a pane opens): follow the control.
    const follow = window.setInterval(() => {
      if (drv.current?.isActive()) drv.current.refresh();
    }, 400);
    return () => {
      retired = true;
      window.clearTimeout(timer);
      window.clearInterval(follow);
      const d = drv.current;
      drv.current = null;
      if (d?.isActive()) d.destroy();
      stopDescribing.current();
    };
  }, [c.active, c.waiting, c.screen, c.lang]);
}

/** A dialog (Radix) is open over the app: the coachmark waits. Dialogs mount in a portal on the body. */
function useDialogOpen(): boolean {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const look = () => setOpen(document.querySelector(".dn-dialog, [role='alertdialog']") !== null);
    look();
    const watch = new MutationObserver(look);
    watch.observe(document.body, { childList: true });
    return () => watch.disconnect();
  }, []);
  return open;
}
