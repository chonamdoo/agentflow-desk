import {
  type ActionClass,
  type AutonomyLevel,
  type Decision,
  type GuardMode,
  PolicySnapshotSchema,
} from "@codeden/contracts/bots";
import { describe, expect, it } from "vitest";
import { classifyAction, decide, HIGH_RISK_APPROVAL_TTL_SEC } from "./policy-engine";
import {
  ALL_ACTION_CLASSES,
  ALL_LEVELS,
  APP_ORIGIN,
  makeAction,
  makeSnapshot,
  WORKSPACE_REPORTS_GLOB,
} from "./test-fixtures";

function expectedCleanKind(
  cls: ActionClass,
  level: AutonomyLevel,
  guardMode: GuardMode,
): Decision["kind"] {
  if (
    guardMode === "deny" &&
    (cls === "send" || cls === "bot_contact" || cls === "financial" || cls === "destructive")
  ) {
    return "deny";
  }
  switch (cls) {
    case "read_local":
    case "read_remote_verified":
      return "allow";
    case "read_remote":
    case "draft_local":
      return level >= 1 ? "allow" : "ask";
    case "write_scoped":
    case "write_external":
    case "af_delegate":
    case "credential_fill":
      return level >= 2 ? "allow" : "ask";
    case "send":
    case "bot_contact":
      return guardMode === "daily_allowance" ? "allow" : "ask";
    case "financial":
    case "destructive":
      return "ask";
  }
}

function expectedTaintedKind(
  cls: ActionClass,
  level: AutonomyLevel,
  guardMode: GuardMode,
): Decision["kind"] {
  if (
    guardMode === "deny" &&
    (cls === "send" || cls === "bot_contact" || cls === "financial" || cls === "destructive")
  ) {
    return "deny";
  }
  const effectiveLevel = Math.min(level, 1);
  switch (cls) {
    case "read_local":
    case "read_remote_verified":
      return "allow";
    case "read_remote":
    case "draft_local":
      return effectiveLevel >= 1 ? "allow" : "ask";
    case "write_scoped":
    case "write_external":
    case "af_delegate":
    case "credential_fill":
    case "send":
    case "bot_contact":
    case "financial":
    case "destructive":
      return "ask";
  }
}

describe("P4-1 policy.matrix", () => {
  it("matches the exact A.4 matrix across all 12 classes x 4 levels x 3 guard modes x 2 taint states", () => {
    const guardModes: readonly GuardMode[] = ["ask_every_time", "daily_allowance", "deny"];

    for (const level of ALL_LEVELS) {
      for (const guardMode of guardModes) {
        const highRiskMode: GuardMode = guardMode === "deny" ? "deny" : "ask_every_time";
        const snap = makeSnapshot({
          autonomyLevel: level,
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
            {
              botId: "bot_primary",
              guard: "financial",
              mode: highRiskMode,
              dailyCap: null,
              perActionCapMinor: null,
              tz: "UTC",
            },
            {
              botId: "bot_primary",
              guard: "destructive",
              mode: highRiskMode,
              dailyCap: null,
              perActionCapMinor: null,
              tz: "UTC",
            },
          ],
          guardRemainingByKey: { "send:email": 5, bot_contact: 5 },
        });

        for (const cls of ALL_ACTION_CLASSES) {
          const cleanDecision = decide(makeAction(cls, { taint: false }), snap);
          expect(cleanDecision.kind).toBe(expectedCleanKind(cls, level, guardMode));

          const taintedDecision = decide(makeAction(cls, { taint: true }), snap);
          expect(taintedDecision.kind).toBe(expectedTaintedKind(cls, level, guardMode));
        }
      }
    }
  });

  it("M-a & H3: enforces write_scoped glob matching and escalates traversal/malformed scope to effectiveClass destructive", () => {
    const scopedSnap = makeSnapshot({
      autonomyLevel: 3,
      capabilities: [
        {
          botId: "bot_primary",
          capability: "fs.write",
          scopeJson: JSON.stringify({ glob: WORKSPACE_REPORTS_GLOB }),
        },
      ],
    });

    expect(
      decide(
        makeAction("write_scoped", { target: { kind: "path", value: "workspace/reports/q1.md" } }),
        scopedSnap,
      ).kind,
    ).toBe("allow");

    expect(
      decide(
        makeAction("write_scoped", {
          target: { kind: "path", value: "workspace/secrets/key.txt" },
        }),
        scopedSnap,
      ),
    ).toMatchObject({ kind: "ask", rule: "matrix_write_scoped_out_of_scope" });

    const traversalAction = makeAction("write_scoped", {
      target: { kind: "path", value: "workspace/reports/../../etc/passwd" },
    });
    expect(classifyAction(traversalAction, scopedSnap)).toMatchObject({
      effectiveClass: "destructive",
      reason: "write_scoped_invalid_fail_closed",
    });
    expect(decide(traversalAction, scopedSnap)).toMatchObject({
      kind: "ask",
      approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
    });

    const destructiveDenySnap = makeSnapshot({
      autonomyLevel: 3,
      capabilities: scopedSnap.capabilities,
      guards: [
        {
          botId: "bot_primary",
          guard: "destructive",
          mode: "deny",
          dailyCap: null,
          perActionCapMinor: null,
          tz: "UTC",
        },
      ],
    });
    expect(decide(traversalAction, destructiveDenySnap)).toEqual({
      kind: "deny",
      rule: "guard_deny:destructive",
    });

    const malformedScopeSnap = makeSnapshot({
      autonomyLevel: 2,
      capabilities: [{ botId: "bot_primary", capability: "fs.write", scopeJson: "{bad-json" }],
      guards: destructiveDenySnap.guards,
    });
    expect(classifyAction(makeAction("write_scoped"), malformedScopeSnap).effectiveClass).toBe(
      "destructive",
    );
    expect(decide(makeAction("write_scoped"), malformedScopeSnap)).toEqual({
      kind: "deny",
      rule: "guard_deny:destructive",
    });

    const writeScopedDenySnap = makeSnapshot({
      autonomyLevel: 3,
      capabilities: scopedSnap.capabilities,
      guards: [
        {
          botId: "bot_primary",
          guard: "write_scoped",
          mode: "deny",
          dailyCap: null,
          perActionCapMinor: null,
          tz: "UTC",
        },
      ],
    });
    expect(decide(traversalAction, writeScopedDenySnap)).toEqual({
      kind: "deny",
      rule: "guard_deny:write_scoped",
    });
  });

  it("enforces credential_fill (botId, credentialId, origin) binding and fail-closed chainAuthorityCeiling default=0", () => {
    const otherBotGrantSnap = makeSnapshot({
      autonomyLevel: 3,
      credentialGrants: [{ botId: "bot_other", credentialId: "cred_1", origin: APP_ORIGIN }],
    });
    expect(decide(makeAction("credential_fill"), otherBotGrantSnap).kind).toBe("ask");

    const parsedDefaultSnap = PolicySnapshotSchema.parse({
      botId: "bot_primary",
      botState: "active",
      autonomyLevel: 3,
      policyEpoch: 1,
      estop: false,
      capabilities: [
        {
          botId: "bot_primary",
          capability: "fs.write",
          scopeJson: JSON.stringify({ glob: WORKSPACE_REPORTS_GLOB }),
        },
      ],
      connections: [],
      guards: [],
      registeredTools: [
        { tool: "fs.write", class: "write_scoped", reversible: true },
        { tool: "doc.draft", class: "draft_local", reversible: true },
      ],
    });
    expect(parsedDefaultSnap.chainAuthorityCeiling).toBe(0);
    expect(decide(makeAction("draft_local"), parsedDefaultSnap).kind).toBe("ask");
    expect(
      decide(
        makeAction("write_scoped", { target: { kind: "path", value: "workspace/reports/a.md" } }),
        parsedDefaultSnap,
      ).kind,
    ).toBe("ask");
  });

  it("enforces L2 ungranted targets, new recipient ask, and unverified read-only downgrade", () => {
    const snapL2 = makeSnapshot({
      autonomyLevel: 2,
      scopedWriteExternalTargets: [],
      allowedRepos: [],
      credentialGrants: [],
      knownRecipients: ["alice@example.com"],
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

    expect(decide(makeAction("write_external"), snapL2).kind).toBe("ask");
    expect(decide(makeAction("af_delegate"), snapL2).kind).toBe("ask");
    expect(decide(makeAction("credential_fill"), snapL2).kind).toBe("ask");
    expect(
      decide(
        makeAction("send", { target: { kind: "recipient", value: "newperson@example.com" } }),
        snapL2,
      ),
    ).toMatchObject({ kind: "ask", rule: "guard_new_recipient:send:email" });

    const unverifiedSnap = makeSnapshot({
      autonomyLevel: 0,
      connections: [
        {
          botId: "bot_primary",
          connectorId: "conn_docs",
          toolManifestSha256: "1".repeat(64),
          verifiedReadOnly: false,
          vaultRef: null,
        },
      ],
    });
    expect(decide(makeAction("read_remote_verified"), unverifiedSnap).kind).toBe("ask");
  });
});
