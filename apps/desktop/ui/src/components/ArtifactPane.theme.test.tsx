import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Api } from "../ipc/commands";
import { ArtifactPane } from "./ArtifactPane";

// The theme path of the starter tokens (ADR-0010 Amendment A): the pane gives the view a theme
// reader, and a change of the app's `data-theme` shows the artifact again in a new frame.
const seen = vi.hoisted(() => ({ opts: null as null | { theme?: () => string }, reloads: 0 }));
vi.mock("@dn-artifacts", () => ({
  ArtifactView: class {
    constructor(_el: HTMLElement, opts: { theme?: () => string }) {
      seen.opts = opts;
    }
    setArtifact() {
      return Promise.resolve();
    }
    reload() {
      seen.reloads += 1;
      return Promise.resolve();
    }
    destroy() {}
  },
}));

afterEach(() => {
  cleanup();
  delete document.documentElement.dataset["theme"];
  seen.opts = null;
  seen.reloads = 0;
});

const detail = { id: "a1", title: "T", artifact_type: { kind: "html" }, versions: [] };
const mount = () =>
  render(
    <ArtifactPane
      api={{} as Api}
      artifacts={[detail as never]}
      openTabs={[detail.id]}
      onCloseTab={() => {}}
      detail={detail as never}
      frameUrl="http://localhost:4175/frame/"
      onOpen={() => {}}
      onRestore={() => {}}
      onFix={() => {}}
      modelName={(r: string) => r}
      modelLine={() => null}
      onClose={() => {}}
      onStale={() => {}}
    />,
  );

describe("the theme the pane gives the artifact view", () => {
  it("is read when each render starts: the system's, then a forced one", async () => {
    mount();
    await waitFor(() => expect(seen.opts?.theme).toBeTypeOf("function"));
    expect(seen.opts?.theme?.()).toBe("system");
    document.documentElement.dataset["theme"] = "dark";
    expect(seen.opts?.theme?.()).toBe("dark");
  });

  it("shows the artifact again when the app's data-theme changes, and not for other attributes", async () => {
    mount();
    await waitFor(() => expect(seen.opts).not.toBeNull());
    document.documentElement.setAttribute("lang", "de");
    await new Promise((r) => setTimeout(r, 0));
    expect(seen.reloads).toBe(0);
    document.documentElement.dataset["theme"] = "light";
    await waitFor(() => expect(seen.reloads).toBe(1));
  });
});
