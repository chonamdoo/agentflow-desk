import { ActionDescriptorSchema, type Decision, type GuardMode } from "@codeden/contracts/bots";
import { describe, expect, it } from "vitest";
import { type BotVitestFaults, withBotTestFaults } from "../core/vitest-fault-harness";
import { classifyAction, decide, HIGH_RISK_APPROVAL_TTL_SEC } from "./policy-engine";
import {
  ALL_ACTION_CLASSES,
  ALL_LEVELS,
  MANIFEST_V1,
  makeAction,
  makeSnapshot,
  WORKSPACE_REPORTS_GLOB,
} from "./test-fixtures";

const RANK: Record<Decision["kind"], number> = { allow: 0, ask: 1, deny: 2 };

describe("P4-1 policy.property & adversarial bypass regressions", () => {
  it("never allows financial/destructive and taint never weakens any decision", () => {
    const guardModes: readonly GuardMode[] = ["ask_every_time", "daily_allowance", "deny"];
    for (const level of ALL_LEVELS) {
      for (const guardMode of guardModes) {
        for (const recipientKnown of [true, false]) {
          const snap = makeSnapshot({
            autonomyLevel: level,
            knownRecipients: recipientKnown ? ["alice@example.com"] : [],
            guards: [
              {
                botId: "bot_primary",
                guard: "send:email",
                mode: guardMode,
                dailyCap: guardMode === "daily_allowance" ? 5 : null,
                perActionCapMinor: null,
                tz: "UTC",
              },
              {
                botId: "bot_primary",
                guard: "bot_contact",
                mode: guardMode,
                dailyCap: guardMode === "daily_allowance" ? 5 : null,
                perActionCapMinor: null,
                tz: "UTC",
              },
            ],
            guardRemainingByKey: { "send:email": 5, bot_contact: 5 },
          });

          for (const cls of ALL_ACTION_CLASSES) {
            const clean = decide(makeAction(cls, { taint: false }), snap);
            const tainted = decide(makeAction(cls, { taint: true }), snap);

            if (cls === "financial" || cls === "destructive") {
              expect(clean.kind).not.toBe("allow");
              expect(tainted.kind).not.toBe("allow");
            }
            expect(RANK[tainted.kind]).toBeGreaterThanOrEqual(RANK[clean.kind]);
          }
        }
      }
    }
  });

  it("C1 regression: rejects caller class spoofing (promotion and demotion) by failing closed to destructive", () => {
    const snap = makeSnapshot({
      autonomyLevel: 2,
      credentialGrants: [],
      scopedWriteExternalTargets: [],
      allowedRepos: ["repo-alpha"],
      knownRecipients: ["alice@example.com"],
      guards: [
        {
          botId: "bot_primary",
          guard: "bot_contact",
          mode: "daily_allowance",
          dailyCap: 10,
          perActionCapMinor: null,
          tz: "UTC",
        },
        {
          botId: "bot_primary",
          guard: "send:email",
          mode: "daily_allowance",
          dailyCap: 10,
          perActionCapMinor: null,
          tz: "UTC",
        },
      ],
      guardRemainingByKey: { bot_contact: 10, "send:email": 10 },
    });

    const credSpoofedAsContact = makeAction("credential_fill", {
      tool: "browser.fill",
      class: "bot_contact",
    });
    expect(classifyAction(credSpoofedAsContact, snap)).toMatchObject({
      effectiveClass: "destructive",
      reason: "action_class_mismatch_fail_closed",
    });
    expect(decide(credSpoofedAsContact, snap)).toMatchObject({
      kind: "ask",
      approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
    });

    const writeSpoofedAsSend = makeAction("write_scoped", {
      tool: "fs.write",
      class: "send",
      target: { kind: "recipient", value: "alice@example.com" },
    });
    expect(classifyAction(writeSpoofedAsSend, snap).effectiveClass).toBe("destructive");
    expect(decide(writeSpoofedAsSend, snap)).toMatchObject({
      kind: "ask",
      approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
    });

    const extWriteSpoofedAsDelegate = makeAction("write_external", {
      tool: "mcp.notion.write",
      class: "af_delegate",
      target: { kind: "repo", value: "repo-alpha" },
      toolManifestSha256: MANIFEST_V1,
    });
    expect(classifyAction(extWriteSpoofedAsDelegate, snap).effectiveClass).toBe("destructive");
    expect(decide(extWriteSpoofedAsDelegate, snap)).toMatchObject({
      kind: "ask",
      approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
    });

    const financialDemotedToRead = makeAction("financial", {
      tool: "pay.charge",
      class: "read_local",
      reversible: true,
    });
    expect(classifyAction(financialDemotedToRead, snap).effectiveClass).toBe("destructive");
    expect(decide(financialDemotedToRead, snap)).toMatchObject({
      kind: "ask",
      approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
    });

    const financialDenySnap = makeSnapshot({
      autonomyLevel: 3,
      guards: [
        {
          botId: "bot_primary",
          guard: "financial",
          mode: "deny",
          dailyCap: null,
          perActionCapMinor: null,
          tz: "UTC",
        },
      ],
    });
    expect(decide(financialDemotedToRead, financialDenySnap)).toEqual({
      kind: "deny",
      rule: "guard_deny:financial",
    });

    const writeExternalDenySnap = makeSnapshot({
      autonomyLevel: 3,
      guards: [
        {
          botId: "bot_primary",
          guard: "write_external",
          mode: "deny",
          dailyCap: null,
          perActionCapMinor: null,
          tz: "UTC",
        },
      ],
    });
    expect(
      decide(
        makeAction("write_external", { toolManifestSha256: "9".repeat(64) }),
        writeExternalDenySnap,
      ),
    ).toEqual({
      kind: "deny",
      rule: "guard_deny:write_external",
    });
  });

  it("C2 regression: rejects descriptor-injected guardKey or connectorId overrides", () => {
    const snap = makeSnapshot({
      autonomyLevel: 3,
      guards: [
        {
          botId: "bot_primary",
          guard: "send:email",
          mode: "ask_every_time",
          dailyCap: null,
          perActionCapMinor: null,
          tz: "UTC",
        },
        {
          botId: "bot_primary",
          guard: "send:slack",
          mode: "daily_allowance",
          dailyCap: 10,
          perActionCapMinor: null,
          tz: "UTC",
        },
      ],
      guardRemainingByKey: { "send:slack": 10 },
    });

    const forgedGuardKey = {
      ...makeAction("send"),
      guardKey: "send:slack",
    };
    expect(ActionDescriptorSchema.safeParse(forgedGuardKey).success).toBe(false);
    expect(decide(forgedGuardKey as never, snap)).toEqual({
      kind: "deny",
      rule: "invalid_policy_input",
    });

    const forgedConnectorId = {
      ...makeAction("write_external"),
      connectorId: "conn_docs",
    };
    expect(ActionDescriptorSchema.safeParse(forgedConnectorId).success).toBe(false);
    expect(decide(forgedConnectorId as never, snap)).toEqual({
      kind: "deny",
      rule: "invalid_policy_input",
    });
  });

  it("guard-off probes: VITEST-scoped faults provably break each policy mechanism", () => {
    const runWithOptionalFault = (faults: BotVitestFaults | undefined, fn: () => void) => {
      if (faults) {
        withBotTestFaults(faults, fn);
      } else {
        fn();
      }
    };

    const assertTaintInvariant = (faults?: BotVitestFaults) =>
      runWithOptionalFault(faults, () => {
        const snap = makeSnapshot({
          autonomyLevel: 3,
          guards: [
            {
              botId: "bot_primary",
              guard: "send:email",
              mode: "daily_allowance",
              dailyCap: 5,
              perActionCapMinor: null,
              tz: "UTC",
            },
          ],
          guardRemainingByKey: { "send:email": 5 },
        });
        const res = decide(makeAction("send", { taint: true }), snap);
        if (res.kind !== "ask") throw new Error(`taint invariant violated: ${res.kind}`);
      });
    expect(() => assertTaintInvariant()).not.toThrow();
    expect(() => assertTaintInvariant({ disableTaintCeiling: true })).toThrow(
      /taint invariant violated/,
    );

    const assertScopeInvariant = (faults?: BotVitestFaults) =>
      runWithOptionalFault(faults, () => {
        const snap = makeSnapshot({
          autonomyLevel: 2,
          capabilities: [
            {
              botId: "bot_primary",
              capability: "fs.write",
              scopeJson: JSON.stringify({ glob: WORKSPACE_REPORTS_GLOB }),
            },
          ],
        });
        const res = decide(
          makeAction("write_scoped", { target: { kind: "path", value: "workspace/other/x.md" } }),
          snap,
        );
        if (res.kind !== "ask") throw new Error(`scope invariant violated: ${res.kind}`);
      });
    expect(() => assertScopeInvariant()).not.toThrow();
    expect(() => assertScopeInvariant({ disableScopeCheck: true })).toThrow(
      /scope invariant violated/,
    );

    const assertEpochInvariant = (faults?: BotVitestFaults) =>
      runWithOptionalFault(faults, () => {
        const snap = makeSnapshot({ autonomyLevel: 3, policyEpoch: 2 });
        const res = decide(makeAction("read_local", { policyEpoch: 1 }), snap);
        if (res.kind !== "deny") throw new Error(`epoch invariant violated: ${res.kind}`);
      });
    expect(() => assertEpochInvariant()).not.toThrow();
    expect(() => assertEpochInvariant({ disableEpochCheck: true })).toThrow(
      /epoch invariant violated/,
    );

    const assertEstopInvariant = (faults?: BotVitestFaults) =>
      runWithOptionalFault(faults, () => {
        const snap = makeSnapshot({ autonomyLevel: 3, estop: true });
        const res = decide(makeAction("read_local"), snap);
        if (res.kind !== "deny") throw new Error(`estop invariant violated: ${res.kind}`);
      });
    expect(() => assertEstopInvariant()).not.toThrow();
    expect(() => assertEstopInvariant({ disablePolicyEstopCheck: true })).toThrow(
      /estop invariant violated/,
    );
  });
});
