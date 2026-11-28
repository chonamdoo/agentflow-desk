import { describe, expect, it } from "vitest";
import {
  classifyNonActionableWait,
  classifySupersededStop,
  extractWorkReference,
  FACTORY_FAILED_SHOWN_MS,
  FactoryDismissRequest,
  type FactoryNeedItem,
  factoryNeed,
  factoryNeedLabel,
} from "../src";

/** Issue #265: one definition of the factory work that waits on a person, and what it needs. */

const NOW = Date.parse("2026-11-14T12:00:00.000Z");
const ago = (ms: number) => new Date(NOW - ms).toISOString();
const item = (patch: Partial<FactoryNeedItem>): FactoryNeedItem => ({
  stage: "failed",
  failureKind: "checks",
  finishedAt: ago(60_000),
  updatedAt: ago(60_000),
  attempts: 0,
  ...patch,
});

describe("what factory work needs from a person (#265)", () => {
  it("names the action for each kind of work that waits on you", () => {
    const at = { now: NOW, ownsOpenPr: false };
    expect(factoryNeed(item({ stage: "escalated", failureKind: "stuck" }), at)).toBe("merge");
    expect(factoryNeed(item({ attempts: 3 }), { ...at, ownsOpenPr: true })).toBe("retry");
    expect(factoryNeed(item({}), at)).toBe("retry_or_dismiss");
    expect(factoryNeed(item({ stage: "building" }), { ...at, agentWaiting: true })).toBe("answer");
    expect(factoryNeed(item({ stage: "verifying" }), { ...at, prWaitsForYou: true })).toBe("merge");
    // A feature's spec waiting for approval (#363); a question to its agent comes first.
    expect(factoryNeed(item({ stage: "building" }), { ...at, specPending: true })).toBe(
      "approve_spec",
    );
    expect(
      factoryNeed(item({ stage: "building" }), { ...at, specPending: true, agentWaiting: true }),
    ).toBe("answer");
    // A stopped item's old spec waits for nothing.
    expect(factoryNeed(item({ stage: "rejected" }), { ...at, specPending: true })).toBeNull();
  });

  it("leaves out what the factory finishes or recovers by itself", () => {
    const at = { now: NOW, ownsOpenPr: false };
    // An infrastructure failure the loop still puts back.
    expect(factoryNeed(item({ failureKind: "infrastructure" }), { ...at, recovering: true })).toBe(
      null,
    );
    // A failure without a PR from before the last day.
    expect(factoryNeed(item({ finishedAt: ago(FACTORY_FAILED_SHOWN_MS + 1) }), at)).toBeNull();
    for (const stage of ["merged", "rejected", "reverted", "ignored", "building"] as const)
      expect(factoryNeed(item({ stage }), at)).toBeNull();
  });

  it("says what is needed in a few words", () => {
    expect(factoryNeedLabel("merge", { attempts: 0, prNumber: 12 })).toBe(
      "Review and merge PR #12",
    );
    expect(factoryNeedLabel("retry", { attempts: 2, prNumber: 12 })).toBe(
      "Retry: stopped after 2 revise rounds; step back and reconsider the approach",
    );
    expect(factoryNeedLabel("retry", { attempts: 1, prNumber: 12 })).toBe(
      "Retry: stopped after 1 review round",
    );
    expect(factoryNeedLabel("retry", { attempts: 0, prNumber: 12 })).toBe(
      "Retry: stopped with PR #12 open",
    );
    expect(factoryNeedLabel("retry_or_dismiss", { attempts: 0, prNumber: null })).toBe(
      "Retry or dismiss: stopped without a pull request",
    );
    expect(factoryNeedLabel("answer", { attempts: 0, prNumber: null })).toBe(
      "Answer the agent's question",
    );
    expect(factoryNeedLabel("approve_spec", { attempts: 0, prNumber: null })).toBe(
      "Approve the spec",
    );
  });

  it("round-trips a dismissal and its optional reason", () => {
    const req = { reason: "Not worth it" };
    expect(FactoryDismissRequest.parse(JSON.parse(JSON.stringify(req)))).toEqual(req);
    expect(FactoryDismissRequest.parse({})).toEqual({});
    expect(FactoryDismissRequest.safeParse({ reason: " " }).success).toBe(false);
  });

  it("excludes draft PRs, prerequisite waits, and superseded duplicates from Needs you (#656)", () => {
    const at = { now: NOW, ownsOpenPr: true };
    expect(
      factoryNeed(item({ stage: "verifying", failureKind: null }), {
        ...at,
        prWaitsForYou: true,
        prIsDraft: true,
      }),
    ).toBeNull();
    expect(
      factoryNeed(item({ stage: "failed", failureKind: "checks" }), {
        ...at,
        prIsDraft: true,
      }),
    ).toBeNull();
    expect(
      classifyNonActionableWait(item({ stage: "verifying", failureKind: null }), {
        prIsDraft: true,
      }),
    ).toBe("draft_pr");

    expect(
      factoryNeed(
        item({
          stage: "failed",
          failureKind: "checks",
          reason: "Waiting on prerequisite PR #40 before merge checks can pass",
        }),
        at,
      ),
    ).toBeNull();
    expect(
      factoryNeed(
        item({
          stage: "verifying",
          failureKind: null,
          note: "Blocked by dependency #88",
        }),
        { ...at, prWaitsForYou: true },
      ),
    ).toBeNull();
    expect(
      classifyNonActionableWait(
        item({ stage: "verifying", failureKind: null, note: "Blocked by dependency #88" }),
        {},
      ),
    ).toBe("dependency_wait");

    expect(
      factoryNeed(
        item({
          stage: "failed",
          reason: "Superseded by PR #123",
        }),
        { now: NOW, ownsOpenPr: false },
      ),
    ).toBeNull();
    expect(
      factoryNeed(
        item({
          stage: "failed",
          reason: "Intentionally stopped: duplicate of #42",
        }),
        { now: NOW, ownsOpenPr: false },
      ),
    ).toBeNull();
    expect(
      classifySupersededStop(item({ stage: "failed", reason: "Superseded by PR #123" })),
    ).toEqual({ originalRef: "PR #123" });
    expect(
      classifySupersededStop(
        item({ stage: "failed", reason: "Intentionally stopped: duplicate of #42" }),
      ),
    ).toEqual({ originalRef: "#42" });
    expect(extractWorkReference("Replaced by #77")).toBe("#77");

    expect(
      factoryNeed(
        item({ stage: "failed", reason: "The builder session stopped without a pull request" }),
        { now: NOW, ownsOpenPr: false },
      ),
    ).toBe("retry_or_dismiss");
    expect(
      factoryNeed(
        item({
          stage: "failed",
          reason:
            "The builder finished without a pull request (success: No pull request is needed)",
        }),
        { now: NOW, ownsOpenPr: false },
      ),
    ).toBe("retry_or_dismiss");
    expect(
      factoryNeed(item({ stage: "escalated", failureKind: "stuck" }), {
        ...at,
        prIsDraft: true,
      }),
    ).toBe("merge");
    expect(
      factoryNeed(item({ stage: "building", failureKind: null }), {
        ...at,
        prIsDraft: true,
        specPending: true,
      }),
    ).toBe("approve_spec");
    expect(
      factoryNeed(item({ stage: "building", failureKind: null }), {
        ...at,
        prIsDraft: true,
        agentWaiting: true,
      }),
    ).toBe("answer");
  });

  it("does not misclassify technical duplicate or dependency-check failures or escalated items", () => {
    const at = { now: NOW, ownsOpenPr: true };

    for (const reason of [
      "SQLITE_CONSTRAINT: duplicate column name 'status'",
      "TypeScript error TS2300: Duplicate identifier 'FactoryView'",
      "Postgres error: duplicate key value violates unique constraint",
      "Linker failed with duplicate symbol _main",
    ]) {
      expect(classifySupersededStop(item({ stage: "failed", reason }))).toBeNull();
      expect(factoryNeed(item({ stage: "failed", reason }), at)).toBe("retry");
    }

    for (const reason of [
      "Duplicate of #42",
      "Duplicate of PR #88",
      "Closed as duplicate",
      "Marked as a duplicate",
      "Duplicate PR opened for the same issue",
    ]) {
      expect(classifySupersededStop(item({ stage: "failed", reason }))).not.toBeNull();
      expect(factoryNeed(item({ stage: "failed", reason }), at)).toBeNull();
    }

    for (const reason of [
      "Dependency check failed: CVE-2026-1234 in lodash",
      "Dependency checks errored with exit code 1",
      "Prerequisite check failed: missing required tool",
      "Dependency issue in package.json lockfile",
      "Dependency merge conflict in Cargo.lock",
    ]) {
      expect(classifyNonActionableWait(item({ stage: "failed", reason }), {})).toBeNull();
      expect(factoryNeed(item({ stage: "failed", reason }), at)).toBe("retry");
    }

    for (const reason of [
      "Prerequisite check pending for PR #40",
      "Dependency PR #40 is not yet merged",
      "Prerequisite checks are not met",
      "Unmet prerequisite #40",
      "Pending dependency #88",
    ]) {
      expect(classifyNonActionableWait(item({ stage: "failed", reason }), {})).toBe(
        "dependency_wait",
      );
      expect(factoryNeed(item({ stage: "failed", reason }), at)).toBeNull();
    }

    expect(
      classifySupersededStop(item({ stage: "escalated", reason: "Superseded by PR #99" }), {
        superseded: true,
        prSuperseded: true,
        prNote: "Superseded by PR #99",
      }),
    ).toBeNull();
    expect(
      factoryNeed(item({ stage: "escalated", reason: "Superseded by PR #99" }), {
        ...at,
        superseded: true,
        prSuperseded: true,
      }),
    ).toBe("merge");

    for (const liveStage of ["candidate", "backlog", "building", "verifying"] as const) {
      expect(
        classifySupersededStop(item({ stage: liveStage, reason: "Retried" }), {
          prSuperseded: true,
          prNote: "Superseded: closes once the new pull request is open",
        }),
      ).toBeNull();
    }
    expect(
      factoryNeed(item({ stage: "building", failureKind: null, reason: "Retried" }), {
        now: NOW,
        ownsOpenPr: false,
        prSuperseded: true,
        prNote: "Superseded: closes once the new pull request is open",
        specPending: true,
      }),
    ).toBe("approve_spec");
    expect(
      factoryNeed(item({ stage: "building", failureKind: null, reason: "Retried" }), {
        now: NOW,
        ownsOpenPr: false,
        prSuperseded: true,
        agentWaiting: true,
      }),
    ).toBe("answer");

    expect(
      classifyNonActionableWait(item({ stage: "failed", failureKind: "stuck" }), {
        prIsDraft: true,
        ownsOpenPr: true,
      }),
    ).toBeNull();
    expect(
      factoryNeed(item({ stage: "failed", failureKind: "stuck" }), {
        ...at,
        prIsDraft: true,
      }),
    ).toBe("retry");

    expect(
      factoryNeed(
        item({
          stage: "failed",
          failureKind: "checks",
          reason: "Waiting on prerequisite PR #40 before merge checks can pass",
        }),
        { now: NOW, ownsOpenPr: false },
      ),
    ).toBe("retry_or_dismiss");

    for (const reason of [
      "check run superseded by newer push; CI failed",
      "Workflow run superseded by commit abc123",
    ]) {
      expect(classifySupersededStop(item({ stage: "failed", reason }))).toBeNull();
      expect(factoryNeed(item({ stage: "failed", reason }), at)).toBe("retry");
    }

    for (const reason of [
      "Timed out awaiting dependency installation",
      "Blocked by upstream rate limit",
      "Fix pending dependency upgrade",
    ]) {
      expect(classifyNonActionableWait(item({ stage: "failed", reason }), {})).toBeNull();
      expect(factoryNeed(item({ stage: "failed", reason }), at)).toBe("retry");
    }

    expect(
      classifySupersededStop(item({ stage: "failed", reason: "Stopped by operator, see #12" })),
    ).toEqual({ originalRef: null });
  });
});
