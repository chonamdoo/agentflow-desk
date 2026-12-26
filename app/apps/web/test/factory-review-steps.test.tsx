import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SpotChecksCard } from "@/components/factory/spot-checks-card";
import { adaptFactoryItemResponse, getFactoryItemServerStep } from "@/lib/api/factory-api";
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

describe("buildItemFlowSteps with real Rust adaptFactoryItemResponse payloads", () => {
  const adaptRaw = (
    item: Record<string, unknown>,
    opts: { workType?: string; id?: string } = {},
  ) => {
    const raw = {
      id: opts.id ?? "item-r3",
      projectId: "p-1",
      createdAt: "2026-12-26T00:00:00Z",
      updatedAt: "2026-12-26T01:00:00Z",
      stageDurations: [],
      totalDurationMs: null,
      item: {
        work_key: "issue:42",
        title: "Sample item",
        work_type: opts.workType ?? "feature",
        ...item,
      },
    };
    const adapted = adaptFactoryItemResponse(raw);
    const step = getFactoryItemServerStep(adapted);
    if (!step) throw new Error(`missing serverStep for ${JSON.stringify(item)}`);
    return buildItemFlowSteps(adapted.item, step);
  };

  it("maps held(ci_red, previous=verifying) to review=mine instead of analyze", () => {
    const steps = adaptRaw({
      stage: "held",
      reason: "ci_red",
      data: {
        stage: "held",
        reason: "ci_red",
        previous: {
          stage: "verifying",
          pr: { number: 12, url: "https://example.invalid/pr/12", state: "open" },
        },
      },
    });
    expect(steps.find((s) => s.id === "review")?.state).toBe("mine");
    expect(steps.find((s) => s.id === "merge")?.state).toBe("pending");
  });

  it("maps held(protected_path, previous=verifying) to review=mine", () => {
    const steps = adaptRaw({
      stage: "held",
      reason: "protected_path",
      data: {
        stage: "held",
        reason: "protected_path",
        previous: {
          stage: "verifying",
          pr: { number: 15, url: "https://example.invalid/pr/15", state: "open" },
        },
      },
    });
    expect(steps.find((s) => s.id === "review")?.state).toBe("mine");
  });

  it("maps held(item_budget, previous=building) to implement=mine", () => {
    const steps = adaptRaw({
      stage: "held",
      reason: "item_budget",
      data: {
        stage: "held",
        reason: "item_budget",
        previous: { stage: "building", run: null },
      },
    });
    expect(steps.find((s) => s.id === "implement")?.state).toBe("mine");
    expect(steps.find((s) => s.id === "review")?.state).toBe("pending");
  });

  it("maps held(ready) and ready to merge", () => {
    const heldReady = adaptRaw({
      stage: "held",
      reason: "needs_human",
      data: {
        stage: "held",
        reason: "needs_human",
        previous: {
          stage: "ready",
          pr: { number: 18, url: "https://example.invalid/pr/18", state: "open" },
        },
      },
    });
    expect(heldReady.find((s) => s.id === "merge")?.state).toBe("mine");
    const ready = adaptRaw({ stage: "ready", data: { stage: "ready" } });
    expect(ready.find((s) => s.id === "merge")?.state).toBe("now");
  });

  it("omits analyze for building(chore)", () => {
    const steps = adaptRaw(
      { stage: "building", data: { stage: "building" } },
      { workType: "chore" },
    );
    expect(steps.map((s) => [s.id, s.state])).toEqual([
      ["intake", "ok"],
      ["implement", "now"],
      ["review", "pending"],
      ["merge", "pending"],
    ]);
  });

  it("handles failed, rejected, watching, and queued accurately", () => {
    const failed = adaptFactoryItemResponse({
      id: "f1",
      projectId: "p-1",
      createdAt: "2026-12-26T00:00:00Z",
      updatedAt: "2026-12-26T01:00:00Z",
      stageDurations: [],
      totalDurationMs: null,
      item: {
        work_key: "issue:1",
        title: "Failed",
        stage: "failed",
        data: { stage: "failed", code: "run_failed" },
      },
    });
    expect(buildItemFlowSteps(failed.item, "stopped")).toEqual([]);
    const rejected = adaptFactoryItemResponse({
      id: "r1",
      projectId: "p-1",
      createdAt: "2026-12-26T00:00:00Z",
      updatedAt: "2026-12-26T01:00:00Z",
      stageDurations: [],
      totalDurationMs: null,
      item: {
        work_key: "issue:2",
        title: "Rejected",
        stage: "rejected",
        data: { stage: "rejected", reason: "pr_closed" },
      },
    });
    expect(buildItemFlowSteps(rejected.item, "stopped")).toEqual([]);
    const watching = adaptRaw({ stage: "watching", data: { stage: "watching" } });
    expect(watching.find((s) => s.id === "review")?.state).toBe("ok");
    expect(watching.find((s) => s.id === "merge")?.state).toBe("now");
    const queued = adaptRaw({ stage: "queued", data: { stage: "queued" } });
    expect(queued.map((s) => [s.id, s.state])).toEqual([
      ["intake", "ok"],
      ["analyze", "pending"],
      ["implement", "now"],
      ["review", "pending"],
      ["merge", "pending"],
    ]);
  });
});
