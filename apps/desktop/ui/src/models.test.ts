import { describe, expect, it } from "vitest";
import type { ModelCatalog } from "./ipc/types";
import {
  chatModelNotFound,
  goneModelName,
  describeModel,
  modelName,
  providerName,
} from "./models";

const server = (id: string, name: string, models: string[]) => ({
  id,
  name,
  models: models.map((x) => ({ id: x, model_ref: `remote:${id}:${x}` })),
});
const catalog = (servers: ReturnType<typeof server>[], models: string[] = []) =>
  ({
    models: models.map((model_ref) => ({
      model_ref,
      available: true,
      capabilities: ["chat"],
      label: model_ref,
    })),
    providers: [],
    remote_servers: servers,
    local_models: [],
    settings: { slots: {} },
  }) as unknown as ModelCatalog;

describe("a model server's models are named by the server's name, not its id", () => {
  const c = catalog(
    [server("s-1f3a", "Home server", ["qwen3:8b"])],
    ["remote:s-1f3a:qwen3:8b"],
  );

  it("describeModel, providerName and modelName", () => {
    expect(describeModel("remote:s-1f3a:qwen3:8b", c)).toEqual({
      local: false,
      text: "Home server · qwen3:8b",
    });
    expect(providerName("remote:s-1f3a:qwen3:8b", c)).toBe("Home server");
    expect(modelName("remote:s-1f3a:qwen3:8b", c)).toBe(
      "qwen3:8b (Home server)",
    );
  });

  it("a server the catalog doesn't have (any more) is named by its id, as before", () => {
    const none = catalog([]);
    expect(providerName("remote:s-1f3a:qwen3:8b", none)).toBe("s-1f3a");
    expect(describeModel("remote:s-1f3a:qwen3:8b", null)?.text).toBe(
      "s-1f3a · qwen3:8b",
    );
  });
});

describe("chatModelNotFound for a model server's model", () => {
  it("is not said while the server lists no model (it hasn't answered, or can't)", () => {
    expect(
      chatModelNotFound(
        catalog([server("s1", "Home server", [])]),
        "remote:s1:qwen3:8b",
      ),
    ).toBe(false);
  });

  it("is said when the server is gone, or lists models and this isn't one of them", () => {
    expect(chatModelNotFound(catalog([]), "remote:s1:qwen3:8b")).toBe(true);
    expect(
      chatModelNotFound(
        catalog([server("s1", "Home server", ["llama3"])]),
        "remote:s1:qwen3:8b",
      ),
    ).toBe(true);
  });

  it("is not said for a model the catalog lists, or while the catalog is loading", () => {
    const c = catalog(
      [server("s1", "Home server", ["qwen3:8b"])],
      ["remote:s1:qwen3:8b"],
    );
    expect(chatModelNotFound(c, "remote:s1:qwen3:8b")).toBe(false);
    expect(chatModelNotFound(null, "remote:s1:qwen3:8b")).toBe(false);
  });
});

describe("goneModelName", () => {
  it("is the file name without folders and extension for a local model", () => {
    expect(
      goneModelName("local:/Users/me/models/Qwen3-8B-Q4_K_M.gguf", null),
    ).toBe("Qwen3-8B-Q4_K_M");
    expect(goneModelName("local:C:\\models\\phi-4.GGUF", null)).toBe("phi-4");
    expect(goneModelName("local:qwen3-8b-q4_k_m", null)).toBe(
      "qwen3-8b-q4_k_m",
    );
  });

  it("is the server's name and the model for a server's model", () => {
    const c = catalog([server("s1", "Home server", [])]);
    expect(goneModelName("remote:s1:qwen3:8b", c)).toBe(
      "Home server · qwen3:8b",
    );
  });
});
