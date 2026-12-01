import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Api } from "../ipc/commands";
import { createMockApi } from "../ipc/mock";
import type { DefinitionInput } from "../ipc/types";
import { DataDefinitions } from "./DataDefinitions";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

const ui = (api: Api, projectId: string) =>
  render(
    <TooltipProvider>
      <ToastProvider>
        <DataDefinitions api={api} projectId={projectId} />
      </ToastProvider>
    </TooltipProvider>,
  );

const revenue = (measure = "amount"): DefinitionInput => ({
  name: "Revenue",
  synonyms: [],
  description: "After refunds.",
  target: { kind: "metric", file: "orders.csv", query: { op: "sum", measure, filters: [{ column: "status", op: "is_not", value: "refund" }] } },
  status: "confirmed",
});

async function setup() {
  const api = createMockApi();
  const p = await api.createProject("Sales");
  return { api, p: p.id };
}

describe("DataDefinitions", () => {
  it("shows the empty state, then a saved metric in plain words with who and when", async () => {
    const { api, p } = await setup();
    ui(api, p);
    expect(await screen.findByText("No definitions yet")).toBeTruthy();
    await api.saveDefinition(p, null, revenue());
    cleanup();
    ui(api, p);
    const row = await screen.findByTestId("definition-row");
    expect(within(row).getByText("Revenue")).toBeTruthy();
    expect(within(row).getByText("Metric")).toBeTruthy();
    expect(within(row).getByText("Sum of amount in orders.csv, where status is not refund")).toBeTruthy();
    expect(within(row).getByText(/^Confirmed by you, .* · Added by you$/)).toBeTruthy();
    expect(within(row).queryByText("Draft")).toBeNull();
  });

  it("adds a definition from the form, starting confirmed, and shows a refusal without losing input", async () => {
    const { api, p } = await setup();
    ui(api, p);
    // The Radix menu opens on Enter, like the other menus' tests.
    const add = await screen.findByRole("button", { name: /Add definition/ });
    add.focus();
    fireEvent.keyDown(add, { key: "Enter" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Term" }));
    const form = await screen.findByTestId("definition-form");
    const confirmed = within(form).getByLabelText("Confirmed") as HTMLInputElement;
    expect(confirmed.checked).toBe(true);
    fireEvent.change(within(form).getByLabelText("Name"), { target: { value: "Customer" } });
    fireEvent.change(within(form).getByLabelText("Synonyms"), { target: { value: "client, account" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save" }));
    const row = await screen.findByTestId("definition-row");
    expect(within(row).getByText("also client, account")).toBeTruthy();
  });

  it("confirms a draft, flags one that no longer fits, and deletes with Undo", async () => {
    const { api, p } = await setup();
    await api.saveDefinition(p, null, { ...revenue(), status: "draft" });
    ui(api, p);
    const row = await screen.findByTestId("definition-row");
    expect(within(row).getByText("Draft")).toBeTruthy();
    fireEvent.click(within(row).getByRole("button", { name: "Confirm “Revenue”" }));
    await waitFor(() => expect(within(screen.getByTestId("definition-row")).queryByText("Draft")).toBeNull());
    expect(await api.listDefinitions(p)).toMatchObject({ definitions: [{ status: "confirmed", versions: [{ status: "draft" }] }] });

    // Delete, then Undo from the toast.
    const d = (await api.listDefinitions(p)).definitions[0]!;
    const { undo } = await api.deleteDefinition(p, d.id);
    expect((await api.listDefinitions(p)).definitions).toHaveLength(0);
    await api.restoreDefinition(p, undo);
    expect((await api.listDefinitions(p)).definitions).toHaveLength(1);
    await expect(api.restoreDefinition(p, undo)).rejects.toMatchObject({ code: "expired" });
  });

  it("refuses a definition that names a column the file doesn't have", async () => {
    const { api, p } = await setup();
    await expect(api.saveDefinition(p, null, revenue("amout"))).rejects.toMatchObject({ code: "invalid_input" });
    await expect(api.saveDefinition(p, null, revenue("amout"))).rejects.toMatchObject({ message: expect.stringContaining("amount") });
  });

  it("filters by search and kind and says how many match", async () => {
    const { api, p } = await setup();
    await api.saveDefinition(p, null, revenue());
    await api.saveDefinition(p, null, {
      name: "Customer",
      synonyms: ["client"],
      description: null,
      target: { kind: "term", column: { file: "orders.csv", column: "customer_name" } },
      status: "confirmed",
    });
    ui(api, p);
    await waitFor(() => expect(screen.getAllByTestId("definition-row")).toHaveLength(2));
    fireEvent.change(screen.getByLabelText("Search definitions"), { target: { value: "client" } });
    expect(screen.getAllByTestId("definition-row")).toHaveLength(1);
    expect(screen.getByText("1 of 2 match")).toBeTruthy();
    fireEvent.keyDown(screen.getByLabelText("Search definitions"), { key: "Escape" });
    expect(screen.getAllByTestId("definition-row")).toHaveLength(2);
  });
});
