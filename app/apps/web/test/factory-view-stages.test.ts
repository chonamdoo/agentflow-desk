import {
  FactoryLimits,
  type FactoryPrEntry,
  FactoryStatus,
  type FactoryWorkItem,
} from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { viewPipeline } from "@/components/factory-view/stages";

/**
 * Issue #181: the Factory view places every work item on one stage of the pipeline, puts what
 * waits on a person in its own lane, and shows the panel's figures.
 */

const NOW = new Date(2026, 10, 13, 15, 0, 0).getTime();
const minutesAgo = (m: number) => new Date(NOW - m * 60_000).toISOString();
const url = (n: number) => `https://github.com/acme/shop/issues/${n}`;
const prRef = (n: number, state: "open" | "merged" | "closed" = "open") => ({
  number: n,
  url: `https://github.com/acme/shop/pull/${n}`,
  state,
});

function w(id: string, n: number, patch: Partial<FactoryWorkItem>): FactoryWorkItem {
  return {
    id,
    title: `Item ${n}`,
    workKey: `issue:${n}`,
    issue: { number: n, url: url(n) },
    pr: null,
    score: null,
    sessionId: null,
    reviewerSessionId: null,
    activeSessionId: null,
    stage: "building",
    step: "implement",
    type: "feature",
    trust: "trusted",
    author: "octocat",
    source: "issue",
    specApproval: null,
    attempts: 0,
    reason: null,
    note: null,
    failureKind: null,
    stepSince: minutesAgo(10),
    mergedAt: null,
    finishedAt: null,
    checks: null,
    ownedPr: null,
    recovering: false,
    cost: null,
    updatedAt: minutesAgo(1),
    ...patch,
  };
}

const pr = (itemId: string, n: number, patch: Partial<FactoryPrEntry>): FactoryPrEntry => ({
  itemId,
  title: `PR ${n}`,
  pr: prRef(n),
  state: "checking",
  queuePosition: null,
  note: null,
  ...patch,
});

function status(patch: Partial<FactoryStatus> = {}): FactoryStatus {
  return FactoryStatus.parse({
    projectId: "p1",
    mode: "dark_factory",
    experimental: true,
    loopState: "building",
    pausedReason: null,
    killSwitch: false,
    globalKillSwitch: false,
    limits: FactoryLimits.parse({ dailyBudget: { usd: 20 }, autoMerge: true }),
    tuning: {},
    spendToday: { usd: 12, tokens: 900_000 },
    mergesToday: 2,
    consecutiveFailures: 1,
    activeSessions: 2,
    backlog: [],
    inProgress: [],
    mergeChecks: [],
    recent: [],
    visionExists: true,
    lastDigest: null,
    lastTickAt: null,
    ...patch,
  });
}

describe("finished work beyond the recent list (#181)", () => {
  it("shows escalations, open failures and today's merges that 30 newer results pushed out", () => {
    const newer = Array.from({ length: 30 }, (_, n) =>
      w(`rejected-${n}`, 200 + n, { stage: "rejected", step: "stopped" }),
    );
    const viewRecent = [
      w("escalated", 40, {
        stage: "escalated",
        step: "merge",
        finishedAt: minutesAgo(60 * 24 * 9),
      }),
      w("open-fail", 41, {
        stage: "failed",
        step: "stopped",
        pr: prRef(41),
        finishedAt: minutesAgo(60 * 24 * 3),
      }),
      w("merged", 42, { stage: "merged", step: "done", mergedAt: minutesAgo(90) }),
    ];
    const p = viewPipeline(
      status({
        recent: newer,
        viewRecent,
        pullRequests: [pr("open-fail", 41, { state: "waiting_for_you" })],
      }),
      new Map(),
      NOW,
    );
    expect(p.needsYou.map((c) => c.item.id)).toEqual(["escalated", "open-fail"]);
    expect(p.stages.merged.map((c) => c.item.id)).toEqual(["merged"]);
    expect(p.needsPerson).toBe(2);
    expect(p.failed).toBe(1);
  });
});
