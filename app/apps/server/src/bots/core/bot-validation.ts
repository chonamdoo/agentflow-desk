import type { DatabaseSync } from "node:sqlite";
import {
  type ActionClass,
  type ApprovalChannel,
  type AutonomyLevel,
  type BotConnection,
  type BotGuard,
  type GuardMode,
  isValidIanaTimeZone,
  validateProviderEndpoint,
} from "@codeden/contracts/bots";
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
export type ConnectionInput = Omit<BotConnection, "botId">;

export function isEstopFlagActive(db: DatabaseSync): boolean {
  const row = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
    | { value: string }
    | undefined;
  return row?.value === "1";
}

export function isEphemeralBotExpired(
  bot: { readonly kind: string; readonly expiresAt: number | null },
  nowMs: number,
): boolean {
  return bot.kind === "ephemeral" && bot.expiresAt !== null && bot.expiresAt <= nowMs;
}

let savepointSeq = 0;

export function runInImmediateTx<T>(db: DatabaseSync, fn: () => T): T {
  if (db.isTransaction) {
    savepointSeq += 1;
    const sp = `af_bots_sp_${savepointSeq}`;
    db.exec(`SAVEPOINT ${sp};`);
    try {
      const result = fn();
      db.exec(`RELEASE SAVEPOINT ${sp};`);
      return result;
    } catch (error) {
      if (db.isTransaction) {
        try {
          db.exec(`ROLLBACK TO SAVEPOINT ${sp};`);
          db.exec(`RELEASE SAVEPOINT ${sp};`);
        } catch (rbError) {
          throw new AggregateError([error, rbError], "savepoint_rollback_failed");
        }
      }
      throw error;
    }
  }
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

const MOBILE_NO_BIO_ALLOWLIST = new Set<ActionClass>([
  "read_local",
  "read_remote_verified",
  "read_remote",
  "draft_local",
  "write_scoped",
  "write_external",
  "send",
]);

const MESSENGER_REVERSIBLE_ALLOWLIST = new Set<ActionClass>([
  "read_local",
  "read_remote_verified",
  "read_remote",
  "draft_local",
  "write_scoped",
  "write_external",
]);

export function assertApprovalChannelAuthorized(
  actionClass: ActionClass,
  channel: ApprovalChannel,
  opts: {
    readonly paired?: boolean;
    readonly biometricVerified?: boolean;
    readonly reversible: boolean;
    readonly tainted: boolean;
  },
): void {
  if (channel === "desktop") return;
  if (opts.paired !== true) {
    throw new BotStoreError(
      "unpaired_guest_sender",
      `Unpaired sender on channel '${channel}' cannot approve actions`,
    );
  }
  if (channel === "mobile") {
    if (opts.biometricVerified === true) return;
    if (MOBILE_NO_BIO_ALLOWLIST.has(actionClass)) return;
    throw new BotStoreError(
      "channel_requires_biometric",
      `Mobile approval for '${actionClass}' requires biometric verification`,
    );
  }
  if (opts.reversible && !opts.tainted && MESSENGER_REVERSIBLE_ALLOWLIST.has(actionClass)) {
    return;
  }
  throw new BotStoreError(
    "channel_not_authorized_for_class",
    `Channel '${channel}' cannot approve '${actionClass}' (reversible=${String(opts.reversible)}, tainted=${String(opts.tainted)})`,
  );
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

const SCOPE_PATH_KEYS = new Set<string>(["glob", "globs", "prefix"]);
const SCOPE_LIST_KEYS = new Set<string>(["origins", "repos", "targets", "recipients"]);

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
  if (
    typeof childParsed !== "object" ||
    childParsed === null ||
    Array.isArray(childParsed) ||
    typeof parentParsed !== "object" ||
    parentParsed === null ||
    Array.isArray(parentParsed)
  ) {
    return false;
  }

  const childObj = childParsed as Record<string, unknown>;
  const parentObj = parentParsed as Record<string, unknown>;
  const childKeys = Object.keys(childObj);
  if (childKeys.length === 0) return Object.keys(parentObj).length === 0;

  let checkedPathPatterns = false;
  for (const key of childKeys) {
    if (SCOPE_PATH_KEYS.has(key)) {
      if (!checkedPathPatterns) {
        const childPatterns = extractWriteScopePatterns(childScopeJson);
        const parentPatterns = extractWriteScopePatterns(parentScopeJson);
        if (childPatterns === null || parentPatterns === null) return false;
        if (!childPatterns.every((cp) => isPatternCoveredByParent(cp, parentPatterns))) {
          return false;
        }
        checkedPathPatterns = true;
      }
      continue;
    }
    if (!Object.hasOwn(parentObj, key)) {
      return false;
    }
    if (SCOPE_LIST_KEYS.has(key)) {
      const childVal = childObj[key];
      const parentVal = parentObj[key];
      if (
        !Array.isArray(childVal) ||
        !Array.isArray(parentVal) ||
        !childVal.every((x) => typeof x === "string") ||
        !parentVal.every((x) => typeof x === "string")
      ) {
        return false;
      }
      const parentSet = new Set(parentVal as string[]);
      if (!(childVal as string[]).every((item) => parentSet.has(item))) {
        return false;
      }
      continue;
    }
    if (!canonicalJsonEqual(childObj[key], parentObj[key])) {
      return false;
    }
  }
  return true;
}

export function findEphemeralHierarchyViolation(params: {
  readonly parentLevel: AutonomyLevel;
  readonly childLevel: AutonomyLevel;
  readonly parentCaps: readonly CapabilityInput[];
  readonly childCaps: readonly CapabilityInput[];
  readonly parentGuards: readonly GuardInput[];
  readonly childGuards: readonly GuardInput[];
  readonly parentConnections?: readonly ConnectionInput[];
  readonly childConnections?: readonly ConnectionInput[];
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

  if (params.childConnections && params.childConnections.length > 0) {
    const parentConnMap = new Map((params.parentConnections ?? []).map((c) => [c.connectorId, c]));
    for (const childConn of params.childConnections) {
      const parentConn = parentConnMap.get(childConn.connectorId);
      if (!parentConn) {
        return {
          code: "ephemeral_connection_exceeds_parent",
          message: `Ephemeral connection '${childConn.connectorId}' is not granted to parent`,
        };
      }
      if (parentConn.toolManifestSha256 !== childConn.toolManifestSha256) {
        return {
          code: "ephemeral_connection_manifest_mismatch",
          message: `Ephemeral connection '${childConn.connectorId}' manifest does not match parent`,
        };
      }
      if (childConn.verifiedReadOnly && !parentConn.verifiedReadOnly) {
        return {
          code: "ephemeral_connection_verified_exceeds_parent",
          message: `Ephemeral connection '${childConn.connectorId}' cannot claim verifiedReadOnly when parent is unverified`,
        };
      }
      if (childConn.vaultRef !== parentConn.vaultRef) {
        return {
          code: "ephemeral_connection_vault_mismatch",
          message: `Ephemeral connection '${childConn.connectorId}' vaultRef must match parent`,
        };
      }
    }
  }

  return null;
}
