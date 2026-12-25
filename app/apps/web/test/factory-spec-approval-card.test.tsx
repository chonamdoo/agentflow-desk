import { FactoryItem } from "@codeden/contracts";
import { act, fireEvent, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RetryButton } from "@/components/factory/retry-button";
import { InboxSpecDecision, SpecApprovalCard } from "@/components/factory/spec-approval";
import { createMockClient } from "@/lib/api/mock";
import { FactoryItemPage } from "@/routes/factory-item";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

/**
 * Issue #365: after a person asked for changes to a spec, a revised analysis that decides not to
 * build it stops the item. Its page shows that decision, not "the agent revises its analysis".
 */

const asked = "2026-11-14T08:00:00.000Z";
const revised = "2026-11-14T08:20:00.000Z";

const item = (patch: Partial<FactoryItem>): FactoryItem =>
  FactoryItem.parse({
    id: "item-1",
    projectId: "p-app",
    workKey: "issue:170",
    title: "Add CSV export",
    summary: "Export the tasks",
    source: "issue",
    area: null,
    acceptanceCriteria: [],
    score: null,
    stage: "building",
    type: "feature",
    issue: { number: 170, url: "https://github.com/acme/app/issues/170" },
    pr: null,
    builderSessionId: "s-1",
    builderProvider: "claude",
    reviewerSessionId: null,
    reviewerProvider: null,
    reviewerNote: null,
    review: null,
    checks: [],
    attempts: 0,
    reason: null,
    note: null,
    mergeSha: null,
    revertOf: null,
    triageRequestedAt: null,
    investigation: {
      kind: "analysis",
      outcome: "implement",
      summary: "No export yet",
      details: "An Export button that downloads the tasks as CSV",
      testPath: null,
      at: "2026-11-14T07:50:00.000Z",
    },
    specApproval: {
      state: "changes_requested",
      requestedAt: "2026-11-14T07:50:00.000Z",
      decidedAt: asked,
      by: "user",
      feedback: "Also offer JSON",
      rounds: 1,
      sentAt: asked,
    },
    createdAt: "2026-11-14T07:00:00.000Z",
    updatedAt: revised,
    mergedAt: null,
    finishedAt: null,
    ...patch,
  });

const card = () => screen.getByTestId("spec-approval").textContent ?? "";

describe("the spec card after a request for changes (#365)", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("doesn't offer Retry or an approval once the work runs without one", () => {
    const spec = item({}).specApproval;
    const running = item({ specApproval: spec && { ...spec, sentAt: null }, runId: "run-1" });
    renderWithClient(
      <>
        <SpecApprovalCard item={running} projectId="p-app" />
        <RetryButton item={running} projectId="p-app" />
      </>,
    );
    expect(card()).toContain("The agent started without the changes you asked for.");
    expect(card()).toContain("Also offer JSON");
    expect(card()).not.toMatch(/revises its analysis|asks for your approval again/);
    expect(screen.queryByTestId("factory-retry")).toBeNull();
  });
});

describe("the decision on an inbox spec", () => {
  afterEach(() => useConnectionStore.setState({ viewOnly: false }));

  const show = (read: () => Promise<FactoryItem>) => {
    const client = createMockClient();
    vi.spyOn(client.factory, "item").mockImplementation(async () => ({
      item: await read(),
      cost: null,
    }));
    return renderWithClient(<InboxSpecDecision projectId="p-app" itemId="item-1" />, client);
  };
  const pending = item({
    specApproval: {
      state: "pending",
      requestedAt: asked,
      decidedAt: null,
      by: null,
      feedback: null,
      rounds: 0,
      sentAt: null,
    },
  });

  it("locks the answers and says why on a view-only connection", async () => {
    useConnectionStore.setState({ viewOnly: true });
    show(async () => pending);
    for (const name of ["Approve spec", "Request changes"]) {
      const button = await screen.findByRole("button", { name });
      expect((button as HTMLButtonElement).disabled).toBe(true);
    }
    expect(screen.getByText(/This connection is view only/)).toBeTruthy();
  });

  it("keeps what you were writing when a later read fails", async () => {
    let down = false;
    const { queryClient } = show(async () => {
      if (down) throw new Error("offline");
      return pending;
    });
    fireEvent.click(await screen.findByRole("button", { name: "Request changes" }));
    const words = screen.getByLabelText<HTMLTextAreaElement>("What to change in the spec");
    fireEvent.change(words, { target: { value: "Also offer JSON" } });
    down = true;
    await act(() => queryClient.refetchQueries());
    expect(queryClient.getQueryCache().getAll()[0]?.state.error?.message).toBe("offline");
    expect(screen.getByLabelText<HTMLTextAreaElement>("What to change in the spec").value).toBe(
      "Also offer JSON",
    );
  });

  it("keeps what you were writing on the item page when a later read fails", async () => {
    let down = false;
    const client = createMockClient();
    vi.spyOn(client.factory, "item").mockImplementation(async () => {
      if (down) throw new Error("offline");
      return { item: { ...pending, projectId: "p-storefront" }, cost: null };
    });
    const { queryClient } = renderWithClient(
      <FactoryItemPage projectId="p-storefront" itemId="item-1" />,
      client,
      { withRouter: true },
    );
    fireEvent.click(await screen.findByRole("button", { name: "Request changes" }));
    const words = () => screen.getByLabelText<HTMLTextAreaElement>("What to change in the spec");
    fireEvent.change(words(), { target: { value: "Also offer JSON" } });
    down = true;
    await act(() => queryClient.refetchQueries());
    expect(
      queryClient
        .getQueryCache()
        .getAll()
        .some((q) => q.state.error),
    ).toBe(true);
    expect(words().value).toBe("Also offer JSON");
  });
});
