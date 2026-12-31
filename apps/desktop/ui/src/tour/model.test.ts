import { describe, expect, it } from "vitest";
import type { TourState } from "../ipc/types";
import { ITEMS, checklist, current, derivedDone, essentialsDone, itemsFor, withDerived, type Facts } from "./model";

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
const fresh: TourState = { status: "started", done: [], hidden: false, collapsed: false };
const kinds = (t: TourState, f: Facts) => Object.fromEntries(checklist(t, f).map((i) => [i.id, i.state.kind]));

describe("the tour checklist", () => {
  it("starts with Get a model next and what needs a model later", () => {
    const k = kinds(fresh, none);
    expect(k["get-model"]).toBe("next");
    expect(k["choose-model"]).toBe("later");
    expect(k["first-message"]).toBe("later");
    expect(k["open-artifact"]).toBe("later");
    expect(k["approval"]).toBe("later");
    // The look steps need nothing, so they are open but only one is "next".
    expect(k["projects"]).toBe("todo");
    expect(checklist(fresh, none).filter((i) => i.state.kind === "next")).toHaveLength(1);
  });

  it("during a download the tour moves on to what needs no model, and shows the progress", () => {
    const f = { ...none, downloading: true, downloadPercent: 42.4 };
    const items = checklist(fresh, f);
    expect(items[0]).toEqual({ id: "get-model", state: { kind: "waiting", percent: 42 } });
    expect(current(items)).toBe("projects");
    expect(items.find((i) => i.id === "choose-model")?.state).toEqual({ kind: "later", reason: "needsModel" });
    expect(checklist(fresh, { ...f, downloadPercent: null })[0]?.state).toEqual({ kind: "waiting", percent: null });
  });

  it("a ready model makes Choose it for chat next; the app decides done, not clicks", () => {
    const f = { ...none, hasModel: true };
    expect(current(checklist(fresh, f))).toBe("choose-model");
    const chosen = { ...f, chatModelSet: true };
    expect(kinds(fresh, chosen)["choose-model"]).toBe("done");
    expect(current(checklist(fresh, chosen))).toBe("first-message");
    const sent = { ...chosen, hasAnswer: true, hasArtifact: true };
    expect(current(checklist(fresh, sent))).toBe("open-artifact");
    expect(kinds(fresh, { ...sent, artifactOpened: true })["open-artifact"]).toBe("done");
  });

  it("counts only the four essentials", () => {
    const items = checklist({ ...fresh, done: ["projects", "tools", "memory"] }, { ...none, hasModel: true, chatModelSet: true });
    expect(essentialsDone(items)).toEqual({ done: 2, of: 4 });
  });

  it("leaves out a feature this build lacks, and never lists it as Later", () => {
    const ids = (f: Facts) => checklist(fresh, f).map((i) => i.id);
    expect(ids(none)).toContain("dictate");
    expect(ids({ ...none, hasDictation: false })).not.toContain("dictate");
    expect(itemsFor({ ...none, hasDictation: false })).toHaveLength(ITEMS.length - 1);
    expect(ids(none)).toContain("node");
    expect(ids({ ...none, hasNode: false })).not.toContain("node");
  });

  it("an answer is kept: what was done stays done, whatever the facts say now", () => {
    const k = kinds({ ...fresh, done: ["get-model", "first-message"] }, none);
    expect(k["get-model"]).toBe("done");
    expect(k["first-message"]).toBe("done");
  });

  it("saves what the app saw once, and nothing when there is nothing new", () => {
    expect(derivedDone({ ...none, hasModel: true, chatModelSet: true })).toEqual(["get-model", "choose-model"]);
    const saved = withDerived(fresh, { ...none, hasModel: true });
    expect(saved.done).toEqual(["get-model"]);
    expect(withDerived(saved, { ...none, hasModel: true })).toBe(saved);
  });

  it("has the same items as the saved list in the backend", () => {
    expect([...ITEMS]).toEqual([
      "get-model", "choose-model", "first-message", "open-artifact", "projects", "tools",
      "approval", "memory", "skills", "dictate", "node",
    ]);
  });
});
