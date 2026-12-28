import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DownloadResult } from "../ipc/types";
import { FILE_CREATE, FileCard, FileList, configureFiles, fileOf, fileVersions } from "./FileCard";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const csv = (name: string) => ({ type: "csv", name, document: { columns: ["A"], rows: [["x"]] } });
const saved: DownloadResult = { status: "saved", services: [], made_safe: false };

function card(props: Partial<Parameters<typeof FileCard>[0]> = {}) {
  return render(
    <TooltipProvider>
      <ToastProvider>
        <FileList>
          <FileCard args={csv("December expenses")} state="done" conversationId="c1" messageId="m1" callId="k1" {...props} />
        </FileList>
      </ToastProvider>
    </TooltipProvider>,
  );
}

describe("FileCard", () => {
  it("shows the file name and an icon-only Download named after the file", () => {
    card();
    expect(screen.getByRole("list", { name: "Files" })).not.toBeNull();
    expect(screen.getByText("December expenses")).not.toBeNull();
    const button = screen.getByRole("button", { name: "Download December expenses.csv" });
    expect(button.textContent).toBe("");
    expect(screen.queryByText(/KB|CSV table|Show in folder|Open/)).toBeNull();
  });

  it("asks the engine for the call, never sending a document", async () => {
    const download = vi.fn(async () => saved);
    configureFiles(download);
    card();
    fireEvent.click(screen.getByTestId("file-card-download"));
    expect(download).toHaveBeenCalledWith("c1", "m1", "k1", false);
  });

  it("asks first when the file holds data read from a service, then downloads", async () => {
    const download = vi.fn(async (_c: string, _m: string, _k: string, confirmed: boolean) =>
      confirmed ? saved : ({ status: "confirm", services: ["Gmail"], made_safe: false } as DownloadResult),
    );
    configureFiles(download);
    card();
    fireEvent.click(screen.getByTestId("file-card-download"));
    expect(await screen.findByText(/data from Gmail/)).not.toBeNull();
    const confirm = await screen.findByRole("button", { name: "Download" });
    await waitFor(() => expect((confirm as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(confirm);
    await waitFor(() => expect(download).toHaveBeenLastCalledWith("c1", "m1", "k1", true));
  });

  it("says so when saving failed, and the card still works", async () => {
    const download = vi.fn(async () => {
      throw { code: "failed", message: "Couldn't save the file." };
    });
    configureFiles(download);
    card();
    fireEvent.click(screen.getByTestId("file-card-download"));
    expect(await screen.findByText("Couldn't save the file.")).not.toBeNull();
    expect((screen.getByTestId("file-card-download") as HTMLButtonElement).disabled).toBe(false);
  });

  it("is silent when the person cancels the save dialog", async () => {
    const download = vi.fn(async () => ({ status: "cancelled", services: [], made_safe: false }) as DownloadResult);
    configureFiles(download);
    card();
    fireEvent.click(screen.getByTestId("file-card-download"));
    await waitFor(() => expect(download).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByText(/Couldn't/)).toBeNull();
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("gives focus back to Download when the confirmation closes, either way", async () => {
    const download = vi.fn(
      async () => ({ status: "confirm", services: ["Gmail"], made_safe: false }) as DownloadResult,
    );
    configureFiles(download);
    card();
    const open = screen.getByTestId("file-card-download");
    fireEvent.click(open);
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(open));
  });

  it("shows a version only when given one", () => {
    card({ version: { n: 2, of: 2 } });
    expect(screen.getByText("v2")).not.toBeNull();
  });

  it("is quiet while generating: Download is disabled", () => {
    card({ state: "running" });
    expect(screen.getByTestId("file-card").getAttribute("aria-busy")).toBe("true");
    expect((screen.getByRole("button", { name: /Download/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("says one short line when it failed or the document is gone, with no button", () => {
    const { unmount } = card({ state: "error" });
    expect(screen.getByText("Couldn't make this file.")).not.toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
    unmount();
    // What the removal sweep leaves of a call: its arguments are an empty object.
    card({ args: {} });
    expect(screen.getByText("This file is no longer here.")).not.toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("fileOf and fileVersions", () => {
  it("reads the name and refuses anything but a csv with a name", () => {
    expect(fileOf(csv(" Budget "))).toEqual({ name: "Budget.csv" });
    expect(fileOf({ type: "xlsx", name: "a" })).toBeNull();
    expect(fileOf({ type: "csv", name: "  " })).toBeNull();
    expect(fileOf(null)).toBeNull();
  });

  it("numbers later calls of one name, without case, and leaves the first and a single file unnumbered", () => {
    const call = (id: string, name: string) => ({ id, name: FILE_CREATE, arguments: csv(name) });
    const messages = [
      { tool_calls: [call("a", "Budget"), call("x", "Other")] },
      { tool_calls: [call("b", "budget"), call("f", "Budget")] },
    ];
    const v = fileVersions(messages, (id) => id !== "f");
    expect(v.has("a")).toBe(false);
    expect(v.get("b")).toEqual({ n: 2, of: 2 });
    expect(v.has("x")).toBe(false);
    expect(v.has("f")).toBe(false);
  });
});
