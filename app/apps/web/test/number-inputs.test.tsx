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
    const openPrs = (await screen.findByLabelText("PRs open at most")) as HTMLInputElement;
    await waitFor(() => expect(openPrs.value).toBe("2"));
    return openPrs;
  }

  it("can be cleared while editing", async () => {
    const openPrs = await openSettings();

    // Backspace over the only digit.
    fireEvent.change(openPrs, { target: { value: "" } });
    expect(openPrs.value).toBe("");
  });

  it("never keeps a leading zero", async () => {
    await openSettings();
    const files = screen.getByLabelText("Most files to review") as HTMLInputElement;

    // The field shows "0" (as it does once cleared); the caret sits after it and the user types 2.
    fireEvent.change(files, { target: { value: "0" } });
    fireEvent.change(files, { target: { value: "02" } });
    fireEvent.blur(files);
    expect(files.value).toBe("2");
  });
});
