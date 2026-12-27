import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { applyAppearance, readAppearance } from "../appearance";
import { AppearanceSetting } from "./AppearanceSetting";

beforeEach(() => {
  localStorage.clear();
  delete document.documentElement.dataset["theme"];
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("Appearance (#1686)", () => {
  it("starts on System and leaves the root alone", () => {
    render(<AppearanceSetting />);
    expect((screen.getByRole("radio", { name: /System/ }) as HTMLInputElement).checked).toBe(true);
    expect(document.documentElement.dataset["theme"]).toBeUndefined();
  });

  it("applies Dark at once, remembers it, and System takes it off again", () => {
    render(<AppearanceSetting />);
    fireEvent.click(screen.getByRole("radio", { name: /Dark/ }));
    expect(document.documentElement.dataset["theme"]).toBe("dark");
    expect(readAppearance()).toBe("dark");
    fireEvent.click(screen.getByRole("radio", { name: /Light/ }));
    expect(document.documentElement.dataset["theme"]).toBe("light");
    fireEvent.click(screen.getByRole("radio", { name: /System/ }));
    expect(document.documentElement.dataset["theme"]).toBeUndefined();
    expect(readAppearance()).toBe("system");
  });

  it("shows the remembered choice, and applyAppearance puts it on the root", () => {
    localStorage.setItem("dn.appearance", "light");
    render(<AppearanceSetting />);
    expect((screen.getByRole("radio", { name: /Light/ }) as HTMLInputElement).checked).toBe(true);
    applyAppearance(readAppearance());
    expect(document.documentElement.dataset["theme"]).toBe("light");
  });

  it("ignores a stored value it does not know", () => {
    localStorage.setItem("dn.appearance", "sepia");
    expect(readAppearance()).toBe("system");
  });

  it("keeps the old look and says so when the choice can't be saved", () => {
    render(<AppearanceSetting />);
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("full");
    });
    fireEvent.click(screen.getByRole("radio", { name: /Dark/ }));
    expect(document.documentElement.dataset["theme"]).toBeUndefined();
    expect(screen.getByText("Couldn't save your choice. Try again.")).toBeTruthy();
    expect((screen.getByRole("radio", { name: /System/ }) as HTMLInputElement).checked).toBe(true);
  });

  it("says what System resolves to", () => {
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q.includes("dark"), addEventListener: () => undefined, removeEventListener: () => undefined }));
    render(<AppearanceSetting />);
    expect(screen.getByText(/Your computer is set to dark, so Almend looks dark now/)).toBeTruthy();
  });

  it("follows the computer while System is chosen", async () => {
    let dark = false;
    let listener: () => void = () => undefined;
    vi.stubGlobal("matchMedia", () => ({
      get matches() {
        return dark;
      },
      addEventListener: (_: string, l: () => void) => (listener = l),
      removeEventListener: () => undefined,
    }));
    render(<AppearanceSetting />);
    expect(screen.getByText(/looks light now/)).toBeTruthy();
    dark = true;
    act(() => listener());
    expect(screen.getByText(/looks dark now/)).toBeTruthy();
  });
});
