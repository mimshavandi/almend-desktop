import { describe, expect, it, vi } from "vitest";

const invoke = vi.fn(async () => ({}));
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));

const { api, MAX_PASTE_BYTES } = await import("./commands");

describe("addPastedFiles (#2053)", () => {
  it("refuses a paste over the cap before reading any file", async () => {
    const read = vi.fn(async () => new ArrayBuffer(0));
    const big = { name: "image.png", size: MAX_PASTE_BYTES + 1, arrayBuffer: read } as unknown as File;
    await expect(api.addPastedFiles([big], null, null, null)).rejects.toThrow("too large to paste");
    expect(read).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalled();
  });

  it("sends the files' bytes with their names and sizes", async () => {
    const f = new File([new Uint8Array([1, 2, 3])], "a.csv");
    await api.addPastedFiles([f], null, null, null);
    const [cmd, body, opts] = invoke.mock.calls[0] as unknown as [string, Uint8Array, { headers: Record<string, string> }];
    expect(cmd).toBe("add_pasted_files");
    expect(Array.from(body)).toEqual([1, 2, 3]);
    const about = JSON.parse(new TextDecoder().decode(Uint8Array.from(atob(opts.headers["x-almend-paste"] ?? ""), (c) => c.charCodeAt(0))));
    expect(about.files).toEqual([{ name: "a.csv", size: 3 }]);
  });
});
