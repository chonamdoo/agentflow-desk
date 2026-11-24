import {
  type ActionClass,
  type ActionDescriptor,
  ActionDescriptorSchema,
  type BotGuard,
  type Decision,
  type PolicySnapshot,
  PolicySnapshotSchema,
} from "../../../../../packages/contracts/src/bots";

export const GENERAL_APPROVAL_TTL_SEC = 600;
export const HIGH_RISK_APPROVAL_TTL_SEC = 300;

const DECISION_RANK: Readonly<Record<Decision["kind"], number>> = Object.freeze({
  allow: 0,
  ask: 1,
  deny: 2,
});

const CLASS_SEVERITY: Readonly<Record<ActionClass, number>> = Object.freeze({
  read_local: 0,
  read_remote_verified: 1,
  read_remote: 2,
  draft_local: 3,
  write_scoped: 4,
  write_external: 5,
  af_delegate: 6,
  credential_fill: 7,
  bot_contact: 8,
  send: 9,
  financial: 10,
  destructive: 11,
});

export function mostRestrictive(...decisions: readonly Decision[]): Decision {
  if (decisions.length === 0) {
    return { kind: "deny", rule: "empty_decision_fail_closed" };
  }
  let winning = decisions[0] as Decision;
  for (let i = 1; i < decisions.length; i += 1) {
    const candidate = decisions[i];
    if (!candidate) continue;
    const winRank = DECISION_RANK[winning.kind];
    const candRank = DECISION_RANK[candidate.kind];
    if (candRank > winRank) {
      winning = candidate;
    } else if (
      candRank === winRank &&
      winning.kind === "ask" &&
      candidate.kind === "ask" &&
      candidate.approvalTtlSec < winning.approvalTtlSec
    ) {
      winning = candidate;
    }
  }
  return winning;
}

export interface ToolClassification {
  readonly effectiveClass: ActionClass;
  readonly reason: string;
  readonly guardKey?: string;
}

export function classifyAction(
  action: ActionDescriptor,
  snapshot: PolicySnapshot,
): ToolClassification {
  if (action.reversible === null) {
    return { effectiveClass: "destructive", reason: "unknown_reversibility_fail_closed" };
  }

  const registered = snapshot.registeredTools.find((t) => t.tool === action.tool);
  if (!registered) {
    return { effectiveClass: "destructive", reason: "unknown_tool_fail_closed" };
  }

  const connectorId = action.connectorId ?? registered.connectorId;
  let effectiveClass: ActionClass =
    CLASS_SEVERITY[action.class] >= CLASS_SEVERITY[registered.class]
      ? action.class
      : registered.class;

  if (connectorId !== undefined) {
    const conn = snapshot.connections.find((c) => c.connectorId === connectorId);
    if (!conn) {
      return { effectiveClass: "destructive", reason: "unregistered_connector_fail_closed" };
    }
    if (
      action.toolManifestSha256 === undefined ||
      action.toolManifestSha256 !== conn.toolManifestSha256
    ) {
      return { effectiveClass: "destructive", reason: "tool_manifest_sha256_mismatch" };
    }
    if (effectiveClass === "read_remote_verified" && !conn.verifiedReadOnly) {
      effectiveClass = "read_remote";
    }
  } else if (effectiveClass === "read_remote_verified") {
    effectiveClass = "read_remote";
  }

  if (
    (!action.reversible || !registered.reversible) &&
    effectiveClass !== "financial" &&
    effectiveClass !== "send" &&
    effectiveClass !== "bot_contact" &&
    effectiveClass !== "credential_fill" &&
    effectiveClass !== "af_delegate"
  ) {
    effectiveClass = "destructive";
  }

  return {
    effectiveClass,
    reason: "static_registry",
    guardKey: action.guardKey ?? registered.guardKey,
  };
}

function findMatchingGuard(
  snapshot: PolicySnapshot,
  effectiveClass: ActionClass,
  guardKey: string | undefined,
): BotGuard | undefined {
  if (guardKey !== undefined) {
    const exact = snapshot.guards.find((g) => g.guard === guardKey);
    if (exact) return exact;
  }
  return snapshot.guards.find((g) => g.guard === effectiveClass);
}

function evaluateLevelMatrix(
  effectiveClass: ActionClass,
  effectiveLevel: number,
  action: ActionDescriptor,
  snapshot: PolicySnapshot,
): Decision {
  switch (effectiveClass) {
    case "read_local":
      return { kind: "allow", rule: "matrix_read_local" };
    case "read_remote_verified":
      return { kind: "allow", rule: "matrix_read_remote_verified" };
    case "read_remote":
      return effectiveLevel >= 1
        ? { kind: "allow", rule: "matrix_read_remote_l1" }
        : { kind: "ask", rule: "matrix_read_remote_l0", approvalTtlSec: GENERAL_APPROVAL_TTL_SEC };
    case "draft_local":
      return effectiveLevel >= 1
        ? { kind: "allow", rule: "matrix_draft_local_l1" }
        : { kind: "ask", rule: "matrix_draft_local_l0", approvalTtlSec: GENERAL_APPROVAL_TTL_SEC };
    case "write_scoped":
      if (effectiveLevel >= 2 && snapshot.capabilities.some((c) => c.capability === "fs.write")) {
        return { kind: "allow", rule: "matrix_write_scoped_l2" };
      }
      return {
        kind: "ask",
        rule: "matrix_write_scoped_ask",
        approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
      };
    case "write_external":
      if (effectiveLevel >= 3) {
        return { kind: "allow", rule: "matrix_write_external_l3" };
      }
      if (
        effectiveLevel === 2 &&
        snapshot.scopedWriteExternalTargets.includes(action.target.value)
      ) {
        return { kind: "allow", rule: "matrix_write_external_l2_scoped" };
      }
      return {
        kind: "ask",
        rule: "matrix_write_external_ask",
        approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
      };
    case "af_delegate":
      if (effectiveLevel >= 3) {
        return { kind: "allow", rule: "matrix_af_delegate_l3" };
      }
      if (effectiveLevel === 2 && snapshot.allowedRepos.includes(action.target.value)) {
        return { kind: "allow", rule: "matrix_af_delegate_l2_repo" };
      }
      return {
        kind: "ask",
        rule: "matrix_af_delegate_ask",
        approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
      };
    case "credential_fill": {
      if (
        effectiveLevel >= 2 &&
        action.credentialId !== undefined &&
        snapshot.credentialGrants.some(
          (g) => g.credentialId === action.credentialId && g.origin === action.target.value,
        )
      ) {
        return { kind: "allow", rule: "matrix_credential_fill_granted" };
      }
      return {
        kind: "ask",
        rule: "matrix_credential_fill_ask",
        approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
      };
    }
    case "send":
    case "bot_contact":
      return { kind: "allow", rule: "matrix_delegated_to_guard" };
    case "financial":
      return {
        kind: "ask",
        rule: "matrix_financial_always_ask",
        approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
      };
    case "destructive":
      return {
        kind: "ask",
        rule: "matrix_destructive_always_ask",
        approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
      };
  }
}

function evaluateGuardRule(
  effectiveClass: ActionClass,
  action: ActionDescriptor,
  snapshot: PolicySnapshot,
  guardKey: string | undefined,
): Decision {
  const guard = findMatchingGuard(snapshot, effectiveClass, guardKey);
  if (guard?.mode === "deny") {
    return { kind: "deny", rule: `guard_deny:${guard.guard}` };
  }

  if (effectiveClass === "financial" || effectiveClass === "destructive") {
    return {
      kind: "ask",
      rule: `guard_high_risk_always_ask:${effectiveClass}`,
      approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
    };
  }

  if (
    guard !== undefined &&
    guard.perActionCapMinor !== null &&
    action.amount !== undefined &&
    action.amount.minor > guard.perActionCapMinor
  ) {
    return {
      kind: "ask",
      rule: `guard_per_action_cap_exceeded:${guard.guard}`,
      approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
    };
  }

  if (effectiveClass !== "send" && effectiveClass !== "bot_contact") {
    return { kind: "allow", rule: "guard_not_required" };
  }

  if (!guard || guard.mode === "ask_every_time") {
    return {
      kind: "ask",
      rule: `guard_ask_every_time:${guard?.guard ?? effectiveClass}`,
      approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
    };
  }

  if (effectiveClass === "send" && !snapshot.knownRecipients.includes(action.target.value)) {
    return {
      kind: "ask",
      rule: `guard_new_recipient:${guard.guard}`,
      approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
    };
  }

  const remaining = snapshot.guardRemainingByKey[guard.guard] ?? 0;
  if (remaining <= 0) {
    return {
      kind: "ask",
      rule: `guard_daily_cap_exhausted:${guard.guard}`,
      approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
    };
  }

  return { kind: "allow", rule: `guard_daily_allowance:${guard.guard}` };
}

function evaluateTaintRule(effectiveClass: ActionClass, action: ActionDescriptor): Decision {
  if (!action.taint) {
    return { kind: "allow", rule: "taint_clean" };
  }
  if (effectiveClass === "financial" || effectiveClass === "destructive") {
    return {
      kind: "ask",
      rule: `taint_high_risk_ask:${effectiveClass}`,
      approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
    };
  }
  if (
    effectiveClass === "send" ||
    effectiveClass === "write_external" ||
    effectiveClass === "credential_fill" ||
    effectiveClass === "af_delegate" ||
    (effectiveClass === "bot_contact" && action.inRoomHandoff !== true)
  ) {
    return {
      kind: "ask",
      rule: `taint_blocks_auto:${effectiveClass}`,
      approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
    };
  }
  return { kind: "allow", rule: "taint_ceiling_applied" };
}

export function decide(rawAction: ActionDescriptor, rawSnapshot: PolicySnapshot): Decision {
  const actionParsed = ActionDescriptorSchema.safeParse(rawAction);
  const snapshotParsed = PolicySnapshotSchema.safeParse(rawSnapshot);
  if (!actionParsed.success || !snapshotParsed.success) {
    return { kind: "deny", rule: "invalid_policy_input" };
  }

  const action = actionParsed.data;
  const snapshot = snapshotParsed.data;

  if (action.botId !== snapshot.botId) {
    return { kind: "deny", rule: "bot_id_mismatch" };
  }

  const estopDecision: Decision =
    snapshot.estop || snapshot.botState === "estopped"
      ? { kind: "deny", rule: "estop_active" }
      : snapshot.botState === "archived"
        ? { kind: "deny", rule: "bot_archived" }
        : snapshot.botState === "paused"
          ? { kind: "deny", rule: "bot_paused" }
          : { kind: "allow", rule: "bot_active" };

  const epochDecision: Decision =
    action.policyEpoch !== snapshot.policyEpoch
      ? { kind: "deny", rule: "stale_policy_epoch" }
      : { kind: "allow", rule: "epoch_current" };

  const classified = classifyAction(action, snapshot);
  const taintCeiling = action.taint ? 1 : 3;
  const effectiveLevel = Math.min(
    snapshot.autonomyLevel,
    snapshot.chainAuthorityCeiling,
    taintCeiling,
  );

  const matrixDecision = evaluateLevelMatrix(
    classified.effectiveClass,
    effectiveLevel,
    action,
    snapshot,
  );
  const guardDecision = evaluateGuardRule(
    classified.effectiveClass,
    action,
    snapshot,
    classified.guardKey,
  );
  const taintDecision = evaluateTaintRule(classified.effectiveClass, action);

  return mostRestrictive(
    estopDecision,
    epochDecision,
    matrixDecision,
    guardDecision,
    taintDecision,
  );
}
