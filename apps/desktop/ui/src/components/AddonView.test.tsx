import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import type { Drawn, RenderedView, VerbTarget } from "../ipc/types";
import { AddonView, diffLines } from "./AddonView";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const verb = (label: string, available: boolean) =>
  ({
    kind: "verb",
    verb: { verb: "open_mail_thread", server: "gmail", thread: "t1" },
    label,
    available,
  }) as const;

function show(
  blocks: Drawn[],
  opts: {
    press?: (v: unknown) => Promise<VerbTarget>;
    render?: () => Promise<RenderedView>;
    api?: Record<string, unknown>;
  } = {},
) {
  const api = {
    addonViewRender:
      opts.render ?? (async () => ({ title: "Morning brief", blocks })),
    addonViewPress:
      opts.press ??
      (async () => ({ open: "link", url: "https://mail.example/t/t1" })),
    ...opts.api,
  } as unknown as Api;
  const calls = { settings: vi.fn(), link: vi.fn(), view: vi.fn() };
  render(
    <TooltipProvider>
      <ToastProvider>
        <AddonView
          api={api}
          addon="brief"
          addonName="Brief"
          view="today"
          title="Morning brief"
          changed={0}
          describe={(ref) =>
            ref === "local:qwen3-8b"
              ? { local: true, text: "On this device · Qwen3 8B" }
              : null
          }
          onSettings={calls.settings}
          onOpenView={calls.view}
          onOpenLink={calls.link}
        />
      </ToastProvider>
    </TooltipProvider>,
  );
  return calls;
}

describe("AddonView", () => {
  it("names the add-on above the title and the region by both", async () => {
    show([{ kind: "text", text: "Hello" }]);
    expect(await screen.findByText("Hello")).toBeTruthy();
    expect(screen.getByText("From Brief")).toBeTruthy();
    expect(
      screen.getByRole("region", { name: "Morning brief, from Brief" }),
    ).toBeTruthy();
  });

  it("draws an add-on's text as text, never as markup or a link", async () => {
    show([
      {
        kind: "text",
        text: '<img src=x onerror="alert(1)"> [a](https://evil.example) https://evil.example',
      },
    ]);
    const p = await screen.findByText(/evil\.example\) https/);
    expect(p.querySelector("img, a")).toBeNull();
    expect(document.querySelector("a")).toBeNull();
  });

  it("shows plain text where a button can't be used, never a disabled button", async () => {
    show([
      {
        kind: "items",
        items: [
          {
            title: "Ruben Osei",
            subtitle: null,
            reason: null,
            badges: ["Organiser"],
            actions: [
              verb("Open", false),
              { kind: "tool", label: "Run" },
              { kind: "unsupported" },
            ],
          },
        ],
      },
    ]);
    expect(await screen.findByText("Can't open this here")).toBeTruthy();
    expect(screen.getByText("Can't run this here yet")).toBeTruthy();
    expect(screen.getByText("Update Almend to use this")).toBeTruthy();
    expect(screen.queryAllByRole("button")).toHaveLength(0);
    expect(
      screen.getByRole("listitem", { name: "Ruben Osei, Organiser" }),
    ).toBeTruthy();
  });

  it("opens a mail thread through the link confirmation, not directly", async () => {
    const press = vi.fn(
      async () =>
        ({ open: "link", url: "https://mail.example/t/t1" }) as VerbTarget,
    );
    const calls = show(
      [
        {
          kind: "items",
          items: [
            {
              title: "Ruben Osei",
              subtitle: null,
              reason: null,
              badges: [],
              actions: [verb("Open", true)],
            },
          ],
        },
      ],
      { press },
    );
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Open last mail with Ruben Osei",
      }),
    );
    await waitFor(() =>
      expect(calls.link).toHaveBeenCalledWith("https://mail.example/t/t1"),
    );
    expect(press).toHaveBeenCalledOnce();
  });

  it("opens the model pop-up for Choose a model, and sends an add-on's setting to Settings", async () => {
    const press = vi
      .fn()
      .mockResolvedValueOnce({ open: "model_choice", slot: "chat" })
      .mockResolvedValueOnce({
        open: "addon_setting",
        addon: "brief",
        key: "budget",
      });
    const calls = show(
      [
        {
          kind: "notice",
          tone: "error",
          text: "Couldn't find open items.",
          actions: [
            {
              kind: "verb",
              verb: { verb: "choose_model", slot: "chat" },
              label: "Choose a model",
              available: true,
            },
            {
              kind: "verb",
              verb: {
                verb: "open_addon_setting",
                key: "budget",
                label: "Raise budget",
              },
              label: "Raise budget",
              available: true,
            },
          ],
        },
      ],
      {
        press,
        api: {
          addonDetail: async () => ({ models_local_only: false }),
          listModels: async () => ({
            models: [],
            providers: [],
            remote_servers: [],
            local_models: [],
            settings: {},
          }),
        },
      },
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Choose a model" }),
    );
    // The choice is made in a pop-up, not in Settings.
    expect(
      await screen.findByRole("dialog", {
        name: "Choose a model for new chats",
      }),
    ).toBeTruthy();
    expect(calls.settings).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    fireEvent.click(
      screen.getByRole("button", { name: "Raise budget for Brief" }),
    );
    await waitFor(() =>
      expect(calls.settings).toHaveBeenCalledWith({
        section: "addons",
        addon: "brief",
        setting: "budget",
      }),
    );
  });

  it("puts the model's badge and note once under the last model text", async () => {
    show([
      {
        kind: "section",
        title: "H2 roadmap workshop",
        subtitle: null,
        blocks: [
          {
            kind: "model_text",
            model: "local:qwen3-8b",
            local: true,
            source: "your mail",
            complete: false,
            lines: [["Ruben Osei, you're waiting for", "access"]],
          },
          {
            kind: "model_text",
            model: "local:qwen3-8b",
            local: true,
            source: "your mail",
            complete: false,
            lines: [["Anja Kowalski, waiting for you", "a decision"]],
          },
        ],
      },
    ]);
    expect(await screen.findByText("access")).toBeTruthy();
    expect(
      screen.getAllByText(
        /Written by the model from your mail and may be incomplete/,
      ),
    ).toHaveLength(1);
    expect(screen.getByText("On this device · Qwen3 8B")).toBeTruthy();
    // Each list of lines is described by the note that covers it.
    const lists = Array.from(
      document.querySelectorAll(".addon-view-model-lines"),
    );
    expect(lists).toHaveLength(2);
    for (const l of lists) {
      const id = l.getAttribute("aria-describedby");
      expect(document.getElementById(id ?? "")?.textContent).toContain(
        "Written by the model",
      );
    }
  });

  it("leaves out 'may be incomplete' only when the add-on says the text is complete", async () => {
    show([
      {
        kind: "model_text",
        model: "local:qwen3-8b",
        local: true,
        source: "your mail",
        complete: true,
        lines: [["a", "b"]],
      },
    ]);
    const note = await screen.findByText(
      /Written by the model from your mail\./,
    );
    expect(note.textContent).not.toContain("incomplete");
  });

  it("never shows model text it can't place", async () => {
    show([{ kind: "model_unknown" }, { kind: "unsupported" }]);
    expect(
      await screen.findByText(
        "Couldn't show this part: the model that wrote it isn't known.",
      ),
    ).toBeTruthy();
    expect(screen.getByText("Update Almend to see this part.")).toBeTruthy();
  });

  it("says why it couldn't draw, with Try again", async () => {
    let n = 0;
    show([], {
      render: async () => {
        if (n++ === 0)
          throw {
            code: "unavailable",
            message: "Brief couldn't draw this: its calendar is offline",
          };
        return {
          title: "Morning brief",
          blocks: [{ kind: "text", text: "Back" }],
        };
      },
    });
    expect(await screen.findByText(/its calendar is offline/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Back")).toBeTruthy();
  });

  it("shows a draft's changes at once, marked by more than colour", async () => {
    show([
      {
        kind: "draft",
        fields: [["To", "Ana"]],
        body: "Hi\nOld line\nBye",
        previous_body: "Hi\nNew line\nBye",
      },
    ]);
    // The previous body is the earlier version: "New line" was removed, "Old line" added.
    expect(await screen.findByText("Old line")).toBeTruthy();
    expect(screen.getByText("Added:")).toBeTruthy();
    expect(screen.getByText("Removed:")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /changes/i })).toBeNull();
  });

  it("says so when a draft is too long to compare, and still shows it", async () => {
    const long = Array.from({ length: 600 }, (_, i) => `line ${i}`).join("\n");
    show([
      { kind: "draft", fields: [], body: long, previous_body: `${long}\nmore` },
    ]);
    expect(
      await screen.findByText("Too long to show what changed."),
    ).toBeTruthy();
  });

  it("gives each model its own badge and note", async () => {
    show([
      {
        kind: "model_text",
        model: "local:qwen3-8b",
        local: true,
        source: "your mail",
        complete: false,
        lines: [["a", "one"]],
      },
      {
        kind: "model_text",
        model: "byok:acme:big",
        local: false,
        source: "your mail",
        complete: false,
        lines: [["b", "two"]],
      },
      {
        kind: "model_text",
        model: "local:qwen3-8b",
        local: true,
        source: "your mail",
        complete: false,
        lines: [["c", "three"]],
      },
    ]);
    expect(await screen.findByText("two")).toBeTruthy();
    // One note for the local model (under its last text) and one for the other model.
    expect(
      screen.getAllByText(/Written by the model from your mail/),
    ).toHaveLength(2);
  });

  it("diffs lines in order", () => {
    expect(diffLines("a\nb\nc", "a\nx\nc")).toEqual([
      { sign: " ", text: "a" },
      { sign: "-", text: "b" },
      { sign: "+", text: "x" },
      { sign: " ", text: "c" },
    ]);
  });
});
