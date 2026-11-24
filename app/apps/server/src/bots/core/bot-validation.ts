import type { DatabaseSync } from "node:sqlite";
import {
  type ActionClass,
  type ApprovalChannel,
  type AutonomyLevel,
  type BotGuard,
  type GuardMode,
  isValidIanaTimeZone,
  validateProviderEndpoint,
} from "../../../../../packages/contracts/src/bots";
import {
  extractWriteScopePatterns,
  GENERAL_APPROVAL_TTL_SEC,
  HIGH_RISK_APPROVAL_TTL_SEC,
  matchesNormalizedGlob,
  normalizeWorkspacePath,
} from "../policy/policy-engine";

export class BotStoreError extends Error {
  readonly code: string;
  constructor(code: string, message: string) {
    super(message);
    this.name = "BotStoreError";
    this.code = code;
  }
}

export interface CapabilityInput {
  readonly capability: string;
  readonly scopeJson: string;
}

export type GuardInput = Omit<BotGuard, "botId">;

export function runInImmediateTx<T>(db: DatabaseSync, fn: () => T): T {
  db.exec("BEGIN IMMEDIATE;");
  try {
    const result = fn();
    db.exec("COMMIT;");
    return result;
  } catch (error) {
    if (db.isTransaction) {
      db.exec("ROLLBACK;");
    }
    throw error;
  }
}

export function runInReadTx<T>(db: DatabaseSync, fn: () => T): T {
  if (db.isTransaction) {
    return fn();
  }
  db.exec("BEGIN DEFERRED;");
  try {
    const result = fn();
    db.exec("COMMIT;");
    return result;
  } catch (error) {
    if (db.isTransaction) {
      db.exec("ROLLBACK;");
    }
    throw error;
  }
}

export function formatDayKeyInTimeZone(nowMs: number, tz: string): string {
  if (!isValidIanaTimeZone(tz)) {
    throw new BotStoreError("invalid_timezone", `Invalid IANA timezone '${tz}'`);
  }
  return new Intl.DateTimeFormat("en-CA", {
    timeZone: tz,
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  }).format(new Date(nowMs));
}

export function assertValidProviderEndpoint(
  harness: string,
  endpoint: string | null,
  allowedEndpointHosts: readonly string[],
): void {
  const err = validateProviderEndpoint(harness, endpoint, allowedEndpointHosts);
  if (err !== null) {
    throw new BotStoreError("invalid_provider_endpoint", err);
  }
}

export function getMaxApprovalTtlSec(actionClass: ActionClass): number {
  return actionClass === "financial" || actionClass === "destructive"
    ? HIGH_RISK_APPROVAL_TTL_SEC
    : GENERAL_APPROVAL_TTL_SEC;
}

export function assertApprovalChannelAuthorized(
  actionClass: ActionClass,
  channel: ApprovalChannel,
  opts: { readonly biometricVerified?: boolean; readonly tainted?: boolean } = {},
): void {
  if (channel === "desktop") return;
  if (channel === "mobile") {
    if (
      (actionClass === "financial" || actionClass === "destructive") &&
      opts.biometricVerified !== true
    ) {
      throw new BotStoreError(
        "channel_requires_biometric",
        `Mobile approval for '${actionClass}' requires biometric verification`,
      );
    }
    return;
  }
  if (
    actionClass === "financial" ||
    actionClass === "destructive" ||
    actionClass === "credential_fill" ||
    (actionClass === "af_delegate" && opts.tainted === true)
  ) {
    throw new BotStoreError(
      "channel_not_authorized_for_class",
      `Channel '${channel}' cannot approve '${actionClass}' actions`,
    );
  }
}

const GUARD_STRICTNESS: Readonly<Record<GuardMode, number>> = Object.freeze({
  daily_allowance: 0,
  ask_every_time: 1,
  deny: 2,
});

function patternToPrefix(pat: string): string | null {
  const clean = pat.startsWith("./") ? pat.slice(2) : pat;
  if (clean.endsWith(`/${"*".repeat(2)}`)) {
    return normalizeWorkspacePath(clean.slice(0, -3));
  }
  return null;
}

function isPatternCoveredByParent(childPat: string, parentPats: readonly string[]): boolean {
  if (parentPats.includes(childPat)) return true;
  const childPrefix = patternToPrefix(childPat);
  if (childPrefix !== null) {
    for (const parentPat of parentPats) {
      const parentPrefix = patternToPrefix(parentPat);
      if (
        parentPrefix !== null &&
        (childPrefix === parentPrefix || childPrefix.startsWith(`${parentPrefix}/`))
      ) {
        return true;
      }
    }
    return false;
  }
  if (childPat.includes("*")) {
    return false;
  }
  const normalizedLeaf = normalizeWorkspacePath(childPat);
  if (normalizedLeaf === null) return false;
  return parentPats.some((p) => matchesNormalizedGlob(normalizedLeaf, p));
}

function canonicalJsonEqual(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (typeof a !== typeof b || a === null || b === null) return false;
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((item, idx) => canonicalJsonEqual(item, b[idx]));
  }
  if (typeof a === "object" && typeof b === "object" && !Array.isArray(a) && !Array.isArray(b)) {
    const keysA = Object.keys(a as Record<string, unknown>).sort();
    const keysB = Object.keys(b as Record<string, unknown>).sort();
    if (keysA.length !== keysB.length) return false;
    return keysA.every(
      (k, idx) =>
        k === keysB[idx] &&
        canonicalJsonEqual((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k]),
    );
  }
  return false;
}

export function isScopeSubset(childScopeJson: string, parentScopeJson: string): boolean {
  let childParsed: unknown;
  let parentParsed: unknown;
  try {
    childParsed = JSON.parse(childScopeJson);
    parentParsed = JSON.parse(parentScopeJson);
  } catch {
    return false;
  }
  if (canonicalJsonEqual(childParsed, parentParsed)) {
    return true;
  }
  const childPatterns = extractWriteScopePatterns(childScopeJson);
  const parentPatterns = extractWriteScopePatterns(parentScopeJson);
  if (childPatterns !== null && parentPatterns !== null) {
    return childPatterns.every((cp) => isPatternCoveredByParent(cp, parentPatterns));
  }
  if (
    typeof childParsed === "object" &&
    childParsed !== null &&
    typeof parentParsed === "object" &&
    parentParsed !== null &&
    !Array.isArray(childParsed) &&
    !Array.isArray(parentParsed)
  ) {
    const childObj = childParsed as Record<string, unknown>;
    const parentObj = parentParsed as Record<string, unknown>;
    const listKeys = ["origins", "repos", "targets", "recipients"] as const;
    for (const key of listKeys) {
      if (Array.isArray(childObj[key]) && Array.isArray(parentObj[key])) {
        const parentSet = new Set(parentObj[key] as unknown[]);
        return (childObj[key] as unknown[]).every((item) => parentSet.has(item));
      }
    }
  }
  return false;
}

export function findEphemeralHierarchyViolation(params: {
  readonly parentLevel: AutonomyLevel;
  readonly childLevel: AutonomyLevel;
  readonly parentCaps: readonly CapabilityInput[];
  readonly childCaps: readonly CapabilityInput[];
  readonly parentGuards: readonly GuardInput[];
  readonly childGuards: readonly GuardInput[];
}): { readonly code: string; readonly message: string } | null {
  if (params.childLevel > params.parentLevel) {
    return {
      code: "ephemeral_level_exceeds_parent",
      message: `Ephemeral autonomyLevel (${params.childLevel}) exceeds parent (${params.parentLevel})`,
    };
  }

  const parentCapMap = new Map(params.parentCaps.map((c) => [c.capability, c.scopeJson]));
  for (const childCap of params.childCaps) {
    const parentScope = parentCapMap.get(childCap.capability);
    if (parentScope === undefined) {
      return {
        code: "ephemeral_capability_exceeds_parent",
        message: `Ephemeral capability '${childCap.capability}' is not granted to parent`,
      };
    }
    if (!isScopeSubset(childCap.scopeJson, parentScope)) {
      return {
        code: "ephemeral_scope_exceeds_parent",
        message: `Ephemeral capability '${childCap.capability}' scope is not a subset of parent scope`,
      };
    }
  }

  const parentGuardMap = new Map(params.parentGuards.map((g) => [g.guard, g]));
  const childGuardMap = new Map(params.childGuards.map((g) => [g.guard, g]));
  const allGuardKeys = new Set([...parentGuardMap.keys(), ...childGuardMap.keys()]);

  for (const key of allGuardKeys) {
    const parentGuard = parentGuardMap.get(key);
    const childGuard = childGuardMap.get(key);
    const parentMode: GuardMode = parentGuard?.mode ?? "ask_every_time";
    const childMode: GuardMode = childGuard?.mode ?? "ask_every_time";

    if (GUARD_STRICTNESS[childMode] < GUARD_STRICTNESS[parentMode]) {
      return {
        code: "ephemeral_guard_weaker_than_parent",
        message: `Ephemeral guard '${key}' (${childMode}) is weaker than parent (${parentMode})`,
      };
    }
    if (parentMode === "daily_allowance" && childMode === "daily_allowance") {
      const parentCap = parentGuard?.dailyCap ?? 0;
      const childCap = childGuard?.dailyCap ?? Number.POSITIVE_INFINITY;
      if (childCap > parentCap) {
        return {
          code: "ephemeral_guard_cap_exceeds_parent",
          message: `Ephemeral guard '${key}' dailyCap (${childCap}) exceeds parent (${parentCap})`,
        };
      }
    }
    if (parentGuard && parentGuard.perActionCapMinor !== null) {
      const childPerAction = childGuard?.perActionCapMinor ?? null;
      if (childPerAction === null || childPerAction > parentGuard.perActionCapMinor) {
        return {
          code: "ephemeral_guard_per_action_exceeds_parent",
          message: `Ephemeral guard '${key}' perActionCapMinor exceeds parent`,
        };
      }
    }
  }

  return null;
}
