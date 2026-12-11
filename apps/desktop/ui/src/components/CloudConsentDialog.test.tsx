import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import { CloudConsentDialog } from "./CloudConsentDialog";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const catalog = (providers: { name: string; key: string; terms_url: string }[], remote: { name: string; cloud: boolean }[] = []) => ({
  providers: providers.map((p) => ({ id: p.name, ...p })),
  remote_servers: remote.map((r) => ({ id: r.name, base_url: "x", key: "none", models: [], ...r })),
});

function ui(
  setCloudConsent: (id: string, allowed: boolean) => Promise<unknown>,
  models: unknown = catalog([]),
  opened: string[] = [],
) {
  const log: string[] = [];
  render(
    <TooltipProvider>
      <ToastProvider>
        <CloudConsentDialog
          api={{ setCloudConsent, listModels: async () => models, openLink: async (u: string) => (opened.push(u), true) } as unknown as Api}
          serverId="gmail"
          service="Gmail"
          open
          onOpenChange={(o) => log.push(`open:${o}`)}
          onAnswered={(a) => log.push(`answered:${a}`)}
        />
      </ToastProvider>
    </TooltipProvider>,
  );
  return log;
}

describe("CloudConsentDialog (#478)", () => {
  it("asks plainly, and Allow saves for this service", async () => {
    const calls: [string, boolean][] = [];
    const log = ui(async (id, a) => void calls.push([id, a]));
    expect(await screen.findByText("Can Gmail's content go to your cloud chat model?")).toBeTruthy();
    expect(screen.getByText(/under its own terms/)).toBeTruthy();
    expect(screen.getByText(/kept 30 days/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Allow for cloud models" }));
    await waitFor(() => expect(calls).toEqual([["gmail", true]]));
    await waitFor(() => expect(log).toContain("answered:true"));
  });

  it("Not now saves a no, so it isn't asked again", async () => {
    const calls: [string, boolean][] = [];
    const log = ui(async (id, a) => void calls.push([id, a]));
    fireEvent.click(await screen.findByRole("button", { name: "Not now" }));
    await waitFor(() => expect(calls).toEqual([["gmail", false]]));
    await waitFor(() => expect(log).toContain("answered:false"));
  });

  it("a failed save says so and stays open, allowing nothing", async () => {
    const log = ui(async () => {
      throw { code: "storage", message: "disk full" };
    });
    fireEvent.click(await screen.findByRole("button", { name: "Allow for cloud models" }));
    expect(await screen.findByText(/Couldn't save your answer\. Try again\./)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Not now" })).toBeTruthy();
    expect(log.some((l) => l.startsWith("answered"))).toBe(false);
  });

  it("Escape means Not now", async () => {
    const calls: [string, boolean][] = [];
    ui(async (id, a) => void calls.push([id, a]));
    fireEvent.keyDown(await screen.findByRole("dialog"), { key: "Escape" });
    await waitFor(() => expect(calls).toEqual([["gmail", false]]));
  });

  it("names the cloud providers it would go to, with a link to each one's terms", async () => {
    const opened: string[] = [];
    ui(
      async () => undefined,
      catalog(
        [
          { name: "Anthropic", key: "saved", terms_url: "https://example.test/anthropic-terms" },
          { name: "OpenAI", key: "none", terms_url: "https://example.test/openai-terms" },
        ],
        [
          { name: "Hosted Llama", cloud: true },
          { name: "My Ollama", cloud: false },
        ],
      ),
      opened,
    );
    const list = await screen.findByTestId("cloud-providers");
    await waitFor(() => expect(list.textContent).toContain("Anthropic"));
    expect(list.textContent).toContain("Hosted Llama");
    expect(list.textContent).not.toContain("OpenAI");
    expect(list.textContent).not.toContain("My Ollama");
    fireEvent.click(screen.getByRole("button", { name: "Anthropic's terms (opens in your browser)" }));
    expect(opened).toEqual(["https://example.test/anthropic-terms"]);
  });

  it("with no cloud model set up, says it applies to any cloud model chosen later", async () => {
    ui(async () => undefined);
    expect((await screen.findByTestId("cloud-providers")).textContent).toContain("any cloud model you choose later");
  });
});
