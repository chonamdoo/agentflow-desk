import { timingSafeEqual } from "node:crypto";
import {
  type ActionClass,
  type AutonomyLevel,
  assertActionClass,
  assertAutonomyLevel,
  assertSha256Hex,
  type BotProfile,
  type OriginClass,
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

function constantTimeHexEqual(a: string, b: string): boolean {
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

export interface EvaluateRoomActionParams {
  readonly roomState: RoomState;
  readonly bot: BotProfile;
  readonly chain: RoomChainRecord;
  readonly actionClass: ActionClass;
  readonly payloadSha256: string;
  readonly targetIsRoomMember: boolean;
  readonly approvedPayloadSha256?: string;
  readonly scopeGranted?: boolean;
  readonly guardDecision?: "allow" | "ask" | "deny";
  readonly disableTaintPropagation: boolean;
}

export function evaluateRoomActionPolicy(params: EvaluateRoomActionParams): RoomActionDecision {
  const actionClass = assertActionClass(params.actionClass);
  const payloadSha256 = assertSha256Hex(params.payloadSha256, "payloadSha256");
  if (params.approvedPayloadSha256 !== undefined) {
    assertSha256Hex(params.approvedPayloadSha256, "approvedPayloadSha256");
  }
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

  if (params.roomState === "ESTOPPED") {
    return {
      kind: "deny",
      rule: "estop",
      effectiveAutonomy,
      chainTaint: params.chain.taint,
      authorityCeiling: effectiveCeiling,
    };
  }

  if (params.chain.status !== "open") {
    return {
      kind: "deny",
      rule: "chain.not_open",
      effectiveAutonomy,
      chainTaint: params.chain.taint,
      authorityCeiling: effectiveCeiling,
    };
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

  if (decision.kind === "ask" && params.approvedPayloadSha256 !== undefined) {
    if (constantTimeHexEqual(params.approvedPayloadSha256, payloadSha256)) {
      return {
        kind: "allow",
        rule: "owner_approval.payload_bound",
        effectiveAutonomy,
        chainTaint: params.chain.taint,
        authorityCeiling: effectiveCeiling,
      };
    }
    return {
      kind: "ask",
      rule: "owner_approval.payload_mismatch",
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
