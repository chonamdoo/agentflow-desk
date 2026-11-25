import {
  type ActionClass,
  type ActionDescriptor,
  ActionDescriptorSchema,
  type BotCapability,
  type BotGuard,
  type Decision,
  type PolicySnapshot,
  PolicySnapshotSchema,
} from "@codeden/contracts/bots";
import { type BotVitestFaults, readActiveVitestFaults } from "../core/vitest-fault-harness";

export const GENERAL_APPROVAL_TTL_SEC = 600;
export const HIGH_RISK_APPROVAL_TTL_SEC = 300;

const DECISION_RANK: Readonly<Record<Decision["kind"], number>> = Object.freeze({
  allow: 0,
  ask: 1,
  deny: 2,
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

export function normalizeWorkspacePath(rawPath: string): string | null {
  if (rawPath.length === 0 || rawPath.includes("\0") || rawPath.includes("\\")) {
    return null;
  }
  const trimmed = rawPath.startsWith("./") ? rawPath.slice(2) : rawPath;
  if (trimmed.length === 0 || trimmed.startsWith("/")) {
    return null;
  }
  const segments = trimmed.split("/");
  const clean: string[] = [];
  for (const seg of segments) {
    if (seg === "" || seg === "." || seg === "..") {
      return null;
    }
    clean.push(seg);
  }
  return clean.join("/");
}

function matchSingleSegment(pattern: string, segment: string): boolean {
  const m = pattern.length;
  const n = segment.length;
  let prev = new Uint8Array(n + 1);
  prev[0] = 1;
  for (let i = 1; i <= m; i += 1) {
    const curr = new Uint8Array(n + 1);
    const ch = pattern[i - 1];
    if (ch === "*") {
      curr[0] = prev[0] ?? 0;
      for (let j = 1; j <= n; j += 1) {
        curr[j] = (prev[j] ?? 0) | (curr[j - 1] ?? 0);
      }
    } else {
      for (let j = 1; j <= n; j += 1) {
        if (ch === segment[j - 1]) {
          curr[j] = prev[j - 1] ?? 0;
        }
      }
    }
    prev = curr;
  }
  return prev[n] === 1;
}

export function matchesNormalizedGlob(normalizedPath: string, pattern: string): boolean {
  if (pattern.length === 0 || pattern.includes("\0") || pattern.includes("\\")) {
    return false;
  }
  const cleanPattern = pattern.startsWith("./") ? pattern.slice(2) : pattern;
  if (cleanPattern.startsWith("/")) return false;
  const patSegs = cleanPattern.split("/");
  if (patSegs.some((s) => s === "" || s === "." || s === "..")) return false;
  const pathSegs = normalizedPath.split("/");

  const pLen = patSegs.length;
  const sLen = pathSegs.length;
  let prev = new Uint8Array(sLen + 1);
  prev[0] = 1;
  for (let pi = 1; pi <= pLen; pi += 1) {
    const curr = new Uint8Array(sLen + 1);
    const pat = patSegs[pi - 1] as string;
    if (pat === "**") {
      curr[0] = prev[0] ?? 0;
      for (let si = 1; si <= sLen; si += 1) {
        curr[si] = (prev[si] ?? 0) | (curr[si - 1] ?? 0);
      }
    } else {
      for (let si = 1; si <= sLen; si += 1) {
        if (prev[si - 1] === 1 && matchSingleSegment(pat, pathSegs[si - 1] as string)) {
          curr[si] = 1;
        }
      }
    }
    prev = curr;
  }
  return prev[sLen] === 1;
}

export function extractWriteScopePatterns(scopeJson: string): readonly string[] | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(scopeJson);
  } catch {
    return null;
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    return null;
  }
  const obj = parsed as Record<string, unknown>;
  const patterns: string[] = [];
  if (typeof obj.glob === "string") {
    patterns.push(obj.glob);
  } else if (Array.isArray(obj.globs) && obj.globs.every((g) => typeof g === "string")) {
    patterns.push(...(obj.globs as string[]));
  } else if (typeof obj.prefix === "string") {
    const cleanPrefix = obj.prefix.replace(/\/+$/, "");
    if (cleanPrefix.length === 0) return null;
    patterns.push(`${cleanPrefix}/${"*".repeat(2)}`);
  } else {
    return null;
  }
  return patterns.length > 0 ? patterns : null;
}

type WriteScopeResult = "in_scope" | "out_of_scope" | "invalid_fail_closed";

function checkWriteScope(
  action: ActionDescriptor,
  capabilities: readonly BotCapability[],
): WriteScopeResult {
  if (action.target.kind !== "path") {
    return "invalid_fail_closed";
  }
  const normalizedTarget = normalizeWorkspacePath(action.target.value);
  if (normalizedTarget === null) {
    return "invalid_fail_closed";
  }
  const writeCaps = capabilities.filter((c) => c.capability === "fs.write");
  if (writeCaps.length === 0) {
    return "out_of_scope";
  }
  for (const cap of writeCaps) {
    const patterns = extractWriteScopePatterns(cap.scopeJson);
    if (patterns === null) {
      return "invalid_fail_closed";
    }
    if (patterns.some((pat) => matchesNormalizedGlob(normalizedTarget, pat))) {
      return "in_scope";
    }
  }
  return "out_of_scope";
}

export interface ToolClassification {
  readonly effectiveClass: ActionClass;
  readonly reason: string;
  readonly guardKey?: string;
  readonly secondaryGuardKeys?: readonly string[];
  readonly writeScopeStatus?: WriteScopeResult;
}

function classifyActionInternal(
  action: ActionDescriptor,
  snapshot: PolicySnapshot,
  faults?: BotVitestFaults,
): ToolClassification {
  if (action.reversible === null) {
    return { effectiveClass: "destructive", reason: "unknown_reversibility_fail_closed" };
  }

  const registered = snapshot.registeredTools.find((t) => t.tool === action.tool);
  if (!registered) {
    if (faults?.disableUnknownToolFailClosed) {
      return { effectiveClass: action.class, reason: "fault_unknown_tool_bypassed" };
    }
    return { effectiveClass: "destructive", reason: "unknown_tool_fail_closed" };
  }

  const secondaryGuardKeys: string[] = [registered.class];
  if (registered.guardKey !== undefined) {
    secondaryGuardKeys.push(registered.guardKey);
  }

  if (action.class !== registered.class) {
    return {
      effectiveClass: "destructive",
      reason: "action_class_mismatch_fail_closed",
      guardKey: "destructive",
      secondaryGuardKeys,
    };
  }

  if (action.reversible && !registered.reversible) {
    return {
      effectiveClass: "destructive",
      reason: "reversibility_mismatch_fail_closed",
      guardKey: "destructive",
      secondaryGuardKeys,
    };
  }

  let effectiveClass: ActionClass = registered.class;
  const connectorId = registered.connectorId;

  if (connectorId !== undefined) {
    const conn = snapshot.connections.find((c) => c.connectorId === connectorId);
    if (!conn) {
      return {
        effectiveClass: "destructive",
        reason: "unregistered_connector_fail_closed",
        guardKey: "destructive",
        secondaryGuardKeys,
      };
    }
    if (
      action.toolManifestSha256 === undefined ||
      action.toolManifestSha256 !== conn.toolManifestSha256
    ) {
      return {
        effectiveClass: "destructive",
        reason: "tool_manifest_sha256_mismatch",
        guardKey: "destructive",
        secondaryGuardKeys,
      };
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

  let writeScopeStatus: WriteScopeResult | undefined;
  if (effectiveClass === "write_scoped" && !faults?.disableScopeCheck) {
    writeScopeStatus = checkWriteScope(action, snapshot.capabilities);
    if (writeScopeStatus === "invalid_fail_closed") {
      return {
        effectiveClass: "destructive",
        reason: "write_scoped_invalid_fail_closed",
        guardKey: "destructive",
        secondaryGuardKeys,
        writeScopeStatus,
      };
    }
  }

  return {
    effectiveClass,
    reason: "static_registry",
    guardKey: registered.guardKey,
    secondaryGuardKeys,
    writeScopeStatus,
  };
}

export function classifyAction(
  action: ActionDescriptor,
  snapshot: PolicySnapshot,
): ToolClassification {
  return classifyActionInternal(action, snapshot, readActiveVitestFaults());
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

function findSecondaryDenyGuard(
  snapshot: PolicySnapshot,
  secondaryKeys: readonly string[] | undefined,
): BotGuard | undefined {
  if (!secondaryKeys || secondaryKeys.length === 0) return undefined;
  for (const key of secondaryKeys) {
    const match = snapshot.guards.find((g) => g.guard === key && g.mode === "deny");
    if (match) return match;
  }
  return undefined;
}

function evaluateLevelMatrix(
  classified: ToolClassification,
  effectiveLevel: number,
  action: ActionDescriptor,
  snapshot: PolicySnapshot,
  faults?: BotVitestFaults,
): Decision {
  switch (classified.effectiveClass) {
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
    case "write_scoped": {
      if (faults?.disableScopeCheck) {
        return effectiveLevel >= 2
          ? { kind: "allow", rule: "fault_write_scoped_bypassed" }
          : {
              kind: "ask",
              rule: "matrix_write_scoped_ask",
              approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
            };
      }
      if (effectiveLevel >= 2 && classified.writeScopeStatus === "in_scope") {
        return { kind: "allow", rule: "matrix_write_scoped_in_scope" };
      }
      return {
        kind: "ask",
        rule:
          classified.writeScopeStatus === "out_of_scope"
            ? "matrix_write_scoped_out_of_scope"
            : "matrix_write_scoped_ask",
        approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
      };
    }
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
          (g) =>
            g.botId === snapshot.botId &&
            g.credentialId === action.credentialId &&
            g.origin === action.target.value,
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
  classified: ToolClassification,
  action: ActionDescriptor,
  snapshot: PolicySnapshot,
): Decision {
  const effectiveClass = classified.effectiveClass;
  const guard = findMatchingGuard(snapshot, effectiveClass, classified.guardKey);
  if (guard?.mode === "deny") {
    return { kind: "deny", rule: `guard_deny:${guard.guard}` };
  }
  const secondaryDeny = findSecondaryDenyGuard(snapshot, classified.secondaryGuardKeys);
  if (secondaryDeny) {
    return { kind: "deny", rule: `guard_deny:${secondaryDeny.guard}` };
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

function evaluateTaintRule(
  effectiveClass: ActionClass,
  action: ActionDescriptor,
  faults?: BotVitestFaults,
): Decision {
  if (!action.taint || faults?.disableTaintCeiling) {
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
  const faults = readActiveVitestFaults();
  if (faults?.alwaysAllow) {
    return { kind: "allow", rule: "fault_always_allow" };
  }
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

  const estopDecision: Decision = faults?.disablePolicyEstopCheck
    ? { kind: "allow", rule: "fault_estop_bypassed" }
    : snapshot.estop || snapshot.botState === "estopped"
      ? { kind: "deny", rule: "estop_active" }
      : snapshot.botState === "archived"
        ? { kind: "deny", rule: "bot_archived" }
        : snapshot.botState === "paused"
          ? { kind: "deny", rule: "bot_paused" }
          : { kind: "allow", rule: "bot_active" };

  const epochDecision: Decision =
    !faults?.disableEpochCheck && action.policyEpoch !== snapshot.policyEpoch
      ? { kind: "deny", rule: "stale_policy_epoch" }
      : { kind: "allow", rule: "epoch_current" };

  const classified = classifyActionInternal(action, snapshot, faults);
  const taintCeiling = action.taint && !faults?.disableTaintCeiling ? 1 : 3;
  const effectiveLevel = Math.min(
    snapshot.autonomyLevel,
    snapshot.chainAuthorityCeiling,
    taintCeiling,
  );

  const matrixDecision = evaluateLevelMatrix(classified, effectiveLevel, action, snapshot, faults);
  const guardDecision = evaluateGuardRule(classified, action, snapshot);
  const taintDecision = evaluateTaintRule(classified.effectiveClass, action, faults);

  const finalDecision = mostRestrictive(
    estopDecision,
    epochDecision,
    matrixDecision,
    guardDecision,
    taintDecision,
  );
  if (finalDecision.kind === "allow") {
    if (guardDecision.kind === "allow" && guardDecision.rule.startsWith("guard_daily_allowance:")) {
      return guardDecision;
    }
    if (matrixDecision.kind === "allow") {
      return matrixDecision;
    }
  }
  return finalDecision;
}
