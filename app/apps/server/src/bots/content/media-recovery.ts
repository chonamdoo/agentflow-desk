import type {
  ExternalEffectRecord,
  P45ExternalEffectKind,
} from "../../../../../packages/contracts/src/p45-content-media";
import type { MediaSlotLedger } from "./media-slot-ledger";

export type ProviderEffectReadbackVerdict =
  | {
      readonly status: "committed";
      readonly remoteReceiptId: string;
      readonly confirmedCostMicros?: number;
    }
  | { readonly status: "pending" }
  | { readonly status: "unknown" }
  | { readonly status: "not_found_pre_execution" };

export interface ProviderEffectReadbackPort {
  queryEffectStatus(query: {
    readonly effectId: string;
    readonly remoteJobId: string | null;
    readonly kind: P45ExternalEffectKind;
    readonly accountId: string;
    readonly targetChannelOrRecipient: string;
  }): Promise<ProviderEffectReadbackVerdict>;
}

export interface UncertainEffectReconciliationCard {
  readonly cardKind: "needs_you_effect_reconciliation";
  readonly effectId: string;
  readonly botId: string;
  readonly runId: string;
  readonly slotIndex: number;
  readonly kind: P45ExternalEffectKind;
  readonly accountId: string;
  readonly targetChannelOrRecipient: string;
  readonly remoteJobId: string | null;
  readonly pendingCostMicros: number;
  readonly autoRepostAllowed: false;
  readonly reason: string;
}

export interface MediaRecoveryItemError {
  readonly effectId: string;
  readonly message: string;
}

export interface MediaRecoveryReport {
  readonly inspectedCount: number;
  readonly resolvedCommittedIds: readonly string[];
  readonly heldUncertainIds: readonly string[];
  readonly autoRepostedCount: 0;
  readonly needsYouCards: readonly UncertainEffectReconciliationCard[];
  readonly errors: readonly MediaRecoveryItemError[];
}

function buildReconciliationCard(
  record: ExternalEffectRecord,
  reason: string,
): UncertainEffectReconciliationCard {
  return Object.freeze({
    cardKind: "needs_you_effect_reconciliation" as const,
    effectId: record.effectId,
    botId: record.botId,
    runId: record.runId,
    slotIndex: record.slotIndex,
    kind: record.kind,
    accountId: record.accountId,
    targetChannelOrRecipient: record.targetChannelOrRecipient,
    remoteJobId: record.remoteJobId,
    pendingCostMicros: record.pendingCostMicros,
    autoRepostAllowed: false as const,
    reason,
  });
}

export class MediaRecovery {
  private readonly ledger: MediaSlotLedger;

  constructor(ledger: MediaSlotLedger) {
    this.ledger = ledger;
  }

  async reconcileInFlightEffects(options?: {
    readonly botId?: string;
    readonly readbackPort?: ProviderEffectReadbackPort;
    readonly nowMs?: number;
  }): Promise<MediaRecoveryReport> {
    const inFlight = this.ledger.listByStates(
      ["reserved", "submitted", "uncertain"],
      options?.botId,
    );
    const resolvedCommittedIds: string[] = [];
    const heldUncertainIds: string[] = [];
    const needsYouCards: UncertainEffectReconciliationCard[] = [];
    const errors: MediaRecoveryItemError[] = [];

    for (const record of inFlight) {
      try {
        if (!options?.readbackPort) {
          const held = this.ledger.markUncertain(record.effectId, { nowMs: options?.nowMs });
          heldUncertainIds.push(held.effectId);
          needsYouCards.push(
            buildReconciliationCard(
              held,
              "Provider readback unavailable; holding uncertain effect with zero automatic retries",
            ),
          );
          continue;
        }

        let verdict: ProviderEffectReadbackVerdict;
        try {
          verdict = await options.readbackPort.queryEffectStatus({
            effectId: record.effectId,
            remoteJobId: record.remoteJobId,
            kind: record.kind,
            accountId: record.accountId,
            targetChannelOrRecipient: record.targetChannelOrRecipient,
          });
        } catch {
          const held = this.ledger.markUncertain(record.effectId, { nowMs: options.nowMs });
          heldUncertainIds.push(held.effectId);
          needsYouCards.push(
            buildReconciliationCard(
              held,
              "Provider readback threw an error; holding uncertain effect with zero automatic retries",
            ),
          );
          continue;
        }

        if (verdict.status === "committed" && verdict.remoteReceiptId.trim().length > 0) {
          try {
            const committed = this.ledger.markCommitted(record.effectId, {
              remoteReceiptId: verdict.remoteReceiptId,
              confirmedCostMicros: verdict.confirmedCostMicros,
              nowMs: options.nowMs,
            });
            resolvedCommittedIds.push(committed.effectId);
            continue;
          } catch (commitErr) {
            const held = this.ledger.markUncertain(record.effectId, { nowMs: options.nowMs });
            heldUncertainIds.push(held.effectId);
            needsYouCards.push(
              buildReconciliationCard(
                held,
                "Provider committed readback failed validation; quarantined as uncertain with zero automatic retries",
              ),
            );
            errors.push({
              effectId: record.effectId,
              message: commitErr instanceof Error ? commitErr.message : String(commitErr),
            });
            continue;
          }
        }

        const held = this.ledger.markUncertain(record.effectId, { nowMs: options.nowMs });
        heldUncertainIds.push(held.effectId);
        const reason =
          verdict.status === "pending"
            ? "Provider reports job still pending; holding uncertain effect without duplicate dispatch"
            : verdict.status === "not_found_pre_execution"
              ? "Provider did not confirm receipt; owner verification required before any re-dispatch"
              : "Provider readback returned ambiguous status; holding uncertain effect";
        needsYouCards.push(buildReconciliationCard(held, reason));
      } catch (err) {
        errors.push({
          effectId: record.effectId,
          message: err instanceof Error ? err.message : String(err),
        });
      }
    }

    return Object.freeze({
      inspectedCount: inFlight.length,
      resolvedCommittedIds: Object.freeze(resolvedCommittedIds),
      heldUncertainIds: Object.freeze(heldUncertainIds),
      autoRepostedCount: 0 as const,
      needsYouCards: Object.freeze(needsYouCards),
      errors: Object.freeze(errors),
    });
  }

  reconcileAfterRestore(options?: {
    readonly botId?: string;
    readonly nowMs?: number;
  }): MediaRecoveryReport {
    const inFlight = this.ledger.listByStates(
      ["reserved", "submitted", "uncertain"],
      options?.botId,
    );
    const heldUncertainIds: string[] = [];
    const needsYouCards: UncertainEffectReconciliationCard[] = [];
    const errors: MediaRecoveryItemError[] = [];

    for (const record of inFlight) {
      try {
        const held = this.ledger.markUncertain(record.effectId, { nowMs: options?.nowMs });
        heldUncertainIds.push(held.effectId);
        needsYouCards.push(
          buildReconciliationCard(
            held,
            record.state === "reserved"
              ? "Post-restore safety hold: pre-backup reserved effect quarantined as uncertain to prevent duplicate repost"
              : "Post-restore safety hold: external effect remains uncertain with zero automatic reposts",
          ),
        );
      } catch (err) {
        errors.push({
          effectId: record.effectId,
          message: err instanceof Error ? err.message : String(err),
        });
      }
    }

    return Object.freeze({
      inspectedCount: inFlight.length,
      resolvedCommittedIds: Object.freeze([]),
      heldUncertainIds: Object.freeze(heldUncertainIds),
      autoRepostedCount: 0 as const,
      needsYouCards: Object.freeze(needsYouCards),
      errors: Object.freeze(errors),
    });
  }
}
