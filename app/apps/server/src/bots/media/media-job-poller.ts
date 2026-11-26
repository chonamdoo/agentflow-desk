import { createHash } from "node:crypto";
import { rmSync } from "node:fs";
import { readFile } from "node:fs/promises";
import type { DatabaseSync } from "node:sqlite";
import { HttpEndpointGateError, isLoopbackEndpointHost } from "../../security/http-endpoint-gate";
import type { PinnedHttpTransport } from "../../security/pinned-https-stream";
import type { SsrfPolicyOptions } from "../../security/ssrf-policy";
import type { SecretStore } from "../../services/secrets";
import type {
  MediaJobPollerPort,
  MediaJobPollResult,
  MediaSlotEffectRow,
} from "../content/media-recovery";
import { BotStore } from "../core/bot-store";
import type { DiskArtifactVaultFileResult } from "../p45-wiring/adapters";
import type { ArtifactVault } from "../receipts/receipt-validators";
import {
  createMediaAdapterContext,
  createMediaArtifactSink,
  type MediaAdapterJob,
  MediaAdapterRegistry,
  type MediaVaultFileWriter,
  type StoredMediaArtifact,
} from "./media-adapter";
import { probeMp4, toMediaProbePayload } from "./mp4-probe";
import { resolveProviderApiKey } from "./provider-secret";
import { createVeniceMediaAdapter } from "./venice-adapter";

const MEDIA_CLEANUP_TIMEOUT_MS = 5_000;

export function createDefaultMediaAdapterRegistry(): MediaAdapterRegistry {
  const registry = new MediaAdapterRegistry();
  registry.register(createVeniceMediaAdapter());
  return registry;
}

export function toMediaVaultFileWriter(vault: ArtifactVault): MediaVaultFileWriter {
  const candidate = vault as Partial<MediaVaultFileWriter> & {
    put?: ((content: Buffer | string) => { vaultRef: string; sha256: string }) &
      ((vaultRef: string, content: Buffer | string) => { vaultRef: string; sha256: string });
  };
  if (typeof candidate.putFile === "function") {
    return { putFile: candidate.putFile.bind(vault) };
  }
  return {
    async putFile(tmpPath: string, expectedSha256?: string): Promise<DiskArtifactVaultFileResult> {
      const bytes = await readFile(tmpPath);
      const sha256 = createHash("sha256").update(bytes).digest("hex");
      if (expectedSha256 !== undefined && sha256 !== expectedSha256.trim().toLowerCase()) {
        throw new Error("Artifact vault sha256 mismatch");
      }
      if (typeof candidate.put !== "function") {
        throw new Error("Vault does not support writing binary media files");
      }
      const vaultRef = `sha256:${sha256}`;
      const stored =
        candidate.put.length <= 1 ? candidate.put(bytes) : candidate.put(vaultRef, bytes);
      try {
        rmSync(tmpPath, { force: true });
      } catch {
        return {
          vaultRef: stored.vaultRef,
          sha256: stored.sha256,
          bytes: bytes.byteLength,
          path: tmpPath,
        };
      }
      return {
        vaultRef: stored.vaultRef,
        sha256: stored.sha256,
        bytes: bytes.byteLength,
        path: tmpPath,
      };
    },
  };
}

export interface CreateMediaJobPollerDeps {
  readonly db: DatabaseSync;
  readonly secrets: SecretStore;
  readonly vault: ArtifactVault;
  readonly settings: () => {
    readonly providers?: {
      readonly httpEndpointHosts?: readonly string[];
    };
  };
  readonly registry?: MediaAdapterRegistry;
  readonly tmpDir?: string;
  readonly allowLoopback?: boolean;
  readonly downloadAllowLoopback?: boolean;
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly transport?: PinnedHttpTransport;
}

interface PinnedMediaJobSnapshot {
  readonly effectId: string;
  readonly remoteJobId: string;
  readonly adapter: string;
  readonly bindingId: string;
  readonly endpoint: string;
  readonly model: string;
  readonly authMode: string;
  readonly vaultRef: string | null;
  readonly requireAudioTrack: boolean;
  readonly downloadUrl?: string;
}

function normalizePositiveBudgetMs(raw: number): number {
  if (!Number.isFinite(raw) || raw < 1) {
    return 1;
  }
  return Math.floor(raw);
}

async function raceWithDeadlineAndSignal<T>(
  promise: Promise<T>,
  deadlineAt: number,
  signal?: AbortSignal,
): Promise<T> {
  if (signal?.aborted) {
    promise.catch(() => undefined);
    throw new HttpEndpointGateError("transfer_aborted", "aborted", null);
  }
  const remainingMs = deadlineAt - Date.now();
  if (remainingMs <= 0) {
    promise.catch(() => undefined);
    throw new HttpEndpointGateError("transfer_timeout", "aborted", null);
  }
  return await new Promise<T>((resolvePromise, rejectPromise) => {
    let settled = false;
    const onAbort = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      rejectPromise(new HttpEndpointGateError("transfer_aborted", "aborted", null));
    };
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      signal?.removeEventListener("abort", onAbort);
      rejectPromise(new HttpEndpointGateError("transfer_timeout", "aborted", null));
    }, remainingMs);
    timer.unref?.();
    signal?.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (value) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        signal?.removeEventListener("abort", onAbort);
        resolvePromise(value);
      },
      (err: unknown) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        signal?.removeEventListener("abort", onAbort);
        rejectPromise(err);
      },
    );
  });
}

function parseEventPayloadObject(raw: string): Record<string, unknown> | null {
  try {
    const parsed = JSON.parse(raw) as unknown;
    return parsed !== null && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

function resolvePinnedMediaJobSnapshot(
  db: DatabaseSync,
  runId: string,
  effectId: string,
): PinnedMediaJobSnapshot | null {
  const tableExists = db
    .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_run_events'")
    .get();
  if (!tableExists) return null;
  const rows = db
    .prepare(
      `SELECT payload_json
         FROM bot_run_events
        WHERE run_id = ? AND type = 'media.job_submitted'
        ORDER BY seq DESC`,
    )
    .all(runId) as Array<{ readonly payload_json?: string | null }>;
  for (const row of rows) {
    if (!row.payload_json) continue;
    const parsed = parseEventPayloadObject(row.payload_json);
    if (!parsed || parsed.effectId !== effectId) continue;
    if (
      typeof parsed.remoteJobId !== "string" ||
      parsed.remoteJobId.trim().length === 0 ||
      typeof parsed.adapter !== "string" ||
      typeof parsed.bindingId !== "string" ||
      typeof parsed.endpoint !== "string" ||
      typeof parsed.model !== "string" ||
      typeof parsed.authMode !== "string" ||
      (parsed.vaultRef !== null && typeof parsed.vaultRef !== "string") ||
      typeof parsed.requireAudioTrack !== "boolean"
    ) {
      continue;
    }
    return {
      effectId,
      remoteJobId: parsed.remoteJobId,
      adapter: parsed.adapter,
      bindingId: parsed.bindingId,
      endpoint: parsed.endpoint,
      model: parsed.model,
      authMode: parsed.authMode,
      vaultRef: parsed.vaultRef,
      requireAudioTrack: parsed.requireAudioTrack,
      ...(typeof parsed.downloadUrl === "string" && parsed.downloadUrl.trim().length > 0
        ? { downloadUrl: parsed.downloadUrl.trim() }
        : {}),
    };
  }
  return null;
}

function buildProbePayload(stored: StoredMediaArtifact): Record<string, unknown> {
  if (stored.probe) {
    return { ...toMediaProbePayload(stored.probe, stored.vaultRef) };
  }
  return {
    mediaVaultRef: stored.vaultRef,
    mediaSha256: stored.sha256,
  };
}

export function createMediaJobPoller(deps: CreateMediaJobPollerDeps): MediaJobPollerPort {
  const registry = deps.registry ?? createDefaultMediaAdapterRegistry();
  const sink = createMediaArtifactSink({
    vault: toMediaVaultFileWriter(deps.vault),
    tmpDir: deps.tmpDir,
    probeMp4,
  });

  const resolveEffectBinding = async (
    effect: MediaSlotEffectRow,
    pinned: PinnedMediaJobSnapshot,
    deadlineAt: number,
    signal?: AbortSignal,
  ) => {
    const botStore = new BotStore(deps.db, { skipSchemaInit: true });
    const binding = botStore.getProviderBinding(effect.accountId);
    if (
      binding?.harness !== "http-media" ||
      binding.bindingId !== pinned.bindingId ||
      binding.adapter !== pinned.adapter ||
      binding.endpoint !== pinned.endpoint ||
      binding.model !== pinned.model ||
      binding.authMode !== pinned.authMode ||
      (binding.vaultRef ?? null) !== pinned.vaultRef
    ) {
      return { kind: "mutated" as const };
    }
    if (!binding.endpoint || !binding.adapter) {
      return { kind: "unavailable" as const };
    }
    const adapter = registry.get(binding.adapter);
    if (!adapter) {
      return { kind: "unavailable" as const };
    }
    const parsedUrl = new URL(binding.endpoint);
    const isLoopback = isLoopbackEndpointHost(parsedUrl.hostname);
    const requiresApiKey = !isLoopback || binding.authMode === "vault_ref";
    const apiKey = await raceWithDeadlineAndSignal(
      resolveProviderApiKey(deps.secrets, binding.vaultRef, {
        required: requiresApiKey,
      }),
      deadlineAt,
      signal,
    );
    return { kind: "ok" as const, binding, adapter, isLoopback, apiKey };
  };

  return {
    async pollEffect(effect, opts): Promise<MediaJobPollResult> {
      if (!effect.remoteJobId || effect.remoteJobId.trim().length === 0) {
        return { status: "failed", code: "missing_remote_job_id" };
      }
      const pollTimeoutBudgetMs = normalizePositiveBudgetMs(opts.timeoutMs);
      const downloadTimeoutBudgetMs = normalizePositiveBudgetMs(
        opts.downloadTimeoutMs ?? opts.timeoutMs,
      );
      const startMs = Date.now();
      const pollDeadlineAt = startMs + pollTimeoutBudgetMs;
      const downloadDeadlineAt = startMs + downloadTimeoutBudgetMs;

      const pinned = resolvePinnedMediaJobSnapshot(deps.db, effect.runId, effect.effectId);
      if (pinned === null || pinned.remoteJobId !== effect.remoteJobId) {
        return { status: "failed", code: "media_binding_snapshot_missing" };
      }

      const resolved = await resolveEffectBinding(effect, pinned, pollDeadlineAt, opts.signal);
      if (resolved.kind === "mutated") {
        return { status: "failed", code: "media_binding_mutated" };
      }
      if (resolved.kind !== "ok") {
        return { status: "failed", code: "media_binding_unavailable" };
      }
      if (opts.signal.aborted) {
        throw new HttpEndpointGateError("transfer_aborted", "aborted", null);
      }
      const remainingPollMs = pollDeadlineAt - Date.now();
      const remainingDownloadMs = downloadDeadlineAt - Date.now();
      if (remainingPollMs <= 0 || remainingDownloadMs <= 0) {
        throw new HttpEndpointGateError("transfer_timeout", "aborted", null);
      }

      const { binding, adapter, isLoopback, apiKey } = resolved;
      const endpoint = binding.endpoint;
      if (!endpoint) {
        return { status: "failed", code: "media_binding_unavailable" };
      }
      const allowedHosts = deps.settings().providers?.httpEndpointHosts ?? [];
      const knownSecrets = apiKey !== null ? [apiKey] : [];
      const ctx = createMediaAdapterContext({
        endpoint,
        ...(apiKey !== null ? { authorization: `Bearer ${apiKey}` } : {}),
        allowedHosts,
        allowLoopback: deps.allowLoopback ?? isLoopback,
        downloadAllowLoopback: deps.downloadAllowLoopback ?? false,
        timeoutMs: remainingPollMs,
        downloadTimeoutMs: remainingDownloadMs,
        signal: opts.signal,
        tmpDir: deps.tmpDir,
        knownSecrets,
        ssrfOptions: deps.ssrfOptions,
        transport: deps.transport,
      });

      const job: MediaAdapterJob = {
        kind: effect.kind === "image" ? "image" : "video",
        endpoint,
        model: binding.model,
        remoteJobId: effect.remoteJobId,
        ...(pinned.downloadUrl ? { downloadUrl: pinned.downloadUrl } : {}),
      };

      const pollResult = await adapter.poll(job, ctx, sink);
      if (pollResult.status === "pending") {
        return { status: "pending" };
      }
      if (pollResult.status === "failed") {
        return { status: "failed", code: pollResult.code };
      }

      let stored: StoredMediaArtifact;
      if (pollResult.status === "ready") {
        stored = pollResult.stored;
      } else {
        if (opts.signal.aborted) {
          throw new HttpEndpointGateError("transfer_aborted", "aborted", null);
        }
        const dlRemainingMs = downloadDeadlineAt - Date.now();
        if (dlRemainingMs <= 0) {
          throw new HttpEndpointGateError("transfer_timeout", "aborted", null);
        }
        stored = await ctx.downloadExternal(pollResult.downloadUrl, sink, {
          kind: job.kind,
          timeoutMs: dlRemainingMs,
          headerTimeoutMs: Math.min(pollTimeoutBudgetMs, dlRemainingMs),
          signal: opts.signal,
        });
      }

      const requireAudioTrack = pinned.requireAudioTrack;
      const receiptId = `${adapter.id}:${job.kind}:${effect.remoteJobId}`;
      const completeCleanup = adapter.complete
        ? async () => {
            const cleanupCtx = createMediaAdapterContext({
              endpoint,
              ...(apiKey !== null ? { authorization: `Bearer ${apiKey}` } : {}),
              allowedHosts: deps.settings().providers?.httpEndpointHosts ?? [],
              allowLoopback: deps.allowLoopback ?? isLoopback,
              timeoutMs: MEDIA_CLEANUP_TIMEOUT_MS,
              tmpDir: deps.tmpDir,
              knownSecrets,
              ssrfOptions: deps.ssrfOptions,
              transport: deps.transport,
            });
            await adapter.complete?.(job, cleanupCtx);
          }
        : undefined;

      return {
        status: "ready",
        artifactSha256: stored.sha256,
        bytes: stored.bytes,
        vaultRef: stored.vaultRef,
        receiptId,
        payload: buildProbePayload(stored),
        requireAudioTrack,
        confirmedCostMicros: effect.estimatedCostMicros,
        ...(completeCleanup ? { completeCleanup } : {}),
      };
    },

    async cancelEffect(effect, opts): Promise<boolean> {
      if (!effect.remoteJobId || effect.remoteJobId.trim().length === 0) {
        return false;
      }
      const cancelDeadlineAt = Date.now() + normalizePositiveBudgetMs(opts.timeoutMs);
      const pinned = resolvePinnedMediaJobSnapshot(deps.db, effect.runId, effect.effectId);
      if (pinned === null || pinned.remoteJobId !== effect.remoteJobId) {
        return false;
      }
      const resolved = await resolveEffectBinding(effect, pinned, cancelDeadlineAt, undefined);
      if (resolved.kind !== "ok" || !resolved.adapter.cancel || !resolved.binding.endpoint) {
        return false;
      }
      const remainingCancelMs = cancelDeadlineAt - Date.now();
      if (remainingCancelMs <= 0) {
        return false;
      }
      const { binding, adapter, isLoopback, apiKey } = resolved;
      const endpoint = binding.endpoint;
      if (!endpoint) return false;
      const ctx = createMediaAdapterContext({
        endpoint,
        ...(apiKey !== null ? { authorization: `Bearer ${apiKey}` } : {}),
        allowedHosts: deps.settings().providers?.httpEndpointHosts ?? [],
        allowLoopback: deps.allowLoopback ?? isLoopback,
        timeoutMs: remainingCancelMs,
        tmpDir: deps.tmpDir,
        knownSecrets: apiKey !== null ? [apiKey] : [],
        ssrfOptions: deps.ssrfOptions,
        transport: deps.transport,
      });
      await adapter.cancel?.(
        {
          kind: effect.kind === "image" ? "image" : "video",
          endpoint,
          model: binding.model,
          remoteJobId: effect.remoteJobId,
          ...(pinned.downloadUrl ? { downloadUrl: pinned.downloadUrl } : {}),
        },
        ctx,
      );
      return true;
    },
  };
}
