import { FactoryItem } from "@codeden/contracts";
import { act, fireEvent, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RetryButton } from "@/components/factory/retry-button";
import { InboxSpecDecision, SpecApprovalCard } from "@/components/factory/spec-approval";
import { httpFactoryApi } from "@/lib/api/factory-api";
import { createFetcher } from "@/lib/api/http";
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

  it("says the agent revises the spec while it does", () => {
    renderWithClient(<SpecApprovalCard item={item({})} projectId="p-app" />);
    expect(card()).toMatch(/the agent revises its analysis/);
  });

  it("says the request was only saved until the agent gets it", () => {
    const spec = item({}).specApproval;
    const specApproval = spec && { ...spec, sentAt: null };
    const { unmount } = renderWithClient(
      <SpecApprovalCard item={item({ specApproval })} projectId="p-app" />,
    );
    expect(card()).toContain("It isn't sent to the agent automatically yet.");
    expect(card()).toContain("If spec approval is off by then, it starts right away.");
    expect(card()).not.toMatch(/revises its analysis/);
    unmount();
    renderWithClient(
      <SpecApprovalCard item={item({ specApproval, stage: "backlog" })} projectId="p-app" />,
    );
    expect(card()).toContain("It asks for your approval again when its turn comes");
    expect(card()).toContain("If spec approval is off by then, it starts right away.");
  });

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

  const run = "run-1";
  const pr = { number: 9, url: "https://github.com/acme/app/pull/9" };
  const verifying = { stage: "verifying", substage: "gates", run, done_sha: "a1", pr };
  const building = { stage: "building", request_id: "r1" };

  it.each([
    ["is being verified", verifying, "started"],
    ["is ready", { stage: "ready", run, done_sha: "a1", pr, head_sha: "a1" }, "started"],
    [
      "is held while verified",
      { stage: "held", reason: "too_large", previous: verifying },
      "started",
    ],
    [
      "is held while built",
      { stage: "held", reason: "too_large", previous: { ...building, run } },
      "started",
    ],
    [
      "is watched after the merge",
      { stage: "watching", merge_sha: "a1", since: revised },
      "started",
    ],
    ["is merged", { stage: "merged", merge_sha: "a1" }, "started"],
    ["is reverted", { stage: "reverted", revert_pr: 10 }, "started"],
    [
      "is held before it ran",
      { stage: "held", reason: "too_large", previous: { ...building, run: null } },
      "stopped",
    ],
    ["failed", { stage: "failed", code: "af_error", aborted_by_human: false }, "stopped"],
    ["is rejected", { stage: "rejected", reason: "declined" }, "stopped"],
  ] as const)("says the changes weren't sent when the server's item %s", async (_, data, said) => {
    const specApproval = { ...item({}).specApproval, sentAt: null };
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(
        Response.json({
          id: "item-1",
          projectId: "p-app",
          workKey: "issue:170",
          stage: data.stage,
          updatedAt: revised,
          item: { id: "item-1", title: "Add CSV export", data, specApproval },
        }),
      ),
    );
    const read = await httpFactoryApi(createFetcher("http://localhost")).item("p-app", "item-1");
    renderWithClient(<SpecApprovalCard item={read.item} projectId="p-app" />);
    expect(card()).toContain(
      said === "started"
        ? "The agent started without the changes you asked for."
        : "This item stopped. The changes you asked for weren't sent to the agent.",
    );
    expect(card()).not.toContain("before the agent submitted a revised spec");
  });

  it("shows the final decision once the revised analysis decided not to build it", () => {
    const stopped = item({
      stage: "rejected",
      reason: "Out of scope for the vision: JSON export doesn't fit the vision",
      finishedAt: revised,
      investigation: {
        kind: "analysis",
        outcome: "out_of_scope",
        summary: "JSON export doesn't fit the vision",
        details: null,
        testPath: null,
        at: revised,
      },
    });
    renderWithClient(<SpecApprovalCard item={stopped} projectId="p-app" />);
    expect(card()).not.toMatch(/revises its analysis/);
    expect(card()).toMatch(/decided not to build it/i);
    expect(card()).toMatch(/out of scope/i);
    expect(card()).toContain("Also offer JSON");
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

  it("offers both answers while the spec waits", async () => {
    show(async () => pending);
    const approve = await screen.findByRole("button", { name: "Approve spec" });
    expect((approve as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByText(/view only/)).toBeNull();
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

  it("shows the answer instead of the buttons once it was given elsewhere", async () => {
    show(async () => item({}));
    expect((await screen.findByTestId("spec-outcome")).textContent).toContain("Also offer JSON");
    expect(screen.queryByRole("button", { name: "Approve spec" })).toBeNull();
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

  it("says why when the spec can't be read", async () => {
    show(async () => {
      throw new Error("Factory item item-1 not found");
    });
    expect((await screen.findByRole("alert")).textContent).toContain(
      "Factory item item-1 not found",
    );
    expect(screen.queryByRole("button")).toBeNull();
  });
});
