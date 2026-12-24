import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SpotChecksCard } from "@/components/factory/spot-checks-card";
import { createMockClient } from "@/lib/api/mock";
import { FactoryItemPage } from "@/routes/factory-item";
import { renderWithClient } from "./utils";

/**
 * #392: the two factory steps that ask a person to read and judge. The spec to approve came after
 * Approve, in raw Markdown; the inbox's Open spot-checks landed far from the Spot-checks list, and
 * the PR view opened from it had no way to record what you found.
 */

afterEach(() => vi.restoreAllMocks());

/** Whether `a` comes before `b` in the page. */
const before = (a: Node, b: Node) =>
  Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);

describe("approving a spec on the item page (#392)", () => {
  // The mock's gift card feature (`fw-14`) waits for its spec to be approved.
  const renderItem = () =>
    renderWithClient(<FactoryItemPage projectId="p-storefront" itemId="fw-14" />, undefined, {
      withRouter: true,
    });

  it("shows the spec and its acceptance criteria before the Approve button", async () => {
    renderItem();
    const approve = await screen.findByRole("button", { name: /Approve spec/ });
    const spec = await screen.findByText(/under the order summary, with an Apply button/);
    const criterion = screen.getByText("A valid code lowers the order total by up to its balance");
    // What is being approved comes first, so the person reads it before deciding.
    expect(before(spec, approve)).toBe(true);
    expect(before(criterion, approve)).toBe(true);
  });
});

describe("the PR view opened from a spot-check (#392)", () => {
  it("offers Looks good and Found a problem beside the change, and records it there", async () => {
    const client = createMockClient();
    const { spotChecks } = await client.factory.status("p-storefront");
    const spotCheck = vi.spyOn(client.factory, "spotCheck");
    renderWithClient(<SpotChecksCard projectId="p-storefront" spotChecks={spotChecks} />, client, {
      withRouter: true,
    });
    const [first] = await screen.findAllByTestId("spot-check-pending");
    const waiting = spotChecks.pending[0];
    if (!first || !waiting) throw new Error("the demo factory has merges to spot-check");
    fireEvent.click(within(first).getByRole("button", { name: /Open PR/ }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("button", { name: /Found a problem/ })).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: /Looks good/ }));
    // The same outcome as the card's button, and the dialog closes once it is recorded.
    await waitFor(() =>
      expect(spotCheck).toHaveBeenCalledWith("p-storefront", waiting.itemId, {
        verdict: "looks_good",
      }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});
