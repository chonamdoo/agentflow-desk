import {
  FactoryLimits,
  type FactoryPrEntry,
  FactoryStatus,
  type FactoryWorkItem,
} from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { type SessionInfo, viewPipeline } from "@/components/factory-view/stages";

const NOW = new Date(2026, 10, 14, 15, 0, 0).getTime();
const minutesAgo = (m: number) => new Date(NOW - m * 60_000).toISOString();

function item(id: string, n: number, patch: Partial<FactoryWorkItem> = {}): FactoryWorkItem {
  return {
    id,
    title: `Item ${n}`,
    workKey: `issue:${n}`,
    issue: { number: n, url: `https://github.com/acme/shop/issues/${n}` },
    pr: null,
    score: null,
    sessionId: null,
    reviewerSessionId: null,
    activeSessionId: null,
    stage: "verifying",
    step: "review",
    type: "feature",
    trust: "trusted",
    author: "octocat",
    source: "issue",
    specApproval: null,
    attempts: 0,
    reason: null,
    note: null,
    failureKind: null,
    stepSince: minutesAgo(30),
    mergedAt: null,
    finishedAt: null,
    checks: null,
    ownedPr: null,
    recovering: false,
    cost: null,
    updatedAt: minutesAgo(30),
    ...patch,
  };
}

function prEntry(itemId: string, n: number, patch: Partial<FactoryPrEntry> = {}): FactoryPrEntry {
  return {
    itemId,
    title: `PR ${n}`,
    pr: { number: n, url: `https://github.com/acme/shop/pull/${n}`, state: "open" },
    state: "waiting_for_you",
    queuePosition: null,
    note: null,
    ...patch,
  };
}

function emptyStatus(patch: Partial<FactoryStatus> = {}): FactoryStatus {
  return FactoryStatus.parse({
    projectId: "p-storefront",
    mode: "software_factory",
    experimental: true,
    loopState: "idle",
    pausedReason: null,
    killSwitch: false,
    globalKillSwitch: false,
    limits: FactoryLimits.parse({ dailyBudget: { usd: 20 } }),
    tuning: {},
    spendToday: { usd: 0, tokens: 0 },
    mergesToday: 0,
    consecutiveFailures: 0,
    activeSessions: 0,
    backlog: [],
    inProgress: [],
    mergeChecks: [],
    recent: [],
    viewRecent: [],
    pullRequests: [],
    visionExists: true,
    lastDigest: null,
    lastTickAt: null,
    ...patch,
  });
}

describe("Factory View Needs you vs non-actionable waits & superseded stops (#656)", () => {
  it("keeps retried live items, stuck draft PRs, and no-PR failures visible and avoids stale builder badges on merged cards", () => {
    const oldPrRef = {
      number: 701,
      url: "https://github.com/acme/shop/pull/701",
      state: "open" as const,
    };
    const stuckDraftRef = {
      number: 702,
      url: "https://github.com/acme/shop/pull/702",
      state: "draft" as const,
    };
    const mergedPrRef = {
      number: 703,
      url: "https://github.com/acme/shop/pull/703",
      state: "merged" as const,
    };

    const f = emptyStatus({
      inProgress: [
        item("retried-building", 71, {
          stage: "building",
          step: "implement",
          pr: null,
          ownedPr: null,
          reason: "Retried",
          sessionId: "s-builder",
          activeSessionId: "s-builder",
        }),
        item("retried-spec-wait", 72, {
          stage: "building",
          step: "analyze",
          pr: null,
          ownedPr: null,
          reason: "Retried",
          specApproval: "pending",
        }),
      ],
      recent: [
        item("stuck-draft", 73, {
          stage: "failed",
          step: "stopped",
          failureKind: "stuck",
          pr: stuckDraftRef,
          ownedPr: stuckDraftRef,
          reason: "Stuck after rebuild",
          finishedAt: minutesAgo(10),
        }),
        item("no-pr-dep-text", 74, {
          stage: "failed",
          step: "stopped",
          failureKind: "checks",
          pr: null,
          ownedPr: null,
          reason: "Waiting on prerequisite PR #40 before merge checks can pass",
          finishedAt: minutesAgo(10),
        }),
        item("merged-card", 75, {
          stage: "merged",
          step: "done",
          pr: mergedPrRef,
          sessionId: "s-old-builder",
          activeSessionId: null,
          mergedAt: minutesAgo(5),
        }),
      ],
      pullRequests: [
        prEntry("retried-building", 701, {
          pr: oldPrRef,
          state: "superseded",
          note: "Superseded: closes once the new pull request is open",
        }),
        prEntry("retried-spec-wait", 704, {
          pr: { ...oldPrRef, number: 704 },
          state: "superseded",
          note: "Superseded: closes once the new pull request is open",
        }),
        prEntry("stuck-draft", 702, {
          pr: stuckDraftRef,
          state: "stuck",
        }),
      ],
    });

    const sessions = new Map<string, SessionInfo>([
      ["s-builder", { status: "running", progress: "Rebuilding", provider: "Codex" }],
      ["s-old-builder", { status: "completed", progress: null, provider: "Codex" }],
    ]);

    const p = viewPipeline(f, sessions, NOW);
    expect(p.superseded).toHaveLength(0);
    expect(p.stages.building.map((c) => c.item.id)).toEqual(["retried-building"]);
    expect(p.needsYou.map((c) => [c.item.id, c.need?.kind, c.state])).toEqual([
      ["retried-spec-wait", "approve_spec", "person"],
      ["stuck-draft", "retry", "person"],
      ["no-pr-dep-text", "retry_or_dismiss", "failed"],
    ]);
    expect(p.stages.merged.map((c) => [c.item.id, c.ownerLabel])).toEqual([
      ["merged-card", "Author @octocat"],
    ]);
  });
});
