import { timingSafeEqual } from "node:crypto";
import {
  type ActionClass,
  type AutonomyLevel,
  assertActionClass,
  assertAutonomyLevel,
  assertSha256Hex,
  type BotProfile,
  type OriginClass,
  type OwnerApprovalRecord,
  type RoomActionDecision,
  type RoomChainRecord,
  RoomRouterError,
  type RoomState,
  type RootPrincipal,
  type TaintFlag,
} from "./room-types.js";

const TAINT_ALWAYS_ASK_CLASSES: ReadonlySet<ActionClass> = new Set([
  "send",
  "financial",
  "destructive",
  "af_delegate",
]);

const DECISION_RANK: Readonly<Record<"allow" | "ask" | "deny", number>> = {
  allow: 0,
  ask: 1,
  deny: 2,
};

export function assertOriginPrincipalMatch(
  originClass: OriginClass,
  rootPrincipal: RootPrincipal,
): void {
  if (originClass === "owner" && rootPrincipal !== "owner") {
    throw new RoomRouterError("invalid_input", "owner originClass requires rootPrincipal=owner");
  }
  if (originClass === "guest" && rootPrincipal !== "channel_guest") {
    throw new RoomRouterError(
      "invalid_input",
      "guest originClass requires rootPrincipal=channel_guest",
    );
  }
  if (
    originClass === "external" &&
    rootPrincipal !== "email" &&
    rootPrincipal !== "webhook" &&
    rootPrincipal !== "channel_guest"
  ) {
    throw new RoomRouterError(
      "invalid_input",
      "external originClass requires email, webhook, or channel_guest rootPrincipal",
    );
  }
  if (originClass === "system" && rootPrincipal !== "schedule" && rootPrincipal !== "webhook") {
    throw new RoomRouterError(
      "invalid_input",
      "system originClass requires schedule or webhook rootPrincipal",
    );
  }
}

export function computeInitialTaint(
  originClass: OriginClass,
  rootPrincipal: RootPrincipal,
  disableTaintPropagation: boolean,
): TaintFlag {
  if (disableTaintPropagation) {
    return 0;
  }
  if (
    originClass === "guest" ||
    originClass === "external" ||
    rootPrincipal === "email" ||
    rootPrincipal === "channel_guest" ||
    rootPrincipal === "webhook"
  ) {
    return 1;
  }
  return 0;
}

export function computeInitialCeiling(
  rootPrincipal: RootPrincipal,
  initialTaint: TaintFlag,
  routineCeiling?: AutonomyLevel,
): AutonomyLevel {
  let ceiling: AutonomyLevel;
  if (rootPrincipal === "owner") {
    ceiling = 3;
  } else if (rootPrincipal === "schedule" || rootPrincipal === "webhook") {
    ceiling =
      routineCeiling !== undefined ? assertAutonomyLevel(routineCeiling, "routineCeiling") : 1;
  } else {
    ceiling = 1;
  }
  if (initialTaint === 1) {
    return Math.min(ceiling, 1) as AutonomyLevel;
  }
  return ceiling;
}

export function propagateChainTaint(
  currentTaint: TaintFlag,
  currentCeiling: AutonomyLevel,
  turnTainted: boolean,
  disableTaintPropagation: boolean,
): { readonly taint: TaintFlag; readonly authorityCeiling: AutonomyLevel } {
  if (disableTaintPropagation) {
    return { taint: currentTaint, authorityCeiling: currentCeiling };
  }
  const nextTaint: TaintFlag = currentTaint === 1 || turnTainted ? 1 : 0;
  const nextCeiling: AutonomyLevel =
    nextTaint === 1 ? (Math.min(currentCeiling, 1) as AutonomyLevel) : currentCeiling;
  return { taint: nextTaint, authorityCeiling: nextCeiling };
}

export function constantTimeHexEqual(a: string, b: string): boolean {
  const bufA = Buffer.from(a, "utf8");
  const bufB = Buffer.from(b, "utf8");
  if (bufA.length !== bufB.length) {
    return false;
  }
  return timingSafeEqual(bufA, bufB);
}

function moreRestrictive(
  first: { readonly kind: "allow" | "ask" | "deny"; readonly rule: string },
  second: { readonly kind: "allow" | "ask" | "deny"; readonly rule: string },
): { readonly kind: "allow" | "ask" | "deny"; readonly rule: string } {
  if (DECISION_RANK[second.kind] > DECISION_RANK[first.kind]) {
    return second;
  }
  return first;
}

function evaluateLevelMatrix(
  actionClass: ActionClass,
  effectiveAutonomy: AutonomyLevel,
  scopeGranted: boolean,
  guardDecision: "allow" | "ask" | "deny" | undefined,
): { readonly kind: "allow" | "ask" | "deny"; readonly rule: string } {
  switch (actionClass) {
    case "read_local":
    case "read_remote_verified":
      return { kind: "allow", rule: `level.L${effectiveAutonomy}.${actionClass}` };
    case "read_remote":
    case "draft_local":
      return effectiveAutonomy >= 1
        ? { kind: "allow", rule: `level.L${effectiveAutonomy}.${actionClass}` }
        : { kind: "ask", rule: `level.L${effectiveAutonomy}.${actionClass}` };
    case "write_scoped":
      return effectiveAutonomy >= 2
        ? { kind: "allow", rule: `level.L${effectiveAutonomy}.${actionClass}` }
        : { kind: "ask", rule: `level.L${effectiveAutonomy}.${actionClass}` };
    case "write_external":
    case "af_delegate":
      if (effectiveAutonomy >= 3) {
        return { kind: "allow", rule: `level.L${effectiveAutonomy}.${actionClass}` };
      }
      if (effectiveAutonomy === 2 && scopeGranted) {
        return { kind: "allow", rule: `level.L2.${actionClass}.scoped` };
      }
      return { kind: "ask", rule: `level.L${effectiveAutonomy}.${actionClass}` };
    case "credential_fill":
      return effectiveAutonomy >= 2 && scopeGranted
        ? { kind: "allow", rule: `level.L${effectiveAutonomy}.credential_fill.granted` }
        : { kind: "ask", rule: `level.L${effectiveAutonomy}.credential_fill` };
    case "send":
    case "bot_contact":
      return {
        kind: guardDecision ?? "ask",
        rule: `guard.${actionClass}.${guardDecision ?? "default_ask"}`,
      };
    case "financial":
    case "destructive":
      return {
        kind: guardDecision === "deny" ? "deny" : "ask",
        rule: `fixed.${actionClass}`,
      };
  }
}

export interface ConsumeApprovalResult {
  readonly consumed: boolean;
  readonly reason: string;
}

export interface EvaluateRoomActionParams {
  readonly roomState: RoomState;
  readonly isActiveChain: boolean;
  readonly isActiveTurnOwner: boolean;
  readonly turnSeqMatches: boolean;
  readonly leaseExpired: boolean;
  readonly bot: BotProfile;
  readonly chain: RoomChainRecord;
  readonly actionClass: ActionClass;
  readonly payloadSha256: string;
  readonly targetIsRoomMember: boolean;
  readonly consumeApproval?: (
    actionClass: ActionClass,
    payloadSha256: string,
  ) => ConsumeApprovalResult;
  readonly scopeGranted?: boolean;
  readonly guardDecision?: "allow" | "ask" | "deny";
  readonly disableTaintPropagation: boolean;
}

export function evaluateRoomActionPolicy(params: EvaluateRoomActionParams): RoomActionDecision {
  const actionClass = assertActionClass(params.actionClass);
  const payloadSha256 = assertSha256Hex(params.payloadSha256, "payloadSha256");
  if (
    params.guardDecision !== undefined &&
    params.guardDecision !== "allow" &&
    params.guardDecision !== "ask" &&
    params.guardDecision !== "deny"
  ) {
    throw new RoomRouterError("invalid_input", "Invalid guardDecision");
  }

  const effectiveCeiling: AutonomyLevel =
    params.chain.taint === 1 && !params.disableTaintPropagation
      ? (Math.min(params.chain.authorityCeiling, 1) as AutonomyLevel)
      : params.chain.authorityCeiling;
  const effectiveAutonomy = Math.min(params.bot.autonomyLevel, effectiveCeiling) as AutonomyLevel;

  const denyWith = (rule: string): RoomActionDecision => ({
    kind: "deny",
    rule,
    effectiveAutonomy,
    chainTaint: params.chain.taint,
    authorityCeiling: effectiveCeiling,
  });

  if (params.roomState === "ESTOPPED") {
    return denyWith("estop");
  }
  if (params.chain.status !== "open") {
    return denyWith("chain.not_open");
  }
  if (!params.isActiveChain) {
    return denyWith("chain.not_active");
  }
  if (!params.isActiveTurnOwner) {
    return denyWith("turn.not_owner");
  }
  if (!params.turnSeqMatches) {
    return denyWith("turn.cas_mismatch");
  }
  if (params.leaseExpired) {
    return denyWith("turn.lease_expired");
  }

  let decision = evaluateLevelMatrix(
    actionClass,
    effectiveAutonomy,
    params.scopeGranted === true,
    params.guardDecision,
  );

  if (params.guardDecision === "deny") {
    decision = moreRestrictive(decision, { kind: "deny", rule: `guard.${actionClass}.deny` });
  }

  if (params.chain.taint === 1 && !params.disableTaintPropagation) {
    if (TAINT_ALWAYS_ASK_CLASSES.has(actionClass)) {
      decision = moreRestrictive(decision, {
        kind: "ask",
        rule: `taint.${actionClass}.ask`,
      });
    } else if (actionClass === "bot_contact" && !params.targetIsRoomMember) {
      decision = moreRestrictive(decision, {
        kind: "ask",
        rule: "taint.bot_contact.outside_room",
      });
    }
  }

  if (decision.kind === "ask" && params.consumeApproval !== undefined) {
    const result = params.consumeApproval(actionClass, payloadSha256);
    if (result.consumed) {
      return {
        kind: "allow",
        rule: "owner_approval.cas_consumed",
        effectiveAutonomy,
        chainTaint: params.chain.taint,
        authorityCeiling: effectiveCeiling,
      };
    }
    return {
      kind: "ask",
      rule: result.reason,
      effectiveAutonomy,
      chainTaint: params.chain.taint,
      authorityCeiling: effectiveCeiling,
    };
  }

  return {
    kind: decision.kind,
    rule: decision.rule,
    effectiveAutonomy,
    chainTaint: params.chain.taint,
    authorityCeiling: effectiveCeiling,
  };
}

export function validateApprovalForConsumption(
  approval: OwnerApprovalRecord | undefined,
  expected: {
    readonly roomId: string;
    readonly chainId: string;
    readonly botId: string;
    readonly actionClass: ActionClass;
    readonly payloadSha256: string;
    readonly policyEpoch: number;
    readonly now: number;
  },
): ConsumeApprovalResult {
  if (approval === undefined) {
    return { consumed: false, reason: "owner_approval.not_found" };
  }
  if (approval.status !== "approved" || approval.consumedAt !== null) {
    return { consumed: false, reason: `owner_approval.${approval.status}` };
  }
  if (
    approval.roomId !== expected.roomId ||
    approval.chainId !== expected.chainId ||
    approval.botId !== expected.botId ||
    approval.actionClass !== expected.actionClass
  ) {
    return { consumed: false, reason: "owner_approval.scope_mismatch" };
  }
  if (approval.policyEpoch !== expected.policyEpoch) {
    return { consumed: false, reason: "owner_approval.epoch_mismatch" };
  }
  if (approval.expiresAt <= expected.now) {
    return { consumed: false, reason: "owner_approval.expired" };
  }
  if (!constantTimeHexEqual(approval.payloadSha256, expected.payloadSha256)) {
    return { consumed: false, reason: "owner_approval.payload_mismatch" };
  }
  return { consumed: true, reason: "owner_approval.cas_consumed" };
}
