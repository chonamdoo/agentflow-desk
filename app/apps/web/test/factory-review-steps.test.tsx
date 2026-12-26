import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SpotChecksCard } from "@/components/factory/spot-checks-card";
import { createMockClient } from "@/lib/api/mock";
import { buildItemFlowSteps, FactoryItemPage } from "@/routes/factory-item";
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

describe("buildItemFlowSteps state mapping", () => {
  const base = {
    type: "feature" as const,
    reason: null,
    investigation: {
      kind: "analysis" as const,
      outcome: "implement" as const,
      summary: "ok",
      details: null,
      testPath: null,
      at: "2026-12-26T00:00:00Z",
    },
    checks: [],
    review: null,
    pr: null,
    specApproval: null,
    builderProvider: "claude",
    reviewerProvider: "codex",
  };

  it("hides flow on failed/stopped items instead of marking every step pending", () => {
    expect(buildItemFlowSteps({ ...base, stage: "failed" }, "stopped")).toEqual([]);
  });

  it("marks intake ok and remaining steps pending while queued/backlog", () => {
    const steps = buildItemFlowSteps({ ...base, stage: "backlog" }, "queued");
    expect(steps.map((s) => [s.id, s.state])).toEqual([
      ["intake", "ok"],
      ["analyze", "pending"],
      ["implement", "pending"],
      ["review", "pending"],
      ["merge", "pending"],
    ]);
  });

  it("marks held(item_budget, building) at implement instead of merge", () => {
    const steps = buildItemFlowSteps(
      { ...base, stage: "escalated", reason: "item_budget", pr: null },
      "merge",
    );
    expect(steps.find((s) => s.id === "implement")?.state).toBe("mine");
    expect(steps.find((s) => s.id === "review")?.state).toBe("pending");
    expect(steps.find((s) => s.id === "merge")?.state).toBe("pending");
  });

  it("marks held(ci_red) with open PR at review instead of merge ok", () => {
    const steps = buildItemFlowSteps(
      {
        ...base,
        stage: "escalated",
        reason: "ci_red",
        pr: { number: 12, url: "https://example.invalid/pr/12", state: "open" },
        checks: [
          {
            name: "ci",
            state: "fail",
            detail: "red",
            escalate: true,
            at: "2026-12-26T00:00:00Z",
          },
        ],
      },
      "merge",
    );
    expect(steps.find((s) => s.id === "review")?.state).toBe("mine");
    expect(steps.find((s) => s.id === "merge")?.state).toBe("pending");
  });

  it("marks all steps ok while watching main after merge", () => {
    const steps = buildItemFlowSteps({ ...base, stage: "watching" }, "merge");
    expect(steps.every((s) => s.state === "ok")).toBe(true);
  });
});
