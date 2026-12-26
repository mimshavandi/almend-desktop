import { describe, expect, it } from "vitest";
import type { ModelCatalog } from "../ipc/types";
import { pickerGroups } from "./ChatModelPicker";

function catalog(provider: { models_error: string | null; models_listing: boolean }): ModelCatalog {
  return {
    models: [{ model_ref: "byok:openai:gpt-5.2", label: "OpenAI · gpt-5.2", source: "byok", capabilities: ["chat"], available: true, note: null }],
    local_models: [],
    providers: [{ id: "openai", name: "OpenAI", key: "saved", ...provider }],
    remote_servers: [],
    settings: {},
  } as unknown as ModelCatalog;
}

const option = (c: ModelCatalog, ref: string) =>
  pickerGroups(c, null, ref)
    .flatMap((g) => g.options)
    .find((o) => o.ref === ref);

describe("a chat's provider model missing from the provider's list", () => {
  it("stays in view, can't be picked, and says why", () => {
    const gone = option(catalog({ models_error: null, models_listing: false }), "byok:openai:gpt-5");
    expect(gone).toMatchObject({ available: false, offNote: "No longer offered by OpenAI" });
    expect(option(catalog({ models_error: null, models_listing: true }), "byok:openai:gpt-5")?.offNote).toBe(
      "Still listing OpenAI's models",
    );
    expect(option(catalog({ models_error: "Couldn't list OpenAI's models: offline", models_listing: false }), "byok:openai:gpt-5")?.offNote).toBe(
      "Couldn't list OpenAI's models: offline",
    );
  });

  it("adds nothing for a model that's listed", () => {
    const groups = pickerGroups(catalog({ models_error: null, models_listing: false }), null, "byok:openai:gpt-5.2");
    expect(groups.flatMap((g) => g.options).map((o) => o.ref)).toEqual(["byok:openai:gpt-5.2"]);
  });
});
