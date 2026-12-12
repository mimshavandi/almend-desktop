import { describe, expect, it } from "vitest";
import type { LocalModelRow, ModelCatalog, StoredMessage } from "../ipc/types";
import { downloadFacts, hasAnswer, hasChatModel } from "./facts";

const row = (state: LocalModelRow["state"], capabilities: LocalModelRow["capabilities"] = ["chat"]) =>
  ({ id: "m", state, capabilities }) as unknown as LocalModelRow;
const catalog = (rows: LocalModelRow[], key: "saved" | "none" = "none") =>
  ({ local_models: rows, providers: [{ id: "openai", name: "OpenAI", key }] }) as unknown as ModelCatalog;

describe("what the tour reads from the app", () => {
  it("a chat model is a ready local one or a saved provider key", () => {
    expect(hasChatModel(null)).toBe(false);
    expect(hasChatModel(catalog([row({ state: "not_downloaded" })]))).toBe(false);
    expect(hasChatModel(catalog([row({ state: "ready" })]))).toBe(true);
    // A ready embedding model can't answer chats.
    expect(hasChatModel(catalog([row({ state: "ready" }, ["embed"] as never)]))).toBe(false);
    expect(hasChatModel(catalog([], "saved"))).toBe(true);
  });

  it("a download is running while queued, downloading or verifying, with its percent", () => {
    expect(downloadFacts(catalog([row({ state: "ready" })]))).toEqual({ downloading: false, downloadPercent: null });
    expect(downloadFacts(catalog([row({ state: "queued", resuming: false })]))).toEqual({
      downloading: true,
      downloadPercent: null,
    });
    expect(
      downloadFacts(catalog([row({ state: "downloading", done: 25, total: 100, bytes_per_sec: 1 })])),
    ).toEqual({ downloading: true, downloadPercent: 25 });
    expect(downloadFacts(catalog([row({ state: "verifying", total: 100 })])).downloading).toBe(true);
    // A paused download isn't running: the person paused it.
    expect(downloadFacts(catalog([row({ state: "paused", done: 1, total: 2 })])).downloading).toBe(false);
  });

  it("an answer counts once it finished, not while it streams or failed", () => {
    const m = (role: string, status: string) => ({ role, status }) as unknown as StoredMessage;
    expect(hasAnswer([m("user", "complete")])).toBe(false);
    expect(hasAnswer([m("assistant", "streaming")])).toBe(false);
    expect(hasAnswer([m("assistant", "error")])).toBe(false);
    expect(hasAnswer([m("user", "complete"), m("assistant", "complete")])).toBe(true);
  });
});
