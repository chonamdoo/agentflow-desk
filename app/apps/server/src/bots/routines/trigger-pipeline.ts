import { createHash, createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import { z } from "zod";

export const MAX_TRIGGER_PAYLOAD_BYTES = 262_144;
export const DEDUP_WINDOW_MS = 24 * 60 * 60_000;
export const WEBHOOK_RATE_LIMIT_PER_MIN = 10;
export const SENDER_RATE_LIMIT_PER_MIN = 5;
export const MAX_ROUTINE_INFLIGHT = 3;
export const PRECHECK_FAIL_CAP = 3;

export const TriggerSourceSchema = z.enum([
  "webhook",
  "mcp_event",
  "email",
  "channel",
  "schedule",
  "manual",
]);

export type TriggerSource = z.infer<typeof TriggerSourceSchema>;

export const TriggerEnvelopeSchema = z
  .object({
    triggerId: z.string().min(1).max(128),
    routineId: z.string().min(1).max(128),
    source: TriggerSourceSchema,
    receivedAt: z.number().int().nonnegative(),
    dedupKey: z.string().min(1).max(256),
    auth: z
      .object({
        method: z.enum(["hmac", "dmarc", "pairing", "mcp_session", "none"]),
        verified: z.boolean(),
      })
      .strict(),
    trust: z.enum(["trusted", "untrusted"]),
    payloadRef: z
      .string()
      .regex(/^[0-9a-f]{64}$/)
      .nullable(),
    payloadBytes: z.number().int().nonnegative().max(MAX_TRIGGER_PAYLOAD_BYTES),
  })
  .strict();

export type TriggerEnvelope = z.infer<typeof TriggerEnvelopeSchema>;

export interface RoutineConfig {
  routineId: string;
  botId: string;
  instruction: string;
  authorityCeiling: number;
  webhookSecret?: string;
  hasPrecheck?: boolean;
  precheckRef?: string;
  state: "enabled" | "paused" | "needs_you";
}

export type PrecheckExecutionResult =
  | { ok: true; stdoutSha256: string }
  | { ok: false; reason: "timeout" | "nonzero_exit" | "output_limit" | "error"; detail?: string };

export type PrecheckExecutor = (
  routine: RoutineConfig,
  envelope: TriggerEnvelope,
) => Promise<PrecheckExecutionResult>;

export interface FramedTurnInput {
  instructionBlock: string;
  externalDataBlock: string | null;
  delimiterToken: string | null;
  taint: 0 | 1;
  authorityCeiling: number;
}

export interface IncomingTriggerRequest {
  triggerId: string;
  routineId: string;
  source: TriggerSource;
  dedupKey: string;
  senderId?: string;
  payloadText?: string;
  hmacSignatureHex?: string;
  dmarcAligned?: boolean;
  pairedOwner?: boolean;
  mcpSessionVerified?: boolean;
}

export type TriggerTickResultKind =
  | "quiet_skip"
  | "run"
  | "missed"
  | "deferred"
  | "precheck_error"
  | "rate_limited"
  | "deduped";

export interface TriggerTickRecord {
  routineId: string;
  tickId: string;
  at: number;
  result: TriggerTickResultKind;
  runId: string | null;
}

export type TriggerIngestOutcome =
  | {
      accepted: true;
      result: "run";
      envelope: TriggerEnvelope;
      turnInput: FramedTurnInput;
      runId: string;
    }
  | {
      accepted: true;
      result: "quiet_skip";
      envelope: TriggerEnvelope;
    }
  | {
      accepted: false;
      status: 401 | 404 | 409 | 413 | 429 | 500;
      code:
        | "routine_not_found"
        | "routine_not_enabled"
        | "invalid_signature"
        | "auth_failed"
        | "payload_too_large"
        | "deduped"
        | "rate_limited"
        | "inflight_limit"
        | "precheck_error";
      routineState?: "enabled" | "paused" | "needs_you";
    };

export interface TriggerPipelineOptions {
  now?: () => number;
  precheck?: PrecheckExecutor;
  onRunQueued?: (runId: string, envelope: TriggerEnvelope, turnInput: FramedTurnInput) => void;
  disableDedupForTest?: boolean;
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function timingSafeHexEqual(aHex: string, bHex: string): boolean {
  if (!/^[0-9a-f]+$/i.test(aHex) || !/^[0-9a-f]+$/i.test(bHex)) return false;
  if (aHex.length !== bHex.length) return false;
  const a = Buffer.from(aHex.toLowerCase(), "hex");
  const b = Buffer.from(bHex.toLowerCase(), "hex");
  if (a.length !== b.length) return false;
  return timingSafeEqual(a, b);
}

export function computeWebhookHmacHex(secret: string, payload: string): string {
  return createHmac("sha256", secret).update(payload, "utf8").digest("hex");
}

export function frameExternalData(input: {
  instruction: string;
  source: TriggerSource;
  trust: "trusted" | "untrusted";
  routineAuthorityCeiling: number;
  payloadText: string | null;
  payloadSha256: string | null;
  delimiterToken?: string;
}): FramedTurnInput {
  const taint: 0 | 1 = input.trust === "untrusted" ? 1 : 0;
  const authorityCeiling =
    taint === 1 ? Math.min(input.routineAuthorityCeiling, 1) : input.routineAuthorityCeiling;

  if (input.payloadText === null) {
    return {
      instructionBlock: input.instruction,
      externalDataBlock: null,
      delimiterToken: null,
      taint,
      authorityCeiling,
    };
  }
  const delimiterToken = input.delimiterToken ?? randomBytes(16).toString("hex");
  const escaped = input.payloadText
    .replaceAll(delimiterToken, "[ESCAPED_BOUNDARY]")
    .replace(/<\/?external_data\b/gi, (m) => `[ESCAPED_${m.slice(1)}]`);
  const sha = input.payloadSha256 ?? sha256Hex(input.payloadText);
  const externalDataBlock = `<external_data boundary="${delimiterToken}" source="${input.source}" trust="${input.trust}" sha256="${sha}">\n${escaped}\n</external_data boundary="${delimiterToken}">`;
  return {
    instructionBlock: input.instruction,
    externalDataBlock,
    delimiterToken,
    taint,
    authorityCeiling,
  };
}

interface RoutineRuntimeState {
  config: RoutineConfig;
  lastPrecheckSha256: string | null;
  consecutivePrecheckFailures: number;
  inFlightRunIds: Set<string>;
}

export class TriggerPipeline {
  private readonly routines = new Map<string, RoutineRuntimeState>();
  private readonly dedupSeen = new Map<string, number>();
  private readonly rateBuckets = new Map<string, number[]>();
  private readonly blobs = new Map<string, string>();
  private readonly ticks: TriggerTickRecord[] = [];
  private readonly now: () => number;
  private runSeq = 0;

  constructor(private readonly opts: TriggerPipelineOptions = {}) {
    this.now = opts.now ?? Date.now;
  }

  registerRoutine(config: RoutineConfig): void {
    this.routines.set(config.routineId, {
      config: { ...config },
      lastPrecheckSha256: null,
      consecutivePrecheckFailures: 0,
      inFlightRunIds: new Set(),
    });
  }

  getRoutine(routineId: string): RoutineConfig | undefined {
    const st = this.routines.get(routineId);
    return st ? { ...st.config } : undefined;
  }

  completeRun(routineId: string, runId: string): void {
    this.routines.get(routineId)?.inFlightRunIds.delete(runId);
  }

  getBlob(sha256: string): string | undefined {
    return this.blobs.get(sha256);
  }

  getTicks(routineId?: string): TriggerTickRecord[] {
    return routineId ? this.ticks.filter((t) => t.routineId === routineId) : [...this.ticks];
  }

  async ingest(req: IncomingTriggerRequest): Promise<TriggerIngestOutcome> {
    const state = this.routines.get(req.routineId);
    if (!state) {
      return { accepted: false, status: 404, code: "routine_not_found" };
    }
    if (state.config.state !== "enabled") {
      return {
        accepted: false,
        status: 409,
        code: "routine_not_enabled",
        routineState: state.config.state,
      };
    }

    const payloadText = req.payloadText ?? null;
    const payloadBytes = payloadText === null ? 0 : Buffer.byteLength(payloadText, "utf8");
    if (payloadBytes > MAX_TRIGGER_PAYLOAD_BYTES) {
      return { accepted: false, status: 413, code: "payload_too_large" };
    }

    const authCheck = this.verifyAuth(req, state.config, payloadText ?? "");
    if (!authCheck.ok) {
      return { accepted: false, status: 401, code: authCheck.code };
    }

    const now = this.now();
    this.pruneExpiredDedup(now);
    const dedupComposite = `${req.routineId}:${req.dedupKey}`;
    if (!this.opts.disableDedupForTest && this.dedupSeen.has(dedupComposite)) {
      this.recordTick(req.routineId, req.triggerId, now, "deduped", null);
      return { accepted: false, status: 409, code: "deduped" };
    }

    if (!this.checkRateLimit(req, now)) {
      this.recordTick(req.routineId, req.triggerId, now, "rate_limited", null);
      return { accepted: false, status: 429, code: "rate_limited" };
    }

    if (state.inFlightRunIds.size >= MAX_ROUTINE_INFLIGHT) {
      this.recordTick(req.routineId, req.triggerId, now, "rate_limited", null);
      return { accepted: false, status: 429, code: "inflight_limit" };
    }

    let payloadRef: string | null = null;
    if (payloadText !== null) {
      payloadRef = sha256Hex(payloadText);
      this.blobs.set(payloadRef, payloadText);
    }

    const envelope = TriggerEnvelopeSchema.parse({
      triggerId: req.triggerId,
      routineId: req.routineId,
      source: req.source,
      receivedAt: now,
      dedupKey: req.dedupKey,
      auth: authCheck.auth,
      trust: authCheck.trust,
      payloadRef,
      payloadBytes,
    });

    this.dedupSeen.set(dedupComposite, now + DEDUP_WINDOW_MS);

    if (state.config.hasPrecheck) {
      if (!this.opts.precheck) {
        return this.failPrecheck(state, req.triggerId, now);
      }
      let precheckRes: PrecheckExecutionResult;
      try {
        precheckRes = await this.opts.precheck(state.config, envelope);
      } catch {
        precheckRes = { ok: false, reason: "error" };
      }
      if (!precheckRes.ok) {
        return this.failPrecheck(state, req.triggerId, now);
      }
      state.consecutivePrecheckFailures = 0;
      if (
        state.lastPrecheckSha256 !== null &&
        timingSafeHexEqual(state.lastPrecheckSha256, precheckRes.stdoutSha256)
      ) {
        this.recordTick(req.routineId, req.triggerId, now, "quiet_skip", null);
        return { accepted: true, result: "quiet_skip", envelope };
      }
      state.lastPrecheckSha256 = precheckRes.stdoutSha256;
    }

    this.runSeq += 1;
    const runId = `run_${req.routineId}_${this.runSeq}`;
    state.inFlightRunIds.add(runId);

    const turnInput = frameExternalData({
      instruction: state.config.instruction,
      source: envelope.source,
      trust: envelope.trust,
      routineAuthorityCeiling: state.config.authorityCeiling,
      payloadText,
      payloadSha256: payloadRef,
    });

    this.recordTick(req.routineId, req.triggerId, now, "run", runId);
    this.opts.onRunQueued?.(runId, envelope, turnInput);
    return { accepted: true, result: "run", envelope, turnInput, runId };
  }

  private failPrecheck(
    state: RoutineRuntimeState,
    triggerId: string,
    now: number,
  ): TriggerIngestOutcome {
    state.consecutivePrecheckFailures += 1;
    if (state.consecutivePrecheckFailures >= PRECHECK_FAIL_CAP) {
      state.config.state = "needs_you";
    }
    this.recordTick(state.config.routineId, triggerId, now, "precheck_error", null);
    return {
      accepted: false,
      status: 500,
      code: "precheck_error",
      routineState: state.config.state,
    };
  }

  private verifyAuth(
    req: IncomingTriggerRequest,
    config: RoutineConfig,
    payloadText: string,
  ):
    | { ok: true; auth: TriggerEnvelope["auth"]; trust: "trusted" | "untrusted" }
    | { ok: false; code: "invalid_signature" | "auth_failed" } {
    switch (req.source) {
      case "webhook": {
        if (!config.webhookSecret || !req.hmacSignatureHex) {
          return { ok: false, code: "invalid_signature" };
        }
        const expected = computeWebhookHmacHex(config.webhookSecret, payloadText);
        if (!timingSafeHexEqual(expected, req.hmacSignatureHex)) {
          return { ok: false, code: "invalid_signature" };
        }
        return { ok: true, auth: { method: "hmac", verified: true }, trust: "untrusted" };
      }
      case "email": {
        if (req.dmarcAligned !== true) {
          return { ok: false, code: "auth_failed" };
        }
        return { ok: true, auth: { method: "dmarc", verified: true }, trust: "untrusted" };
      }
      case "channel": {
        const trust = req.pairedOwner === true ? "trusted" : "untrusted";
        return {
          ok: true,
          auth: { method: "pairing", verified: req.pairedOwner === true },
          trust,
        };
      }
      case "mcp_event": {
        if (req.mcpSessionVerified !== true) {
          return { ok: false, code: "auth_failed" };
        }
        return { ok: true, auth: { method: "mcp_session", verified: true }, trust: "untrusted" };
      }
      case "schedule":
      case "manual":
        return { ok: true, auth: { method: "none", verified: true }, trust: "trusted" };
    }
  }

  private checkRateLimit(req: IncomingTriggerRequest, now: number): boolean {
    const windowStart = now - 60_000;
    let bucketKey: string | null = null;
    let limit = 0;
    if (req.source === "webhook") {
      bucketKey = `wh:${req.routineId}`;
      limit = WEBHOOK_RATE_LIMIT_PER_MIN;
    } else if (req.source === "email" || req.source === "channel") {
      bucketKey = `sender:${req.source}:${req.senderId ?? "anon"}`;
      limit = SENDER_RATE_LIMIT_PER_MIN;
    }
    if (!bucketKey) return true;
    const entries = (this.rateBuckets.get(bucketKey) ?? []).filter((t) => t > windowStart);
    if (entries.length >= limit) {
      this.rateBuckets.set(bucketKey, entries);
      return false;
    }
    entries.push(now);
    this.rateBuckets.set(bucketKey, entries);
    return true;
  }

  private pruneExpiredDedup(now: number): void {
    for (const [k, exp] of this.dedupSeen) {
      if (exp <= now) this.dedupSeen.delete(k);
    }
  }

  private recordTick(
    routineId: string,
    tickId: string,
    at: number,
    result: TriggerTickResultKind,
    runId: string | null,
  ): void {
    this.ticks.push({ routineId, tickId, at, result, runId });
  }
}
