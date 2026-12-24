import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { createMockClient } from "@/lib/api/mock";
import { NewAutomationPage } from "@/routes/automation-new";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), { success: vi.fn(), error: vi.fn(), warning: vi.fn(), info: vi.fn() }),
);
vi.mock("sonner", () => ({ toast }));

describe("New automation from a session", () => {
  it("opens prefilled and saves nothing until Save, then saves it off", async () => {
    const client = createMockClient();
    const create = vi.spyOn(client.automations, "create");
    renderWithClient(<NewAutomationPage projectId="p-storefront" sessionId="s-search" />, client, {
      withRouter: true,
    });
    // The name and, under Advanced options, the session title.
    expect(await screen.findAllByDisplayValue("Add product search with filters")).toHaveLength(2);
    expect(screen.getByText("New from Add product search with filters")).toBeTruthy();
    expect(create).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(create).toHaveBeenCalledTimes(1));
    const request = create.mock.calls[0]?.[0];
    expect(request).toMatchObject({
      projectId: "p-storefront",
      name: "Add product search with filters",
      trigger: { type: "manual" },
      enabled: false,
      action: {
        type: "start_session",
        provider: "codex",
        model: "default",
        effort: "medium",
        autonomy: "full",
      },
    });
    const action = request?.action;
    expect(action?.type === "start_session" && action.prompt).toMatch(
      /^Implement #139: product search/,
    );
  });
});
