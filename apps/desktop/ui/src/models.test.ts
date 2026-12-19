import { describe, expect, it } from "vitest";
import { artifactNotice } from "./components/ArtifactPane";
import type { ModelCatalog } from "./ipc/types";
import { chatModelFor } from "./models";

// The artifact notice (#1212): the model the visible chat answers with decides it, not the Chat slot.
const catalog = (slot: string | null): ModelCatalog =>
  ({
    chat_model: slot,
    settings: { slots: slot === null ? {} : { chat: slot } },
    models: [{ model_ref: "local:gpt-oss" }, { model_ref: "local:plain" }],
    tool_models: ["local:gpt-oss"],
  }) as unknown as ModelCatalog;

const notice = (c: ModelCatalog, chat: Parameters<typeof chatModelFor>[1]) =>
  artifactNotice(c, chatModelFor(c, chat));
const open = (conversationModel: string | null) => ({
  conversationId: 7,
  pendingModel: null,
  conversationModel,
});

describe("the model a chat answers with", () => {
  it("is the chat's own, then a pending pick for a new chat, then the Chat slot's", () => {
    const c = catalog("local:plain");
    expect(chatModelFor(c, open("local:gpt-oss"))).toBe("local:gpt-oss");
    expect(chatModelFor(c, open(null))).toBe("local:plain");
    expect(
      chatModelFor(c, {
        conversationId: null,
        pendingModel: "local:gpt-oss",
        conversationModel: undefined,
      }),
    ).toBe("local:gpt-oss");
    expect(
      chatModelFor(c, {
        conversationId: null,
        pendingModel: null,
        conversationModel: undefined,
      }),
    ).toBe("local:plain");
    expect(chatModelFor(catalog(null), open(null))).toBeNull();
  });
});

describe("the notice for a chat whose model differs from the Chat slot", () => {
  it("shows no notice for a tool-capable chat model when the slot is empty or tool-less", () => {
    expect(notice(catalog(null), open("local:gpt-oss"))).toBeNull();
    expect(notice(catalog("local:plain"), open("local:gpt-oss"))).toBeNull();
    expect(
      notice(catalog("local:plain"), {
        conversationId: null,
        pendingModel: "local:gpt-oss",
        conversationModel: undefined,
      }),
    ).toBeNull();
  });
  it("shows the notice for a chat model without tool calls even when the slot has them", () => {
    expect(
      notice(catalog("local:gpt-oss"), open("local:plain")),
    ).not.toBeNull();
  });
});
