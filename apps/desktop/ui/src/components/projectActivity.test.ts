import { describe, expect, it } from "vitest";
import type { Conversation, ProjectSummary } from "../ipc/types";
import { activityByProject, whenText } from "./projectActivity";

const DAY = 86_400_000;
const noon = new Date(2026, 5, 15, 12).getTime();
const project = (id: string, updated_at: number): ProjectSummary => ({
  id,
  name: id,
  instructions: "",
  created_at: 0,
  updated_at,
  chats: 0,
  files: 0,
});
const chat = (project_id: string | null, updated_at: number): Conversation => ({
  id: `${project_id}-${updated_at}`,
  title: "t",
  model: null,
  project_id,
  incognito: false,
  created_at: 0,
  updated_at,
});

describe("project activity", () => {
  it("is the newest of the project's own change and its chats'", () => {
    const a = project("a", 100);
    expect(activityByProject([a], [chat("a", 300), chat("a", 200), chat("b", 900), chat(null, 999)])).toEqual({ a: 300 });
    expect(activityByProject([a], [chat("a", 50)])).toEqual({ a: 100 });
    expect(activityByProject([a, project("b", 10)], [chat("a", 300), chat("b", 5), chat(null, 999)])).toEqual({
      a: 300,
      b: 10,
    });
  });

  it("says today, yesterday, days ago, then the date", () => {
    expect(whenText(noon - 3_600_000, noon)).toBe("today");
    expect(whenText(noon - DAY, noon)).toBe("yesterday");
    expect(whenText(noon - 3 * DAY, noon)).toBe("3 days ago");
    expect(whenText(noon - 6 * DAY, noon)).toBe("6 days ago");
    expect(whenText(noon - 7 * DAY, noon)).toBe(new Date(noon - 7 * DAY).toLocaleDateString(undefined, { day: "numeric", month: "short" }));
    // From another year the date carries it.
    expect(whenText(noon - 400 * DAY, noon)).toContain(String(new Date(noon - 400 * DAY).getFullYear()));
  });
});
