import { createHash } from "node:crypto";
import { rmSync } from "node:fs";
import { readFile } from "node:fs/promises";
import type { DatabaseSync } from "node:sqlite";
import { BotMediaStepParamsSchema } from "@codeden/contracts/bots";
import { isLoopbackEndpointHost } from "../../security/http-endpoint-gate";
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
  readonly remoteJobId?: string;
  readonly adapter: string;
  readonly bindingId: string;
  readonly endpoint: string;
  readonly model: string;
  readonly authMode: string;
  readonly vaultRef: string | null;
  readonly requireAudioTrack: boolean;
  readonly downloadUrl?: string;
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
    try {
      const parsed = JSON.parse(row.payload_json) as Record<string, unknown> | null;
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) continue;
      if (parsed.effectId !== effectId) continue;
      if (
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
        ...(typeof parsed.remoteJobId === "string" ? { remoteJobId: parsed.remoteJobId } : {}),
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
    } catch {
      continue;
    }
  }
  return null;
}

function resolveRequireAudioTrack(
  db: DatabaseSync,
  botId: string,
  bindingId: string,
  slotIndex?: number,
): boolean {
  const tableExists = db
    .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_route_steps'")
    .get();
  if (!tableExists) return false;
  const rows = db
    .prepare(
      `SELECT seq, params_json
         FROM bot_route_steps
        WHERE bot_id = ? AND slot = 'bot_media' AND binding_id = ?
        ORDER BY updated_at DESC
        LIMIT 8`,
    )
    .all(botId, bindingId) as Array<{
    readonly seq?: number | null;
    readonly params_json?: string | null;
  }>;
  const orderedRows =
    slotIndex !== undefined
      ? [
          ...rows.filter((row) => row.seq === slotIndex),
          ...rows.filter((row) => row.seq !== slotIndex),
        ]
      : rows;
  for (const row of orderedRows) {
    if (!row.params_json) continue;
    try {
      const parsed = BotMediaStepParamsSchema.safeParse(JSON.parse(row.params_json));
      if (parsed.success && parsed.data.kind === "video") {
        return parsed.data.audio === true;
      }
    } catch {
      continue;
    }
  }
  return false;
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
    pinned: PinnedMediaJobSnapshot | null,
  ) => {
    const botStore = new BotStore(deps.db, { skipSchemaInit: true });
    const binding = botStore.getProviderBinding(effect.accountId);
    if (pinned !== null) {
      if (
        !binding ||
        binding.harness !== "http-media" ||
        binding.adapter !== pinned.adapter ||
        binding.endpoint !== pinned.endpoint ||
        binding.model !== pinned.model ||
        binding.authMode !== pinned.authMode ||
        (binding.vaultRef ?? null) !== pinned.vaultRef
      ) {
        return { kind: "mutated" as const };
      }
    }
    if (binding?.harness !== "http-media" || !binding.endpoint || !binding.adapter) {
      return { kind: "unavailable" as const };
    }
    const adapter = registry.get(binding.adapter);
    if (!adapter) {
      return { kind: "unavailable" as const };
    }
    const parsedUrl = new URL(binding.endpoint);
    const isLoopback = isLoopbackEndpointHost(parsedUrl.hostname);
    const requiresApiKey = !isLoopback || binding.authMode === "vault_ref";
    const apiKey = await resolveProviderApiKey(deps.secrets, binding.vaultRef, {
      required: requiresApiKey,
    });
    return { kind: "ok" as const, binding, adapter, isLoopback, apiKey };
  };

  return {
    async pollEffect(effect, opts): Promise<MediaJobPollResult> {
      if (!effect.remoteJobId || effect.remoteJobId.trim().length === 0) {
        return { status: "failed", code: "missing_remote_job_id" };
      }
      const pinned = resolvePinnedMediaJobSnapshot(deps.db, effect.runId, effect.effectId);
      const resolved = await resolveEffectBinding(effect, pinned);
      if (resolved.kind === "mutated") {
        return { status: "failed", code: "media_binding_mutated" };
      }
      if (resolved.kind !== "ok") {
        return { status: "failed", code: "media_binding_unavailable" };
      }
      const { binding, adapter, isLoopback, apiKey } = resolved;
      const endpoint = binding.endpoint;
      if (!endpoint) {
        return { status: "failed", code: "media_binding_unavailable" };
      }
      const allowedHosts = deps.settings().providers?.httpEndpointHosts ?? [];
      const knownSecrets = apiKey !== null ? [apiKey] : [];
      const downloadTimeoutMs = opts.downloadTimeoutMs ?? opts.timeoutMs;
      const ctx = createMediaAdapterContext({
        endpoint,
        ...(apiKey !== null ? { authorization: `Bearer ${apiKey}` } : {}),
        allowedHosts,
        allowLoopback: deps.allowLoopback ?? isLoopback,
        downloadAllowLoopback: deps.downloadAllowLoopback ?? false,
        timeoutMs: opts.timeoutMs,
        downloadTimeoutMs,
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
        ...(pinned?.downloadUrl ? { downloadUrl: pinned.downloadUrl } : {}),
      };

      const pollResult = await adapter.poll(job, ctx, sink);
      if (pollResult.status === "pending") {
        return { status: "pending" };
      }
      if (pollResult.status === "failed") {
        return { status: "failed", code: pollResult.code };
      }

      const stored =
        pollResult.status === "ready"
          ? pollResult.stored
          : await ctx.downloadExternal(pollResult.downloadUrl, sink, {
              kind: job.kind,
              timeoutMs: downloadTimeoutMs,
              signal: opts.signal,
            });

      const requireAudioTrack =
        pinned !== null
          ? pinned.requireAudioTrack
          : resolveRequireAudioTrack(deps.db, effect.botId, binding.bindingId, effect.slotIndex);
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
      const pinned = resolvePinnedMediaJobSnapshot(deps.db, effect.runId, effect.effectId);
      const resolved = await resolveEffectBinding(effect, pinned);
      if (resolved.kind !== "ok" || !resolved.adapter.cancel || !resolved.binding.endpoint) {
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
        timeoutMs: opts.timeoutMs,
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
          ...(pinned?.downloadUrl ? { downloadUrl: pinned.downloadUrl } : {}),
        },
        ctx,
      );
      return true;
    },
  };
}
