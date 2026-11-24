import { randomUUID } from "node:crypto";
import { ControlNotHeldError, type InputArbiter } from "./input-arbiter";
import {
  detectWall,
  normalizeOrigin,
  type WallDetectionResult,
  type WallKind,
  type WallObservation,
} from "./wall-detector";

export type ControlState =
  | "BLOCKED_RECOVERY"
  | "AUTONOMOUS"
  | "WAITING_HUMAN_WALL"
  | "WAITING_APPROVAL"
  | "HUMAN_CONTROL"
  | "HANDBACK_VERIFIED"
  | "ESTOPPED";

export type TakeoverCardStatus = "open" | "taken" | "handed_back" | "skipped" | "expired";

export type StepOutcome =
  | "blocked_recovery"
  | "running"
  | "blocked_wall"
  | "failed_denied"
  | "fill_uncertain"
  | "submit_uncertain";

export type RunAttentionState = "active" | "NEEDS_YOU" | "estopped";

export interface TakeoverCard {
  cardId: string;
  runId: string;
  botId: string;
  siteEtld1: string;
  kind: WallKind;
  status: TakeoverCardStatus;
  autoHandback: boolean;
  createdAt: number;
  expiresAt: number;
  pushCount: number;
  pushMessage: string;
}

export interface PushNotification {
  cardId: string;
  message: string;
}

export interface HandbackVerificationInput {
  observation: WallObservation;
  pinnedOrigins: readonly string[];
  requireExplicitMaskRegistration?: boolean;
}

export interface WallLadderParams {
  runId: string;
  botId: string;
  botName: string;
  observation: WallObservation;
  hasConnectorForOrigin?: (origin: string) => string | null;
  waitMs: (ms: number) => Promise<void>;
  reloadPage: () => Promise<void>;
  recheckWall: () => Promise<WallObservation>;
  autoHandback?: boolean;
  cardTtlMs?: number;
}

export interface WallLadderOutcome {
  stage:
    | "NO_WALL"
    | "W1_SETTLED"
    | "W2_INTERSTITIAL_CLEARED"
    | "W3_CONNECTOR_REROUTED"
    | "W4_TAKEOVER_CARD";
  detection?: Extract<WallDetectionResult, { detected: true }>;
  reloadsUsed: number;
  waitedMs: number;
  connectorId?: string;
  card?: TakeoverCard;
  pushSent: boolean;
}

export interface TakeoverControllerOptions {
  arbiter: InputArbiter;
  clock?: () => number;
  onPush?: (notification: PushNotification) => void;
  defaultCardTtlMs?: number;
}

export class TakeoverTransitionError extends Error {
  readonly code:
    | "E_INVALID_TRANSITION"
    | "E_LOCAL_TAKEOVER_REQUIRED"
    | "E_AUTO_HANDBACK_GUARD"
    | "E_APPROVAL_CAS_FAILED"
    | "E_SYSTEM_LOCK_ACTIVE"
    | "E_RUN_NEEDS_YOU";

  constructor(
    code:
      | "E_INVALID_TRANSITION"
      | "E_LOCAL_TAKEOVER_REQUIRED"
      | "E_AUTO_HANDBACK_GUARD"
      | "E_APPROVAL_CAS_FAILED"
      | "E_SYSTEM_LOCK_ACTIVE"
      | "E_RUN_NEEDS_YOU",
    message: string,
  ) {
    super(message);
    this.name = "TakeoverTransitionError";
    this.code = code;
  }
}

const W1_SETTLE_MS = 15_000;
const W2_INTERSTITIAL_MS = 30_000;
const DEFAULT_CARD_TTL_MS = 30 * 60_000;
const AUTO_HANDBACK_PROBE_GAP_MS = 2_000;
const AUTO_HANDBACK_IDLE_MS = 5_000;

function cardKey(runId: string, siteEtld1: string): string {
  return `${runId}\0${siteEtld1}`;
}

export function formatTakeoverPushMessage(botName: string, siteEtld1: string): string {
  const cleanBot =
    botName
      .replace(/[\r\n\t]/g, " ")
      .trim()
      .slice(0, 64) || "Bot";
  const cleanSite = siteEtld1.replace(/[^a-zA-Z0-9.-]/g, "").slice(0, 128) || "unknown";
  return `${cleanBot}: ${cleanSite} 로그인 확인 필요`;
}

export class TakeoverController {
  private state: ControlState = "BLOCKED_RECOVERY";
  private recoveryCompleted = false;
  private readonly arbiter: InputArbiter;
  private readonly clock: () => number;
  private readonly onPush?: (notification: PushNotification) => void;
  private readonly defaultCardTtlMs: number;
  private readonly cards = new Map<string, TakeoverCard>();
  private readonly pushLog: PushNotification[] = [];
  private activeCardKey: string | null = null;
  private stepOutcome: StepOutcome = "blocked_recovery";
  private runAttention: RunAttentionState = "NEEDS_YOU";
  private autoHandbackNegativeProbeAt: number | null = null;

  constructor(options: TakeoverControllerOptions) {
    this.arbiter = options.arbiter;
    this.clock = options.clock ?? (() => Date.now());
    this.onPush = options.onPush;
    this.defaultCardTtlMs = options.defaultCardTtlMs ?? DEFAULT_CARD_TTL_MS;
    this.arbiter.setOwner("none");
  }

  recoverToAutonomous(params?: { persistedEstopped?: boolean }): void {
    this.assertNotSystemLocked("system.recover");
    if (params?.persistedEstopped === true) {
      this.recoveryCompleted = true;
      this.estop();
      return;
    }
    this.assertState(["BLOCKED_RECOVERY"], "system.recover");
    this.arbiter.acquireBotControl();
    this.recoveryCompleted = true;
    this.state = "AUTONOMOUS";
    this.runAttention = "active";
    this.stepOutcome = "running";
  }

  getState(): ControlState {
    return this.state;
  }

  getStepOutcome(): StepOutcome {
    return this.stepOutcome;
  }

  getRunAttention(): RunAttentionState {
    return this.runAttention;
  }

  getCard(runId: string, siteEtld1: string): TakeoverCard | undefined {
    const found = this.cards.get(cardKey(runId, siteEtld1));
    return found ? { ...found } : undefined;
  }

  listCards(): TakeoverCard[] {
    return Array.from(this.cards.values(), (c) => ({ ...c }));
  }

  getPushLog(): readonly PushNotification[] {
    return this.pushLog;
  }

  private assertNotSystemLocked(event: string): void {
    if (this.arbiter.getOwner() === "system") {
      throw new TakeoverTransitionError(
        "E_SYSTEM_LOCK_ACTIVE",
        `Event "${event}" blocked while system lock is active`,
      );
    }
  }

  private assertState(allowed: readonly ControlState[], event: string): void {
    if (!allowed.includes(this.state)) {
      throw new TakeoverTransitionError(
        "E_INVALID_TRANSITION",
        `Event "${event}" is not allowed from state "${this.state}"`,
      );
    }
  }

  private assertRunActive(event: string): void {
    if (this.runAttention === "NEEDS_YOU") {
      throw new TakeoverTransitionError(
        "E_RUN_NEEDS_YOU",
        `Event "${event}" blocked while run is in NEEDS_YOU (${this.stepOutcome})`,
      );
    }
  }

  acquireSystemLock(): void {
    if (this.state !== "AUTONOMOUS" || this.runAttention !== "active") {
      throw new ControlNotHeldError(this.arbiter.getOwner(), "input");
    }
    this.arbiter.acquireSystemLock("input");
  }

  markNeedsYou(reason: "blocked_wall" | "fill_uncertain" | "submit_uncertain"): void {
    if (this.state !== "ESTOPPED" && this.runAttention !== "estopped") {
      this.stepOutcome = reason;
      this.runAttention = "NEEDS_YOU";
    }
    this.arbiter.setOwner("none");
  }

  freezeOnOriginEscape(): void {
    const activeCard = this.activeCardKey ? this.cards.get(this.activeCardKey) : undefined;
    if (activeCard && (activeCard.status === "open" || activeCard.status === "taken")) {
      activeCard.status = "expired";
    }
    this.activeCardKey = null;
    this.state = "ESTOPPED";
    this.runAttention = "NEEDS_YOU";
    this.autoHandbackNegativeProbeAt = null;
    this.arbiter.setOwner("none");
  }

  acknowledgeNeedsYou(): void {
    this.assertNotSystemLocked("human.ack_needs_you");
    if (!this.recoveryCompleted || this.stepOutcome === "blocked_recovery") {
      throw new TakeoverTransitionError(
        "E_INVALID_TRANSITION",
        "Cannot acknowledge NEEDS_YOU before persisted estop recovery completes",
      );
    }
    this.assertState(["AUTONOMOUS"], "human.ack_needs_you");
    if (this.runAttention !== "NEEDS_YOU") {
      return;
    }
    this.runAttention = "active";
    this.stepOutcome = "running";
    this.arbiter.setOwner("bot");
  }

  private upsertCard(params: {
    runId: string;
    botId: string;
    botName: string;
    siteEtld1: string;
    kind: WallKind;
    autoHandback: boolean;
    cardTtlMs?: number;
  }): { card: TakeoverCard; pushSent: boolean } {
    const key = cardKey(params.runId, params.siteEtld1);
    const now = this.clock();
    const existing = this.cards.get(key);
    if (existing) {
      const shouldRepush = existing.status === "expired" || existing.status === "skipped";
      existing.kind = params.kind;
      existing.status = "open";
      existing.autoHandback = params.autoHandback;
      existing.expiresAt = now + (params.cardTtlMs ?? this.defaultCardTtlMs);
      this.activeCardKey = key;
      if (shouldRepush) {
        existing.pushCount += 1;
        const notif: PushNotification = {
          cardId: existing.cardId,
          message: existing.pushMessage,
        };
        this.pushLog.push(notif);
        this.onPush?.(notif);
        return { card: { ...existing }, pushSent: true };
      }
      return { card: { ...existing }, pushSent: false };
    }
    const pushMessage = formatTakeoverPushMessage(params.botName, params.siteEtld1);
    const created: TakeoverCard = {
      cardId: `tc_${randomUUID()}`,
      runId: params.runId,
      botId: params.botId,
      siteEtld1: params.siteEtld1,
      kind: params.kind,
      status: "open",
      autoHandback: params.autoHandback,
      createdAt: now,
      expiresAt: now + (params.cardTtlMs ?? this.defaultCardTtlMs),
      pushCount: 1,
      pushMessage,
    };
    this.cards.set(key, created);
    this.activeCardKey = key;
    const notif: PushNotification = { cardId: created.cardId, message: pushMessage };
    this.pushLog.push(notif);
    this.onPush?.(notif);
    return { card: { ...created }, pushSent: true };
  }

  requestPolicyApproval(): void {
    this.assertNotSystemLocked("policy.ask");
    this.assertState(["AUTONOMOUS"], "policy.ask");
    this.assertRunActive("policy.ask");
    this.state = "WAITING_APPROVAL";
    this.arbiter.setOwner("none");
  }

  consumeApproval(casSucceeded: boolean): void {
    this.assertNotSystemLocked("approval.consumed");
    this.assertState(["WAITING_APPROVAL"], "approval.consumed");
    this.assertRunActive("approval.consumed");
    if (!casSucceeded) {
      throw new TakeoverTransitionError(
        "E_APPROVAL_CAS_FAILED",
        "Approval CAS failed; cannot resume autonomous control",
      );
    }
    this.state = "AUTONOMOUS";
    this.arbiter.setOwner("bot");
  }

  denyOrExpireApproval(): void {
    this.assertNotSystemLocked("approval.denied_or_expired");
    this.assertState(["WAITING_APPROVAL"], "approval.denied_or_expired");
    this.assertRunActive("approval.denied_or_expired");
    this.state = "AUTONOMOUS";
    this.stepOutcome = "failed_denied";
    this.arbiter.setOwner("bot");
  }

  enterWallWait(params: {
    runId: string;
    botId: string;
    botName: string;
    siteEtld1: string;
    kind: WallKind;
    autoHandback?: boolean;
    cardTtlMs?: number;
  }): { card: TakeoverCard; pushSent: boolean } {
    this.assertNotSystemLocked("wall.detected");
    this.assertState(["AUTONOMOUS"], "wall.detected");
    this.assertRunActive("wall.detected");
    this.state = "WAITING_HUMAN_WALL";
    this.arbiter.setOwner("none");
    return this.upsertCard({
      runId: params.runId,
      botId: params.botId,
      botName: params.botName,
      siteEtld1: params.siteEtld1,
      kind: params.kind,
      autoHandback: params.autoHandback === true,
      cardTtlMs: params.cardTtlMs,
    });
  }

  humanTake(params: { source: "desktop_local" | "mobile" | "remote"; site?: string }): void {
    this.assertNotSystemLocked("human.take");
    this.assertState(["BLOCKED_RECOVERY", "AUTONOMOUS", "WAITING_HUMAN_WALL"], "human.take");
    if (params.source !== "desktop_local") {
      throw new TakeoverTransitionError(
        "E_LOCAL_TAKEOVER_REQUIRED",
        `Takeover requires desktop_local input; rejected "${params.source}"`,
      );
    }
    const activeCard =
      this.state === "WAITING_HUMAN_WALL" && this.activeCardKey
        ? this.cards.get(this.activeCardKey)
        : undefined;
    if (activeCard) {
      activeCard.status = "taken";
    } else {
      this.activeCardKey = null;
    }
    this.state = "HUMAN_CONTROL";
    this.autoHandbackNegativeProbeAt = null;
    this.arbiter.setOwner("human", { site: params.site ?? activeCard?.siteEtld1 });
  }

  expireOrSkipCard(reason: "expired" | "skipped"): void {
    this.assertNotSystemLocked(`card.${reason}`);
    this.assertState(["WAITING_HUMAN_WALL"], `card.${reason}`);
    const activeCard = this.activeCardKey ? this.cards.get(this.activeCardKey) : undefined;
    if (activeCard) {
      activeCard.status = reason;
    }
    this.activeCardKey = null;
    this.state = "AUTONOMOUS";
    this.stepOutcome = "blocked_wall";
    this.runAttention = "NEEDS_YOU";
    this.arbiter.setOwner("none");
  }

  humanHandback(): void {
    this.assertNotSystemLocked("human.handback");
    this.assertState(["HUMAN_CONTROL"], "human.handback");
    this.state = "HANDBACK_VERIFIED";
    this.autoHandbackNegativeProbeAt = null;
    this.arbiter.setOwner("none");
  }

  tryAutoHandback(probeObservation: WallObservation): boolean {
    this.assertNotSystemLocked("page.cleared");
    this.assertState(["HUMAN_CONTROL"], "page.cleared");
    const activeCard = this.activeCardKey ? this.cards.get(this.activeCardKey) : undefined;
    if (!activeCard?.autoHandback) {
      throw new TakeoverTransitionError(
        "E_AUTO_HANDBACK_GUARD",
        "Auto-handback is disabled for this takeover card",
      );
    }
    const now = this.clock();
    const lastInput = this.arbiter.getLastHumanInputAt();
    if (lastInput !== null && now - lastInput < AUTO_HANDBACK_IDLE_MS) {
      this.autoHandbackNegativeProbeAt = null;
      return false;
    }
    const probe = detectWall(probeObservation);
    if (probe.detected) {
      this.autoHandbackNegativeProbeAt = null;
      return false;
    }
    if (this.autoHandbackNegativeProbeAt === null) {
      this.autoHandbackNegativeProbeAt = now;
      return false;
    }
    if (now - this.autoHandbackNegativeProbeAt < AUTO_HANDBACK_PROBE_GAP_MS) {
      return false;
    }
    this.state = "HANDBACK_VERIFIED";
    this.autoHandbackNegativeProbeAt = null;
    this.arbiter.setOwner("none");
    return true;
  }

  completeHandbackVerification(check: HandbackVerificationInput): boolean {
    this.assertNotSystemLocked("verify");
    this.assertState(["HANDBACK_VERIFIED"], "verify");
    const currentOrigin = normalizeOrigin(check.observation.url);
    const allowedSet = new Set(
      check.pinnedOrigins.map((o) => normalizeOrigin(o)).filter((o): o is string => o !== null),
    );
    const originAllowed = currentOrigin !== null && allowedSet.has(currentOrigin);
    const wallCheck = detectWall(check.observation);
    const maskingOk =
      check.requireExplicitMaskRegistration === true
        ? this.arbiter.hasRegisteredSensitiveMasking()
        : true;
    const ok = originAllowed && !wallCheck.detected && maskingOk;
    const activeCard = this.activeCardKey ? this.cards.get(this.activeCardKey) : undefined;
    if (ok) {
      if (activeCard) {
        activeCard.status = "handed_back";
      }
      this.activeCardKey = null;
      if (!this.recoveryCompleted) {
        this.state = "BLOCKED_RECOVERY";
        this.runAttention = "NEEDS_YOU";
        this.stepOutcome = "blocked_recovery";
        this.arbiter.setOwner("none");
        return false;
      }
      this.state = "AUTONOMOUS";
      this.arbiter.setOwner(this.runAttention === "NEEDS_YOU" ? "none" : "bot");
      return true;
    }
    if (activeCard) {
      activeCard.status = "open";
    }
    if (!this.recoveryCompleted) {
      this.state = "BLOCKED_RECOVERY";
      this.runAttention = "NEEDS_YOU";
      this.stepOutcome = "blocked_recovery";
      this.arbiter.setOwner("none");
      return false;
    }
    this.state = "WAITING_HUMAN_WALL";
    this.arbiter.setOwner("none");
    return false;
  }

  estop(): void {
    const activeCard = this.activeCardKey ? this.cards.get(this.activeCardKey) : undefined;
    if (activeCard && (activeCard.status === "open" || activeCard.status === "taken")) {
      activeCard.status = "expired";
    }
    this.activeCardKey = null;
    this.state = "ESTOPPED";
    this.runAttention = "estopped";
    this.autoHandbackNegativeProbeAt = null;
    this.arbiter.setOwner("none");
  }

  async handleWallLadder(params: WallLadderParams): Promise<WallLadderOutcome> {
    this.assertNotSystemLocked("wall.ladder");
    this.assertState(["AUTONOMOUS"], "wall.ladder");
    this.assertRunActive("wall.ladder");
    const first = detectWall(params.observation);
    if (!first.detected) {
      return { stage: "NO_WALL", reloadsUsed: 0, waitedMs: 0, pushSent: false };
    }

    this.arbiter.setOwner("none");
    let waitedMs = 0;
    let reloadsUsed = 0;

    try {
      await params.waitMs(W1_SETTLE_MS);
      waitedMs += W1_SETTLE_MS;
      if (this.state !== "AUTONOMOUS" || this.runAttention !== "active") {
        return { stage: "W1_SETTLED", detection: first, reloadsUsed, waitedMs, pushSent: false };
      }
      const afterW1 = detectWall(await params.recheckWall());
      if (!afterW1.detected) {
        if (this.state === "AUTONOMOUS" && this.runAttention === "active") {
          this.arbiter.setOwner("bot");
        }
        return { stage: "W1_SETTLED", detection: first, reloadsUsed, waitedMs, pushSent: false };
      }

      if (first.kind === "interstitial") {
        await params.reloadPage();
        reloadsUsed += 1;
        await params.waitMs(W2_INTERSTITIAL_MS);
        waitedMs += W2_INTERSTITIAL_MS;
        if (this.state !== "AUTONOMOUS" || this.runAttention !== "active") {
          return {
            stage: "W2_INTERSTITIAL_CLEARED",
            detection: first,
            reloadsUsed,
            waitedMs,
            pushSent: false,
          };
        }
        const afterW2 = detectWall(await params.recheckWall());
        if (!afterW2.detected) {
          if (this.state === "AUTONOMOUS" && this.runAttention === "active") {
            this.arbiter.setOwner("bot");
          }
          return {
            stage: "W2_INTERSTITIAL_CLEARED",
            detection: first,
            reloadsUsed,
            waitedMs,
            pushSent: false,
          };
        }
      }

      const origin = normalizeOrigin(params.observation.url);
      if (origin && params.hasConnectorForOrigin) {
        const connectorId = params.hasConnectorForOrigin(origin);
        if (connectorId) {
          if (this.state === "AUTONOMOUS" && this.runAttention === "active") {
            this.arbiter.setOwner("bot");
          }
          return {
            stage: "W3_CONNECTOR_REROUTED",
            detection: first,
            reloadsUsed,
            waitedMs,
            connectorId,
            pushSent: false,
          };
        }
      }

      const { card, pushSent } = this.enterWallWait({
        runId: params.runId,
        botId: params.botId,
        botName: params.botName,
        siteEtld1: first.siteEtld1,
        kind: first.kind,
        autoHandback: params.autoHandback,
        cardTtlMs: params.cardTtlMs,
      });
      return {
        stage: "W4_TAKEOVER_CARD",
        detection: first,
        reloadsUsed,
        waitedMs,
        card,
        pushSent,
      };
    } catch (err) {
      if (this.state === "AUTONOMOUS" && this.runAttention === "active") {
        this.markNeedsYou("blocked_wall");
      }
      throw err;
    }
  }
}
