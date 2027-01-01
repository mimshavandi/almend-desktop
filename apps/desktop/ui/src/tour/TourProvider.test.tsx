import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import type { TourState } from "../ipc/types";
import { ToastProvider } from "../components/toast";
import { TooltipProvider } from "../components/primitives";
import { GettingStarted } from "./GettingStarted";
import type { Facts } from "./model";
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

function setup(initial: TourState, facts: Facts, suppressed = false, control?: "button" | "menu") {
  let saved = initial;
  const shown: string[] = [];
  const api = {
    getTour: async () => saved,
    setTour: async (t: TourState) => {
      saved = t;
      return t;
    },
  } as unknown as Api;
  const ui = (f: Facts, s = suppressed) => (
    <TooltipProvider>
      <ToastProvider>
        <TourProvider api={api} facts={f} suppressed={s} screen="chat" refresh={() => {}} show={(id) => shown.push(id)}>
          <button data-tour="get-model">Download model</button>
          {control !== undefined && (
            <button data-tour="choose-model" data-tour-control={control}>
              {control === "button" ? "Use for new chats" : "Set as default"}
            </button>
          )}
          <GettingStarted />
        </TourProvider>
      </ToastProvider>
    </TooltipProvider>
  );
  const view = render(ui(facts));
  return { view, ui, shown, saved: () => saved };
}

const started: TourState = { status: "started", done: [], hidden: false, collapsed: false };
const popover = () => document.querySelector(".driver-popover");

afterEach(cleanup);

describe("the tour over the app", () => {
  it("points at the real control and says which step it is", async () => {
    setup(started, none);
    await waitFor(() => expect(popover()).not.toBeNull());
    expect(popover()?.textContent).toContain("Step 1 of 10");
    expect(popover()?.textContent).toContain("Download a model for this computer");
    expect(popover()?.getAttribute("role")).toBe("dialog");
  });

  it("describes the lit control by the coachmark's text, next to what it already had, and puts it back", async () => {
    const { view, ui } = setup(started, none);
    const control = () => document.querySelector('[data-tour="get-model"]') as HTMLElement;
    control().setAttribute("aria-describedby", "name-1");
    await waitFor(() => expect(popover()).not.toBeNull());
    await waitFor(() => expect(control().getAttribute("aria-describedby")).toBe("name-1 driver-popover-description"));
    expect(document.getElementById("driver-popover-description")?.textContent).toContain("Download model");
    view.rerender(ui({ ...none, downloading: true, downloadPercent: 5 }));
    await waitFor(() => expect(control().getAttribute("aria-describedby")).toBe("name-1"));
  });

  describe("Choose it for chat names the control that is really there", () => {
    const ready: TourState = { ...started, done: ["get-model"] };
    const hasModel = { ...none, hasModel: true };

    const description = () => document.querySelector(".driver-popover-description");
    const bold = () => Array.from(description()?.querySelectorAll("strong") ?? []).map((e) => e.textContent);

    it("Chat is the only task left: it says to select Use for Chat, in bold", async () => {
      setup(ready, hasModel, false, "button");
      await waitFor(() => expect(popover()?.textContent).toContain("Choose it for chat"));
      expect(description()?.textContent).toBe(
        "Your model is ready. Almend never picks one for you, so select Use for new chats to answer chats with it.",
      );
      expect(bold()).toEqual(["Use for new chats"]);
    });

    it("Chat and another task are left: it says to open Set as default and choose Chat, in bold", async () => {
      setup(ready, hasModel, false, "menu");
      await waitFor(() => expect(popover()?.textContent).toContain("Choose it for chat"));
      expect(description()?.textContent).toBe(
        "Your model is ready. Almend never picks one for you, so open Set as default and choose New chats to answer chats with it.",
      );
      expect(bold()).toEqual(["Set as default", "New chats"]);
    });

    it("Chat is already set: the step is done and there is no coachmark for it", async () => {
      setup(ready, { ...hasModel, chatModelSet: true }, false, undefined);
      await waitFor(() => expect(popover()).not.toBeNull());
      expect(popover()?.textContent).not.toContain("Choose it for chat");
    });

    it("the control is not on screen: the centred coachmark names no control", async () => {
      setup(ready, hasModel, false, undefined);
      await waitFor(() => expect(popover()?.textContent).toContain("Choose it for chat"));
      expect(description()?.textContent).toBe(
        "Your model is ready. Almend never picks one for you, so set it as the default for New chats to answer chats with it.",
      );
      expect(bold()).toEqual([]);
    });
  });

  it("shows nothing until the tour is started, and no checklist", async () => {
    setup({ ...started, status: "new" }, none);
    await new Promise((r) => setTimeout(r, 150));
    expect(popover()).toBeNull();
    expect(screen.queryByTestId("tour-card")).toBeNull();
  });

  it("waits while an approval is open, and while a download runs", async () => {
    const { view, ui } = setup(started, none, true);
    await new Promise((r) => setTimeout(r, 150));
    expect(popover()).toBeNull();
    // The checklist shows progress instead of a coachmark during a download.
    view.rerender(ui({ ...none, downloading: true, downloadPercent: 40 }, false));
    await waitFor(() => expect(screen.getByTestId("tour-item-get-model").textContent).toContain("Downloading · 40%"));
    // Get a model is waiting, so the tour moves on to a step that needs no model.
    await waitFor(() => expect(popover()?.textContent).toContain("Chats and projects"));
  });

  it("saves what the app saw, and moves on by itself when the person has done the step", async () => {
    const { view, ui, saved } = setup(started, none);
    await waitFor(() => expect(popover()).not.toBeNull());
    view.rerender(ui({ ...none, hasModel: true }));
    await waitFor(() => expect(saved().done).toContain("get-model"));
    await waitFor(() => expect(popover()?.textContent).toContain("Choose it for chat"));
  });

  it("Skip stops the tour, keeps the checklist and says how to replay it", async () => {
    const { saved } = setup(started, none);
    await waitFor(() => expect(popover()).not.toBeNull());
    fireEvent.click(document.querySelector(".driver-popover-close-btn") as HTMLElement);
    await waitFor(() => expect(saved().status).toBe("stopped"));
    expect(await screen.findByText(/Replay it in Settings/)).toBeTruthy();
    expect(screen.getByTestId("tour-card")).toBeTruthy();
    await waitFor(() => expect(popover()).toBeNull());
  });

  it("a look step is done with Next, and an action step is only skipped", async () => {
    const { saved } = setup({ ...started, done: ["get-model", "choose-model", "first-message", "open-artifact"] }, {
      ...none,
      hasModel: true,
      chatModelSet: true,
      hasAnswer: true,
      hasArtifact: true,
      artifactOpened: true,
    });
    await waitFor(() => expect(popover()?.textContent).toContain("Chats and projects"));
    // The control isn't on this screen: the button takes the person there instead of moving on.
    const next = document.querySelector(".driver-popover-next-btn") as HTMLElement;
    expect(next.textContent).toBe("Show projects");
    await act(async () => fireEvent.click(next));
    expect(saved().done).not.toContain("projects");
  });
});
