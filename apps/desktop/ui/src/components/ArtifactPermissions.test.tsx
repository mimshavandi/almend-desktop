import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useRef, useState } from "react";
import { createPortal } from "react-dom";
import { afterEach, describe, expect, it } from "vitest";
import type { ArtifactCapability, ArtifactGrant, ArtifactPermissionsView } from "../ipc/types";
import type { PermissionSummary } from "./ArtifactMenu";
import { ArtifactPermissions, formatBytes, summarise, type ArtifactPermissionsProps } from "./ArtifactPermissions";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

function fake(opts: { incognito?: boolean; used?: number; grants?: ArtifactGrant[]; failSave?: boolean; sites?: string[]; blocked?: string[] } = {}) {
  const calls: string[] = [];
  let grants = opts.grants ?? [];
  let used = opts.used ?? 0;
  let sites = (opts.sites ?? []).map((host) => ({ host, added_at: "2026-12-20T10:00:00Z" }));
  const api: ArtifactPermissionsProps["api"] = {
    artifactPermissions: async (): Promise<ArtifactPermissionsView> => {
      calls.push("read");
      return {
        grants,
        storage_used: used,
        storage_max: 5 * 1024 * 1024,
        incognito: opts.incognito ?? false,
        model: "byok:acme:big",
        model_calls: 12,
        model_tokens: 3400,
        model_max_calls: 50,
        model_max_tokens: 50_000,
      };
    },
    artifactSetGrant: async (_c, _a, capability: ArtifactCapability, allowed: boolean) => {
      calls.push(`${capability}=${allowed}`);
      if (opts.failSave) throw { code: "storage", message: "Could not read or write local data." };
      const g = { capability, allowed, paused: false, decided_at: "2026-12-02T10:00:00Z" };
      grants = [g];
      return g;
    },
    artifactResolvePaused: async (_c, _a, seen: number, keep: boolean) => {
      calls.push(`resolve v${seen} keep=${keep}`);
      const was = grants.filter((g) => g.paused).map((g) => g.capability);
      grants = grants.map((g) => (g.paused ? { ...g, paused: false, allowed: keep } : g));
      return was;
    },
    artifactSites: async () => sites,
    artifactAddSite: async (_c, _a, site: string, understood: boolean) => {
      calls.push(`add ${site} understood=${understood}`);
      if (site === "bad") throw { code: "invalid_input", message: "That isn't a site name." };
      const s = { host: site, added_at: "2026-12-23T10:00:00Z" };
      sites = [...sites, s];
      return s;
    },
    artifactRemoveSite: async (_c, _a, host: string) => {
      calls.push(`remove ${host}`);
      sites = sites.filter((s) => s.host !== host);
      return true;
    },
    artifactBlockedSites: async () => opts.blocked ?? [],
    artifactClearStorage: async () => {
      calls.push("clear");
      used = 0;
      return 1;
    },
  };
  return { api, calls };
}

/** The red button of the second step stays disabled for a moment (the key guard): wait, then press. */
async function allowSite(host: string) {
  const b = await screen.findByRole("button", { name: `Allow ${host}` });
  await waitFor(() => expect((b as HTMLButtonElement).disabled).toBe(false));
  fireEvent.click(b);
}

type Props = Omit<ArtifactPermissionsProps, "openRequest" | "menuTrigger" | "onSummary">;

/** Stands in for the pane: a "Permissions…" button where the "…" menu's entry would be. */
function WithMenu({ barSlot, summaries, ...props }: Props & { barSlot: HTMLElement; summaries: (PermissionSummary | null)[] }) {
  const [request, setRequest] = useState(0);
  const trigger = useRef<HTMLButtonElement>(null);
  return (
    <>
      {createPortal(
        <button ref={trigger} type="button" data-testid="artifact-permissions-open" onClick={() => setRequest((r) => r + 1)}>
          Permissions…
        </button>,
        barSlot,
      )}
      <ArtifactPermissions {...props} openRequest={request} menuTrigger={trigger} onSummary={(x) => summaries.push(x)} />
    </>
  );
}

function setup(api: ArtifactPermissionsProps["api"], over: Partial<Props> = {}) {
  const summaries: (PermissionSummary | null)[] = [];
  const barSlot = document.createElement("div");
  const noticeSlot = document.createElement("div");
  document.body.append(barSlot, noticeSlot);
  const events: string[] = [];
  const props: Props = {
    api,
    conversationId: "c1",
    artifactId: "a1",
    title: "Habit tracker",
    asks: ["storage"],
    version: 2,
    newest: true,
    noticeSlot,
    notNow: false,
    onNotNow: () => events.push("not now"),
    modelLine: (ref) => (ref === null ? null : { name: "Acme · big", provider: "Acme" }),
    onReload: () => events.push("reload"),
    onAnswered: () => {},
    onAnswerable: () => {},
    ...over,
  };
  const r = render(
    <TooltipProvider>
      <ToastProvider>
        <WithMenu {...props} barSlot={barSlot} summaries={summaries} />
      </ToastProvider>
    </TooltipProvider>,
  );
  return { barSlot, noticeSlot, events, summaries, rerender: r.rerender };
}

describe("ArtifactPermissions", () => {
  it("asks for the file items in plain words, each on its own line", async () => {
    const { api } = fake();
    const { noticeSlot } = setup(api, { asks: ["files.open", "files.save"] });
    const region = await within(noticeSlot).findByRole("region", { name: "What this artifact asks for" });
    expect(within(region).getByText(/Open a file you pick\./)).toBeTruthy();
    expect(within(region).getByText(/Save a file where you choose\./)).toBeTruthy();
    expect(within(region).getByRole("button", { name: "Allow: Open files" })).toBeTruthy();
    expect(within(region).getByRole("button", { name: "Don't allow: Save files" })).toBeTruthy();
  });

  it("asks to keep what a model's version paused, and Keep restores exactly that", async () => {
    const paused: ArtifactGrant = { capability: "model", allowed: true, paused: true, decided_at: "2026-12-02T10:00:00Z" };
    const kept: ArtifactGrant = { capability: "storage", allowed: true, paused: false, decided_at: "2026-12-02T10:00:00Z" };
    const { api, calls } = fake({ grants: [kept, paused] });
    const { noticeSlot, events } = setup(api, { asks: ["storage", "model"] });
    const region = await within(noticeSlot).findByRole("region", { name: "This artifact changed" });
    expect(within(region).getByText("This artifact changed. Keep its permissions?")).toBeTruthy();
    expect(within(region).getByText(/Ask your model questions/)).toBeTruthy();
    expect(within(region).queryByText(/Remember things/)).toBeNull();
    fireEvent.click(within(region).getByRole("button", { name: "Keep" }));
    await waitFor(() => expect(calls).toContain("resolve v2 keep=true"));
    await waitFor(() => expect(events).toContain("reload"));
    await waitFor(() => expect(within(noticeSlot).queryByRole("region")).toBeNull());
  });

  it("reads the grants again when the shown version changes, so a pause shows without reopening", async () => {
    const { api, calls } = fake();
    const s = setup(api, { version: 1 });
    await waitFor(() => expect(calls.filter((c) => c === "read")).toHaveLength(1));
    s.rerender(
      <TooltipProvider>
        <ToastProvider>
          <ArtifactPermissions
            api={api}
            conversationId="c1"
            artifactId="a1"
            title="Habit tracker"
            asks={["storage"]}
            version={2}
            newest
            noticeSlot={s.noticeSlot}
            openRequest={0}
            menuTrigger={{ current: null }}
            onSummary={() => {}}
            notNow={false}
            onNotNow={() => {}}
            modelLine={() => null}
            onReload={() => {}}
            onAnswered={() => {}}
            onAnswerable={() => {}}
          />
        </ToastProvider>
      </TooltipProvider>,
    );
    await waitFor(() => expect(calls.filter((c) => c === "read")).toHaveLength(2));
  });

  it("says a notice is answerable only while one is on screen", async () => {
    const seen: boolean[] = [];
    const onAnswerable = (open: boolean) => seen.push(open);
    // The ask is on screen.
    const first = setup(fake().api, { onAnswerable });
    await within(first.noticeSlot).findByRole("region", { name: "What this artifact asks for" });
    expect(seen.at(-1)).toBe(true);
    cleanup();
    // After "Not now" the notice is folded: nothing to answer, so held calls are let go.
    seen.length = 0;
    const folded = setup(fake().api, { onAnswerable, notNow: true });
    await within(folded.noticeSlot).findByTestId("artifact-permissions-folded");
    expect(seen.at(-1)).toBe(false);
    cleanup();
    // An older version with a paused answer shows only "open the newest": nothing to answer.
    seen.length = 0;
    const paused: ArtifactGrant = { capability: "model", allowed: true, paused: true, decided_at: "2026-12-02T10:00:00Z" };
    const older = setup(fake({ grants: [paused] }).api, { asks: ["model"], newest: false, onAnswerable });
    await within(older.noticeSlot).findByRole("region", { name: "Permissions are paused" });
    expect(seen.at(-1)).toBe(false);
    expect(seen).not.toContain(true);
    cleanup();
    // The newest version asks to keep: answerable.
    seen.length = 0;
    const newest = setup(fake({ grants: [paused] }).api, { asks: ["model"], newest: true, onAnswerable });
    await within(newest.noticeSlot).findByRole("region", { name: "This artifact changed" });
    expect(seen.at(-1)).toBe(true);
  });

  it("offers no Keep on a version that isn't the newest", async () => {
    const paused: ArtifactGrant = { capability: "model", allowed: true, paused: true, decided_at: "2026-12-02T10:00:00Z" };
    const { api } = fake({ grants: [paused] });
    const { noticeSlot } = setup(api, { asks: ["model"], newest: false });
    await waitFor(() => expect(within(noticeSlot).queryByRole("region", { name: "This artifact changed" })).toBeNull());
    expect(within(noticeSlot).queryByRole("button", { name: "Keep" })).toBeNull();
    // It says where to do it instead, and the dialog's row says the same.
    const note = await within(noticeSlot).findByRole("region", { name: "Permissions are paused" });
    expect(within(note).getByText("Permissions are paused. Open the newest version to keep or turn them off.")).toBeTruthy();
    expect(within(note).queryByRole("button")).toBeNull();
    fireEvent.click(await screen.findByTestId("artifact-permissions-open"));
    expect(await screen.findByText("Paused. Open the newest version to keep or turn them off.")).toBeTruthy();
    expect(screen.queryByText("Paused until you keep its permissions.")).toBeNull();
  });

  it("Turn them off turns the paused ones off", async () => {
    const paused: ArtifactGrant = { capability: "model", allowed: true, paused: true, decided_at: "2026-12-02T10:00:00Z" };
    const { api, calls } = fake({ grants: [paused] });
    const { noticeSlot } = setup(api, { asks: ["model"] });
    const region = await within(noticeSlot).findByRole("region", { name: "This artifact changed" });
    fireEvent.click(within(region).getByRole("button", { name: "Turn them off" }));
    await waitFor(() => expect(calls).toContain("resolve v2 keep=false"));
  });

  it("asks in the pane, and Allow saves the answer and shows the artifact again", async () => {
    const { api, calls } = fake();
    const { noticeSlot, barSlot, events } = setup(api);
    const ask = await waitFor(() => within(noticeSlot).getByRole("region", { name: "What this artifact asks for" }));
    expect(ask.textContent).toContain("This artifact asks to:");
    expect(ask.textContent).toContain("Remember things on this computer");
    expect(ask.textContent).toContain("Up to 5 MB, only for this artifact.");
    // Nothing is allowed by default, and there's no "Allow all".
    expect(calls).toEqual(["read"]);
    expect(within(ask).queryByText(/allow all/i)).toBeNull();
    expect(within(barSlot).getByRole("button", { name: "Permissions…" })).toBeTruthy();

    fireEvent.click(within(ask).getByRole("button", { name: "Allow: Remember things" }));
    await waitFor(() => expect(events).toEqual(["reload"]));
    expect(calls).toContain("storage=true");
    await waitFor(() => expect(within(noticeSlot).queryByRole("region")).toBeNull());
    expect(await screen.findByText("Allowed for this artifact.")).toBeTruthy();
    expect(screen.getByText("Allowed: Remember things")).toBeTruthy();
  });

  it("Don't allow saves no and doesn't reload; Not now folds the notice", async () => {
    const { api, calls } = fake();
    const { noticeSlot, events } = setup(api);
    fireEvent.click(await waitFor(() => within(noticeSlot).getByRole("button", { name: "Not now" })));
    expect(events).toEqual(["not now"]);
    fireEvent.click(within(noticeSlot).getByRole("button", { name: "Don't allow: Remember things" }));
    await waitFor(() => expect(calls).toContain("storage=false"));
    await waitFor(() => expect(within(noticeSlot).queryByRole("region")).toBeNull());
    expect(events).toEqual(["not now"]);
  });

  it("folded after Not now: one line, and Permissions… opens the dialog", async () => {
    const { api } = fake();
    const { noticeSlot } = setup(api, { notNow: true });
    const fold = await waitFor(() => within(noticeSlot).getByTestId("artifact-permissions-folded"));
    expect(fold.textContent).toContain("This artifact can't remember things.");
    fireEvent.click(within(fold).getByRole("button", { name: "Permissions…" }));
    const d = await screen.findByRole("dialog", { name: "Permissions for “Habit tracker”" });
    expect(within(d).getByText("Not allowed.")).toBeTruthy();
  });

  it("a failed save says nothing was allowed and keeps the buttons", async () => {
    const { api } = fake({ failSave: true });
    const { noticeSlot, events } = setup(api);
    fireEvent.click(await waitFor(() => within(noticeSlot).getByRole("button", { name: "Allow: Remember things" })));
    expect(await within(noticeSlot).findByText("Couldn't save your answer. Nothing was allowed.")).toBeTruthy();
    expect(within(noticeSlot).getByRole("button", { name: "Allow: Remember things" })).toBeTruthy();
    expect(events).toEqual([]);
  });

  it("shows nothing in an incognito chat, or for a version that asks for nothing", async () => {
    const incognito = fake({ incognito: true });
    const a = setup(incognito.api);
    await waitFor(() => expect(incognito.calls).toEqual(["read"]));
    expect(a.noticeSlot.childElementCount).toBe(0);
    expect(a.summaries.at(-1) ?? null).toBeNull();
    cleanup();
    const none = fake();
    const b = setup(none.api, { asks: [] });
    await act(async () => {});
    expect(none.calls).toEqual([]);
    expect(b.summaries.at(-1) ?? null).toBeNull();
  });

  it("tells the menu what is waiting, then what is allowed", async () => {
    const { api } = fake();
    const { noticeSlot, summaries } = setup(api);
    await waitFor(() => expect(summaries.at(-1)).toEqual({ waiting: 1, allowed: [] }));
    fireEvent.click(await waitFor(() => within(noticeSlot).getByRole("button", { name: "Allow: Remember things" })));
    await waitFor(() => expect(summaries.at(-1)).toEqual({ waiting: 0, allowed: ["Storage"] }));
  });

  it("counts paused grants as waiting only on the newest version", () => {
    const view = (grants: ArtifactGrant[]): ArtifactPermissionsView => ({
      grants,
      storage_used: 0,
      storage_max: 1,
      incognito: false,
      model: null,
      model_calls: 0,
      model_tokens: 0,
      model_max_calls: 1,
      model_max_tokens: 1,
    });
    const paused: ArtifactGrant = { capability: "model", allowed: true, paused: true, decided_at: "x" };
    const kept: ArtifactGrant = { capability: "storage", allowed: true, paused: false, decided_at: "x" };
    expect(summarise(view([kept, paused]), ["storage", "model", "files.open"], true)).toEqual({ waiting: 2, allowed: ["Storage"] });
    expect(summarise(view([kept, paused]), ["storage", "model"], false)).toEqual({ waiting: 0, allowed: ["Storage"] });
  });

  it("Turn off takes effect at once, with Undo", async () => {
    const { api, calls } = fake({ grants: [{ capability: "storage", allowed: true, paused: false, decided_at: "x" }], used: 1_258_291 });
    const { barSlot, noticeSlot, events } = setup(api);
    fireEvent.click(await waitFor(() => within(barSlot).getByRole("button", { name: "Permissions…" })));
    expect(noticeSlot.childElementCount).toBe(0);
    const d = await screen.findByRole("dialog");
    expect(within(d).getByText("1.2 MB of 5 MB on this computer.")).toBeTruthy();
    fireEvent.click(within(d).getByRole("button", { name: "Turn off" }));
    await waitFor(() => expect(events).toEqual(["reload"]));
    expect(calls).toContain("storage=false");
    expect(await screen.findByText("Turned off “Remember things” for this artifact.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(events).toEqual(["reload", "reload"]));
    expect(calls.filter((c) => c === "storage=true")).toHaveLength(1);
  });

  it("a Permissions… opened before doesn't open by itself on another artifact", async () => {
    const { api } = fake({ grants: [{ capability: "storage", allowed: true, paused: false, decided_at: "x" }] });
    const barSlot = document.createElement("div");
    const noticeSlot = document.createElement("div");
    document.body.append(barSlot, noticeSlot);
    // As in the pane: the request counter outlives the dialog, which is keyed by artifact.
    function Pane() {
      const [request, setRequest] = useState(0);
      const [artifact, setArtifact] = useState("a1");
      const trigger = useRef<HTMLButtonElement>(null);
      return (
        <>
          <button ref={trigger} type="button" onClick={() => setRequest((r) => r + 1)}>
            Open permissions
          </button>
          <button type="button" onClick={() => setArtifact("a2")}>
            Other artifact
          </button>
          <ArtifactPermissions
            key={artifact}
            api={api}
            conversationId="c1"
            artifactId={artifact}
            title="Habit tracker"
            asks={["storage"]}
            version={2}
            newest
            noticeSlot={noticeSlot}
            notNow={false}
            onNotNow={() => {}}
            modelLine={() => null}
            onReload={() => {}}
            openRequest={request}
            menuTrigger={trigger}
            onSummary={() => {}}
            onAnswered={() => {}}
            onAnswerable={() => {}}
          />
        </>
      );
    }
    render(
      <TooltipProvider>
        <ToastProvider>
          <Pane />
        </ToastProvider>
      </TooltipProvider>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Open permissions" }));
    const d = await screen.findByRole("dialog");
    fireEvent.click(within(d).getAllByRole("button", { name: "Close" }).at(-1)!);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Other artifact" }));
    // Give a wrongly opened dialog the time to show.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 50));
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    // A new request still opens it there.
    fireEvent.click(screen.getByRole("button", { name: "Open permissions" }));
    expect(await screen.findByRole("dialog")).toBeTruthy();
  });

  it("Clear storage asks first, focused on Keep", async () => {
    const { api, calls } = fake({ grants: [{ capability: "storage", allowed: true, paused: false, decided_at: "x" }], used: 1_258_291 });
    const { barSlot, events } = setup(api);
    fireEvent.click(await waitFor(() => within(barSlot).getByRole("button", { name: "Permissions…" })));
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Clear storage" }));
    const confirm = await screen.findByRole("alertdialog", { name: "Clear what this artifact stored?" });
    expect(confirm.textContent).toContain("1.2 MB. This can't be undone.");
    await waitFor(() => expect(document.activeElement?.textContent).toBe("Keep"));
    expect(calls).not.toContain("clear");
    const clear = within(confirm).getByRole("button", { name: "Clear" });
    await waitFor(() => expect((clear as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(clear);
    await waitFor(() => expect(calls).toContain("clear"));
    await waitFor(() => expect(events).toEqual(["reload"]));
  });

  it("asks for the model in the design's words, naming where a cloud model's text goes", async () => {
    const { api, calls } = fake();
    const { noticeSlot, events } = setup(api, { asks: ["model"] });
    const ask = await waitFor(() => within(noticeSlot).getByRole("group"));
    expect(ask.textContent).toContain("Ask your model questions: Acme · big, up to 50 calls or 50,000 tokens a day.");
    expect(ask.textContent).toContain("The text it sends goes to Acme.");
    fireEvent.click(within(noticeSlot).getByRole("button", { name: "Allow: Ask your model" }));
    await waitFor(() => expect(calls).toContain("model=true"));
    await waitFor(() => expect(events).toEqual(["reload"]));
  });

  it("a local model's line has no provider sentence", async () => {
    const { api } = fake();
    const { noticeSlot } = setup(api, { asks: ["model"], modelLine: () => ({ name: "On this device · Qwen3 8B", provider: null }) });
    const ask = await waitFor(() => within(noticeSlot).getByRole("group"));
    expect(ask.textContent).toContain("Ask your model questions: On this device · Qwen3 8B, up to 50 calls");
    expect(ask.textContent).not.toContain("goes to");
  });

  it("shows today's use of the model in Permissions…, with Turn off and no Clear storage", async () => {
    const { api } = fake({ grants: [{ capability: "model", allowed: true, paused: false, decided_at: "x" }] });
    const { barSlot } = setup(api, { asks: ["model"] });
    fireEvent.click(await waitFor(() => within(barSlot).getByRole("button", { name: "Permissions…" })));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("Today: 12 calls · about 3,400 tokens of 50,000.")).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Turn off" })).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: "Clear storage" })).toBeNull();
  });

  it("says storage is full", async () => {
    const { api } = fake({ grants: [{ capability: "storage", allowed: true, paused: false, decided_at: "x" }], used: 5 * 1024 * 1024 });
    const { barSlot } = setup(api);
    fireEvent.click(await waitFor(() => within(barSlot).getByRole("button", { name: "Permissions…" })));
    expect(within(await screen.findByRole("dialog")).getByText("Full: 5 MB of 5 MB.")).toBeTruthy();
  });
});

describe("ArtifactPermissions sites", () => {
  const on: ArtifactGrant = { capability: "network", allowed: true, paused: false, decided_at: "2026-12-20T10:00:00Z" };

  it("asks for sites in plain words, with no site until the person adds one", async () => {
    const { api } = fake();
    const { noticeSlot } = setup(api, { asks: ["network"] });
    const region = await within(noticeSlot).findByRole("region", { name: "What this artifact asks for" });
    expect(within(region).getByText(/Send and receive data with sites you choose\./)).toBeTruthy();
    expect(within(region).getByRole("button", { name: "Allow: Reach sites" })).toBeTruthy();
  });

  it("adds a site only after the second step, which starts on Keep it off", async () => {
    const { api, calls } = fake({ grants: [on] });
    const { barSlot, events } = setup(api, { asks: ["network"] });
    fireEvent.click(await within(barSlot).findByTestId("artifact-permissions-open"));
    const dialog = await screen.findByTestId("artifact-permissions-dialog");
    expect(within(dialog).getByText("No sites allowed.")).toBeTruthy();
    fireEvent.change(within(dialog).getByLabelText("Add a site"), { target: { value: "api.example.com" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add site…" }));
    const confirm = await screen.findByRole("alertdialog");
    expect(calls.some((c) => c.startsWith("add"))).toBe(false);
    expect(within(confirm).getByText(/will receive what this artifact sends/)).toBeTruthy();
    expect(document.activeElement?.textContent).toBe("Keep it off");
    await waitFor(() => expect((within(confirm).getByRole("button", { name: "Allow api.example.com" }) as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(within(confirm).getByRole("button", { name: "Allow api.example.com" }));
    await waitFor(() => expect(calls).toContain("add api.example.com understood=true"));
    await waitFor(() => expect(events).toContain("reload"));
  });

  it("shows the field's own error and saves nothing when the site isn't one", async () => {
    const { api } = fake({ grants: [on] });
    const { barSlot } = setup(api, { asks: ["network"] });
    fireEvent.click(await within(barSlot).findByTestId("artifact-permissions-open"));
    const dialog = await screen.findByTestId("artifact-permissions-dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Add site…" }));
    expect(await within(dialog).findByText("Type a site name, such as api.example.com.")).toBeTruthy();
    fireEvent.change(within(dialog).getByLabelText("Add a site"), { target: { value: "bad" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add site…" }));
    await allowSite("bad");
    expect(await within(dialog).findByText("That isn't a site name.")).toBeTruthy();
  });

  it("removes a site at once, with Undo, and the list is paused for a model's version", async () => {
    const { api, calls } = fake({ grants: [on], sites: ["api.example.com"] });
    const { barSlot, events } = setup(api, { asks: ["network"] });
    fireEvent.click(await within(barSlot).findByTestId("artifact-permissions-open"));
    const dialog = await screen.findByTestId("artifact-permissions-dialog");
    expect(within(dialog).getByText("1 of 10")).toBeTruthy();
    fireEvent.click(await within(dialog).findByRole("button", { name: "Remove api.example.com" }));
    await waitFor(() => expect(calls).toContain("remove api.example.com"));
    await waitFor(() => expect(events).toContain("reload"));
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    await waitFor(() => expect(calls).toContain("add api.example.com understood=true"));
  });

  it("a paused list can't be changed", async () => {
    const paused: ArtifactGrant = { ...on, paused: true };
    const { api } = fake({ grants: [paused], sites: ["api.example.com"] });
    const { barSlot } = setup(api, { asks: ["network"] });
    fireEvent.click(await within(barSlot).findByTestId("artifact-permissions-open"));
    const dialog = await screen.findByTestId("artifact-permissions-dialog");
    expect((await within(dialog).findByRole("button", { name: "Add site…" }) as HTMLButtonElement).disabled).toBe(true);
    expect((within(dialog).getByRole("button", { name: "Remove api.example.com" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("tells once what the page asked for that isn't on the list, with Add and Keep it blocked", async () => {
    const { api, calls } = fake({ grants: [on], blocked: ["a.example.com", "b.example.com", "c.example.com"] });
    const { noticeSlot } = setup(api, { asks: ["network"] });
    const notice = await within(noticeSlot).findByTestId("artifact-sites-notice");
    expect(notice.textContent).toContain("tried to reach a.example.com and 2 more");
    expect(within(notice).getByRole("button", { name: "Review sites…" })).toBeTruthy();
    fireEvent.click(within(notice).getByRole("button", { name: "Add a.example.com…" }));
    await allowSite("a.example.com");
    await waitFor(() => expect(calls).toContain("add a.example.com understood=true"));
    cleanup();
    const again = fake({ grants: [on], blocked: ["a.example.com"] });
    const s2 = setup(again.api, { asks: ["network"] });
    fireEvent.click(await within(await within(s2.noticeSlot).findByTestId("artifact-sites-notice")).findByText("Keep it blocked"));
    await waitFor(() => expect(within(s2.noticeSlot).queryByTestId("artifact-sites-notice")).toBeNull());
  });
});

describe("formatBytes", () => {
  it("writes sizes in plain units", () => {
    expect(formatBytes(1)).toBe("1 byte");
    expect(formatBytes(340)).toBe("340 bytes");
    expect(formatBytes(34 * 1024)).toBe("34 KB");
    expect(formatBytes(1_258_291)).toBe("1.2 MB");
    expect(formatBytes(5 * 1024 * 1024)).toBe("5 MB");
    expect(formatBytes(12 * 1024 * 1024)).toBe("12 MB");
  });
});
