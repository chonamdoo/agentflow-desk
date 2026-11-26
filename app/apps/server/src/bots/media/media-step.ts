import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  type BotMediaStepParams,
  BotMediaStepParamsSchema,
  stableStringify,
} from "@codeden/contracts/bots";
import { HttpEndpointGateError, isLoopbackEndpointHost } from "../../security/http-endpoint-gate";
import {
  formatHttpMediaTarget,
  HTTP_MEDIA_TARGET_PREFIX,
  isHttpMediaEffect,
  isHttpMediaTarget,
  type MediaSlotLedger,
} from "../content/media-slot-ledger";
import { runInSavepointTx } from "../runtime/run-fsm";
import {
  assertMetadataFreeOfSecrets,
  type MediaAdapter,
  type MediaAdapterContext,
  type MediaAdapterRequest,
  type MediaArtifactSink,
  MediaSecretEchoError,
  type StoredMediaArtifact,
} from "./media-adapter";
import { MediaReferenceImageError } from "./venice-adapter";

export { HTTP_MEDIA_TARGET_PREFIX, isHttpMediaEffect, isHttpMediaTarget };

export interface ExecuteBotMediaStepOptions {
  readonly db: DatabaseSync;
  readonly ledger: MediaSlotLedger;
  readonly adapter: MediaAdapter;
  readonly ctx: MediaAdapterContext;
  readonly sink: MediaArtifactSink;
  readonly botId: string;
  readonly runId: string;
  readonly seq: number;
  readonly slotIndex?: number;
  readonly accountId: string;
  readonly approvedIntentSha256: string;
  readonly endpoint: string;
  readonly model: string;
  readonly prompt: string;
  readonly params: BotMediaStepParams;
  readonly budgetCeilingMicros: number;
  readonly maxSlotsPerRun?: number;
  readonly extraParams?: Readonly<Record<string, unknown>>;
  readonly nowMs?: number;
  readonly onQueuedInTx?: (queued: {
    readonly effectId: string;
    readonly remoteJobId: string;
    readonly downloadUrl?: string;
  }) => void;
}

export type BotMediaStepResult =
  | {
      readonly kind: "sync";
      readonly stored: StoredMediaArtifact;
      readonly effectId: string;
      readonly receiptId: string;
      readonly outputLine: string;
    }
  | {
      readonly kind: "queued";
      readonly effectId: string;
      readonly remoteJobId: string;
      readonly downloadUrl?: string;
    }
  | {
      readonly kind: "rejected";
      readonly effectId: string | null;
      readonly httpStatus: number;
      readonly code: string;
    }
  | {
      readonly kind: "refused";
      readonly code:
        | "active_mcp_task_in_run"
        | "unsupported_media_kind"
        | "media_cost_estimate_required"
        | "media_cost_quote_unavailable"
        | "budget_ceiling_exceeded"
        | "slot_cap_exceeded"
        | "slot_conflict"
        | "effect_already_reserved"
        | "effect_already_committed"
        | "effect_blocked_uncertain"
        | "aborted_before_submit";
      readonly effectId?: string;
      readonly message: string;
    }
  | {
      readonly kind: "uncertain";
      readonly effectId: string;
      readonly code: string;
    };

export function computeMediaStepArtifactSha256(input: {
  readonly runId: string;
  readonly seq: number;
  readonly adapter: string;
  readonly model: string;
  readonly params: BotMediaStepParams;
  readonly prompt: string;
}): string {
  const canonical = stableStringify([
    input.runId,
    input.seq,
    input.adapter,
    input.model,
    input.params,
    input.prompt,
  ]);
  return createHash("sha256").update(canonical, "utf8").digest("hex");
}

function hasActiveMcpTasksForRun(db: DatabaseSync, runId: string): boolean {
  const tableRow = db
    .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_mcp_tasks'")
    .get() as { hit: number } | undefined;
  if (!tableRow) return false;
  const activeRow = db
    .prepare("SELECT COUNT(*) AS cnt FROM bot_mcp_tasks WHERE run_id = ? AND terminal_at IS NULL")
    .get(runId) as { cnt: number };
  return Number(activeRow.cnt) > 0;
}

function classifyUncertainErrorCode(err: unknown): string {
  if (err instanceof MediaSecretEchoError || err instanceof MediaReferenceImageError) {
    return err.code;
  }
  if (err instanceof HttpEndpointGateError) {
    return err.code;
  }
  if (err instanceof Error && err.name === "AbortError") {
    return "transfer_aborted";
  }
  return "submit_uncertain";
}

function mapPreSubmitClientRejection(
  err: unknown,
): { readonly httpStatus: number; readonly code: string } | null {
  if (!(err instanceof HttpEndpointGateError)) return null;
  if (
    err.code === "upstream_http_error" &&
    err.upstreamStatus !== undefined &&
    err.upstreamStatus >= 400 &&
    err.upstreamStatus < 500
  ) {
    return {
      httpStatus: err.upstreamStatus,
      code: `http_${err.upstreamStatus}`,
    };
  }
  return null;
}

export async function executeBotMediaStep(
  opts: ExecuteBotMediaStepOptions,
): Promise<BotMediaStepResult> {
  const parsedParams = BotMediaStepParamsSchema.parse(opts.params);
  const model = opts.model.trim();
  const prompt = opts.prompt.trim();
  const endpoint = opts.endpoint.trim();
  if (model.length === 0 || prompt.length === 0 || endpoint.length === 0) {
    throw new RangeError("model, prompt, and endpoint must be non-empty");
  }
  if (!Number.isSafeInteger(opts.seq) || opts.seq < 0) {
    throw new RangeError("seq must be a non-negative safe integer");
  }

  if (hasActiveMcpTasksForRun(opts.db, opts.runId)) {
    return {
      kind: "refused",
      code: "active_mcp_task_in_run",
      message: `Run '${opts.runId}' has active non-terminal bot_mcp_tasks`,
    };
  }

  if (!opts.adapter.kinds.includes(parsedParams.kind)) {
    return {
      kind: "refused",
      code: "unsupported_media_kind",
      message: `Media adapter '${opts.adapter.id}' does not support kind '${parsedParams.kind}'`,
    };
  }

  const adapterRequest: MediaAdapterRequest = {
    kind: parsedParams.kind,
    endpoint,
    model,
    prompt,
    ...(parsedParams.duration !== undefined ? { duration: parsedParams.duration } : {}),
    ...(parsedParams.resolution !== undefined ? { resolution: parsedParams.resolution } : {}),
    ...(parsedParams.aspectRatio !== undefined ? { aspectRatio: parsedParams.aspectRatio } : {}),
    ...(parsedParams.audio !== undefined ? { audio: parsedParams.audio } : {}),
    ...(parsedParams.referenceImageSha256 !== undefined
      ? { referenceImageSha256: parsedParams.referenceImageSha256 }
      : {}),
    ...(opts.extraParams !== undefined ? { extraParams: opts.extraParams } : {}),
  };

  const isLoopback = isLoopbackEndpointHost(new URL(endpoint).hostname);
  let quotedCostMicros = 0;
  if (opts.adapter.quote) {
    try {
      const quoted = await opts.adapter.quote(adapterRequest, opts.ctx);
      if (!Number.isSafeInteger(quoted.costMicros) || quoted.costMicros < 0) {
        throw new RangeError("Media adapter quote returned invalid costMicros");
      }
      quotedCostMicros = quoted.costMicros;
    } catch (err) {
      const rejected = mapPreSubmitClientRejection(err);
      if (rejected) {
        return {
          kind: "rejected",
          effectId: null,
          httpStatus: rejected.httpStatus,
          code: rejected.code,
        };
      }
      throw err;
    }
  }

  if (!isLoopback && (!opts.adapter.quote || quotedCostMicros <= 0)) {
    return {
      kind: "refused",
      code: "media_cost_quote_unavailable",
      message: `Remote ${parsedParams.kind} media steps require a verified positive adapter cost quote`,
    };
  }

  const estimatedCostMicros = Math.max(quotedCostMicros, parsedParams.estimatedCostMicros ?? 0);

  const budgetCeilingMicros =
    parsedParams.budgetCeilingMicros !== undefined
      ? Math.min(parsedParams.budgetCeilingMicros, opts.budgetCeilingMicros)
      : opts.budgetCeilingMicros;
  const artifactSha256 = computeMediaStepArtifactSha256({
    runId: opts.runId,
    seq: opts.seq,
    adapter: opts.adapter.id,
    model,
    params: parsedParams,
    prompt,
  });

  const reserved = opts.ledger.reserveEffect({
    botId: opts.botId,
    runId: opts.runId,
    slotIndex: opts.slotIndex ?? opts.seq,
    kind: parsedParams.kind,
    accountId: opts.accountId,
    targetChannelOrRecipient: formatHttpMediaTarget(opts.adapter.id, model),
    approvedIntentSha256: opts.approvedIntentSha256,
    artifactSha256,
    estimatedCostMicros,
    budgetCeilingMicros,
    maxSlotsPerRun: opts.maxSlotsPerRun,
    nowMs: opts.nowMs,
  });

  if (reserved.status !== "reserved") {
    switch (reserved.status) {
      case "rejected_budget_ceiling":
        return {
          kind: "refused",
          code: "budget_ceiling_exceeded",
          message: reserved.message,
        };
      case "rejected_slot_cap":
        return {
          kind: "refused",
          code: "slot_cap_exceeded",
          message: reserved.message,
        };
      case "rejected_slot_conflict":
        return {
          kind: "refused",
          code: "slot_conflict",
          message: reserved.message,
        };
      case "already_reserved":
        return {
          kind: "refused",
          code: "effect_already_reserved",
          effectId: reserved.record.effectId,
          message: `Effect '${reserved.record.effectId}' is already reserved`,
        };
      case "already_committed":
        return {
          kind: "refused",
          code: "effect_already_committed",
          effectId: reserved.record.effectId,
          message: `Effect '${reserved.record.effectId}' is already committed`,
        };
      case "blocked_uncertain":
        return {
          kind: "refused",
          code: "effect_blocked_uncertain",
          effectId: reserved.record.effectId,
          message: `Effect '${reserved.record.effectId}' is blocked in ${reserved.record.state} state`,
        };
    }
  }

  const effectId = reserved.record.effectId;

  if (opts.ctx.signal?.aborted) {
    opts.ledger.releaseReservation(effectId, opts.nowMs);
    return {
      kind: "refused",
      code: "aborted_before_submit",
      effectId,
      message: "Media step was aborted before network submission",
    };
  }

  try {
    const outcome = await opts.adapter.submit(adapterRequest, opts.ctx, opts.sink);
    if (outcome.kind === "sync") {
      assertMetadataFreeOfSecrets(outcome.receiptId, opts.ctx.knownSecrets, "receiptId");
      runInSavepointTx(opts.db, () => {
        opts.ledger.markSubmitted(effectId, { nowMs: opts.nowMs });
        opts.ledger.markCommitted(effectId, {
          remoteReceiptId: outcome.receiptId,
          confirmedCostMicros: estimatedCostMicros,
          nowMs: opts.nowMs,
        });
      });
      return {
        kind: "sync",
        stored: outcome.stored,
        effectId,
        receiptId: outcome.receiptId,
        outputLine: `media:${effectId} sha256:${outcome.stored.sha256}`,
      };
    }
    if (outcome.kind === "queued") {
      assertMetadataFreeOfSecrets(outcome.remoteJobId, opts.ctx.knownSecrets, "remoteJobId");
      if (outcome.downloadUrl) {
        assertMetadataFreeOfSecrets(outcome.downloadUrl, opts.ctx.knownSecrets, "downloadUrl");
      }
      const queuedInfo = {
        effectId,
        remoteJobId: outcome.remoteJobId,
        ...(outcome.downloadUrl ? { downloadUrl: outcome.downloadUrl } : {}),
      };
      runInSavepointTx(opts.db, () => {
        opts.ledger.markSubmitted(effectId, {
          remoteJobId: outcome.remoteJobId,
          nowMs: opts.nowMs,
        });
        opts.onQueuedInTx?.(queuedInfo);
      });
      return {
        kind: "queued",
        ...queuedInfo,
      };
    }

    const current = opts.ledger.getEffect(effectId);
    if (current?.state === "submitted") {
      opts.ledger.releaseSubmitted(effectId, {
        evidence: `http_${outcome.httpStatus}:${outcome.code}`,
        nowMs: opts.nowMs,
      });
    } else if (current?.state === "reserved") {
      opts.ledger.releaseReservation(effectId, opts.nowMs);
    }
    return {
      kind: "rejected",
      effectId,
      httpStatus: outcome.httpStatus,
      code: outcome.code,
    };
  } catch (err) {
    opts.ledger.markUncertain(effectId, { nowMs: opts.nowMs });
    return {
      kind: "uncertain",
      effectId,
      code: classifyUncertainErrorCode(err),
    };
  }
}
