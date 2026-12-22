import type { Project } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { AutonomyDialog } from "@/components/factory/autonomy-dialog";
import { createMockClient } from "@/lib/api/mock";
import { projects } from "@/lib/api/mock/fixtures/world";
import { renderWithClient } from "./utils";

const storefront = projects.find((p) => p.id === "p-storefront") as Project;

/**
 * Issue #327: clearing a number field left "0", so typing a digit gave "02". The input events
 * are what a browser sends: the field's whole new text after each keystroke.
 */
describe("number fields in the factory settings", () => {
  async function openSettings() {
    renderWithClient(
      <AutonomyDialog project={storefront} open onOpenChange={() => {}} />,
      createMockClient(),
      { withRouter: true },
    );
    const agents = (await screen.findByLabelText("Agents at once")) as HTMLInputElement;
    await waitFor(() => expect(agents.value).toBe("3"));
    return agents;
  }

  it("can be cleared while editing", async () => {
    const agents = await openSettings();

    // Backspace over the only digit.
    fireEvent.change(agents, { target: { value: "" } });
    expect(agents.value).toBe("");
  });

  it("never keeps a leading zero", async () => {
    await openSettings();
    const cap = screen.getByLabelText("Per-item cap (USD)") as HTMLInputElement;

    // The field shows "0" (as it does once cleared); the caret sits after it and the user types 2.
    fireEvent.change(cap, { target: { value: "0" } });
    fireEvent.change(cap, { target: { value: "02" } });
    fireEvent.blur(cap);
    expect(cap.value).toBe("2");
  });
});

it("clamps to the least allowed value on blur, with a note", async () => {
  renderWithClient(
    <AutonomyDialog project={storefront} open onOpenChange={() => {}} />,
    createMockClient(),
    { withRouter: true },
  );
  const prs = (await screen.findByLabelText("PRs open at most")) as HTMLInputElement;
  fireEvent.change(prs, { target: { value: "-3" } });
  fireEvent.blur(prs);
  expect(prs.value).toBe("1");
  expect(screen.getByText("The least is 1.")).toBeTruthy();
});
