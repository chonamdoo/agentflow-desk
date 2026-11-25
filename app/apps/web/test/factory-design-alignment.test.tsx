import {
  FactoryItem,
  FactoryLimits,
  FactoryStatus,
  type FactoryWorkItem,
  type MergeCheck,
} from "@codeden/contracts";
import { screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { CheckPill } from "@/components/factory/factory-columns";
import { CheckRow } from "@/components/factory/item-parts";
import { Badge } from "@/components/factory/node-badge";
import { PipelineBoard } from "@/components/factory-view/pipeline-board";
import { viewPipeline } from "@/components/factory-view/stages";
import { createMockClient } from "@/lib/api/mock";
import { FactoryItemPage } from "@/routes/factory-item";
import { VisionPage } from "@/routes/vision";
import { renderWithClient } from "./utils";

const NOW = new Date(2026, 10, 14, 15, 0, 0).getTime();
const AT = "2026-11-14T14:30:00.000Z";

function makeCheck(patch: Partial<MergeCheck>): MergeCheck {
  return {
    name: "ci",
    state: "pass",
    detail: null,
    escalate: false,
    at: AT,
    ...patch,
  };
}

describe("factory & vision v2.1 design alignment", () => {
  it("renders protected_paths check with --refusal authority boundary instead of --failed", () => {
    const protectedCheck = makeCheck({
      name: "protected_paths",
      state: "fail",
      escalate: true,
      detail: "Touches src/payments/checkout.ts",
    });
    const ciFail = makeCheck({
      name: "ci",
      state: "fail",
      escalate: false,
      detail: "Unit tests failed",
    });

    const { container } = renderWithClient(
      <div>
        <CheckPill check={protectedCheck} />
        <CheckPill check={ciFail} />
        <CheckRow check={protectedCheck} />
        <CheckRow check={ciFail} />
      </div>,
    );

    const protectedPill = container.querySelector(
      '[data-check="protected_paths"][data-boundary="refusal"]',
    ) as HTMLElement;
    expect(protectedPill).toBeTruthy();
    expect(protectedPill.className).toContain("--refusal");
    expect(protectedPill.className).not.toContain("--failed");

    const protectedRow = container.querySelector(
      '[data-check-row="protected_paths"][data-boundary="refusal"]',
    ) as HTMLElement;
    expect(protectedRow).toBeTruthy();
    expect(protectedRow.textContent).toContain("Authority boundary");
    expect(protectedRow.dataset.r).not.toBe("no");

    const ciFailPill = container.querySelector('[data-check="ci"]') as HTMLElement;
    expect(ciFailPill.dataset.boundary).toBeUndefined();
    expect(ciFailPill.className).toContain("--failed");

    const ciFailRow = container.querySelector('[data-check-row="ci"]') as HTMLElement;
    expect(ciFailRow.dataset.r).toBe("no");
  });

  it("renders .nb authority badges for human, auto, and agent kinds", () => {
    const { container } = renderWithClient(
      <div className="node">
        <Badge kind="human" />
        <Badge kind="auto" />
        <Badge kind="llm" />
      </div>,
    );
    expect(container.querySelector(".nb.human[data-authority='human']")).toBeTruthy();
    expect(container.querySelector(".nb.auto[data-authority='auto']")).toBeTruthy();
    expect(container.querySelector(".nb[data-authority='llm']")).toBeTruthy();
  });

  it("places the Needs you lane above the 6-stage .lane pipeline board", async () => {
    const escalated: FactoryWorkItem = {
      id: "fw-prot",
      title: "Update payment retries",
      workKey: "issue:145",
      issue: { number: 145, url: "https://github.com/acme/shop/issues/145" },
      pr: { number: 245, url: "https://github.com/acme/shop/pull/245", state: "open" },
      score: null,
      sessionId: null,
      reviewerSessionId: null,
      activeSessionId: null,
      stage: "escalated",
      step: "merge",
      type: "feature",
      trust: "trusted",
      author: "octocat",
      source: "issue",
      specApproval: null,
      attempts: 0,
      reason: "Touches protected path src/payments/**",
      note: null,
      failureKind: null,
      stepSince: AT,
      mergedAt: null,
      finishedAt: null,
      checks: null,
      ownedPr: { number: 245, url: "https://github.com/acme/shop/pull/245", state: "open" },
      recovering: false,
      cost: null,
      updatedAt: AT,
    };
    const f = FactoryStatus.parse({
      projectId: "p-storefront",
      mode: "software_factory",
      experimental: true,
      loopState: "building",
      pausedReason: null,
      killSwitch: false,
      globalKillSwitch: false,
      limits: FactoryLimits.parse({ dailyBudget: { usd: 25 } }),
      tuning: {},
      spendToday: { usd: 4.5, tokens: 50000 },
      mergesToday: 1,
      consecutiveFailures: 0,
      activeSessions: 1,
      backlog: [],
      inProgress: [escalated],
      mergeChecks: [],
      recent: [],
      visionExists: true,
      lastDigest: null,
      lastTickAt: AT,
    });
    const pipeline = viewPipeline(f, new Map(), NOW);

    renderWithClient(
      <PipelineBoard f={f} pipeline={pipeline} now={NOW} onOpen={() => {}} />,
      undefined,
      {
        withRouter: true,
      },
    );

    const needsLane = await screen.findByTestId("factory-view-needs-you");
    const board = screen.getByTestId("factory-view-pipeline");
    expect(
      Boolean(needsLane.compareDocumentPosition(board) & Node.DOCUMENT_POSITION_FOLLOWING),
    ).toBe(true);
    const stages = within(board).getAllByTestId("factory-view-stage");
    expect(stages).toHaveLength(6);
    for (const stage of stages) {
      expect(stage.className).toContain("lane");
    }
  });

  it("renders FactoryItemPage with .kv metadata and protected_paths authority boundary check", async () => {
    const client = createMockClient();
    const item = FactoryItem.parse({
      id: "fw-boundary",
      projectId: "p-storefront",
      workKey: "issue:145",
      title: "Update payment retry window",
      summary: "Adjust retry timing",
      source: "issue",
      area: null,
      acceptanceCriteria: [],
      score: null,
      stage: "escalated",
      type: "feature",
      issue: { number: 145, url: "https://github.com/acme/shop/issues/145" },
      pr: { number: 245, url: "https://github.com/acme/shop/pull/245", state: "open" },
      builderSessionId: null,
      builderProvider: "claude",
      reviewerSessionId: null,
      reviewerProvider: "codex",
      reviewerNote: null,
      review: null,
      checks: [
        makeCheck({ name: "ci", state: "pass" }),
        makeCheck({
          name: "protected_paths",
          state: "fail",
          escalate: true,
          detail: "Touches src/payments/**",
        }),
      ],
      attempts: 0,
      reason: "Protected area touched",
      note: null,
      mergeSha: null,
      revertOf: null,
      triageRequestedAt: null,
      investigation: null,
      specApproval: null,
      createdAt: AT,
      updatedAt: AT,
      mergedAt: null,
      finishedAt: null,
    });
    vi.spyOn(client.factory, "item").mockResolvedValue({ item, cost: null });

    const { container } = renderWithClient(
      <FactoryItemPage projectId="p-storefront" itemId="fw-boundary" />,
      client,
      { withRouter: true },
    );

    const checks = await screen.findByTestId("item-checks");
    expect(
      checks.querySelector('[data-check="protected_paths"][data-boundary="refusal"]'),
    ).toBeTruthy();
    expect(container.querySelector("dl.kv")).toBeTruthy();
  });

  it("renders VisionPage split layout with live 5-section status panel, protected paths, and achromatic save CTA", async () => {
    const client = createMockClient();
    const { container } = renderWithClient(<VisionPage projectId="p-storefront" />, client, {
      withRouter: true,
    });

    const preview = await screen.findByTestId("vision-preview");
    expect(screen.getByTestId("vision-editor")).toBeTruthy();
    expect(preview.querySelector("dl.kv")).toBeTruthy();
    expect(preview.querySelectorAll(".check[data-section]")).toHaveLength(5);
    expect(screen.getByTestId("protected-globs")).toBeTruthy();
    const saveBtn = container.querySelector('button[data-variant="action"]');
    expect(saveBtn).toBeTruthy();
  });
});
