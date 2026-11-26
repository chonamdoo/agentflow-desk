import type { ExternalEffectRecord, P45ExternalEffectKind } from "@codeden/contracts/bots";
import type { MediaSlotLedger } from "./media-slot-ledger";

export type MediaSlotEffectRow = ExternalEffectRecord;

export type MediaJobPollReadyResult = {
  readonly status: "ready";
  readonly artifactSha256: string;
  readonly bytes: number;
  readonly vaultRef: string;
  readonly receiptId: string;
  readonly payload: Record<string, unknown>;
  readonly requireAudioTrack: boolean;
  readonly confirmedCostMicros?: number;
  readonly completeCleanup?: () => Promise<void>;
};

export type MediaJobPollResult =
  | { readonly status: "pending" }
  | MediaJobPollReadyResult
  | { readonly status: "failed"; readonly code: string };

export interface MediaJobPollerPort {
  pollEffect(
    effect: MediaSlotEffectRow,
    opts: { readonly timeoutMs: number; readonly signal: AbortSignal },
  ): Promise<MediaJobPollResult>;
  cancelEffect?(effect: MediaSlotEffectRow, opts: { readonly timeoutMs: number }): Promise<boolean>;
}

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
    readonly record?: ExternalEffectRecord;
  }): Promise<ProviderEffectReadbackVerdict>;
}

const DEFAULT_READBACK_POLL_TIMEOUT_MS = 5_000;
const FALLBACK_ZERO_SHA256 = "0".repeat(64);

export function createPollerBackedEffectReadbackPort(
  poller: MediaJobPollerPort,
  options?: {
    readonly ledger?: MediaSlotLedger;
    readonly timeoutMs?: number;
  },
): ProviderEffectReadbackPort {
  const timeoutMs = Math.max(50, options?.timeoutMs ?? DEFAULT_READBACK_POLL_TIMEOUT_MS);

  return {
    async queryEffectStatus(query): Promise<ProviderEffectReadbackVerdict> {
      const record = query.record ?? options?.ledger?.getEffect(query.effectId) ?? null;
      if (record?.state === "reserved" || !query.remoteJobId) {
        return { status: "unknown" };
      }

      const effectRow: MediaSlotEffectRow = record ?? {
        effectId: query.effectId,
        botId: "unknown",
        runId: "unknown",
        slotIndex: 0,
        kind: query.kind,
        state: "submitted",
        accountId: query.accountId,
        targetChannelOrRecipient: query.targetChannelOrRecipient,
        approvedIntentSha256: FALLBACK_ZERO_SHA256,
        artifactSha256: FALLBACK_ZERO_SHA256,
        estimatedCostMicros: 0,
        pendingCostMicros: 0,
        confirmedCostMicros: 0,
        remoteJobId: query.remoteJobId,
        remoteReceiptId: null,
        updatedAt: 0,
      };

      const abortController = new AbortController();
      const timer = setTimeout(() => {
        abortController.abort(new Error("media_readback_poll_timeout"));
      }, timeoutMs);
      timer.unref?.();

      try {
        const result = await poller.pollEffect(effectRow, {
          timeoutMs,
          signal: abortController.signal,
        });
        if (result.status === "ready") {
          return {
            status: "committed",
            remoteReceiptId: result.receiptId,
            ...(result.confirmedCostMicros !== undefined
              ? { confirmedCostMicros: result.confirmedCostMicros }
              : {}),
          };
        }
        if (result.status === "pending") {
          return { status: "pending" };
        }
        return { status: "unknown" };
      } finally {
        clearTimeout(timer);
      }
    },
  };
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
  readonly resumedPendingIds: readonly string[];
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
    const resumedPendingIds: string[] = [];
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
            record,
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

        if (verdict.status === "pending" && record.state === "submitted") {
          resumedPendingIds.push(record.effectId);
          continue;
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
      resumedPendingIds: Object.freeze(resumedPendingIds),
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
      resumedPendingIds: Object.freeze([]),
      heldUncertainIds: Object.freeze(heldUncertainIds),
      autoRepostedCount: 0 as const,
      needsYouCards: Object.freeze(needsYouCards),
      errors: Object.freeze(errors),
    });
  }
}
