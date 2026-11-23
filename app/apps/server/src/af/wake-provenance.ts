import { randomUUID } from "node:crypto";
import type { QueueSender, Session, UserInput } from "@codeden/contracts";
import type { AfBoardAllSnapshot } from "./projection-db";

export type WakeProvenance = "user" | "ledger" | "schedule" | "external";

export const DEFAULT_PM_TURN_CAP = 3;
const MAX_TRACKED_USER_TURNS = 1024;

export function isTurnCapBypassed(): boolean {
  return process.env.AFDESK_B_OFF === "1";
}

export interface WakeTurnContext {
  readonly provenance: WakeProvenance;
  readonly userTurnId: string | null;
  readonly turnNo: number;
}

export type WakeRoleEvent =
  | {
      readonly kind: "user_message";
      readonly provenance: "user";
      readonly input: UserInput;
      readonly whenBusy?: "queue" | "steer" | "reject";
      readonly from?: QueueSender;
      readonly userTurnId?: string;
      readonly turnNo?: number;
    }
  | {
      readonly kind: "relay";
      readonly provenance: WakeProvenance;
      readonly input: UserInput;
      readonly whenBusy?: "queue" | "steer" | "reject";
      readonly from: QueueSender;
      readonly fromSessionId?: string | null;
      readonly userTurnId?: string | null;
      readonly turnNo?: number;
      readonly noSpawn?: boolean;
    }
  | {
      readonly kind: "card_transition";
      readonly provenance: "ledger";
      readonly origin: string;
      readonly cardState: string;
      readonly text: string;
      readonly whenBusy?: "queue" | "steer" | "reject";
    }
  | {
      readonly kind: "notice_wake";
      readonly provenance: "ledger" | "schedule";
      readonly input: UserInput;
      readonly whenBusy?: "queue" | "steer" | "reject";
      readonly from?: QueueSender;
    };

export interface PmStartPermission {
  readonly ok: boolean;
  readonly reason?: "non_user_turn" | "turn_cap_exceeded";
  readonly provenance: WakeProvenance;
  readonly userTurnId: string | null;
  readonly turnNo: number;
}

export interface AfSnapshotCardTransition {
  readonly projectId: string;
  readonly origin: string;
  readonly cardState: string;
  readonly title: string | null;
}

export interface TurnProvenanceHandle {
  readonly accepted: () => void;
  readonly failed: (mayHaveStarted: boolean) => void;
}

interface QueuedTurnEntry {
  readonly id?: string;
  readonly ctx: WakeTurnContext;
}

export class WakeProvenanceRecorder {
  private readonly turns = new Map<string, WakeTurnContext>();
  private readonly queuedTurns = new Map<string, QueuedTurnEntry[]>();
  private readonly stagedDirectSends = new WeakMap<UserInput, WakeTurnContext>();
  private readonly consumedDirectSends = new WeakSet<UserInput>();
  private readonly userTurnCounts = new Map<string, number>();
  private readonly seenLedgerTransitions = new Set<string>();
  private readonly lastObservedCardStates = new Map<string, Map<string, string>>();

  recordTurn(sessionId: string, ctx: WakeTurnContext): void {
    this.turns.set(sessionId, ctx);
  }

  getTurn(sessionId: string): WakeTurnContext | undefined {
    return this.turns.get(sessionId);
  }

  queuedTurnsFor(sessionId: string): readonly WakeTurnContext[] {
    return (this.queuedTurns.get(sessionId) ?? []).map((entry) => entry.ctx);
  }

  stageDirectSend(input: UserInput, ctx: WakeTurnContext): void {
    this.stagedDirectSends.set(input, ctx);
  }

  clearDirectSend(input: UserInput): void {
    this.stagedDirectSends.delete(input);
  }

  wasDirectSendConsumed(input: UserInput): boolean {
    return this.consumedDirectSends.has(input);
  }

  enqueueTurn(sessionId: string, ctx: WakeTurnContext, queuedMessageId?: string): void {
    let queue = this.queuedTurns.get(sessionId);
    if (!queue) {
      queue = [];
      this.queuedTurns.set(sessionId, queue);
    }
    queue.push({ ...(queuedMessageId ? { id: queuedMessageId } : {}), ctx });
  }

  dropQueuedTurn(sessionId: string, queuedMessageId: string): void {
    const queue = this.queuedTurns.get(sessionId);
    if (!queue) return;
    const idx = queue.findIndex((entry) => entry.id === queuedMessageId);
    if (idx === -1) return;
    queue.splice(idx, 1);
    if (queue.length === 0) this.queuedTurns.delete(sessionId);
  }

  moveSessionTurns(fromSessionId: string, toSessionId: string): void {
    const queued = this.queuedTurns.get(fromSessionId);
    if (queued && queued.length > 0) {
      const target = this.queuedTurns.get(toSessionId) ?? [];
      target.push(...queued);
      this.queuedTurns.set(toSessionId, target);
      this.queuedTurns.delete(fromSessionId);
    }
    const active = this.turns.get(fromSessionId);
    if (active && !this.turns.has(toSessionId)) {
      this.turns.set(toSessionId, active);
    }
    this.turns.delete(fromSessionId);
  }

  promoteQueuedTurn(sessionId: string, queuedMessageId?: string): WakeTurnContext | undefined {
    const popped = this.takeQueuedEntry(sessionId, queuedMessageId);
    if (!popped) return undefined;
    this.turns.set(sessionId, popped.ctx);
    return popped.ctx;
  }

  beginTurn(
    session: Pick<Session, "id" | "role">,
    input: UserInput,
    queuedMessageId?: string,
  ): TurnProvenanceHandle {
    if (session.role !== "pm" && session.role !== "orchestrator") {
      return { accepted: () => {}, failed: () => {} };
    }
    const previous = this.turns.get(session.id);
    const staged = this.stagedDirectSends.get(input);
    if (staged) {
      this.consumedDirectSends.add(input);
      this.turns.set(session.id, staged);
      return {
        accepted: () => {},
        failed: (mayHaveStarted) => this.restoreTurn(session.id, previous, mayHaveStarted),
      };
    }
    if (queuedMessageId !== undefined) {
      const popped = this.takeQueuedEntry(session.id, queuedMessageId);
      const nextCtx: WakeTurnContext = popped?.ctx ?? {
        provenance: "external",
        userTurnId: null,
        turnNo: 0,
      };
      this.turns.set(session.id, nextCtx);
      return {
        accepted: () => {},
        failed: (mayHaveStarted) => {
          this.restoreTurn(session.id, previous, mayHaveStarted);
          if (popped) this.restoreQueuedEntry(session.id, popped);
        },
      };
    }
    this.turns.set(session.id, { provenance: "external", userTurnId: null, turnNo: 0 });
    return {
      accepted: () => {},
      failed: (mayHaveStarted) => this.restoreTurn(session.id, previous, mayHaveStarted),
    };
  }

  private takeQueuedEntry(
    sessionId: string,
    queuedMessageId?: string,
  ): QueuedTurnEntry | undefined {
    const queue = this.queuedTurns.get(sessionId);
    if (!queue || queue.length === 0) return undefined;
    const idx =
      queuedMessageId !== undefined ? queue.findIndex((entry) => entry.id === queuedMessageId) : 0;
    if (idx === -1) return undefined;
    const [entry] = queue.splice(idx, 1);
    if (queue.length === 0) this.queuedTurns.delete(sessionId);
    return entry;
  }

  private restoreQueuedEntry(sessionId: string, entry: QueuedTurnEntry): void {
    let queue = this.queuedTurns.get(sessionId);
    if (!queue) {
      queue = [];
      this.queuedTurns.set(sessionId, queue);
    }
    queue.unshift(entry);
  }

  private restoreTurn(
    sessionId: string,
    previous: WakeTurnContext | undefined,
    mayHaveStarted: boolean,
  ): void {
    if (mayHaveStarted || previous === undefined) {
      this.turns.delete(sessionId);
      return;
    }
    this.turns.set(sessionId, previous);
  }

  canStartCard(sessionId: string | null): PmStartPermission {
    const ctx = sessionId ? this.turns.get(sessionId) : undefined;
    if (ctx?.provenance !== "user") {
      return {
        ok: false,
        reason: "non_user_turn",
        provenance: ctx?.provenance ?? "ledger",
        userTurnId: ctx?.userTurnId ?? null,
        turnNo: ctx?.turnNo ?? 0,
      };
    }
    if (!isTurnCapBypassed() && ctx.turnNo > DEFAULT_PM_TURN_CAP) {
      return {
        ok: false,
        reason: "turn_cap_exceeded",
        provenance: ctx.provenance,
        userTurnId: ctx.userTurnId,
        turnNo: ctx.turnNo,
      };
    }
    return {
      ok: true,
      provenance: ctx.provenance,
      userTurnId: ctx.userTurnId,
      turnNo: ctx.turnNo,
    };
  }

  private setUserTurnCount(userTurnId: string, count: number): void {
    const next = Math.max(this.userTurnCounts.get(userTurnId) ?? 0, count);
    this.userTurnCounts.delete(userTurnId);
    this.userTurnCounts.set(userTurnId, next);
    while (this.userTurnCounts.size > MAX_TRACKED_USER_TURNS) {
      const oldest = this.userTurnCounts.keys().next().value;
      if (oldest === undefined) break;
      this.userTurnCounts.delete(oldest);
    }
  }

  resolveEventContext(event: WakeRoleEvent): WakeTurnContext {
    switch (event.kind) {
      case "user_message": {
        const userTurnId = event.userTurnId ?? randomUUID();
        const turnNo = event.turnNo ?? 1;
        this.setUserTurnCount(userTurnId, turnNo);
        return {
          provenance: "user",
          userTurnId,
          turnNo,
        };
      }
      case "relay": {
        const sender = event.fromSessionId ? this.turns.get(event.fromSessionId) : undefined;
        if (sender) {
          if (sender.provenance !== "user") {
            return {
              provenance: sender.provenance,
              userTurnId: null,
              turnNo: 0,
            };
          }
          const userTurnId = sender.userTurnId ?? randomUUID();
          const baseTurn = Math.max(sender.turnNo, this.userTurnCounts.get(userTurnId) ?? 0);
          const turnNo = baseTurn + 1;
          this.setUserTurnCount(userTurnId, turnNo);
          return {
            provenance: "user",
            userTurnId,
            turnNo,
          };
        }
        if (event.provenance === "user") {
          const userTurnId = event.userTurnId ?? null;
          const baseTurn = userTurnId ? (this.userTurnCounts.get(userTurnId) ?? 0) : 0;
          const turnNo = event.turnNo ?? baseTurn + 1;
          if (userTurnId) {
            this.setUserTurnCount(userTurnId, turnNo);
          }
          return {
            provenance: "user",
            userTurnId,
            turnNo,
          };
        }
        return {
          provenance: event.provenance,
          userTurnId: null,
          turnNo: 0,
        };
      }
      case "card_transition":
      case "notice_wake":
        return {
          provenance: event.provenance,
          userTurnId: null,
          turnNo: 0,
        };
    }
  }

  markTransition(projectId: string | null, origin: string, cardState: string): boolean {
    const key = `${projectId ?? ""}\0${origin}\0${cardState}`;
    if (this.seenLedgerTransitions.has(key)) return false;
    this.seenLedgerTransitions.add(key);
    return true;
  }

  collectSnapshotTransitions(
    snapshot: AfBoardAllSnapshot,
    resolveProjectId: (afId: string, path: string) => string | null,
  ): AfSnapshotCardTransition[] {
    const transitions: AfSnapshotCardTransition[] = [];
    for (const entry of snapshot.projects) {
      const projectId = resolveProjectId(entry.id, entry.path);
      if (!projectId) continue;
      let byOrigin = this.lastObservedCardStates.get(projectId);
      const isBaseline = !byOrigin;
      if (!byOrigin) {
        byOrigin = new Map();
        this.lastObservedCardStates.set(projectId, byOrigin);
      }
      for (const card of entry.board.cards) {
        const origin = card.origin ?? `card:${card.key}`;
        const prev = byOrigin.get(origin);
        byOrigin.set(origin, card.card_state);
        if (!isBaseline && prev !== card.card_state) {
          transitions.push({
            projectId,
            origin,
            cardState: card.card_state,
            title: card.title ?? card.key,
          });
        }
      }
    }
    return transitions;
  }
}
