import { describe, expect, it } from "vitest";
import {
  AfReviewPolicy,
  AfReviewPolicyCandidate,
  AfReviewStatusResponse,
  UpdateAfReviewConfigRequest,
} from "../src/af-review";

describe("af-review contracts (#960 afdesk/9 + afdesk/6)", () => {
  it("parses full afdesk/9 status response with per-account policy and stack conflict metadata", () => {
    const parsed = AfReviewStatusResponse.parse({
      projectId: "proj-alpha",
      supportsReviewConfig: true,
      supportsPolicyConfig: true,
      kitCapabilities: ["afdesk/1", "afdesk/6", "afdesk/9"],
      floor: "cross_provider",
      required: 2,
      usableCount: 2,
      legacyMaxSlotCap: 2,
      runnerMaxParallelCap: 3,
      maxParallelCap: 3,
      recommendedMaxParallel: 2,
      effectiveMaxParallel: 2,
      independentProviderCount: 2,
      minRoundsCap: 1,
      maxRoundsCap: 3,
      drift: "none",
      revision: "rev-42",
      policy: {
        revision: "rev-42",
        parallel: true,
        max_rounds: 2,
        slots: [
          {
            id: "slot-1",
            primary: {
              provider: "claude",
              account_id: "acct-claude-1",
              model: "claude-opus-4-6",
              effort: "high",
            },
            backups: [
              { provider: "codex", account_id: "acct-codex-1", model: "gpt-5.4", effort: "medium" },
            ],
          },
          {
            id: "slot-2",
            primary: { provider: "codex", accountId: "acct-codex-2" },
            backups: [],
          },
        ],
      },
      hasExtendedPolicy: true,
      stackPolicies: [
        {
          stack: "rust",
          profile: "default",
          policy: {
            parallel: true,
            max_rounds: 2,
            slots: [{ id: "slot-1", primary: { provider: "claude", account_id: "acct-claude-1" } }],
          },
        },
      ],
      stackConflict: true,
      units: [
        {
          provider: "claude",
          usable: true,
          accountCount: 2,
          accountLabels: ["Work", "Personal"],
          accountIds: ["acct-claude-1", "acct-claude-2"],
        },
      ],
    });

    expect(parsed.supportsPolicyConfig).toBe(true);
    expect(parsed.revision).toBe("rev-42");
    expect(parsed.effectiveMaxParallel).toBe(2);
    expect(parsed.stackConflict).toBe(true);
    expect(parsed.policy?.max_rounds).toBe(2);
    expect(parsed.policy?.slots[1]?.primary.account_id).toBe("acct-codex-2");
    expect(parsed.units[0]?.accountIds).toEqual(["acct-claude-1", "acct-claude-2"]);
  });

  it("stays backward compatible with legacy afdesk/6 payloads", () => {
    const parsed = AfReviewStatusResponse.parse({
      projectId: "proj-legacy",
      supportsReviewConfig: true,
      kitCapabilities: ["afdesk/1", "afdesk/6"],
      declared: { slots: [{ provider: "claude" }], maxParallel: 1 },
      units: [{ provider: "claude", usable: true }],
    });
    expect(parsed.supportsReviewConfig).toBe(true);
    expect(parsed.supportsPolicyConfig).toBeUndefined();
    expect(parsed.policy).toBeUndefined();
  });

  it("rejects out-of-range max_rounds and empty slots", () => {
    expect(() =>
      AfReviewPolicy.parse({
        parallel: true,
        max_rounds: 0,
        slots: [{ id: "slot-1", primary: { provider: "claude", account_id: "default" } }],
      }),
    ).toThrow();
    expect(() =>
      AfReviewPolicy.parse({
        parallel: true,
        max_rounds: 4,
        slots: [{ id: "slot-1", primary: { provider: "claude", account_id: "default" } }],
      }),
    ).toThrow();
    expect(() =>
      AfReviewPolicy.parse({
        parallel: false,
        max_rounds: 2,
        slots: [],
      }),
    ).toThrow();
    expect(() =>
      AfReviewPolicyCandidate.parse({
        provider: "claude",
      }),
    ).toThrow();
    expect(() =>
      AfReviewPolicyCandidate.parse({
        provider: "claude",
        account_id: "   ",
      }),
    ).toThrow();
    expect(() =>
      AfReviewPolicyCandidate.parse({
        provider: "claude",
        accountId: "\t \n",
      }),
    ).toThrow();
  });

  it("accepts both afdesk/9 policy and afdesk/6 legacy update requests", () => {
    const ext = UpdateAfReviewConfigRequest.parse({
      projectId: "proj-1",
      revision: "rev-1",
      policy: {
        revision: "rev-1",
        parallel: true,
        max_rounds: 2,
        slots: [{ id: "slot-1", primary: { provider: "claude", account_id: "default" } }],
      },
    });
    expect("policy" in ext).toBe(true);

    const legacy = UpdateAfReviewConfigRequest.parse({
      projectId: "proj-1",
      slots: [{ provider: "claude" }],
      maxParallel: 1,
    });
    expect("slots" in legacy).toBe(true);
  });
});
