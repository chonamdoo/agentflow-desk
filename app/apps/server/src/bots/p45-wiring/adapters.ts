import { execFile, execFileSync, spawn } from "node:child_process";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import {
  closeSync,
  createReadStream,
  createWriteStream,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readdirSync,
  readFileSync,
  readSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { chmod, lstat, rename } from "node:fs/promises";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, extname, isAbsolute, join, relative, resolve, sep } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import { Transform } from "node:stream";
import { pipeline } from "node:stream/promises";
import { promisify } from "node:util";
import {
  AfCompositionSelector,
  classifyAfStartRefusal,
  type McpFileDownloadRefWire,
  type McpFileUploadRequiredWire,
  type McpProtocolVersion,
  type McpTaskStatus,
  normalizeAfModelValue,
  type RunnerCommandResult,
  type Settings,
} from "@codeden/contracts";
import {
  type ConflictPreviewFile,
  type ConflictPreviewResult,
  ConflictPreviewResultSchema,
  type DirtyInspectionResult,
  GitCommitShaSchema,
  MAX_CONFLICT_PREVIEW_FILES,
  MAX_CONFLICT_PREVIEW_HUNKS,
  type P45ActionClass,
  type P45ArtifactVault,
  type P45ArtifactVaultBlob,
  SafeIdentifierSchema,
  type WalkthroughDiffHunk,
  type WorkflowDefinition,
  WorkflowDefinitionSchema,
  WorktreeSlugSchema,
} from "@codeden/contracts/bots";
import {
  ExtensionHost,
  type ExtensionHostOptions,
  type McpLogRedactedRecord,
  ShimRegistry,
  type UnshipReconcileResult,
} from "../../extensions";
import { isExtensionNegotiatedValue } from "../../extensions/capability-gate";
import type { McpExtensionMethodHandler } from "../../mcp/registry";
import { ConnectorSecretVault, isConnectorVaultRef } from "../../security/connector-vault";
import type { PinnedHttpTransport } from "../../security/pinned-https-stream";
import type { SsrfPolicyOptions } from "../../security/ssrf-policy";
import { evaluateTestTamperGate } from "../../security/test-tamper-gate";
import {
  type SealedVaultEnvelope,
  unsealVaultValue,
  type VaultAadBinding,
} from "../../security/vault-crypto";
import {
  type ResolveRouteContext,
  resolveExecutionRoute,
} from "../../services/routing/resolve-route";
import type { RunnerRouter } from "../../services/runner-port";
import type { SecretStore } from "../../services/secrets";
import {
  AfDelegationManager,
  type AfFreshStatusRead,
  AfSubmitError,
  type AfSubmitResult,
  type ControlBridgePort,
  DEFAULT_AF_DELEGATION_COMPOSITION,
  isAfScopedWorkerProvider,
  SqliteAfDelegationStore,
  type TamperGatePort,
} from "../af-delegation/af-delegation";
import { CredentialBroker } from "../box/credential-broker";
import { SqliteEstopStore } from "../box/harness-gate";
import { InputArbiter } from "../computer/input-arbiter";
import type {
  ApprovalConsumePort,
  OpaqueFillExecutorPort,
  VaultPort,
} from "../computer/opaque-fill";
import { TakeoverController } from "../computer/takeover-fsm";
import {
  type MediaJobPollerPort,
  MediaRecovery,
  type MediaRecoveryReport,
} from "../content/media-recovery";
import { MediaSlotLedger } from "../content/media-slot-ledger";
import { consumeApprovalRecord } from "../core/bot-approvals-store";
import { BotStore } from "../core/bot-store";
import {
  HttpMcpTransport,
  type McpServerDiscoverCapabilities,
  OutboundMcpClient,
} from "../mcp-client";
import { McpTasksRuntime, type ReconcileRestoreMcpTasksResult } from "../mcp-tasks";
import type { MediaAdapterRegistry } from "../media/media-adapter";
import { createDefaultMediaAdapterRegistry, createMediaJobPoller } from "../media/media-job-poller";
import { ActionTicketStore } from "../omnichannel/omnichannel-tickets";
import { decide as evaluateBotPolicy } from "../policy/policy-engine";
import {
  type ArtifactVault,
  type ArtifactVaultBlob,
  detectSecretLeaks,
} from "../receipts/receipt-validators";
import { SqliteTriggerDedupStore, TriggerPipeline } from "../routines/trigger-pipeline";
import { abortActiveBotRuns } from "../runtime/bot-live-run";
import { McpFileBridge } from "../runtime/file-bridge";
import { BotRunRuntime, runInSavepointTx } from "../runtime/run-fsm";
import { SkillStagingService, type StagedSkillFile } from "../runtime/skill-staging";
import { BUILTIN_SCENARIO_PACKS } from "../scenarios/builtin-packs";
import {
  type ApprovalsPort,
  defaultP45SecretScanner,
  type EstopPort,
  type JailSpawnPort,
  type PolicyDecisionRequest,
  type PolicyPort,
  type SecretScanPort,
  type SkillTreeFsPort,
} from "../scenarios/scenario-ports";
import { ScenarioStore } from "../scenarios/scenario-store";
import { SkillCatalogStore } from "../scenarios/skill-catalog-store";
import { createFsSkillTreeReader } from "../scenarios/skill-tree-verify";
import { SubscriptionManager } from "../subscriptions";
import { OccurrenceOutbox } from "../watches/occurrence-outbox";
import { HandoffDispatch } from "../workflows/handoff-dispatch";
import {
  computeWorkflowDefinitionSha256,
  type WorkflowExecutionOutcome,
  WorkflowRunner,
} from "../workflows/workflow-runner";
import { WorkflowStore } from "../workflows/workflow-store";
import {
  BotWorktreeManager,
  type InspectionWorktreeRunnerPort,
} from "../worktrees/bot-worktree-manager";
import {
  type ControlBridgeRunStatus,
  FollowUpRouter,
  type PtySessionRegistryPort,
} from "../worktrees/follow-up-router";
import {
  type BootReconcileReport,
  reconcileWorktreesOnBoot,
} from "../worktrees/worktree-boot-reconcile";
import { WorktreeStore } from "../worktrees/worktree-store";
import { syncParentWorkflowRunRow, type WorkflowHandoffDispatchEvent } from "./run-driver";

const SHA256_RE = /^[0-9a-f]{64}$/;
const VAULT_STREAM_CHUNK_BYTES = 64 * 1024;
const VAULT_HEADER_PREVIEW_BYTES = 64;
const MAX_SYNC_VAULT_GET_FULL_BYTES = 32 * 1024 * 1024;

export interface DiskArtifactVaultFileResult {
  readonly vaultRef: string;
  readonly sha256: string;
  readonly bytes: number;
  readonly path: string;
}

export interface DiskArtifactVaultVerifiedFile {
  readonly vaultRef: string;
  readonly sha256: string;
  readonly bytes: number;
  readonly headerBytes: Buffer;
}

async function computeFileSha256AndHeaderStream(
  filePath: string,
): Promise<{ readonly sha256: string; readonly bytes: number; readonly headerBytes: Buffer }> {
  const hash = createHash("sha256");
  const headerChunks: Buffer[] = [];
  let headerCollected = 0;
  let bytes = 0;
  for await (const rawChunk of createReadStream(filePath, {
    highWaterMark: VAULT_STREAM_CHUNK_BYTES,
  })) {
    const chunk = Buffer.isBuffer(rawChunk) ? rawChunk : Buffer.from(rawChunk);
    bytes += chunk.length;
    hash.update(chunk);
    if (headerCollected < VAULT_HEADER_PREVIEW_BYTES) {
      const remaining = VAULT_HEADER_PREVIEW_BYTES - headerCollected;
      const slice = chunk.subarray(0, Math.min(chunk.length, remaining));
      headerChunks.push(Buffer.from(slice));
      headerCollected += slice.length;
    }
  }
  return {
    sha256: hash.digest("hex"),
    bytes,
    headerBytes:
      headerChunks.length === 1 && headerChunks[0] ? headerChunks[0] : Buffer.concat(headerChunks),
  };
}

function hashFileSyncBounded(filePath: string): {
  readonly sha256: string;
  readonly headerBytes: Buffer;
} {
  const fd = openSync(filePath, "r");
  try {
    const hash = createHash("sha256");
    const chunk = Buffer.allocUnsafe(VAULT_STREAM_CHUNK_BYTES);
    const headerChunks: Buffer[] = [];
    let headerCollected = 0;
    for (;;) {
      const n = readSync(fd, chunk, 0, chunk.length, null);
      if (n <= 0) break;
      const slice = chunk.subarray(0, n);
      hash.update(slice);
      if (headerCollected < VAULT_HEADER_PREVIEW_BYTES) {
        const remaining = VAULT_HEADER_PREVIEW_BYTES - headerCollected;
        const headerSlice = slice.subarray(0, Math.min(slice.length, remaining));
        headerChunks.push(Buffer.from(headerSlice));
        headerCollected += headerSlice.length;
      }
    }
    return {
      sha256: hash.digest("hex"),
      headerBytes:
        headerChunks.length === 1 && headerChunks[0]
          ? headerChunks[0]
          : Buffer.concat(headerChunks),
    };
  } finally {
    closeSync(fd);
  }
}

async function computeFileSha256Stream(
  filePath: string,
): Promise<{ readonly sha256: string; readonly bytes: number }> {
  const { sha256, bytes } = await computeFileSha256AndHeaderStream(filePath);
  return { sha256, bytes };
}

async function copyFileStreamingWithHash(
  sourcePath: string,
  destPath: string,
): Promise<{ readonly sha256: string; readonly bytes: number }> {
  const hash = createHash("sha256");
  let bytes = 0;
  const hasher = new Transform({
    transform(rawChunk: Buffer | string, _enc, cb) {
      const chunk = Buffer.isBuffer(rawChunk) ? rawChunk : Buffer.from(rawChunk);
      bytes += chunk.length;
      hash.update(chunk);
      cb(null, chunk);
    },
  });
  await pipeline(
    createReadStream(sourcePath, { highWaterMark: VAULT_STREAM_CHUNK_BYTES }),
    hasher,
    createWriteStream(destPath, { flags: "wx", mode: 0o600 }),
  );
  return { sha256: hash.digest("hex"), bytes };
}

export function createDiskArtifactVault(homeDir: string): ArtifactVault &
  P45ArtifactVault & {
    put(content: Buffer | string): ArtifactVaultBlob;
    putFile(tmpPath: string, expectedSha256?: string): Promise<DiskArtifactVaultFileResult>;
    verifyFile(vaultRef: string): Promise<DiskArtifactVaultVerifiedFile | null>;
    readHeaderBytes(vaultRef: string): DiskArtifactVaultVerifiedFile | null;
  } {
  const baseDir = resolve(homeDir, "deliverables", "sha256");
  mkdirSync(baseDir, { recursive: true });

  const parseExpectedSha = (vaultRef: string): string | null => {
    const clean = vaultRef
      .trim()
      .replace(/^vault:/, "")
      .replace(/^sha256:/, "")
      .toLowerCase();
    return SHA256_RE.test(clean) ? clean : null;
  };

  const put = (content: Buffer | string): ArtifactVaultBlob => {
    const bytes = Buffer.isBuffer(content) ? Buffer.from(content) : Buffer.from(content, "utf8");
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    const target = join(baseDir, sha256);
    if (!existsSync(target)) {
      const tmpPath = join(baseDir, `.tmp-${sha256}-${randomUUID()}`);
      try {
        writeFileSync(tmpPath, bytes, { mode: 0o600 });
        renameSync(tmpPath, target);
      } catch (err) {
        try {
          rmSync(tmpPath, { force: true });
        } catch (rmErr) {
          console.error("Failed to remove temp artifact vault file", rmErr);
        }
        throw err;
      }
    }
    return { vaultRef: `sha256:${sha256}`, bytes: Buffer.from(bytes), sha256 };
  };

  const putFile = async (
    tmpPath: string,
    expectedSha256?: string,
  ): Promise<DiskArtifactVaultFileResult> => {
    if (!tmpPath || /[\0\r\n]/.test(tmpPath)) {
      throw new Error("Invalid temp artifact file path");
    }
    let normalizedExpected: string | null = null;
    if (expectedSha256 !== undefined) {
      const candidate = expectedSha256.trim().toLowerCase();
      if (!SHA256_RE.test(candidate)) {
        throw new Error("Invalid expectedSha256 format");
      }
      normalizedExpected = candidate;
    }

    const st = await lstat(tmpPath);
    if (st.isSymbolicLink() || !st.isFile()) {
      throw new Error("Artifact vault putFile requires a regular non-symlink file");
    }

    const { sha256, bytes } = await computeFileSha256Stream(tmpPath);
    if (normalizedExpected !== null && sha256 !== normalizedExpected) {
      throw new Error("Artifact vault sha256 mismatch");
    }

    const removeTempSafe = (filePath: string): void => {
      try {
        rmSync(filePath, { force: true });
      } catch (rmErr) {
        const code =
          typeof rmErr === "object" && rmErr !== null && "code" in rmErr
            ? String((rmErr as { code?: unknown }).code)
            : "unknown";
        if (code !== "ENOENT") {
          process.stderr.write(`disk-artifact-vault: temp cleanup error (${code})\n`);
        }
      }
    };

    const target = join(baseDir, sha256);
    if (existsSync(target)) {
      let existingValid = false;
      try {
        const existingStat = await lstat(target);
        if (!existingStat.isSymbolicLink() && existingStat.isFile()) {
          const existingHash = await computeFileSha256Stream(target);
          existingValid = existingHash.sha256 === sha256 && existingHash.bytes === bytes;
        }
      } catch {
        existingValid = false;
      }
      if (existingValid) {
        removeTempSafe(tmpPath);
        return { vaultRef: `sha256:${sha256}`, sha256, bytes, path: target };
      }
    }

    const stagedPath = join(baseDir, `.tmp-${sha256}-${randomUUID()}`);
    try {
      let movedIntoStage = false;
      try {
        await rename(tmpPath, stagedPath);
        movedIntoStage = true;
      } catch (renameErr) {
        const errCode =
          typeof renameErr === "object" && renameErr !== null && "code" in renameErr
            ? String((renameErr as { code?: unknown }).code)
            : "";
        if (errCode !== "EXDEV") {
          throw renameErr;
        }
      }

      if (movedIntoStage) {
        await chmod(stagedPath, 0o600);
        const verified = await computeFileSha256Stream(stagedPath);
        if (verified.sha256 !== sha256) {
          throw new Error("Artifact vault sha256 mismatch after stage move");
        }
        await rename(stagedPath, target);
      } else {
        const copied = await copyFileStreamingWithHash(tmpPath, stagedPath);
        if (copied.sha256 !== sha256) {
          throw new Error("Artifact vault sha256 mismatch after streaming copy");
        }
        await rename(stagedPath, target);
        removeTempSafe(tmpPath);
      }
    } catch (err) {
      removeTempSafe(stagedPath);
      throw err;
    }

    return { vaultRef: `sha256:${sha256}`, sha256, bytes, path: target };
  };

  const verifyFile = async (vaultRef: string): Promise<DiskArtifactVaultVerifiedFile | null> => {
    const expectedSha = parseExpectedSha(vaultRef);
    if (!expectedSha) return null;
    const target = join(baseDir, expectedSha);
    if (!existsSync(target)) return null;
    try {
      const st = await lstat(target);
      if (st.isSymbolicLink() || !st.isFile()) return null;
      const { sha256, bytes, headerBytes } = await computeFileSha256AndHeaderStream(target);
      if (sha256 !== expectedSha) return null;
      return { vaultRef, sha256, bytes, headerBytes };
    } catch {
      return null;
    }
  };

  const readHeaderBytes = (vaultRef: string): DiskArtifactVaultVerifiedFile | null => {
    const expectedSha = parseExpectedSha(vaultRef);
    if (!expectedSha) return null;
    const target = join(baseDir, expectedSha);
    if (!existsSync(target)) return null;
    const st = lstatSync(target);
    if (st.isSymbolicLink() || !st.isFile()) return null;
    const { sha256, headerBytes } = hashFileSyncBounded(target);
    if (sha256 !== expectedSha) return null;
    return { vaultRef, sha256, bytes: st.size, headerBytes };
  };

  const get = (vaultRef: string): (ArtifactVaultBlob & P45ArtifactVaultBlob) | null => {
    const expectedSha = parseExpectedSha(vaultRef);
    if (!expectedSha) return null;
    const target = join(baseDir, expectedSha);
    if (!existsSync(target)) return null;
    const st = lstatSync(target);
    if (st.isSymbolicLink() || !st.isFile()) return null;
    if (st.size > MAX_SYNC_VAULT_GET_FULL_BYTES) {
      const err = new Error(
        `artifact_too_large_for_memory_read: Artifact '${vaultRef}' (${st.size} bytes) exceeds ${MAX_SYNC_VAULT_GET_FULL_BYTES} byte sync read limit`,
      ) as Error & { code: string };
      err.code = "artifact_too_large_for_memory_read";
      throw err;
    }
    const bytes = readFileSync(target);
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    if (sha256 !== expectedSha) return null;
    return { vaultRef, bytes, sha256 };
  };

  return { put, putFile, verifyFile, readHeaderBytes, get };
}

export function createRealVaultOpaqueFillAdapter(opts: {
  readonly masterKey: Buffer;
  readonly loadEnvelope: (vaultId: string) => SealedVaultEnvelope | null;
  readonly db?: DatabaseSync;
  readonly insertTextIntoDom?: (backendNodeId: number, plaintext: Buffer) => Promise<void>;
}): {
  readonly vault: VaultPort;
  readonly executor: OpaqueFillExecutorPort;
  readonly approvalConsume: ApprovalConsumePort;
} {
  const vault: VaultPort = {
    async decrypt(_credentialId, _aad, binding) {
      const envelope = opts.loadEnvelope(binding.vaultId);
      if (!envelope) {
        throw new Error(`Vault envelope not found: ${binding.vaultId}`);
      }
      const aadBinding: VaultAadBinding = {
        hostId: binding.hostId,
        ownerId: binding.ownerId,
        vaultId: binding.vaultId,
        origin: binding.origin,
        purpose: binding.purpose,
      };
      const plaintext = unsealVaultValue(envelope, opts.masterKey, aadBinding);
      return Buffer.from(plaintext, "utf8");
    },
  };

  const executor: OpaqueFillExecutorPort = {
    async decryptAndInsert(params) {
      params.assertNotEstopped();
      if (!opts.insertTextIntoDom) {
        throw new Error("Opaque fill requires an active insertTextIntoDom executor");
      }
      const plainBuf = await vault.decrypt(params.credentialId, params.aad, params.aadBinding);
      try {
        params.onPlaintextForRedaction(Buffer.from(plainBuf));
        params.assertNotEstopped();
        await opts.insertTextIntoDom(params.backendNodeId, plainBuf);
      } finally {
        plainBuf.fill(0);
      }
    },
  };

  const approvalConsume: ApprovalConsumePort = {
    async consumeFillApproval(params) {
      if (!opts.db || !params.approvalId) return false;
      const payloadSha256 = createHash("sha256")
        .update(
          JSON.stringify([
            params.botId,
            params.runId,
            params.origin,
            params.urlSha256,
            params.elementSha256,
            params.credentialId,
            params.useId,
          ]),
          "utf8",
        )
        .digest("hex");
      const res = consumeApprovalRecord(opts.db, {
        approvalId: params.approvalId,
        botId: params.botId,
        runId: params.runId,
        actionClass: "credential_fill",
        payloadSha256,
        policyEpoch: params.policyEpoch,
        nowMs: Date.now(),
      });
      return res.consumed;
    },
  };

  return { vault, executor, approvalConsume };
}

function parseJsonObjectSafe(raw: string): Record<string, unknown> | null {
  try {
    const parsed: unknown = JSON.parse(raw);
    return parsed !== null && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

const AFTER_SEQ_RE = /--after-seq\s+(\d+)/;
const HEX_40_RE = /^[0-9a-f]{40}$/;
const ORIGIN_SEG_RE = /^[A-Za-z0-9_-]{1,64}$/;
const MAX_WATCH_EVENT_PAGES = 50;

function parseAfStartRunId(rawOutput: string): string {
  const extract = (obj: Record<string, unknown> | null): string => {
    if (!obj) return "";
    if (typeof obj.run === "string" && obj.run.length > 0) return obj.run;
    if (typeof obj.run_id === "string" && obj.run_id.length > 0) return obj.run_id;
    if (typeof obj.runId === "string" && obj.runId.length > 0) return obj.runId;
    return "";
  };
  const whole = extract(parseJsonObjectSafe(rawOutput));
  if (whole) return whole;
  for (const line of rawOutput.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed.startsWith("{")) continue;
    const found = extract(parseJsonObjectSafe(trimmed));
    if (found) return found;
  }
  return "";
}

function findRawRunDoneEventLine(rawOutput: string): string | null {
  let matchedLine: string | null = null;
  for (const rawLine of rawOutput.split(/\r?\n/)) {
    if (rawLine.trim().length === 0) continue;
    const obj = parseJsonObjectSafe(rawLine);
    if (!obj) continue;
    const tag =
      typeof obj.name === "string"
        ? obj.name
        : typeof obj.type === "string"
          ? obj.type
          : typeof obj.event === "string"
            ? obj.event
            : typeof obj.kind === "string"
              ? obj.kind
              : "";
    if (tag === "run.done") {
      matchedLine = rawLine;
    }
  }
  return matchedLine;
}

function readGitUnifiedDiff(params: {
  readonly cwd: string;
  readonly baseCommit: string;
  readonly headCommit: string;
}): string {
  if (!HEX_40_RE.test(params.baseCommit) || !HEX_40_RE.test(params.headCommit)) {
    return "";
  }
  try {
    return execFileSync(
      "git",
      [
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "diff.external=",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        `${params.baseCommit}..${params.headCommit}`,
      ],
      {
        cwd: params.cwd,
        encoding: "utf8",
        maxBuffer: 16 * 1024 * 1024,
        timeout: 15_000,
      },
    );
  } catch {
    return "";
  }
}

export interface AfCommandBridgeCall {
  readonly kind: "read" | "write";
  readonly argv: string[];
  readonly cwd: string;
  readonly timeoutMs?: number;
}

export interface AfCommandBridgeResult {
  readonly code: number | null;
  readonly stdout: string;
  readonly stderr: string;
  readonly timedOut?: boolean;
}

export type AfCommandBridge =
  | ((call: AfCommandBridgeCall) => Promise<AfCommandBridgeResult>)
  | {
      readonly af: (call: AfCommandBridgeCall) => Promise<AfCommandBridgeResult>;
    };

const SAFE_DELEGATION_OPTION_RE = /^[A-Za-z0-9][A-Za-z0-9._:@/-]{0,127}$/;
const AF_STDERR_CODE_RE = /\baf:\s*([a-z0-9_-]+)\s*:/i;
const KNOWN_AF_START_REFUSAL_CODES = [
  "composition_required",
  "composition_invalid",
  "invalid_args",
  "dirty_leader",
  "conflict_state",
  "start_cancelled",
  "secret_shaped",
] as const;

const KNOWN_AF_START_REFUSAL_SET: ReadonlySet<string> = new Set(KNOWN_AF_START_REFUSAL_CODES);

function classifyAfStartNonZeroExit(
  exitCode: number,
  stderr: string,
  stdout = "",
): { readonly kind: "deterministic_refusal" | "uncertain_transport"; readonly reasonCode: string } {
  if (exitCode === 4) {
    return { kind: "uncertain_transport", reasonCode: "af_start_accepted_pending_cleanup" };
  }
  if (exitCode === 101) {
    return { kind: "uncertain_transport", reasonCode: "af_start_panic" };
  }
  if (exitCode === 1) {
    return { kind: "uncertain_transport", reasonCode: "af_start_io_error" };
  }
  const trimmed = stderr.trim();
  if (/\bepipe\b|broken pipe/i.test(trimmed)) {
    return { kind: "uncertain_transport", reasonCode: "af_start_epipe" };
  }
  const structuredRefusal = classifyAfStartRefusal({ code: exitCode, stdout, stderr });
  if (structuredRefusal) {
    return {
      kind: "deterministic_refusal",
      reasonCode: `af_start_${structuredRefusal.diagnostic.code}`,
    };
  }
  if (exitCode === 78) {
    return { kind: "deterministic_refusal", reasonCode: "af_start_config_error" };
  }
  if (exitCode !== 2 && exitCode !== 3) {
    return { kind: "uncertain_transport", reasonCode: "af_start_uncertain_exit" };
  }
  for (const line of trimmed.split(/\r?\n/)) {
    const obj = parseJsonObjectSafe(line.trim());
    if (obj && typeof obj.code === "string" && obj.code.trim().length > 0) {
      const raw = obj.code
        .trim()
        .toLowerCase()
        .replace(/^af_start_/, "")
        .replace(/[^a-z0-9_]+/g, "_");
      if (KNOWN_AF_START_REFUSAL_SET.has(raw)) {
        return { kind: "deterministic_refusal", reasonCode: `af_start_${raw}` };
      }
    }
  }
  const prefixed = AF_STDERR_CODE_RE.exec(trimmed);
  if (prefixed?.[1]) {
    const raw = prefixed[1]
      .toLowerCase()
      .replace(/^af_start_/, "")
      .replace(/[^a-z0-9_]+/g, "_");
    if (KNOWN_AF_START_REFUSAL_SET.has(raw)) {
      return { kind: "deterministic_refusal", reasonCode: `af_start_${raw}` };
    }
  }
  const lower = trimmed.toLowerCase();
  for (const known of KNOWN_AF_START_REFUSAL_CODES) {
    if (lower.includes(known)) {
      return { kind: "deterministic_refusal", reasonCode: `af_start_${known}` };
    }
  }
  return { kind: "uncertain_transport", reasonCode: "af_start_uncertain_exit" };
}

export function createRealAfControlBridgeAdapter(opts: {
  readonly invoker: AfCommandBridge;
  readonly resolveRepoPath: (repoId: string) => string;
  readonly resolveExistingRepoPath?: (repoId: string) => string;
  readonly resolveRunRepoId?: (afRunId: string) => string | undefined;
  readonly defaultComposition?: string;
  readonly resolveRouteContext?: (repoId: string) => ResolveRouteContext | undefined;
  readonly readGitDiff?: (params: {
    readonly cwd: string;
    readonly baseCommit: string;
    readonly headCommit: string;
  }) => string;
}): {
  readonly controlBridge: ControlBridgePort;
  readonly tamperGate: TamperGatePort;
} {
  const runRepoByAfRunId = new Map<string, string>();
  const readDiff = opts.readGitDiff ?? readGitUnifiedDiff;
  const invokeAf = async (
    kind: "read" | "write",
    argv: readonly string[],
    cwd: string,
  ): Promise<AfCommandBridgeResult> => {
    const call: AfCommandBridgeCall = { kind, argv: [...argv], cwd, timeoutMs: 30_000 };
    return typeof opts.invoker === "function" ? opts.invoker(call) : opts.invoker.af(call);
  };

  const controlBridge: ControlBridgePort = {
    async submitRun(input): Promise<AfSubmitResult> {
      const cwd = opts.resolveRepoPath(input.repoId);
      const rawStep = input.stepId?.trim() ?? "";
      if (!ORIGIN_SEG_RE.test(rawStep)) {
        throw new AfSubmitError({
          kind: "deterministic_refusal",
          reasonCode: "invalid_step_id",
          message: `Invalid or missing stepId for af --origin: "${rawStep}"`,
        });
      }

      const composition =
        input.composition?.trim() ||
        opts.defaultComposition?.trim() ||
        DEFAULT_AF_DELEGATION_COMPOSITION;
      if (!AfCompositionSelector.safeParse(composition).success) {
        throw new AfSubmitError({
          kind: "deterministic_refusal",
          reasonCode: "invalid_composition",
          message: `Invalid af start --composition value: "${composition}"`,
        });
      }

      let resolvedProvider: string | undefined;
      if (input.workerProvider !== undefined) {
        const trimmedProvider = String(input.workerProvider).trim();
        if (!isAfScopedWorkerProvider(trimmedProvider)) {
          throw new AfSubmitError({
            kind: "deterministic_refusal",
            reasonCode: "provider_not_af_scoped",
            message: `af_delegate workerProvider "${trimmedProvider}" is not af-scoped (allowed: claude, codex)`,
          });
        }
        resolvedProvider = trimmedProvider;
      } else {
        const routeCtx = opts.resolveRouteContext?.(input.repoId);
        if (routeCtx) {
          const routeResult = resolveExecutionRoute("code_implement", routeCtx);
          if (!routeResult.ok) {
            throw new AfSubmitError({
              kind: "deterministic_refusal",
              reasonCode: routeResult.code,
              message: `af_delegate route resolution failed (${routeResult.code}): ${routeResult.message}`,
            });
          }
          if (!isAfScopedWorkerProvider(routeResult.route.provider)) {
            throw new AfSubmitError({
              kind: "deterministic_refusal",
              reasonCode: "lane_scope_required",
              message: `af_delegate resolved provider "${routeResult.route.provider}" is not af-scoped (allowed: claude, codex)`,
            });
          }
          resolvedProvider = routeResult.route.provider;
        }
      }

      const rawWorkerModel = input.workerModel?.trim() || undefined;
      const workerModel =
        rawWorkerModel !== undefined
          ? (normalizeAfModelValue(rawWorkerModel) ?? undefined)
          : undefined;
      const workerEffort =
        rawWorkerModel !== undefined && workerModel === undefined
          ? undefined
          : input.workerEffort?.trim() || undefined;
      if (workerModel !== undefined && !SAFE_DELEGATION_OPTION_RE.test(workerModel)) {
        throw new AfSubmitError({
          kind: "deterministic_refusal",
          reasonCode: "invalid_worker_model",
          message: `Invalid af start --model worker value: "${workerModel}"`,
        });
      }
      if (workerEffort !== undefined && !SAFE_DELEGATION_OPTION_RE.test(workerEffort)) {
        throw new AfSubmitError({
          kind: "deterministic_refusal",
          reasonCode: "invalid_worker_effort",
          message: `Invalid af start --effort worker value: "${workerEffort}"`,
        });
      }
      if (workerEffort !== undefined && workerModel === undefined) {
        throw new AfSubmitError({
          kind: "deterministic_refusal",
          reasonCode: "effort_requires_model",
          message: "af start --effort worker=<level> requires --model worker=<model>",
        });
      }
      const requiresManaged = composition === "orchestrate@1" || workerModel !== undefined;
      if (requiresManaged && input.managed !== true) {
        throw new AfSubmitError({
          kind: "deterministic_refusal",
          reasonCode: "managed_required",
          message: `af start requires --managed for composition "${composition}"${workerModel ? ` and --model worker=${workerModel}` : ""}`,
        });
      }

      const origin = `bot:${rawStep}`;
      const combinedPrompt =
        input.acceptance.trim().length > 0
          ? `Task: ${input.task.trim()}\nAcceptance: ${input.acceptance.trim()}`
          : `Task: ${input.task.trim()}`;
      const startArgv = [
        "start",
        "--composition",
        composition,
        ...(resolvedProvider ? ["--provider", resolvedProvider] : []),
        ...(workerModel ? ["--model", `worker=${workerModel}`] : []),
        ...(workerModel && workerEffort ? ["--effort", `worker=${workerEffort}`] : []),
        ...(input.managed === true ? ["--managed"] : []),
        "--request-id",
        input.requestId,
        "--origin",
        origin,
        combinedPrompt,
      ];

      let res: AfCommandBridgeResult;
      try {
        res = await invokeAf("write", startArgv, cwd);
      } catch (err) {
        if (err instanceof AfSubmitError) throw err;
        throw new AfSubmitError({
          kind: "uncertain_transport",
          reasonCode: "af_start_transport_error",
          message: err instanceof Error ? err.message : String(err),
        });
      }

      if (res.timedOut === true) {
        throw new AfSubmitError({
          kind: "uncertain_transport",
          reasonCode: "af_start_timeout",
          message: `af start timed out: ${res.stderr.trim() || "deadline exceeded"}`,
          exitCode: res.code,
          timedOut: true,
        });
      }
      if (res.code === null) {
        throw new AfSubmitError({
          kind: "uncertain_transport",
          reasonCode: "af_start_uncertain_exit",
          message: `af start terminated without exit code: ${res.stderr.trim()}`,
          exitCode: null,
        });
      }
      if (res.code !== 0) {
        const classified = classifyAfStartNonZeroExit(res.code, res.stderr, res.stdout);
        throw new AfSubmitError({
          kind: classified.kind,
          reasonCode: classified.reasonCode,
          message: `af start failed (exit=${String(res.code)}): ${res.stderr.trim()}`,
          exitCode: res.code,
        });
      }
      const afRunId = parseAfStartRunId(res.stdout);
      if (!afRunId) {
        throw new AfSubmitError({
          kind: "uncertain_transport",
          reasonCode: "af_start_missing_run_id",
          message: "af start did not return a run id",
          exitCode: 0,
        });
      }
      runRepoByAfRunId.set(afRunId, input.repoId);
      return { afRunId };
    },

    async readRunStatus(afRunId: string): Promise<AfFreshStatusRead> {
      const mappedRepoId = runRepoByAfRunId.get(afRunId) ?? opts.resolveRunRepoId?.(afRunId);
      if (!mappedRepoId) {
        throw new Error(`Unknown repoId for afRunId "${afRunId}"`);
      }
      const cwd = (opts.resolveExistingRepoPath ?? opts.resolveRepoPath)(mappedRepoId);

      const boardRes = await invokeAf("read", ["status", "--board", "--run", afRunId], cwd);
      if (boardRes.code !== 0) {
        throw new Error(`af status --board failed (exit=${String(boardRes.code)})`);
      }
      const board = parseJsonObjectSafe(boardRes.stdout);
      const boardProject =
        board && typeof board.project === "object" && board.project !== null
          ? (board.project as Record<string, unknown>)
          : null;
      const boardProjectId = typeof boardProject?.id === "string" ? boardProject.id : "";
      const boardRuns = Array.isArray(board?.runs)
        ? (board.runs as Array<Record<string, unknown>>)
        : [];
      const primaryRun = boardRuns[0];
      const boardMatchesRun =
        boardProjectId === mappedRepoId &&
        typeof primaryRun?.run === "string" &&
        primaryRun.run === afRunId;
      if (!boardMatchesRun) {
        throw new Error(
          `af status --board mismatch: expected project=${mappedRepoId} run=${afRunId}`,
        );
      }
      const desiredRaw = typeof primaryRun?.desired === "string" ? primaryRun.desired : "running";
      const state: AfFreshStatusRead["state"] =
        desiredRaw === "done"
          ? "done"
          : desiredRaw === "aborted" || desiredRaw === "cancelled"
            ? "cancelled"
            : desiredRaw === "failed"
              ? "failed"
              : desiredRaw === "needs_you"
                ? "needs_you"
                : "running";

      if (state !== "done") {
        return {
          afRunId,
          repoId: boardProjectId,
          fresh: boardMatchesRun,
          state,
        };
      }

      const summaryRes = await invokeAf("read", ["status", "--run", afRunId, "--summary"], cwd);
      if (summaryRes.code !== 0) {
        throw new Error(`af status --summary failed (exit=${String(summaryRes.code)})`);
      }
      const summaryEnvelope = parseJsonObjectSafe(summaryRes.stdout) ?? {};
      const summaryObj =
        typeof summaryEnvelope.summary === "object" &&
        summaryEnvelope.summary !== null &&
        !Array.isArray(summaryEnvelope.summary)
          ? (summaryEnvelope.summary as Record<string, unknown>)
          : null;
      if (summaryObj && (typeof summaryObj.run !== "string" || summaryObj.run !== afRunId)) {
        throw new Error(
          `af status --summary run mismatch: expected=${afRunId} got=${String(summaryObj.run)}`,
        );
      }
      const rawBaseOid =
        typeof summaryObj?.base_oid === "string" ? summaryObj.base_oid.trim().toLowerCase() : "";
      const baseCommit = HEX_40_RE.test(rawBaseOid) ? rawBaseOid : undefined;
      const rawSha = typeof summaryObj?.sha === "string" ? summaryObj.sha.trim().toLowerCase() : "";
      const headCommitSha = HEX_40_RE.test(rawSha) ? rawSha : undefined;
      const verifyArr = Array.isArray(summaryObj?.verify) ? summaryObj.verify : null;
      const scopeExecOutputSha256 = verifyArr
        ? createHash("sha256").update(JSON.stringify(verifyArr), "utf8").digest("hex")
        : "";

      let runDoneEventSha256: string | undefined;
      let eventsComplete = state !== "done";
      if (state === "done") {
        let afterSeq: number | undefined;
        let rawRunDoneLine: string | null = null;
        for (let page = 0; page < MAX_WATCH_EVENT_PAGES; page += 1) {
          const watchArgv = [
            "status",
            "--run",
            afRunId,
            "--watch",
            "--events",
            ...(afterSeq !== undefined ? ["--after-seq", String(afterSeq)] : []),
          ];
          const eventsRes = await invokeAf("read", watchArgv, cwd);
          const foundLine = findRawRunDoneEventLine(eventsRes.stdout);
          if (foundLine !== null) {
            rawRunDoneLine = foundLine;
          }
          if (eventsRes.code === 0) {
            eventsComplete = true;
            break;
          }
          if (eventsRes.code === 1) {
            const match = AFTER_SEQ_RE.exec(eventsRes.stderr);
            const nextSeq = match?.[1] ? Number(match[1]) : Number.NaN;
            if (
              Number.isSafeInteger(nextSeq) &&
              nextSeq >= 0 &&
              (afterSeq === undefined || nextSeq > afterSeq)
            ) {
              afterSeq = nextSeq;
              continue;
            }
          }
          eventsComplete = false;
          break;
        }
        if (eventsComplete && rawRunDoneLine !== null) {
          runDoneEventSha256 = createHash("sha256").update(rawRunDoneLine, "utf8").digest("hex");
        }
      }

      const inlineDiffSnapshot =
        typeof summaryObj?.diff_snapshot === "string"
          ? summaryObj.diff_snapshot
          : typeof summaryEnvelope.diff_snapshot === "string"
            ? summaryEnvelope.diff_snapshot
            : "";
      const diffSnapshot =
        inlineDiffSnapshot.trim().length > 0
          ? inlineDiffSnapshot
          : baseCommit && headCommitSha
            ? readDiff({ cwd, baseCommit, headCommit: headCommitSha })
            : "";
      const changedPathsObj =
        summaryObj &&
        typeof summaryObj.changed_paths === "object" &&
        summaryObj.changed_paths !== null &&
        !Array.isArray(summaryObj.changed_paths)
          ? (summaryObj.changed_paths as Record<string, unknown>)
          : null;
      const changedCount =
        typeof changedPathsObj?.n === "number" && Number.isFinite(changedPathsObj.n)
          ? changedPathsObj.n
          : null;
      const diffSummary =
        typeof summaryObj?.diff_summary === "string"
          ? summaryObj.diff_summary
          : typeof summaryEnvelope.diff_summary === "string"
            ? summaryEnvelope.diff_summary
            : changedCount !== null
              ? `${changedCount} file(s) changed`
              : verifyArr
                ? `${verifyArr.length} verify entry(s)`
                : "";

      return {
        afRunId,
        repoId: boardProjectId,
        fresh: boardMatchesRun && summaryRes.code === 0 && eventsComplete,
        state,
        baseCommit,
        headCommitSha,
        runDoneEventSha256,
        diffSnapshot,
        evidence: {
          diffSummary,
          scopeExecOutputSha256,
        },
      };
    },
  };

  const tamperGate: TamperGatePort = {
    async evaluate(input) {
      if (!input.baseCommit || !HEX_40_RE.test(input.baseCommit)) {
        return {
          passed: false,
          baseCommit: "",
          headCommit: input.headCommit,
          ruleVersion: "v1",
          resultSha256: "",
          reasons: ["missing_base_commit"],
        };
      }
      const verdict = evaluateTestTamperGate({
        unifiedDiff: input.diffSnapshot,
        baseCommit: input.baseCommit,
        headCommit: input.headCommit,
      });
      return {
        passed: verdict.passed,
        baseCommit: verdict.baseCommit ?? "",
        headCommit: verdict.headCommit ?? input.headCommit,
        ruleVersion: verdict.ruleVersion,
        resultSha256: verdict.resultSha256,
        reasons: verdict.violations.map((v) => `${v.ruleId}:${v.file}`),
      };
    },
  };

  return { controlBridge, tamperGate };
}

export interface ToolGrantsPort {
  isToolGranted(botId: string, toolName: string): boolean;
}

export function createDbToolGrantsPort(db: DatabaseSync): ToolGrantsPort {
  return {
    isToolGranted(botId: string, toolName: string): boolean {
      const group = (toolName.includes(".") ? toolName.split(".")[0] : toolName) ?? toolName;
      try {
        const cap = db
          .prepare(
            "SELECT 1 AS hit FROM bot_capabilities WHERE bot_id = ? AND capability IN (?, ?) LIMIT 1",
          )
          .get(botId, toolName, group);
        if (cap) return true;
        const conn = db
          .prepare(
            "SELECT 1 AS hit FROM bot_connections WHERE bot_id = ? AND connector_id IN (?, ?) LIMIT 1",
          )
          .get(botId, toolName, group);
        return Boolean(conn);
      } catch {
        return false;
      }
    },
  };
}

export function createP45PortAdapters(opts: {
  readonly db: DatabaseSync;
  readonly homeDir: string;
}): {
  readonly approvals: ApprovalsPort;
  readonly policy: PolicyPort;
  readonly secrets: SecretScanPort;
  readonly estop: EstopPort;
  readonly vault: ReturnType<typeof createDiskArtifactVault>;
  readonly skillTreeFs: SkillTreeFsPort;
  readonly toolGrants: ToolGrantsPort;
} {
  const botStore = new BotStore(opts.db, { skipSchemaInit: true });
  const vault = createDiskArtifactVault(opts.homeDir);
  const skillTreeFs = createFsSkillTreeReader(join(opts.homeDir, "bots"));
  const toolGrants = createDbToolGrantsPort(opts.db);

  const approvals: ApprovalsPort = {
    consume(req) {
      const res = consumeApprovalRecord(opts.db, {
        approvalId: req.approvalId,
        botId: req.botId,
        runId: req.runId,
        actionClass: req.actionClass,
        payloadSha256: req.payloadSha256,
        policyEpoch: req.policyEpoch,
        nowMs: req.nowMs,
      });
      return res.consumed ? { ok: true } : { ok: false, code: res.reason };
    },
  };

  const policy: PolicyPort = {
    decide(req: PolicyDecisionRequest) {
      try {
        const snapshot = botStore.buildPolicySnapshot(req.botId);
        const decision = evaluateBotPolicy(
          {
            actionId: `${req.runId}:${req.actionClass}`,
            botId: req.botId,
            runId: req.runId,
            chainId: req.runId,
            tool: req.target,
            class: req.actionClass as P45ActionClass,
            reversible: req.actionClass === "read_local" || req.actionClass === "draft_local",
            target: { kind: "path", value: req.target },
            payloadSha256: req.payloadSha256,
            taint: req.taint === 1,
            policyEpoch: snapshot.policyEpoch,
          },
          snapshot,
        );
        if (decision.kind === "allow") {
          return { verdict: "allow", policyEpoch: snapshot.policyEpoch };
        }
        if (decision.kind === "ask") {
          return {
            verdict: "ask",
            policyEpoch: snapshot.policyEpoch,
            reason: decision.rule,
          };
        }
        return {
          verdict: "deny",
          policyEpoch: snapshot.policyEpoch,
          reason: decision.rule,
        };
      } catch (err) {
        return {
          verdict: "deny",
          policyEpoch: req.policyEpoch,
          reason: err instanceof Error ? err.message : "policy_snapshot_unavailable",
        };
      }
    },
  };

  const secrets: SecretScanPort = {
    scan(text: string) {
      const p45 = defaultP45SecretScanner.scan(text);
      const p42 = detectSecretLeaks(text);
      if (p45.clean && p42.length === 0) {
        return { clean: true, hits: [] };
      }
      return {
        clean: false,
        hits: [
          ...p45.hits,
          ...p42.map((finding) => ({ kind: finding.code, offset: 0, length: 0 })),
        ],
      };
    },
    redact(text: string) {
      return defaultP45SecretScanner.redact
        ? defaultP45SecretScanner.redact(text)
        : { redacted: text, hitCount: 0 };
    },
  };

  const estop: EstopPort = {
    isEstopped(): boolean {
      try {
        const row = opts.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
          | { value?: string }
          | undefined;
        return row?.value === "1";
      } catch {
        return true;
      }
    },
  };

  return { approvals, policy, secrets, estop, vault, skillTreeFs, toolGrants };
}

export async function scanBotWorkspaceNestedRepos(
  runners: RunnerRouter,
  params: {
    readonly workspaceRoot: string;
    readonly forbiddenCodingRoots?: readonly string[];
    readonly maxDepth?: number;
  },
): Promise<RunnerCommandResult<"botWorkspace.scanNestedRepos">> {
  return runners.home().request({
    name: "botWorkspace.scanNestedRepos",
    workspaceRoot: params.workspaceRoot,
    forbiddenCodingRoots: params.forbiddenCodingRoots
      ? [...params.forbiddenCodingRoots]
      : undefined,
    maxDepth: params.maxDepth,
  });
}

const FORBIDDEN_SCRATCH_SEGMENTS = new Set([".git", ".agent-flow", "agent-flow", ".."]);
const SAFE_BOT_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const SAFE_WORKFLOW_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;
const SAFE_SCRIPT_EXT_RE = /^\.[A-Za-z0-9]{1,8}$/;
const MAX_WORKFLOW_DEF_BYTES = 512 * 1024;

function escapeSeatbeltString(raw: string): string {
  return raw.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
}

function collectSensitiveDarwinReadPaths(homeDir?: string): string[] {
  const denied = new Set<string>();
  const addWithReal = (target: string) => {
    const resolved = resolve(target);
    denied.add(resolved);
    if (existsSync(resolved)) {
      try {
        denied.add(realpathSync(resolved));
      } catch (err) {
        console.error(`Failed to resolve realpath for ${resolved}`, err);
      }
    }
  };
  const osHome = homedir();
  const osHomes = new Set<string>([resolve(osHome)]);
  if (existsSync(osHome)) {
    try {
      osHomes.add(realpathSync(osHome));
    } catch (err) {
      console.error(`Failed to resolve realpath for ${osHome}`, err);
    }
  }
  const sensitiveRelPaths = [
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    ".config",
    ".npmrc",
    ".netrc",
    ".git-credentials",
    ".codeden",
    ".env",
    "Documents",
    "Desktop",
    "Downloads",
    join("Library", "Keychains"),
    join("Library", "Application Support"),
    join("Library", "Cookies"),
    join("Library", "Preferences"),
    join("Library", "Containers"),
  ];
  for (const base of osHomes) {
    for (const rel of sensitiveRelPaths) {
      addWithReal(join(base, rel));
    }
  }
  if (homeDir) {
    addWithReal(homeDir);
  }
  return [...denied];
}

function buildDarwinNetworkDeniedProfile(
  canonicalCwd: string,
  canonicalStageDir: string,
  homeDir?: string,
): string {
  const escapedCwd = escapeSeatbeltString(canonicalCwd);
  const escapedStage = escapeSeatbeltString(canonicalStageDir);
  const denyRules = collectSensitiveDarwinReadPaths(homeDir)
    .map((p) => `(deny file-read* (subpath "${escapeSeatbeltString(p)}"))`)
    .join("");
  return [
    "(version 1)",
    "(deny default)",
    "(deny network*)",
    "(allow process-exec)",
    "(allow process-fork)",
    "(allow sysctl-read)",
    "(allow mach-lookup)",
    "(allow file-read*)",
    denyRules,
    `(allow file-read* (subpath "${escapedCwd}") (subpath "${escapedStage}"))`,
    `(deny file-read* (regex #"/\\.git(/|$)" #"/\\.agent-flow(/|$)" #"/agent-flow(/|$)"))`,
    `(allow file-write* (subpath "${escapedCwd}") (literal "/dev/null"))`,
    `(deny file-write* (regex #"/\\.git(/|$)" #"/\\.agent-flow(/|$)" #"/agent-flow(/|$)"))`,
  ].join("");
}

function resolveStagedExecCommand(
  reqFile: string,
  scriptBytes: Buffer,
  stagedScriptPath: string,
  argv: readonly string[],
): string[] {
  const hasShebang = scriptBytes.length >= 2 && scriptBytes[0] === 0x23 && scriptBytes[1] === 0x21;
  if (hasShebang) {
    return [stagedScriptPath, ...argv];
  }
  const ext = extname(basename(reqFile)).toLowerCase();
  if (ext === ".py") {
    return ["/usr/bin/env", "python3", stagedScriptPath, ...argv];
  }
  if (ext === ".js" || ext === ".mjs" || ext === ".cjs") {
    return [process.execPath, stagedScriptPath, ...argv];
  }
  return ["/bin/sh", stagedScriptPath, ...argv];
}

function resolveConfinedScratchPath(homeDir: string, botId: string, relPath: string): string {
  if (!SAFE_BOT_ID_RE.test(botId)) {
    throw new Error(`Invalid botId for scratch access: ${botId}`);
  }
  if (relPath.startsWith("/") || relPath.includes("\\") || relPath.includes("\0")) {
    throw new Error("E_SCRATCH_UNSAFE_PATH");
  }
  const segments = relPath.split("/").filter((seg) => seg.length > 0);
  if (segments.length === 0) {
    throw new Error("E_SCRATCH_UNSAFE_PATH");
  }
  for (const seg of segments) {
    if (FORBIDDEN_SCRATCH_SEGMENTS.has(seg.toLowerCase())) {
      throw new Error("E_SCRATCH_FORBIDDEN_SEGMENT");
    }
  }
  const root = resolve(homeDir, "bots", botId, "scratch");
  mkdirSync(root, { recursive: true });
  const canonicalRoot = realpathSync(root);
  const candidate = resolve(canonicalRoot, ...segments);
  const rel = relative(canonicalRoot, candidate);
  if (rel.startsWith("..") || rel.includes("..")) {
    throw new Error("E_SCRATCH_ESCAPE");
  }
  return candidate;
}

export function createProcessJailSpawnPort(opts: {
  readonly vault: ReturnType<typeof createDiskArtifactVault>;
  readonly homeDir?: string;
}): JailSpawnPort {
  return {
    async run(req) {
      if (req.networkAccess !== "none") {
        return { exitCode: 126, stdoutRef: "", closed: true, timedOut: false };
      }
      const expectedSha = req.scriptSha256.toLowerCase();
      const actualSha = createHash("sha256").update(req.scriptBytes).digest("hex");
      if (actualSha !== expectedSha) {
        return { exitCode: 126, stdoutRef: "", closed: true, timedOut: false };
      }
      mkdirSync(req.cwd, { recursive: true });
      const canonicalCwd = realpathSync(req.cwd);
      const stageDirRaw = mkdtempSync(join(tmpdir(), "af-jail-stage-"));
      const canonicalStageDir = realpathSync(stageDirRaw);
      const rawExt = extname(basename(req.file)).toLowerCase();
      const safeExt = SAFE_SCRIPT_EXT_RE.test(rawExt) ? rawExt : ".sh";
      const stagedScriptPath = join(canonicalStageDir, `script-${randomUUID()}${safeExt}`);

      try {
        writeFileSync(stagedScriptPath, req.scriptBytes, { mode: 0o500 });
        const stagedBytes = readFileSync(stagedScriptPath);
        const stagedSha = createHash("sha256").update(stagedBytes).digest("hex");
        if (stagedSha !== expectedSha) {
          return { exitCode: 126, stdoutRef: "", closed: true, timedOut: false };
        }
        const execCmd = resolveStagedExecCommand(req.file, stagedBytes, stagedScriptPath, req.argv);

        let bin: string;
        let spawnArgs: string[];
        if (process.platform === "darwin" && existsSync("/usr/bin/sandbox-exec")) {
          bin = "/usr/bin/sandbox-exec";
          spawnArgs = [
            "-p",
            buildDarwinNetworkDeniedProfile(canonicalCwd, canonicalStageDir, opts.homeDir),
            ...execCmd,
          ];
        } else if (process.platform === "linux" && existsSync("/usr/bin/bwrap")) {
          bin = "/usr/bin/bwrap";
          spawnArgs = [
            "--die-with-parent",
            "--unshare-pid",
            "--unshare-net",
            "--ro-bind",
            "/usr",
            "/usr",
            "--ro-bind",
            "/bin",
            "/bin",
            "--ro-bind",
            "/lib",
            "/lib",
            "--ro-bind-try",
            "/lib64",
            "/lib64",
            "--ro-bind-try",
            "/etc",
            "/etc",
            "--ro-bind-try",
            "/opt",
            "/opt",
            "--tmpfs",
            "/tmp",
            "--tmpfs",
            "/home",
            "--tmpfs",
            "/root",
            "--ro-bind",
            canonicalStageDir,
            canonicalStageDir,
            "--bind",
            canonicalCwd,
            canonicalCwd,
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--chdir",
            canonicalCwd,
            "--",
            ...execCmd,
          ];
        } else {
          return { exitCode: 126, stdoutRef: "", closed: true, timedOut: false };
        }

        const maxBytes = Math.max(1, req.maxOutputBytes);
        const timeoutMs = Math.max(50, req.timeoutMs);

        return await new Promise((resolveRun) => {
          const child = spawn(bin, spawnArgs, {
            cwd: canonicalCwd,
            env: { ...req.env },
            shell: false,
            detached: true,
            stdio: ["ignore", "pipe", "pipe"],
          });
          const chunks: Buffer[] = [];
          let totalBytes = 0;
          let timedOut = false;
          let settled = false;
          let forceResolveTimer: ReturnType<typeof setTimeout> | null = null;

          const killProcessTree = (destroyStreams: boolean) => {
            if (typeof child.pid === "number" && child.pid > 0) {
              try {
                process.kill(-child.pid, "SIGKILL");
              } catch (err) {
                if ((err as NodeJS.ErrnoException)?.code !== "ESRCH") {
                  console.error(`Failed to kill process group ${child.pid}`, err);
                }
              }
            }
            try {
              child.kill("SIGKILL");
            } catch (err) {
              if ((err as NodeJS.ErrnoException)?.code !== "ESRCH") {
                console.error("Failed to kill jail child process", err);
              }
            }
            if (destroyStreams) {
              child.stdout?.destroy();
              child.stderr?.destroy();
            }
          };

          const appendChunk = (chunk: Buffer) => {
            if (totalBytes >= maxBytes) return;
            const remaining = maxBytes - totalBytes;
            const slice = chunk.length > remaining ? chunk.subarray(0, remaining) : chunk;
            chunks.push(Buffer.from(slice));
            totalBytes += slice.length;
          };

          child.stdout?.on("data", (d: Buffer) => appendChunk(d));
          child.stderr?.on("data", (d: Buffer) => appendChunk(d));
          child.stdout?.on("error", () => undefined);
          child.stderr?.on("error", () => undefined);

          const finish = (exitCode: number | null) => {
            if (settled) return;
            settled = true;
            clearTimeout(timer);
            if (forceResolveTimer) {
              clearTimeout(forceResolveTimer);
              forceResolveTimer = null;
            }
            killProcessTree(false);
            const combined = Buffer.concat(chunks);
            const stored = opts.vault.put(combined);
            resolveRun({
              exitCode,
              stdoutRef: stored.vaultRef,
              closed: true,
              timedOut,
            });
          };

          const timer = setTimeout(() => {
            timedOut = true;
            killProcessTree(true);
            forceResolveTimer = setTimeout(() => finish(null), 100);
            forceResolveTimer.unref();
          }, timeoutMs);

          child.on("error", () => finish(127));
          child.on("close", (code) => finish(code));
        });
      } finally {
        rmSync(canonicalStageDir, { recursive: true, force: true });
      }
    },
  };
}

function parseVerifiedWorkflowDefinition(
  candidate: unknown,
  expectedWorkflowId: string,
  expectedBotId?: string,
  expectedSha256?: string,
): WorkflowDefinition | null {
  const parsed = WorkflowDefinitionSchema.safeParse(candidate);
  if (!parsed.success) return null;
  if (parsed.data.workflowId !== expectedWorkflowId) return null;
  if (expectedBotId && parsed.data.botId !== expectedBotId) return null;
  if (expectedSha256 && computeWorkflowDefinitionSha256(parsed.data) !== expectedSha256) {
    return null;
  }
  return parsed.data;
}

function readConfinedWorkflowFile(
  rootDir: string,
  fileName: string,
  expectedWorkflowId: string,
  expectedBotId?: string,
  expectedSha256?: string,
): WorkflowDefinition | null {
  if (!existsSync(rootDir)) return null;
  let canonicalRoot: string;
  try {
    canonicalRoot = realpathSync(rootDir);
  } catch {
    return null;
  }
  const target = resolve(canonicalRoot, fileName);
  if (!existsSync(target)) return null;
  try {
    const lst = lstatSync(target);
    if (!lst.isFile() || lst.isSymbolicLink() || lst.size > MAX_WORKFLOW_DEF_BYTES) {
      return null;
    }
    const realTarget = realpathSync(target);
    if (!realTarget.startsWith(`${canonicalRoot}${sep}`)) {
      return null;
    }
    const raw = JSON.parse(readFileSync(realTarget, "utf8")) as unknown;
    return parseVerifiedWorkflowDefinition(raw, expectedWorkflowId, expectedBotId, expectedSha256);
  } catch {
    return null;
  }
}

export function createWorkflowDefinitionResolver(opts: {
  readonly db: DatabaseSync;
  readonly homeDir: string;
}): (workflowId: string) => WorkflowDefinition | null {
  return (workflowId: string): WorkflowDefinition | null => {
    if (!SAFE_WORKFLOW_ID_RE.test(workflowId)) {
      return null;
    }
    let row:
      | {
          readonly bot_id?: string;
          readonly definition_sha256?: string;
          readonly definition_version?: number;
        }
      | undefined;
    try {
      row = opts.db
        .prepare(
          `SELECT bot_id, definition_sha256, definition_version
           FROM workflow_runs
           WHERE workflow_id = ? AND status = 'PENDING' AND workflow_run_id NOT LIKE '%:exec'
           ORDER BY created_at ASC
           LIMIT 1`,
        )
        .get(workflowId) as
        | {
            readonly bot_id?: string;
            readonly definition_sha256?: string;
            readonly definition_version?: number;
          }
        | undefined;
      if (!row) {
        row = opts.db
          .prepare(
            `SELECT bot_id, definition_sha256, definition_version
             FROM workflow_runs
             WHERE workflow_id = ?
             ORDER BY created_at DESC
             LIMIT 1`,
          )
          .get(workflowId) as
          | {
              readonly bot_id?: string;
              readonly definition_sha256?: string;
              readonly definition_version?: number;
            }
          | undefined;
      }
    } catch {
      row = undefined;
    }

    const expectedBotId =
      typeof row?.bot_id === "string" && SAFE_BOT_ID_RE.test(row.bot_id) ? row.bot_id : undefined;
    const expectedSha256 =
      typeof row?.definition_sha256 === "string" && SHA256_RE.test(row.definition_sha256)
        ? row.definition_sha256
        : undefined;

    if (hasSqliteTable(opts.db, "workflow_definitions")) {
      let dbDef: WorkflowDefinition | null = null;
      try {
        const defRow = opts.db
          .prepare("SELECT definition_json FROM workflow_definitions WHERE workflow_id = ? LIMIT 1")
          .get(workflowId) as { readonly definition_json?: string } | undefined;
        if (defRow?.definition_json) {
          const parsed = JSON.parse(defRow.definition_json) as unknown;
          dbDef = parseVerifiedWorkflowDefinition(
            parsed,
            workflowId,
            expectedBotId,
            expectedSha256,
          );
        }
      } catch {
        dbDef = null;
      }
      if (dbDef) return dbDef;
    }

    const fileName = `${workflowId}.json`;

    if (expectedBotId) {
      const botScoped = readConfinedWorkflowFile(
        resolve(opts.homeDir, "bots", expectedBotId, "workflows"),
        fileName,
        workflowId,
        expectedBotId,
        expectedSha256,
      );
      if (botScoped) return botScoped;
    }

    const deskScoped = readConfinedWorkflowFile(
      resolve(opts.homeDir, "workflows"),
      fileName,
      workflowId,
      expectedBotId,
      expectedSha256,
    );
    if (deskScoped) return deskScoped;

    if (expectedBotId) {
      const candidatePacks = [...BUILTIN_SCENARIO_PACKS];
      if (hasSqliteTable(opts.db, "bot_scenario_packs")) {
        const storedPacks = new ScenarioStore(opts.db, { skipSchemaInit: true }).listPacks();
        for (const stored of storedPacks) {
          candidatePacks.push(stored.pack);
        }
      }
      for (const pack of candidatePacks) {
        for (const routine of pack.routines) {
          const directId = `${pack.packId}:${routine.routineId}`;
          const builtinId = `builtin:${pack.packId}:${routine.routineId}`;
          if (workflowId !== directId && workflowId !== builtinId) {
            continue;
          }
          const synthesized = parseVerifiedWorkflowDefinition(
            {
              workflowId,
              version: pack.packVersion,
              botId: expectedBotId,
              steps: [
                {
                  kind: "check",
                  stepName: "routine_ready",
                  predicate: { stateKey: "trigger", op: "non_empty" },
                  outputKey: "ready",
                },
                {
                  kind: "ai",
                  stepName: routine.routineId,
                  goalPrompt: routine.promptMd,
                  inputStateKeys: ["trigger"],
                  outputKey: "result",
                  deadlineMs: 300_000,
                },
              ],
            },
            workflowId,
            expectedBotId,
            expectedSha256,
          );
          if (synthesized) return synthesized;
        }
      }
    }

    return null;
  };
}

const WORKFLOW_INTERNAL_REGISTERED_TOOLS = [
  { tool: "workflow.handoff.ai", class: "read_remote" as const, reversible: true },
  { tool: "workflow.handoff.review", class: "read_remote" as const, reversible: true },
  { tool: "workflow.handoff.ask_owner", class: "read_local" as const, reversible: true },
  { tool: "workflow.handoff.delegate_af", class: "af_delegate" as const, reversible: false },
  { tool: "workflow.file.read", class: "read_local" as const, reversible: true },
  { tool: "workflow.file.write", class: "draft_local" as const, reversible: true },
  { tool: "workflow.connector.read", class: "read_remote" as const, reversible: true },
  { tool: "workflow.code.exec", class: "draft_local" as const, reversible: true },
] as const;

export function createProductionWorkflowRunner(opts: {
  readonly db: DatabaseSync;
  readonly homeDir: string;
  readonly policy: PolicyPort;
  readonly jail: JailSpawnPort;
  readonly vault: ReturnType<typeof createDiskArtifactVault>;
}): WorkflowRunner {
  const store = new WorkflowStore(opts.db);
  const handoffs = new HandoffDispatch(opts.db);
  const botStore = new BotStore(opts.db, { skipSchemaInit: true });
  return new WorkflowRunner({
    store,
    handoffs,
    policy: {
      decide: (req) => {
        try {
          const clampedCeiling =
            req.authorityCeiling <= 0
              ? 0
              : req.authorityCeiling === 1
                ? 1
                : req.authorityCeiling === 2
                  ? 2
                  : 3;
          const snapshot = botStore.buildPolicySnapshot(req.botId, {
            chainAuthorityCeiling: clampedCeiling,
            registeredTools: [...WORKFLOW_INTERNAL_REGISTERED_TOOLS],
          });
          const decision = evaluateBotPolicy(
            {
              actionId: `${req.runId}:${req.tool}:${req.actionClass}`,
              botId: req.botId,
              runId: req.runId,
              chainId: req.runId,
              tool: req.tool,
              class: req.actionClass as P45ActionClass,
              reversible: req.reversible,
              target: { kind: "path", value: req.target },
              payloadSha256: req.payloadSha256,
              taint: req.taint === 1,
              policyEpoch: snapshot.policyEpoch,
            },
            snapshot,
          );
          if (decision.kind === "allow") return { kind: "allow", rule: decision.rule };
          if (decision.kind === "ask") return { kind: "ask", rule: decision.rule };
          return { kind: "deny", rule: decision.rule };
        } catch {
          const res = opts.policy.decide({
            botId: req.botId,
            runId: req.runId,
            actionClass: req.actionClass,
            target: req.target,
            payloadSha256: req.payloadSha256,
            taint: req.taint,
            policyEpoch: req.policyEpoch,
          });
          if (res.verdict === "allow") return { kind: "allow", rule: "p45_policy_allow" };
          if (res.verdict === "ask") return { kind: "ask", rule: res.reason };
          return { kind: "deny", rule: res.reason };
        }
      },
    },
    files: {
      readFile: (botId, relPath) => {
        const target = resolveConfinedScratchPath(opts.homeDir, botId, relPath);
        return readFileSync(target, "utf8");
      },
      writeFile: (botId, relPath, content) => {
        const target = resolveConfinedScratchPath(opts.homeDir, botId, relPath);
        mkdirSync(dirname(target), { recursive: true });
        writeFileSync(target, content, "utf8");
      },
    },
    connectors: {
      isVerifiedReadOnly: (botId, connectorId) => {
        try {
          const row = opts.db
            .prepare(
              "SELECT verified_read_only FROM bot_connections WHERE bot_id = ? AND connector_id = ? LIMIT 1",
            )
            .get(botId, connectorId) as { verified_read_only?: number } | undefined;
          return row?.verified_read_only === 1;
        } catch {
          return false;
        }
      },
      read: () => {
        throw new Error("E_CONNECTOR_UNBOUND");
      },
    },
    codeExec: {
      run: async (input) => {
        const cwd = resolveConfinedScratchPath(opts.homeDir, input.botId, input.scratchSubdir);
        mkdirSync(cwd, { recursive: true });
        const script = Buffer.from('#!/bin/sh\nexec "$@"\n', "utf8");
        const scriptSha256 = createHash("sha256").update(script).digest("hex");
        const res = await opts.jail.run({
          file: "scripts/workflow-exec.sh",
          scriptBytes: script,
          scriptSha256,
          argv: [input.command, ...input.args],
          env: { PATH: "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin" },
          cwd,
          networkAccess: "none",
          timeoutMs: 15_000,
          maxOutputBytes: 64 * 1024,
        });
        const blob = res.stdoutRef ? opts.vault.get(res.stdoutRef) : null;
        return {
          exitCode: res.exitCode ?? 1,
          stdout: blob ? blob.bytes.toString("utf8") : "",
        };
      },
    },
    allowedCodeCommands: new Set(["jq", "python3", "node"]),
  });
}

export type SanitizedWorkflowExecutionOutcome = Omit<WorkflowExecutionOutcome, "pendingHandoff"> & {
  readonly pendingHandoff?: Omit<
    NonNullable<WorkflowExecutionOutcome["pendingHandoff"]>,
    "rawToken"
  >;
};

export interface WorkflowHandoffConsumer {
  readonly onHandoffDispatched: (event: WorkflowHandoffDispatchEvent) => void;
  readonly listPendingHandoffs: () => ReadonlyArray<Omit<WorkflowHandoffDispatchEvent, "rawToken">>;
  readonly completeHandoff: (input: {
    readonly handoffId: string;
    readonly output: unknown;
    readonly nowMs?: number;
  }) => Promise<SanitizedWorkflowExecutionOutcome>;
  readonly voidAllPending: () => void;
}

export function createWorkflowHandoffConsumer(opts: {
  readonly db: DatabaseSync;
  readonly workflowRunner: WorkflowRunner;
  readonly resolveWorkflowDefinition: (workflowId: string) => WorkflowDefinition | null;
  readonly estop?: EstopPort;
  readonly maxRetained?: number;
}): WorkflowHandoffConsumer {
  const handoffs = new HandoffDispatch(opts.db);
  const maxRetained = Math.max(1, opts.maxRetained ?? 256);
  const pending = new Map<string, WorkflowHandoffDispatchEvent & { readonly rawToken: string }>();

  const isEstopped = (): boolean => {
    if (opts.estop) return opts.estop.isEstopped();
    try {
      const row = opts.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
        | { value?: string }
        | undefined;
      return row !== undefined && row.value !== "0";
    } catch {
      return true;
    }
  };

  const retain = (event: WorkflowHandoffDispatchEvent): void => {
    if (!event.rawToken || isEstopped()) return;
    if (pending.size >= maxRetained) {
      const oldestKey = pending.keys().next().value;
      if (oldestKey !== undefined) {
        pending.delete(oldestKey);
      }
    }
    pending.set(event.handoffId, { ...event, rawToken: event.rawToken });
  };

  return {
    onHandoffDispatched: retain,
    listPendingHandoffs: () =>
      Array.from(pending.values(), ({ rawToken: _omit, ...summary }) => summary),
    completeHandoff: async (input) => {
      if (isEstopped()) {
        throw new Error("E_ESTOP_ACTIVE");
      }
      const entry = pending.get(input.handoffId);
      if (!entry) {
        throw new Error("E_HANDOFF_TOKEN_UNAVAILABLE");
      }
      const nowMs = input.nowMs ?? Date.now();
      const runRow = opts.db
        .prepare("SELECT workflow_id FROM workflow_runs WHERE workflow_run_id = ?")
        .get(entry.workflowRunId) as { workflow_id?: string } | undefined;
      if (!runRow?.workflow_id) {
        throw new Error("E_WORKFLOW_RUN_NOT_FOUND");
      }
      const definition = opts.resolveWorkflowDefinition(runRow.workflow_id);
      if (!definition) {
        throw new Error("E_WORKFLOW_DEFINITION_NOT_FOUND");
      }
      const outcome = await opts.workflowRunner.resumeAfterHandoff({
        workflowRunId: entry.workflowRunId,
        definition,
        handoffId: entry.handoffId,
        generation: entry.generation,
        rawToken: entry.rawToken,
        output: input.output,
        nowMs,
      });
      pending.delete(input.handoffId);
      const parentWorkflowRunId =
        entry.parentWorkflowRunId ??
        (entry.workflowRunId.endsWith(":exec")
          ? entry.workflowRunId.slice(0, -":exec".length)
          : undefined);
      if (parentWorkflowRunId) {
        syncParentWorkflowRunRow(opts.db, parentWorkflowRunId, outcome.run);
      }
      if (outcome.pendingHandoff && !isEstopped()) {
        handoffs.dispatchHandoff(
          outcome.pendingHandoff.handoffId,
          outcome.pendingHandoff.generation,
          nowMs,
        );
        retain({
          handoffId: outcome.pendingHandoff.handoffId,
          workflowRunId: outcome.run.workflowRunId,
          parentWorkflowRunId,
          stepIndex: outcome.run.currentStepIndex,
          generation: outcome.pendingHandoff.generation,
          kind: outcome.pendingHandoff.kind,
          rawToken: outcome.pendingHandoff.rawToken,
        });
      }
      if (!outcome.pendingHandoff) {
        return {
          run: outcome.run,
          totalLlmCalls: outcome.totalLlmCalls,
          ...(outcome.failureCode !== undefined ? { failureCode: outcome.failureCode } : {}),
        };
      }
      const { rawToken: _omitRawToken, ...sanitizedHandoff } = outcome.pendingHandoff;
      return {
        run: outcome.run,
        totalLlmCalls: outcome.totalLlmCalls,
        pendingHandoff: sanitizedHandoff,
        ...(outcome.failureCode !== undefined ? { failureCode: outcome.failureCode } : {}),
      };
    },
    voidAllPending: () => {
      pending.clear();
    },
  };
}

export interface EngageBotPlatformEstopResult {
  readonly estopEpoch: number;
  readonly bumpedBots: number;
  readonly voidedApprovals: number;
  readonly voidedInstallApprovals: number;
  readonly estoppedRuns: number;
  readonly updatedSteps: number;
}

function hasSqliteTable(db: DatabaseSync, tableName: string): boolean {
  return Boolean(
    db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName),
  );
}

export function engageBotPlatformEstop(opts: {
  readonly db: DatabaseSync;
  readonly botPlatform: Pick<
    BotPlatformWiring,
    "delegationManager" | "takeover" | "ticketStore" | "handoffConsumer"
  > &
    Partial<Pick<BotPlatformWiring, "subscriptions">>;
  readonly nowMs?: number;
}): EngageBotPlatformEstopResult {
  const nowMs = opts.nowMs ?? Date.now();
  const db = opts.db;
  const result = runInSavepointTx(db, () => {
    const estopStore = new SqliteEstopStore(db, { now: () => nowMs });
    let beforeEpoch = 0;
    try {
      beforeEpoch = estopStore.readEstopState().estopEpoch;
    } catch {
      beforeEpoch = 0;
    }
    if (opts.botPlatform.delegationManager) {
      opts.botPlatform.delegationManager.estop();
    }
    const afterState = estopStore.readEstopState();
    const targetEpoch = Math.max(afterState.estopEpoch, beforeEpoch + 1);
    if (!afterState.estopped || afterState.estopEpoch < targetEpoch) {
      estopStore.writeEstopState({ estopped: true, estopEpoch: targetEpoch });
    }
    const verifiedState = estopStore.readEstopState();
    if (!verifiedState.estopped || verifiedState.estopEpoch < 1) {
      throw new Error("E_ESTOP_PERSIST_FAILED");
    }
    const estopEpoch = verifiedState.estopEpoch;

    let bumpedBots = 0;
    if (hasSqliteTable(db, "bots")) {
      const res = db
        .prepare(
          "UPDATE bots SET policy_epoch = policy_epoch + 1, updated_at = ? WHERE state != 'archived'",
        )
        .run(nowMs);
      bumpedBots = Number(res.changes);
    }

    let voidedApprovals = 0;
    if (hasSqliteTable(db, "bot_approvals")) {
      const res = db
        .prepare("UPDATE bot_approvals SET status = 'void' WHERE status IN ('pending', 'approved')")
        .run();
      voidedApprovals = Number(res.changes);
    }

    let voidedInstallApprovals = 0;
    if (hasSqliteTable(db, "owner_install_approvals")) {
      const res = db
        .prepare(
          "UPDATE owner_install_approvals SET status = 'void' WHERE status IN ('pending', 'approved')",
        )
        .run();
      voidedInstallApprovals = Number(res.changes);
    }

    let updatedSteps = 0;
    if (hasSqliteTable(db, "bot_run_steps") && hasSqliteTable(db, "bot_runs")) {
      const res = db
        .prepare(
          `UPDATE bot_run_steps
              SET state = CASE WHEN side_effect = 1 THEN 'uncertain' ELSE 'failed' END,
                  ended_at = ?
            WHERE state = 'executing'
              AND run_id IN (
                SELECT run_id FROM bot_runs
                 WHERE state NOT IN ('QUIET_SKIP','DONE','FAILED','CANCELLED','ESTOPPED')
              )`,
        )
        .run(nowMs);
      updatedSteps = Number(res.changes);
    }

    let estoppedRuns = 0;
    if (hasSqliteTable(db, "bot_runs")) {
      const res = db
        .prepare(
          `UPDATE bot_runs
              SET state = 'ESTOPPED', updated_at = ?, finished_at = ?
            WHERE state NOT IN ('QUIET_SKIP','DONE','FAILED','CANCELLED','ESTOPPED')`,
        )
        .run(nowMs, nowMs);
      estoppedRuns = Number(res.changes);
    }

    if (hasSqliteTable(db, "bot_external_effects")) {
      db.prepare(
        `UPDATE bot_external_effects
            SET state = 'uncertain',
                pending_cost_micros = estimated_cost_micros,
                updated_at = ?
          WHERE state IN ('reserved', 'submitted')
            AND substr(target_channel, 1, 11) = 'http-media:'`,
      ).run(nowMs);
    }

    if (opts.botPlatform.takeover.getState() !== "ESTOPPED") {
      opts.botPlatform.takeover.estop();
    }
    opts.botPlatform.ticketStore.voidAllPending();
    opts.botPlatform.handoffConsumer.voidAllPending();

    return {
      estopEpoch,
      bumpedBots,
      voidedApprovals,
      voidedInstallApprovals,
      estoppedRuns,
      updatedSteps,
    };
  });
  opts.botPlatform.subscriptions?.abortAll("estop");
  abortActiveBotRuns(db, "estop");
  return result;
}

const execFileAsync = promisify(execFile);

const INSPECTION_GIT_MIN_MAJOR = 2;
const INSPECTION_GIT_MIN_MINOR = 36;
const INSPECTION_GIT_MAX_BUFFER_BYTES = 64 * 1024 * 1024;
const INSPECTION_GIT_TIMEOUT_MS = 30_000;
const INSPECTION_MAX_HUNK_CHARS = 3_500;

const INSPECTION_GIT_FLAGS: readonly string[] = [
  "-c",
  "protocol.file.allow=never",
  "-c",
  "core.fsmonitor=",
  "-c",
  "core.hooksPath=/dev/null",
  "-c",
  "diff.external=",
  "-c",
  "core.pager=cat",
  "-c",
  "core.excludesFile=/dev/null",
  "-c",
  "core.ignoreStat=false",
  "-c",
  "core.checkStat=default",
  "-c",
  "core.trustctime=true",
  "-c",
  "log.showSignature=false",
  "--no-replace-objects",
];

function buildHardenedInspectionGitEnv(): NodeJS.ProcessEnv {
  return {
    PATH: process.env.PATH ?? "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin",
    HOME: "/nonexistent",
    GIT_OPTIONAL_LOCKS: "0",
    GIT_TERMINAL_PROMPT: "0",
    GIT_NO_LAZY_FETCH: "1",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_ATTR_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: "/dev/null",
    LC_ALL: "C",
    LANG: "C",
  };
}

function canonicalizePathIfExists(targetPath: string): string {
  const abs = resolve(targetPath);
  if (existsSync(abs)) {
    try {
      return realpathSync.native(abs);
    } catch {
      return abs;
    }
  }
  const parent = dirname(abs);
  if (parent !== abs && existsSync(parent)) {
    try {
      const realParent = realpathSync.native(parent);
      return join(realParent, abs.slice(parent.length).replace(/^[\\/]+/, ""));
    } catch {
      return abs;
    }
  }
  return abs;
}

function isStrictDescendantPath(parentDir: string, candidatePath: string): boolean {
  const p = canonicalizePathIfExists(parentDir).replace(/\\/g, "/").replace(/\/+$/, "");
  const c = canonicalizePathIfExists(candidatePath).replace(/\\/g, "/").replace(/\/+$/, "");
  return c !== p && c.startsWith(`${p}/`);
}

function isSameOrDescendantPath(parentDir: string, candidatePath: string): boolean {
  const p = canonicalizePathIfExists(parentDir).replace(/\\/g, "/").replace(/\/+$/, "");
  const c = canonicalizePathIfExists(candidatePath).replace(/\\/g, "/").replace(/\/+$/, "");
  return c === p || c.startsWith(`${p}/`);
}

function assertInsideDeskPrivateWorktreeRoot(
  deskHome: string,
  botId: string,
  kind: "repos" | "checkouts",
  candidatePath: string,
): string {
  const safeBotId = SafeIdentifierSchema.parse(botId);
  const subDir = kind === "repos" ? "inspection-repos" : "inspection-checkouts";
  const root = join(canonicalizePathIfExists(deskHome), "bots", safeBotId, subDir);
  if (!isAbsolute(candidatePath) || !isStrictDescendantPath(root, candidatePath)) {
    throw new Error(`E_OUTSIDE_DESK_PRIVATE_ROOT: "${candidatePath}" outside "${root}"`);
  }
  return canonicalizePathIfExists(candidatePath);
}

function assertNotForbiddenCodingPath(
  targetPath: string,
  forbiddenRoots: readonly string[] = [],
): void {
  const normalizedTarget = canonicalizePathIfExists(targetPath).replace(/\\/g, "/");
  for (const segment of normalizedTarget.split("/")) {
    if (segment.toLowerCase() === ".agent-flow") {
      throw new Error("E_CODING_COMMON_MUTATION_FORBIDDEN: protected coding ledger segment");
    }
  }
  for (const forbidden of forbiddenRoots) {
    if (isSameOrDescendantPath(forbidden, targetPath)) {
      throw new Error(
        `E_CODING_COMMON_MUTATION_FORBIDDEN: refuses mutation targeting "${forbidden}"`,
      );
    }
  }
}

async function execInspectionGit(
  subArgs: readonly string[],
  options: { readonly input?: Buffer; readonly allowNonZeroExit?: boolean } = {},
): Promise<{ readonly stdout: string; readonly stderr: string; readonly exitCode: number }> {
  const fullArgs = [...INSPECTION_GIT_FLAGS, ...subArgs];
  return new Promise((resolvePromise, rejectPromise) => {
    const child = execFile(
      "git",
      fullArgs,
      {
        env: buildHardenedInspectionGitEnv(),
        encoding: "utf8",
        maxBuffer: INSPECTION_GIT_MAX_BUFFER_BYTES,
        timeout: INSPECTION_GIT_TIMEOUT_MS,
      },
      (error, stdout, stderr) => {
        if (!error) {
          resolvePromise({ stdout, stderr, exitCode: 0 });
          return;
        }
        const code = typeof error.code === "number" ? error.code : 1;
        if (options.allowNonZeroExit) {
          resolvePromise({ stdout, stderr, exitCode: code });
          return;
        }
        rejectPromise(
          new Error(`E_GIT_EXEC_FAILED (exit ${code}): ${stderr.trim() || error.message}`),
        );
      },
    );
    if (options.input && child.stdin) {
      child.stdin.end(options.input);
    }
  });
}

async function execInspectionGitBuffer(
  subArgs: readonly string[],
  options: { readonly input?: Buffer } = {},
): Promise<Buffer> {
  const fullArgs = [...INSPECTION_GIT_FLAGS, ...subArgs];
  return new Promise((resolvePromise, rejectPromise) => {
    const child = execFile(
      "git",
      fullArgs,
      {
        env: buildHardenedInspectionGitEnv(),
        encoding: "buffer",
        maxBuffer: INSPECTION_GIT_MAX_BUFFER_BYTES,
        timeout: INSPECTION_GIT_TIMEOUT_MS,
      },
      (error, stdout, stderr) => {
        if (!error) {
          resolvePromise(stdout);
          return;
        }
        const code = typeof error.code === "number" ? error.code : 1;
        rejectPromise(
          new Error(
            `E_GIT_EXEC_FAILED (exit ${code}): ${stderr.toString("utf8").trim() || error.message}`,
          ),
        );
      },
    );
    if (options.input && child.stdin) {
      child.stdin.end(options.input);
    }
  });
}

async function readInspectionGitVersion(): Promise<{
  readonly raw: string;
  readonly supported: boolean;
}> {
  const { stdout } = await execFileAsync("git", ["--version"], {
    env: buildHardenedInspectionGitEnv(),
    encoding: "utf8",
    timeout: INSPECTION_GIT_TIMEOUT_MS,
  });
  const raw = stdout.trim();
  const match = /git version (\d+)\.(\d+)/i.exec(raw);
  if (!match?.[1] || !match[2]) {
    return { raw, supported: false };
  }
  const major = Number.parseInt(match[1], 10);
  const minor = Number.parseInt(match[2], 10);
  const supported =
    major > INSPECTION_GIT_MIN_MAJOR ||
    (major === INSPECTION_GIT_MIN_MAJOR && minor >= INSPECTION_GIT_MIN_MINOR);
  return { raw, supported };
}

function verifyInspectionWorktreeGitdir(
  worktreePath: string,
  mirrorRepoPath: string,
):
  | { readonly ok: true; readonly worktreeGitDir: string; readonly mirrorConfigPath: string }
  | {
      readonly ok: false;
      readonly reason: string;
    } {
  const absWt = canonicalizePathIfExists(worktreePath);
  const absMirror = canonicalizePathIfExists(mirrorRepoPath);
  const dotGitPath = join(absWt, ".git");
  if (!existsSync(dotGitPath)) {
    return { ok: false, reason: "Missing .git pointer file in inspection checkout" };
  }
  const st = lstatSync(dotGitPath);
  if (st.isSymbolicLink() || !st.isFile()) {
    return { ok: false, reason: "Inspection checkout .git must be a regular pointer file" };
  }
  const content = readFileSync(dotGitPath, "utf8").trim();
  const match = /^gitdir:\s*(.+)$/.exec(content);
  if (!match?.[1]) {
    return { ok: false, reason: "Malformed .git gitdir pointer file" };
  }
  const rawGitDir = resolve(absWt, match[1].trim());
  if (!existsSync(rawGitDir)) {
    return { ok: false, reason: "Resolved gitdir target does not exist" };
  }
  const worktreeGitDir = realpathSync.native(rawGitDir);
  const expectedWorktreesDir = join(absMirror, "worktrees");
  if (!isStrictDescendantPath(expectedWorktreesDir, worktreeGitDir)) {
    return { ok: false, reason: "Untrusted gitdir points outside mirror worktrees" };
  }
  const commonDirFile = join(worktreeGitDir, "commondir");
  if (!existsSync(commonDirFile)) {
    return { ok: false, reason: "Missing commondir pointer inside worktree gitdir" };
  }
  const commonStat = lstatSync(commonDirFile);
  if (commonStat.isSymbolicLink() || !commonStat.isFile()) {
    return { ok: false, reason: "Worktree commondir pointer must be a regular file" };
  }
  const commonRel = readFileSync(commonDirFile, "utf8").trim();
  const resolvedCommon = canonicalizePathIfExists(resolve(worktreeGitDir, commonRel));
  if (resolvedCommon !== absMirror) {
    return { ok: false, reason: "Worktree commondir does not match mirror" };
  }
  const mirrorConfigPath = join(absMirror, "config");
  if (!existsSync(mirrorConfigPath)) {
    return { ok: false, reason: "Mirror config file missing" };
  }
  return { ok: true, worktreeGitDir, mirrorConfigPath };
}

function isInspectionDotGitMissing(worktreePath: string): boolean {
  const dotGitPath = join(canonicalizePathIfExists(worktreePath), ".git");
  try {
    lstatSync(dotGitPath);
    return false;
  } catch (error) {
    return (error as NodeJS.ErrnoException | null)?.code === "ENOENT";
  }
}

function findVerifiedInspectionWorktreeGitdirByPath(
  worktreePath: string,
  mirrorRepoPath: string,
): string | null {
  const absWt = canonicalizePathIfExists(worktreePath);
  const absMirror = canonicalizePathIfExists(mirrorRepoPath);
  const mirrorConfigPath = join(absMirror, "config");
  if (!existsSync(mirrorConfigPath)) {
    return null;
  }
  const worktreesDir = join(absMirror, "worktrees");
  let worktreesStat;
  try {
    worktreesStat = lstatSync(worktreesDir);
  } catch {
    return null;
  }
  if (worktreesStat.isSymbolicLink() || !worktreesStat.isDirectory()) {
    return null;
  }
  const matches: string[] = [];
  for (const entry of readdirSync(worktreesDir, { withFileTypes: true })) {
    if (!entry.isDirectory() || entry.isSymbolicLink()) {
      continue;
    }
    const entryDir = join(worktreesDir, entry.name);
    let entryStat;
    try {
      entryStat = lstatSync(entryDir);
    } catch {
      continue;
    }
    if (entryStat.isSymbolicLink() || !entryStat.isDirectory()) {
      continue;
    }
    let realEntryDir: string;
    try {
      realEntryDir = realpathSync.native(entryDir);
    } catch {
      continue;
    }
    if (!isStrictDescendantPath(worktreesDir, realEntryDir)) {
      continue;
    }
    const commonDirFile = join(realEntryDir, "commondir");
    let commonStat;
    try {
      commonStat = lstatSync(commonDirFile);
    } catch {
      continue;
    }
    if (commonStat.isSymbolicLink() || !commonStat.isFile()) {
      continue;
    }
    const commonRel = readFileSync(commonDirFile, "utf8").trim();
    if (canonicalizePathIfExists(resolve(realEntryDir, commonRel)) !== absMirror) {
      continue;
    }
    const gitdirFile = join(realEntryDir, "gitdir");
    let gitdirStat;
    try {
      gitdirStat = lstatSync(gitdirFile);
    } catch {
      continue;
    }
    if (gitdirStat.isSymbolicLink() || !gitdirStat.isFile()) {
      continue;
    }
    const rawGitdir = readFileSync(gitdirFile, "utf8").trim();
    if (!rawGitdir) {
      continue;
    }
    const resolvedGitdir = isAbsolute(rawGitdir) ? rawGitdir : resolve(realEntryDir, rawGitdir);
    const linkedWorktreePath =
      basename(resolvedGitdir) === ".git" ? dirname(resolvedGitdir) : resolvedGitdir;
    if (canonicalizePathIfExists(linkedWorktreePath) === absWt) {
      matches.push(realEntryDir);
    }
  }
  return matches.length === 1 ? (matches[0] ?? null) : null;
}

function hashInspectionGitConfigs(paths: readonly string[]): string | null {
  const hash = createHash("sha256");
  let count = 0;
  for (const cfgPath of paths) {
    if (!existsSync(cfgPath)) continue;
    try {
      const bytes = readFileSync(cfgPath);
      hash.update(cfgPath);
      hash.update("\0");
      hash.update(bytes);
      hash.update("\0");
      count += 1;
    } catch {
      return null;
    }
  }
  return count > 0 ? hash.digest("hex") : null;
}

async function inspectLocalWorktreeDirtyState(
  worktreePath: string,
  mirrorRepoPath: string,
  expectedBaseCommitSha: string,
): Promise<DirtyInspectionResult> {
  const versionInfo = await readInspectionGitVersion();
  if (!versionInfo.supported) {
    return {
      safeToRemove: false,
      reason: "git_version_unsupported",
      untrackedFiles: [],
      modifiedFiles: [],
      unpushedCommitCount: 0,
      submoduleDirty: false,
      configSha256Before: null,
      configSha256After: null,
      gitVersion: versionInfo.raw,
    };
  }

  const verifiedGitdir = verifyInspectionWorktreeGitdir(worktreePath, mirrorRepoPath);
  if (!verifiedGitdir.ok) {
    return {
      safeToRemove: false,
      reason: "gitdir_tampered",
      untrackedFiles: [],
      modifiedFiles: [],
      unpushedCommitCount: 0,
      submoduleDirty: false,
      configSha256Before: null,
      configSha256After: null,
      gitVersion: versionInfo.raw,
    };
  }

  const configPaths = [
    verifiedGitdir.mirrorConfigPath,
    join(verifiedGitdir.worktreeGitDir, "config"),
    join(verifiedGitdir.worktreeGitDir, "config.worktree"),
  ];
  const configSha256Before = hashInspectionGitConfigs(configPaths);
  if (!configSha256Before) {
    return {
      safeToRemove: false,
      reason: "config_unreadable",
      untrackedFiles: [],
      modifiedFiles: [],
      unpushedCommitCount: 0,
      submoduleDirty: false,
      configSha256Before: null,
      configSha256After: null,
      gitVersion: versionInfo.raw,
    };
  }

  const gitPrefix = [
    `--git-dir=${verifiedGitdir.worktreeGitDir}`,
    `--work-tree=${canonicalizePathIfExists(worktreePath)}`,
  ];
  const statusRes = await execInspectionGit([
    ...gitPrefix,
    "status",
    "--porcelain=v1",
    "--untracked-files=all",
    "--ignore-submodules=dirty",
  ]);
  const subStatusRes = await execInspectionGit(
    [...gitPrefix, "submodule", "status", "--recursive"],
    {
      allowNonZeroExit: true,
    },
  );

  const untrackedFiles: string[] = [];
  const modifiedFiles: string[] = [];
  for (const rawLine of statusRes.stdout.split(/\r?\n/)) {
    if (rawLine.length < 4) continue;
    const xy = rawLine.slice(0, 2);
    const filePath = rawLine.slice(3).trim();
    if (xy === "??") {
      untrackedFiles.push(filePath);
    } else {
      modifiedFiles.push(filePath);
    }
  }

  const submoduleDirty =
    subStatusRes.exitCode === 0 &&
    subStatusRes.stdout
      .split(/\r?\n/)
      .some((line) => line.startsWith("+") || line.startsWith("-") || line.startsWith("U"));

  const safeBase = GitCommitShaSchema.parse(expectedBaseCommitSha);
  const headRes = await execInspectionGit([...gitPrefix, "rev-parse", "HEAD"], {
    allowNonZeroExit: true,
  });
  const aheadRes = await execInspectionGit(
    [...gitPrefix, "rev-list", "--count", `${safeBase}..HEAD`],
    {
      allowNonZeroExit: true,
    },
  );
  let unpushedCommitCount = 0;
  let commitHistoryDiverged = false;
  if (headRes.exitCode !== 0 || aheadRes.exitCode !== 0) {
    commitHistoryDiverged = true;
    unpushedCommitCount = 1;
  } else {
    const parsedCount = Number.parseInt(aheadRes.stdout.trim(), 10);
    const currentHead = headRes.stdout.trim();
    if (!Number.isInteger(parsedCount) || parsedCount > 0 || currentHead !== safeBase) {
      commitHistoryDiverged = true;
      unpushedCommitCount = Number.isInteger(parsedCount) && parsedCount > 0 ? parsedCount : 1;
    }
  }

  const recheckGitdir = verifyInspectionWorktreeGitdir(worktreePath, mirrorRepoPath);
  if (!recheckGitdir.ok || recheckGitdir.worktreeGitDir !== verifiedGitdir.worktreeGitDir) {
    return {
      safeToRemove: false,
      reason: "gitdir_tampered",
      untrackedFiles,
      modifiedFiles,
      unpushedCommitCount,
      submoduleDirty,
      configSha256Before,
      configSha256After: null,
      gitVersion: versionInfo.raw,
    };
  }

  const configSha256After = hashInspectionGitConfigs(configPaths);
  if (!configSha256After || configSha256Before !== configSha256After) {
    return {
      safeToRemove: false,
      reason: "config_mutated_mid_scan",
      untrackedFiles,
      modifiedFiles,
      unpushedCommitCount,
      submoduleDirty,
      configSha256Before,
      configSha256After,
      gitVersion: versionInfo.raw,
    };
  }

  if (submoduleDirty) {
    return {
      safeToRemove: false,
      reason: "dirty_submodules",
      untrackedFiles,
      modifiedFiles,
      unpushedCommitCount,
      submoduleDirty,
      configSha256Before,
      configSha256After,
      gitVersion: versionInfo.raw,
    };
  }

  if (untrackedFiles.length > 0 || modifiedFiles.length > 0) {
    return {
      safeToRemove: false,
      reason: "untracked_or_modified_files",
      untrackedFiles,
      modifiedFiles,
      unpushedCommitCount,
      submoduleDirty,
      configSha256Before,
      configSha256After,
      gitVersion: versionInfo.raw,
    };
  }

  if (commitHistoryDiverged || unpushedCommitCount > 0) {
    return {
      safeToRemove: false,
      reason: "unpushed_commits",
      untrackedFiles,
      modifiedFiles,
      unpushedCommitCount,
      submoduleDirty,
      configSha256Before,
      configSha256After,
      gitVersion: versionInfo.raw,
    };
  }

  return {
    safeToRemove: true,
    reason: "clean",
    untrackedFiles,
    modifiedFiles,
    unpushedCommitCount,
    submoduleDirty,
    configSha256Before,
    configSha256After,
    gitVersion: versionInfo.raw,
  };
}

function extractInspectionConflictPath(line: string): string | null {
  const modifyDelete =
    /^CONFLICT\s*\((?:modify\/delete|rename\/delete)\):\s+(.+?)\s+(?:deleted|modified)\s+in\s+/i.exec(
      line,
    );
  if (modifyDelete?.[1]) return modifyDelete[1].trim();
  const mergeConflictIn = /^CONFLICT\s*\([^)]*\):\s+.*?\bin\s+([^\s].*)$/i.exec(line);
  return mergeConflictIn?.[1] ? mergeConflictIn[1].trim() : null;
}

function parseInspectionDiffPreview(
  diffText: string,
  conflictingSet: ReadonlySet<string>,
): {
  readonly files: ConflictPreviewFile[];
  readonly hunks: WalkthroughDiffHunk[];
  readonly truncatedFiles: boolean;
  readonly truncatedHunks: boolean;
} {
  const files: ConflictPreviewFile[] = [];
  const hunks: WalkthroughDiffHunk[] = [];
  let truncatedFiles = false;
  let truncatedHunks = false;
  let currentFile: string | null = null;
  let currentStatus: ConflictPreviewFile["status"] = "modified";
  let fileAdditions = 0;
  let fileDeletions = 0;
  let hunkHeader: string | null = null;
  let hunkLines: string[] = [];
  let hunkAdditions = 0;
  let hunkDeletions = 0;

  const flushHunk = (): void => {
    if (!currentFile || !hunkHeader) return;
    if (hunks.length >= MAX_CONFLICT_PREVIEW_HUNKS) {
      truncatedHunks = true;
    } else {
      const hunkId = createHash("sha256")
        .update(`${currentFile}\0${hunkHeader}\0${hunks.length}`)
        .digest("hex")
        .slice(0, 16);
      hunks.push({
        hunkId,
        filePath: currentFile,
        header: hunkHeader.slice(0, 256),
        additions: hunkAdditions,
        deletions: hunkDeletions,
        snippet: hunkLines.join("\n").slice(0, INSPECTION_MAX_HUNK_CHARS),
      });
    }
    hunkHeader = null;
    hunkLines = [];
    hunkAdditions = 0;
    hunkDeletions = 0;
  };

  const flushFile = (): void => {
    flushHunk();
    if (!currentFile) return;
    if (files.length >= MAX_CONFLICT_PREVIEW_FILES) {
      truncatedFiles = true;
    } else {
      const status = conflictingSet.has(currentFile) ? "conflicted" : currentStatus;
      files.push({
        filePath: currentFile,
        status,
        additions: fileAdditions,
        deletions: fileDeletions,
        summary: `${status} (${fileAdditions}+ / ${fileDeletions}-)`,
      });
    }
    currentFile = null;
    currentStatus = "modified";
    fileAdditions = 0;
    fileDeletions = 0;
  };

  for (const line of diffText.split(/\r?\n/)) {
    if (line.startsWith("diff --git ")) {
      flushFile();
      const match = /^diff --git a\/(.+) b\/(.+)$/.exec(line);
      currentFile = match?.[2] ?? match?.[1] ?? "unknown";
      currentStatus = "modified";
      continue;
    }
    if (line.startsWith("new file mode ")) {
      currentStatus = "added";
      continue;
    }
    if (line.startsWith("deleted file mode ")) {
      currentStatus = "deleted";
      continue;
    }
    if (line.startsWith("@@ ")) {
      flushHunk();
      hunkHeader = line;
      hunkLines = [line];
      continue;
    }
    if (hunkHeader !== null) {
      hunkLines.push(line);
      if (line.startsWith("+") && !line.startsWith("+++")) {
        fileAdditions += 1;
        hunkAdditions += 1;
      } else if (line.startsWith("-") && !line.startsWith("---")) {
        fileDeletions += 1;
        hunkDeletions += 1;
      }
    }
  }
  flushFile();

  for (const conflictPath of conflictingSet) {
    if (!files.some((f) => f.filePath === conflictPath)) {
      if (files.length >= MAX_CONFLICT_PREVIEW_FILES) {
        truncatedFiles = true;
      } else {
        files.push({
          filePath: conflictPath,
          status: "conflicted",
          additions: 0,
          deletions: 0,
          summary: "conflicted (0+ / 0-)",
        });
      }
    }
  }

  return { files, hunks, truncatedFiles, truncatedHunks };
}

type InspectionGitExecutor = typeof execInspectionGit;

function cleanupResidualInspectionWorktree(
  safeMirror: string,
  safeCheckout: string,
  worktreeGitDir: string | null,
): void {
  if (existsSync(safeCheckout)) {
    rmSync(safeCheckout, { recursive: true, force: true });
  }
  if (worktreeGitDir !== null) {
    const mirrorWorktreesDir = join(canonicalizePathIfExists(safeMirror), "worktrees");
    if (isStrictDescendantPath(mirrorWorktreesDir, worktreeGitDir) && existsSync(worktreeGitDir)) {
      rmSync(worktreeGitDir, { recursive: true, force: true });
    }
  }
}

export function createLocalInspectionWorktreeRunner(opts?: {
  readonly forbiddenCodingRepoRoots?: readonly string[];
  readonly execGit?: InspectionGitExecutor;
}): InspectionWorktreeRunnerPort {
  const baseForbidden = opts?.forbiddenCodingRepoRoots ?? [];
  const runGit = opts?.execGit ?? execInspectionGit;

  return {
    async createLockedCheckout(params) {
      const safeBotId = SafeIdentifierSchema.parse(params.botId);
      const safeRepoSlug = SafeIdentifierSchema.parse(params.repoIdSlug);
      const safeSlug = WorktreeSlugSchema.parse(params.slug);
      const safeCommit = GitCommitShaSchema.parse(params.commitSha);
      const forbiddenRoots = [params.sourceRepoDir, ...baseForbidden];

      const reposRoot = join(
        canonicalizePathIfExists(params.deskHome),
        "bots",
        safeBotId,
        "inspection-repos",
      );
      mkdirSync(reposRoot, { recursive: true });
      const mirrorRepoPath = assertInsideDeskPrivateWorktreeRoot(
        params.deskHome,
        safeBotId,
        "repos",
        join(reposRoot, `${safeRepoSlug}.git`),
      );
      assertNotForbiddenCodingPath(mirrorRepoPath, forbiddenRoots);
      if (!existsSync(join(mirrorRepoPath, "HEAD"))) {
        await execInspectionGit(["init", "--bare", mirrorRepoPath]);
      }

      const revListBuf = await execInspectionGitBuffer([
        "-C",
        params.sourceRepoDir,
        "rev-list",
        "--objects",
        safeCommit,
      ]);
      const packBuf = await execInspectionGitBuffer(
        ["-C", params.sourceRepoDir, "pack-objects", "--stdout", "-q"],
        { input: revListBuf },
      );
      await execInspectionGit(["-C", mirrorRepoPath, "unpack-objects", "-q"], {
        input: packBuf,
      });
      await execInspectionGit([
        "-C",
        mirrorRepoPath,
        "update-ref",
        `refs/p45/pinned/${safeCommit}`,
        safeCommit,
      ]);

      const checkoutsRoot = join(
        canonicalizePathIfExists(params.deskHome),
        "bots",
        safeBotId,
        "inspection-checkouts",
      );
      mkdirSync(checkoutsRoot, { recursive: true });
      const checkoutPath = assertInsideDeskPrivateWorktreeRoot(
        params.deskHome,
        safeBotId,
        "checkouts",
        join(checkoutsRoot, safeSlug),
      );
      assertNotForbiddenCodingPath(checkoutPath, forbiddenRoots);
      if (existsSync(checkoutPath)) {
        throw new Error(`Inspection checkout path "${checkoutPath}" already exists`);
      }

      await execInspectionGit([
        "-C",
        mirrorRepoPath,
        "worktree",
        "add",
        "--lock",
        "--reason",
        params.lockReason,
        "--detach",
        checkoutPath,
        safeCommit,
      ]);

      return { mirrorRepoPath, checkoutPath };
    },

    async removeLockedCheckout(params) {
      const safeBotId = SafeIdentifierSchema.parse(params.botId);
      const safeMirror = assertInsideDeskPrivateWorktreeRoot(
        params.deskHome,
        safeBotId,
        "repos",
        params.mirrorRepoPath,
      );
      const safeCheckout = assertInsideDeskPrivateWorktreeRoot(
        params.deskHome,
        safeBotId,
        "checkouts",
        params.checkoutPath,
      );
      assertNotForbiddenCodingPath(safeMirror, baseForbidden);
      assertNotForbiddenCodingPath(safeCheckout, baseForbidden);

      const inspection = await inspectLocalWorktreeDirtyState(
        safeCheckout,
        safeMirror,
        params.expectedBaseCommitSha,
      );
      if (!inspection.safeToRemove) {
        return { removed: false, inspection };
      }

      const verifiedGitdir = verifyInspectionWorktreeGitdir(safeCheckout, safeMirror);
      const worktreeGitDir = verifiedGitdir.ok
        ? verifiedGitdir.worktreeGitDir
        : isInspectionDotGitMissing(safeCheckout)
          ? findVerifiedInspectionWorktreeGitdirByPath(safeCheckout, safeMirror)
          : null;

      await runGit(["-C", safeMirror, "worktree", "unlock", safeCheckout], {
        allowNonZeroExit: true,
      });
      const removeRes = await runGit(["-C", safeMirror, "worktree", "remove", safeCheckout], {
        allowNonZeroExit: true,
      });

      if (removeRes.exitCode !== 0 && existsSync(safeCheckout)) {
        if (isInspectionDotGitMissing(safeCheckout)) {
          if (worktreeGitDir === null) {
            throw new Error(
              `E_GIT_EXEC_FAILED: refusing to force-delete unverified residual worktree "${safeCheckout}" (exit ${removeRes.exitCode}): ${removeRes.stderr.trim()}`,
            );
          }
          const residualStatus = await runGit(
            [
              `--git-dir=${worktreeGitDir}`,
              `--work-tree=${canonicalizePathIfExists(safeCheckout)}`,
              "status",
              "--porcelain=v1",
              "--untracked-files=all",
            ],
            { allowNonZeroExit: true },
          );
          const hasDirtyOrUntracked =
            residualStatus.exitCode !== 0 ||
            residualStatus.stdout
              .split(/\r?\n/)
              .some((line) => line.length >= 2 && line.slice(0, 2) !== " D");
          if (hasDirtyOrUntracked) {
            throw new Error(
              `E_GIT_EXEC_FAILED: refusing to force-delete dirty residual worktree "${safeCheckout}" (exit ${removeRes.exitCode}): ${removeRes.stderr.trim()}`,
            );
          }
        } else {
          const recheck = await inspectLocalWorktreeDirtyState(
            safeCheckout,
            safeMirror,
            params.expectedBaseCommitSha,
          );
          if (!recheck.safeToRemove) {
            throw new Error(
              `E_GIT_EXEC_FAILED: refusing to force-delete dirty residual worktree "${safeCheckout}" (${recheck.reason}, exit ${removeRes.exitCode}): ${removeRes.stderr.trim()}`,
            );
          }
        }
      }

      cleanupResidualInspectionWorktree(safeMirror, safeCheckout, worktreeGitDir);

      const checkoutRemains = existsSync(safeCheckout);
      const metadataRemains = worktreeGitDir !== null && existsSync(worktreeGitDir);
      if (checkoutRemains || metadataRemains) {
        throw new Error(
          `E_GIT_EXEC_FAILED: failed to clean target worktree "${safeCheckout}" (exit ${removeRes.exitCode}): ${removeRes.stderr.trim()}`,
        );
      }
      return { removed: true, inspection };
    },

    async previewMergeConflicts(params): Promise<ConflictPreviewResult> {
      const baseCommitSha = GitCommitShaSchema.parse(params.baseCommitSha);
      const headCommitSha = GitCommitShaSchema.parse(params.headCommitSha);
      assertNotForbiddenCodingPath(params.mirrorRepoPath, baseForbidden);

      const mergeRes = await execInspectionGit(
        [
          "-C",
          params.mirrorRepoPath,
          "merge-tree",
          "--write-tree",
          "--messages",
          baseCommitSha,
          headCommitSha,
        ],
        { allowNonZeroExit: true },
      );
      if (mergeRes.exitCode !== 0 && mergeRes.exitCode !== 1) {
        throw new Error(
          `E_GIT_EXEC_FAILED: merge-tree exited ${mergeRes.exitCode}: ${mergeRes.stderr.trim()}`,
        );
      }
      const lines = mergeRes.stdout.split(/\r?\n/);
      const firstLine = (lines[0] ?? "").trim();
      const treeSha = /^[0-9a-f]{40}$/.test(firstLine) ? firstLine : null;
      const conflictSet = new Set<string>();
      for (let i = 1; i < lines.length; i += 1) {
        const line = lines[i] ?? "";
        const stageMatch = /^\d{6}\s+[0-9a-f]{40}\s+[123]\t(.+)$/.exec(line);
        if (stageMatch?.[1]) {
          conflictSet.add(stageMatch[1].trim());
          continue;
        }
        const msgPath = extractInspectionConflictPath(line);
        if (msgPath) conflictSet.add(msgPath);
      }
      const sortedConflicts = Array.from(conflictSet).sort((a, b) => a.localeCompare(b));

      const diffRes = await execInspectionGit([
        "-C",
        params.mirrorRepoPath,
        "diff",
        "--unified=3",
        "--no-ext-diff",
        "--no-textconv",
        `${baseCommitSha}...${headCommitSha}`,
      ]);
      const preview = parseInspectionDiffPreview(diffRes.stdout, conflictSet);

      return ConflictPreviewResultSchema.parse({
        baseCommitSha,
        headCommitSha,
        hasConflicts: mergeRes.exitCode === 1 || sortedConflicts.length > 0,
        treeSha,
        conflictingPaths: sortedConflicts.slice(0, MAX_CONFLICT_PREVIEW_FILES),
        files: preview.files,
        hunks: preview.hunks,
        truncatedFiles:
          preview.truncatedFiles || sortedConflicts.length > MAX_CONFLICT_PREVIEW_FILES,
        truncatedHunks: preview.truncatedHunks,
      });
    },
  };
}

export interface BotPlatformMcpEndpointInput {
  readonly serverId: string;
  readonly url: string;
  readonly headers?: Readonly<Record<string, string>>;
  readonly protocolVersion?: McpProtocolVersion;
  readonly sessionId?: string;
  readonly capabilities?: McpServerDiscoverCapabilities;
  readonly connectorOrigin?: string;
}

export interface BotPlatformWiring {
  readonly ports: ReturnType<typeof createP45PortAdapters>;
  readonly jail: JailSpawnPort;
  readonly workflowRunner: WorkflowRunner;
  readonly resolveWorkflowDefinition: (workflowId: string) => WorkflowDefinition | null;
  readonly handoffConsumer: WorkflowHandoffConsumer;
  readonly arbiter: InputArbiter;
  readonly takeover: TakeoverController;
  readonly credentialBroker: CredentialBroker;
  readonly ticketStore: ActionTicketStore;
  readonly afBridge: ReturnType<typeof createRealAfControlBridgeAdapter> | null;
  readonly delegationManager: AfDelegationManager | null;
  readonly worktreeStore: WorktreeStore;
  readonly worktreeRunner: InspectionWorktreeRunnerPort;
  readonly worktreeManager: BotWorktreeManager;
  readonly followUpRouter: FollowUpRouter;
  readonly extensionHost: ExtensionHost;
  readonly shimRegistry: ShimRegistry;
  readonly outboundMcpClient: OutboundMcpClient;
  readonly mcpTasksRuntime: McpTasksRuntime;
  readonly skillStaging: SkillStagingService;
  readonly fileBridge: McpFileBridge;
  readonly triggerPipeline: TriggerPipeline;
  readonly subscriptions: SubscriptionManager;
  readonly mediaSlotLedger: MediaSlotLedger;
  readonly mediaRegistry: MediaAdapterRegistry;
  readonly mediaJobPoller?: MediaJobPollerPort;
  readonly connectorVault: ConnectorSecretVault;
  readonly nativeSkillServerIds: ReadonlySet<string>;
  readonly mcpExtensionDispatcher: McpExtensionMethodHandler;
  readonly promoteAndActivateStagedSkill: (input: {
    readonly stagingId: string;
    readonly approvalId: string;
    readonly runId: string;
    readonly skillId: string;
    readonly gitCommit: string;
    readonly policyEpoch: number;
  }) =>
    | {
        readonly ok: true;
        readonly skillId: string;
        readonly treeSha256: string;
        readonly isDynamic: boolean;
        readonly activated: boolean;
      }
    | { readonly ok: false; readonly code: string };
  readonly setTriggerRunQueuedHandler: (handler: (runId: string) => void | Promise<void>) => void;
  readonly registerMcpEndpoint: (
    serverId: string,
    endpoint: Omit<BotPlatformMcpEndpointInput, "serverId">,
  ) => void;
  readonly discoverAndRegisterMcpEndpoint: (
    serverId: string,
    endpoint: Omit<BotPlatformMcpEndpointInput, "serverId">,
  ) => Promise<McpServerDiscoverCapabilities>;
  readonly discoverBotConnectionMcpEndpoints: (opts?: {
    readonly botId?: string;
    readonly log?: (message: string) => void;
  }) => Promise<
    ReadonlyArray<{
      readonly serverId: string;
      readonly url: string;
      readonly ok: boolean;
      readonly error?: string;
    }>
  >;
  readonly createOpaqueFillAdapter: typeof createRealVaultOpaqueFillAdapter;
  readonly scanWorkspaceNestedRepos: (params: {
    readonly workspaceRoot: string;
    readonly forbiddenCodingRoots?: readonly string[];
    readonly maxDepth?: number;
  }) => Promise<RunnerCommandResult<"botWorkspace.scanNestedRepos">>;
}

export function createBotPlatformWiring(opts: {
  readonly db: DatabaseSync;
  readonly homeDir: string;
  readonly runners: RunnerRouter;
  readonly settings?: () => Settings;
  readonly secrets?: SecretStore;
  readonly mediaRegistry?: MediaAdapterRegistry;
  readonly mediaSsrfOptions?: SsrfPolicyOptions;
  readonly mediaTransport?: PinnedHttpTransport;
  readonly resolveRouteContext?: (repoId: string) => ResolveRouteContext | undefined;
  readonly afInvoker?: AfCommandBridge;
  readonly resolveRepoPath?: (repoId: string) => string;
  readonly resolveExistingRepoPath?: (repoId: string) => string;
  readonly worktreeRunner?: InspectionWorktreeRunnerPort;
  readonly forbiddenCodingRepoRoots?: readonly string[];
  readonly ptyRegistry?: PtySessionRegistryPort;
  readonly extensionsDir?: string;
  readonly classBEnabled?: boolean;
  readonly extensionEnv?: Readonly<Record<string, string | undefined>>;
  readonly extensionHost?: ExtensionHost;
  readonly mcpClient?: OutboundMcpClient;
  readonly mcpServers?: readonly BotPlatformMcpEndpointInput[];
  readonly onTriggerRunQueued?: (runId: string) => void | Promise<void>;
  readonly onExtensionLog?: (record: McpLogRedactedRecord) => void;
  readonly getLimitedProviders?: () => Record<string, string>;
  readonly getReadyProviders?: () => string[];
}): BotPlatformWiring {
  const ports = createP45PortAdapters({ db: opts.db, homeDir: opts.homeDir });
  const connectorVault = new ConnectorSecretVault({
    homeDir: opts.homeDir,
    secretStore: opts.secrets,
  });
  const jail = createProcessJailSpawnPort({ vault: ports.vault, homeDir: opts.homeDir });
  const workflowRunner = createProductionWorkflowRunner({
    db: opts.db,
    homeDir: opts.homeDir,
    policy: ports.policy,
    jail,
    vault: ports.vault,
  });
  const resolveWorkflowDefinition = createWorkflowDefinitionResolver({
    db: opts.db,
    homeDir: opts.homeDir,
  });
  const handoffConsumer = createWorkflowHandoffConsumer({
    db: opts.db,
    workflowRunner,
    resolveWorkflowDefinition,
    estop: ports.estop,
  });
  const arbiter = new InputArbiter();
  const takeover = new TakeoverController({ arbiter });
  const persistedEstop = new SqliteEstopStore(opts.db);
  const credentialBroker = new CredentialBroker({ persistedEstop });
  const ticketStore = new ActionTicketStore({
    signingKey: randomBytes(32),
    db: opts.db,
  });
  const afBridge =
    opts.afInvoker && opts.resolveRepoPath
      ? createRealAfControlBridgeAdapter({
          invoker: opts.afInvoker,
          resolveRepoPath: opts.resolveRepoPath,
          ...(opts.resolveExistingRepoPath
            ? { resolveExistingRepoPath: opts.resolveExistingRepoPath }
            : {}),
          resolveRouteContext:
            opts.resolveRouteContext ??
            (opts.settings
              ? (repoId) => {
                  const providers = opts.runners.home().providers();
                  if (providers.length === 0) return undefined;
                  const limited = opts.getLimitedProviders?.();
                  const ready = opts.getReadyProviders?.();
                  return {
                    provenance: "bot",
                    projectId: repoId,
                    settings: opts.settings?.().providers,
                    providers,
                    ...(limited ? { limited } : {}),
                    ...(ready ? { ready } : {}),
                  };
                }
              : undefined),
          resolveRunRepoId: (afRunId) => {
            const row = opts.db
              .prepare("SELECT repo_id FROM af_delegations WHERE af_run_id = ? LIMIT 1")
              .get(afRunId) as { repo_id?: string } | undefined;
            return typeof row?.repo_id === "string" ? row.repo_id : undefined;
          },
        })
      : null;
  const delegationStore = afBridge ? new SqliteAfDelegationStore(opts.db) : null;
  const delegationManager =
    afBridge && delegationStore
      ? new AfDelegationManager({
          controlBridge: afBridge.controlBridge,
          tamperGate: afBridge.tamperGate,
          store: delegationStore,
          persistedEstop,
          verifyOwnerApproval: (input) => {
            if (ports.estop.isEstopped()) return false;
            if (hasSqliteTable(opts.db, "bot_approvals")) {
              const row = opts.db
                .prepare(
                  "SELECT run_id, action_id, action_class, payload_sha256, policy_epoch FROM bot_approvals WHERE approval_id = ?",
                )
                .get(input.approvalId) as
                | {
                    readonly run_id?: string;
                    readonly action_id?: string | null;
                    readonly action_class?: string;
                    readonly payload_sha256?: string;
                    readonly policy_epoch?: number;
                  }
                | undefined;
              if (row) {
                if (row.action_class !== "af_delegate") return false;
                if (!row.run_id || row.run_id !== input.runId) return false;
                const storedActionId =
                  typeof row.action_id === "string" ? row.action_id.trim() : "";
                if (storedActionId.length > 0 && storedActionId !== input.stepId) return false;
                const botRow = opts.db
                  .prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?")
                  .get(input.botId) as { readonly policy_epoch?: number } | undefined;
                if (typeof botRow?.policy_epoch !== "number") return false;
                const res = consumeApprovalRecord(opts.db, {
                  approvalId: input.approvalId,
                  botId: input.botId,
                  runId: input.runId,
                  actionId: input.stepId,
                  actionClass: "af_delegate",
                  payloadSha256: input.taskSha256,
                  policyEpoch: botRow.policy_epoch,
                  nowMs: Date.now(),
                });
                return res.consumed;
              }
            }
            return delegationStore.consumeApprovalGrant({
              approvalId: input.approvalId,
              botId: input.botId,
              runId: input.runId,
              stepId: input.stepId,
              repoId: input.repoId,
              taskSha256: input.taskSha256,
              now: Date.now(),
              requireRunStepBinding: true,
            });
          },
        })
      : null;
  const worktreeStore = new WorktreeStore(opts.db);
  const worktreeRunner =
    opts.worktreeRunner ??
    createLocalInspectionWorktreeRunner({
      forbiddenCodingRepoRoots: opts.forbiddenCodingRepoRoots,
    });
  const worktreeManager = new BotWorktreeManager({
    deskHome: opts.homeDir,
    store: worktreeStore,
    runner: worktreeRunner,
  });
  const followUpRouter = new FollowUpRouter({
    store: worktreeStore,
    controlBridge: {
      async readRunStatus(afRunId: string): Promise<ControlBridgeRunStatus> {
        if (!afBridge) {
          return { afRunId, state: "unknown", terminal: false };
        }
        const fresh = await afBridge.controlBridge.readRunStatus(afRunId);
        const mappedState: ControlBridgeRunStatus["state"] =
          fresh.state === "done"
            ? "done"
            : fresh.state === "failed"
              ? "failed"
              : fresh.state === "cancelled"
                ? "aborted"
                : fresh.state === "needs_you"
                  ? "waiting"
                  : "running";
        return {
          afRunId: fresh.afRunId,
          state: mappedState,
          terminal: mappedState === "done" || mappedState === "failed" || mappedState === "aborted",
          runDoneEventSha256: fresh.runDoneEventSha256,
          headCommitSha: fresh.headCommitSha,
        };
      },
    },
    approvalConsume: {
      async consumeFollowUpApproval(params): Promise<boolean> {
        if (ports.estop.isEstopped()) return false;
        const wt = worktreeStore.getWorktree(params.worktreeId);
        if (!wt || wt.botId !== params.botId || wt.repoId !== params.repoId) {
          return false;
        }
        if (!hasSqliteTable(opts.db, "bots") || !hasSqliteTable(opts.db, "bot_approvals")) {
          return false;
        }
        const botRow = opts.db
          .prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?")
          .get(params.botId) as { readonly policy_epoch?: number } | undefined;
        if (typeof botRow?.policy_epoch !== "number") {
          return false;
        }
        const res = consumeApprovalRecord(opts.db, {
          approvalId: params.approvalId,
          botId: params.botId,
          runId: wt.runId,
          actionClass: "af_delegate",
          payloadSha256: params.briefSha256,
          policyEpoch: botRow.policy_epoch,
          nowMs: Date.now(),
        });
        return res.consumed;
      },
    },
    delegationSubmit: {
      async submitNewRun(params): Promise<{ afRunId: string }> {
        if (ports.estop.isEstopped()) {
          throw new Error("E_ESTOP_ACTIVE");
        }
        if (!afBridge) {
          throw new Error("E_AF_CONTROL_BRIDGE_UNAVAILABLE");
        }
        const stepId = `fu_${params.requestId.replace(/[^A-Za-z0-9_-]/g, "").slice(0, 32)}`;
        const taskSha256 = createHash("sha256")
          .update(JSON.stringify([params.repoId, params.rawTask, params.rawAcceptance]), "utf8")
          .digest("hex");
        return afBridge.controlBridge.submitRun({
          requestId: params.requestId,
          repoId: params.repoId,
          task: params.rawTask,
          acceptance: params.rawAcceptance,
          taskSha256,
          stepId,
        });
      },
    },
    ptyRegistry: opts.ptyRegistry,
  });

  const mcpServerEndpoints = new Map<
    string,
    { readonly url: string; readonly headers?: Readonly<Record<string, string>> }
  >();
  const mcpConnectorOrigins = new Map<string, string>();
  const mcpNativeSkillServerIds = new Set<string>();
  const outboundMcpClient =
    opts.mcpClient ??
    new OutboundMcpClient(
      new HttpMcpTransport({
        resolveEndpoint: (serverId) => {
          const target = mcpServerEndpoints.get(serverId);
          if (!target) {
            throw new Error(`Unknown MCP server endpoint: ${serverId}`);
          }
          return target;
        },
      }),
    );
  const registerMcpEndpoint = (
    serverId: string,
    endpoint: Omit<BotPlatformMcpEndpointInput, "serverId">,
  ): void => {
    mcpServerEndpoints.set(serverId, {
      url: endpoint.url,
      ...(endpoint.headers ? { headers: endpoint.headers } : {}),
    });
    const connectorOrigin =
      endpoint.connectorOrigin ??
      (URL.canParse(endpoint.url) ? new URL(endpoint.url).origin : undefined);
    if (connectorOrigin) {
      mcpConnectorOrigins.set(serverId, connectorOrigin);
    }
    const rawCaps = endpoint.capabilities as
      | {
          readonly protocolVersion?: unknown;
          readonly resources?: Readonly<Record<string, unknown>>;
          readonly tools?: Readonly<Record<string, unknown>>;
          readonly tasks?: Readonly<Record<string, unknown>>;
          readonly skills?: Readonly<Record<string, unknown>>;
          readonly files?: Readonly<Record<string, unknown>>;
          readonly extensions?: Readonly<Record<string, unknown>>;
          readonly experimental?: Readonly<Record<string, unknown>>;
        }
      | undefined;
    const isDeskLoopback = serverId === "desk";
    const normalizedExtensions =
      rawCaps?.extensions && isDeskLoopback
        ? Object.fromEntries(
            Object.entries(rawCaps.extensions).filter(
              ([cap]) => !extensionHostRef?.getExtension(cap as never),
            ),
          )
        : rawCaps?.extensions;
    const effectiveCapabilities = rawCaps
      ? {
          ...rawCaps,
          ...(normalizedExtensions !== undefined ? { extensions: normalizedExtensions } : {}),
        }
      : undefined;
    if (
      !isDeskLoopback &&
      (isExtensionNegotiatedValue(effectiveCapabilities?.skills) ||
        isExtensionNegotiatedValue(
          effectiveCapabilities?.extensions?.["io.modelcontextprotocol/skills"],
        ) ||
        isExtensionNegotiatedValue(
          effectiveCapabilities?.experimental?.["io.modelcontextprotocol/skills"],
        ))
    ) {
      mcpNativeSkillServerIds.add(serverId);
    } else {
      mcpNativeSkillServerIds.delete(serverId);
    }
    const serverConfig = {
      serverId,
      protocolVersion: endpoint.protocolVersion ?? ("2026-07-28" as McpProtocolVersion),
      ...(endpoint.sessionId ? { sessionId: endpoint.sessionId } : {}),
      ...(effectiveCapabilities ? { capabilities: effectiveCapabilities } : {}),
      url: endpoint.url,
      ...(endpoint.headers ? { headers: endpoint.headers } : {}),
    };
    outboundMcpClient.registerServer(
      serverConfig as Parameters<OutboundMcpClient["registerServer"]>[0],
    );
  };
  const discoverAndRegisterMcpEndpoint = async (
    serverId: string,
    endpoint: Omit<BotPlatformMcpEndpointInput, "serverId">,
  ): Promise<McpServerDiscoverCapabilities> => {
    registerMcpEndpoint(serverId, endpoint);
    const discovered = await outboundMcpClient.discover(serverId);
    registerMcpEndpoint(serverId, {
      ...endpoint,
      protocolVersion: discovered.protocolVersion ?? endpoint.protocolVersion,
      capabilities: discovered,
    });
    return discovered;
  };
  const extractMcpConnectorEndpoint = async (row: {
    readonly connector_id: string;
    readonly vault_ref: string | null;
  }): Promise<BotPlatformMcpEndpointInput | null> => {
    const connectorId = row.connector_id.trim();
    if (!connectorId || connectorId === "desk") return null;
    if (row.vault_ref) {
      let parsed: Record<string, unknown> | null = null;
      if (isConnectorVaultRef(row.vault_ref)) {
        try {
          parsed = await connectorVault.getJson<Record<string, unknown>>(row.vault_ref);
        } catch (err) {
          console.warn(
            `Failed to unseal MCP connector vault payload for '${connectorId}': ${err instanceof Error ? err.message : String(err)}`,
          );
        }
      } else {
        const blob = ports.vault.get(row.vault_ref);
        if (blob) {
          try {
            parsed = JSON.parse(blob.bytes.toString("utf8")) as Record<string, unknown>;
          } catch (err) {
            console.warn(
              `Invalid MCP connector vault payload for '${connectorId}': ${err instanceof Error ? err.message : String(err)}`,
            );
          }
        }
      }
      if (parsed) {
        const rawUrl = typeof parsed.url === "string" ? parsed.url.trim() : "";
        if (/^https?:\/\//i.test(rawUrl)) {
          const rawHeaders = parsed.headers;
          const headers: Record<string, string> = {};
          if (rawHeaders && typeof rawHeaders === "object" && !Array.isArray(rawHeaders)) {
            for (const [k, v] of Object.entries(rawHeaders as Record<string, unknown>)) {
              if (typeof v === "string") headers[k] = v;
            }
          }
          const serverId =
            typeof parsed.serverId === "string" && parsed.serverId.trim().length > 0
              ? parsed.serverId.trim()
              : connectorId;
          return {
            serverId,
            url: rawUrl,
            ...(Object.keys(headers).length > 0 ? { headers } : {}),
            ...(typeof parsed.protocolVersion === "string"
              ? { protocolVersion: parsed.protocolVersion as McpProtocolVersion }
              : {}),
          };
        }
      }
    }
    const stripped = connectorId.startsWith("mcp:")
      ? connectorId.slice("mcp:".length).trim()
      : connectorId;
    if (/^https?:\/\//i.test(stripped)) {
      return {
        serverId: connectorId,
        url: stripped,
      };
    }
    return null;
  };
  const discoverBotConnectionMcpEndpoints = async (discoverOpts?: {
    readonly botId?: string;
    readonly log?: (message: string) => void;
    readonly timeoutMs?: number;
  }): Promise<
    ReadonlyArray<{
      readonly serverId: string;
      readonly url: string;
      readonly ok: boolean;
      readonly error?: string;
    }>
  > => {
    if (!hasSqliteTable(opts.db, "bot_connections")) {
      return [];
    }
    const rows = discoverOpts?.botId
      ? (opts.db
          .prepare("SELECT connector_id, vault_ref FROM bot_connections WHERE bot_id = ?")
          .all(discoverOpts.botId) as Array<{
          readonly connector_id: string;
          readonly vault_ref: string | null;
        }>)
      : (opts.db.prepare("SELECT connector_id, vault_ref FROM bot_connections").all() as Array<{
          readonly connector_id: string;
          readonly vault_ref: string | null;
        }>);
    const seen = new Set<string>();
    const endpoints: BotPlatformMcpEndpointInput[] = [];
    for (const row of rows) {
      const endpoint = await extractMcpConnectorEndpoint(row);
      if (!endpoint || seen.has(endpoint.serverId)) continue;
      seen.add(endpoint.serverId);
      endpoints.push(endpoint);
    }
    const timeoutMs = Math.max(100, discoverOpts?.timeoutMs ?? 5_000);
    const settled = await Promise.allSettled(
      endpoints.map(async (endpoint) => {
        let timer: ReturnType<typeof setTimeout> | undefined;
        try {
          await Promise.race([
            discoverAndRegisterMcpEndpoint(endpoint.serverId, endpoint),
            new Promise<never>((_, reject) => {
              timer = setTimeout(
                () => reject(new Error(`MCP discovery timed out after ${timeoutMs}ms`)),
                timeoutMs,
              );
              timer.unref?.();
            }),
          ]);
          return { serverId: endpoint.serverId, url: endpoint.url, ok: true as const };
        } finally {
          if (timer) clearTimeout(timer);
        }
      }),
    );
    return settled.map((outcome, index) => {
      const endpoint = endpoints[index] as BotPlatformMcpEndpointInput;
      if (outcome.status === "fulfilled") {
        return outcome.value;
      }
      const message =
        outcome.reason instanceof Error ? outcome.reason.message : String(outcome.reason);
      discoverOpts?.log?.(`mcp connector discovery failed for '${endpoint.serverId}': ${message}`);
      return {
        serverId: endpoint.serverId,
        url: endpoint.url,
        ok: false,
        error: message,
      };
    });
  };
  for (const srv of opts.mcpServers ?? []) {
    registerMcpEndpoint(srv.serverId, srv);
  }
  const shimRegistry = opts.extensionHost?.registry ?? new ShimRegistry();
  const skillStaging = new SkillStagingService({
    db: opts.db,
    mcpClient: outboundMcpClient,
    secretScanner: ports.secrets,
    skipSchemaInit: true,
  });
  const fileBridge = new McpFileBridge({
    db: opts.db,
    persistedEstop,
    vault: ports.vault,
    mcpClient: outboundMcpClient,
    resolveConnectorOrigin: (_botId, serverId) =>
      serverId ? mcpConnectorOrigins.get(serverId) : undefined,
    resolveAllowedDownloadRoots: (botId) => {
      const safeBotId = SafeIdentifierSchema.parse(botId);
      return [join(opts.homeDir, "bots", safeBotId), join(opts.homeDir, "workspaces", safeBotId)];
    },
    skipSchemaInit: true,
    onTrace: opts.onExtensionLog
      ? (entry) => {
          opts.onExtensionLog?.({
            capability: entry.capability,
            event: entry.event,
            ...(entry.bytes !== null ? { bytes: entry.bytes } : {}),
            ...(entry.status_class !== null ? { status_class: entry.status_class } : {}),
            ...(entry.code !== null ? { code: entry.code } : {}),
            ...(entry.target_ref !== null ? { target_ref: entry.target_ref } : {}),
          });
        }
      : undefined,
  });
  const triggerDedupStore = new SqliteTriggerDedupStore(opts.db);
  const occurrenceOutbox = new OccurrenceOutbox(opts.db);
  let onTriggerRunQueued = opts.onTriggerRunQueued;
  const triggerPipeline = new TriggerPipeline({
    store: triggerDedupStore,
    outbox: occurrenceOutbox,
    onRunQueued: async (runId) => {
      await onTriggerRunQueued?.(runId);
    },
  });
  const subscriptions = new SubscriptionManager(triggerPipeline);
  let extensionHostRef: ExtensionHost | null = opts.extensionHost ?? null;
  const mcpTasksRuntime = new McpTasksRuntime({
    db: opts.db,
    mcpClient: outboundMcpClient,
    skipSchemaInit: true,
    isShimAvailable: (shimId) => extensionHostRef?.isShimLoaded(shimId) ?? false,
  });
  const extensionHostOptions: ExtensionHostOptions & { readonly mcpClient?: OutboundMcpClient } = {
    extensionsDir: opts.extensionsDir,
    classBEnabled: opts.classBEnabled,
    env: opts.extensionEnv,
    registry: shimRegistry,
    mcpClient: outboundMcpClient,
    onLog: opts.onExtensionLog,
    ports: {
      taskLedger: {
        createTask: async (input) =>
          mcpTasksRuntime.startTaskFromToolResult({
            serverId: String(input.serverId ?? ""),
            botId: String(input.botId ?? ""),
            runId: String(input.runId ?? ""),
            stepId: String(input.stepId ?? ""),
            toolName: String(input.toolName ?? ""),
            routeMode: "shim",
            shimId: typeof input.shimId === "string" ? input.shimId : "mcp_tasks_polyfill",
            task: {
              protocolVersion: (input.protocolVersion === "2026-07-28"
                ? "2026-07-28"
                : "2025-11-25") as McpProtocolVersion,
              resultType: "task",
              taskId: String(input.taskId ?? ""),
              status: (typeof input.status === "string"
                ? input.status
                : "working") as McpTaskStatus,
              statusMessage: typeof input.statusMessage === "string" ? input.statusMessage : null,
              createdAt: typeof input.createdAt === "string" ? input.createdAt : null,
              lastUpdatedAt: typeof input.lastUpdatedAt === "string" ? input.lastUpdatedAt : null,
              ttlMs: typeof input.ttlMs === "number" ? input.ttlMs : null,
              pollIntervalMs:
                typeof input.pollIntervalMs === "number" ? input.pollIntervalMs : undefined,
              inputRequests: Array.isArray(input.inputRequests) ? input.inputRequests : undefined,
              isError: input.isError === true,
            },
          }),
        getTask: async (serverId, taskId) =>
          mcpTasksRuntime.store.getTask(String(serverId ?? ""), String(taskId ?? "")),
        updateTask: (async (
          serverId: unknown,
          taskId: unknown,
          inputResponses: unknown,
          requestMeta?: unknown,
        ) => {
          const serverIdStr = String(serverId ?? "");
          const taskIdStr = String(taskId ?? "");
          const responses =
            inputResponses && typeof inputResponses === "object"
              ? (inputResponses as Record<string, unknown>)
              : {};
          const extra =
            requestMeta && typeof requestMeta === "object"
              ? (requestMeta as Record<string, unknown>)
              : {};
          const existingTask = mcpTasksRuntime.store.getTask(serverIdStr, taskIdStr);
          const approvalId = typeof extra.approvalId === "string" ? extra.approvalId : undefined;
          const botId =
            typeof extra.botId === "string" ? extra.botId : (existingTask?.botId ?? undefined);
          const runId =
            typeof extra.runId === "string" ? extra.runId : (existingTask?.runId ?? undefined);
          const stepId =
            typeof extra.stepId === "string" ? extra.stepId : (existingTask?.stepId ?? undefined);
          const needsYouCardId =
            typeof extra.needsYouCardId === "string"
              ? extra.needsYouCardId
              : (existingTask?.needsYouCardId ?? undefined);
          const policyEpoch = typeof extra.policyEpoch === "number" ? extra.policyEpoch : undefined;
          const action = typeof extra.action === "string" ? extra.action : undefined;
          const actionClass =
            extra.actionClass === "bot_contact" || extra.actionClass === "write_external"
              ? extra.actionClass
              : undefined;
          return mcpTasksRuntime.updateTaskGated({
            serverId: serverIdStr,
            taskId: taskIdStr,
            inputResponses: responses,
            ...(approvalId !== undefined ? { approvalId } : {}),
            ...(botId !== undefined ? { botId } : {}),
            ...(runId !== undefined ? { runId } : {}),
            ...(stepId !== undefined ? { stepId } : {}),
            ...(needsYouCardId !== undefined ? { needsYouCardId } : {}),
            ...(policyEpoch !== undefined ? { policyEpoch } : {}),
            ...(action !== undefined ? { action } : {}),
            ...(actionClass !== undefined ? { actionClass } : {}),
          });
        }) as NonNullable<ExtensionHostOptions["ports"]>["taskLedger"] extends infer L
          ? L extends { updateTask: infer U }
            ? U
            : never
          : never,
        cancelTask: async (serverId, taskId) =>
          mcpTasksRuntime.cancelTask({
            serverId: typeof serverId === "string" && serverId.length > 0 ? serverId : undefined,
            taskId: String(taskId ?? ""),
          }),
      },
      skillGate: {
        listSkills: async (serverId: unknown) => {
          const id = String(serverId ?? "");
          if (!mcpNativeSkillServerIds.has(id)) {
            throw new Error("capability_unavailable");
          }
          return outboundMcpClient.skillsList(id);
        },
        listTools: async (serverId: unknown) => {
          const id = String(serverId ?? "");
          const caps = outboundMcpClient.getServerCapabilities(id) as
            | Readonly<Record<string, unknown>>
            | undefined;
          if (caps && Object.hasOwn(caps, "tools") && !isExtensionNegotiatedValue(caps.tools)) {
            throw new Error("capability_unavailable");
          }
          return outboundMcpClient.toolsList(id);
        },
        callTool: async (input: Record<string, unknown>) => {
          const id = String(input.serverId ?? "");
          const caps = outboundMcpClient.getServerCapabilities(id) as
            | Readonly<Record<string, unknown>>
            | undefined;
          if (caps && Object.hasOwn(caps, "tools") && !isExtensionNegotiatedValue(caps.tools)) {
            throw new Error("capability_unavailable");
          }
          return outboundMcpClient.callTool({
            serverId: id,
            toolName: String(input.toolName ?? ""),
            arguments:
              input.arguments &&
              typeof input.arguments === "object" &&
              !Array.isArray(input.arguments)
                ? (input.arguments as Readonly<Record<string, unknown>>)
                : {},
            ...(typeof input.requestState === "string" ? { requestState: input.requestState } : {}),
            ...(input.taskMeta && typeof input.taskMeta === "object"
              ? { taskMeta: input.taskMeta as Readonly<Record<string, unknown>> }
              : {}),
          });
        },
        listResources: async (serverId: unknown) => {
          const id = String(serverId ?? "");
          const caps = outboundMcpClient.getServerCapabilities(id) as
            | Readonly<Record<string, unknown>>
            | undefined;
          if (
            caps &&
            Object.hasOwn(caps, "resources") &&
            !isExtensionNegotiatedValue(caps.resources)
          ) {
            throw new Error("capability_unavailable");
          }
          return outboundMcpClient.resourcesList(id);
        },
        stageSkillManifest: async (input: Record<string, unknown>) => {
          const extraResourceUris = Array.isArray(input.extraResourceUris)
            ? input.extraResourceUris.filter((u): u is string => typeof u === "string")
            : undefined;
          return skillStaging.stageAndVerifyFromMcp({
            botId: String(input.botId ?? ""),
            serverId: String(input.serverId ?? ""),
            skillUri: String(input.skillUri ?? ""),
            ...(extraResourceUris ? { extraResourceUris } : {}),
            routeMode: input.routeMode === "native" ? "native" : "shim",
            shimId: typeof input.shimId === "string" ? input.shimId : null,
            runId: typeof input.runId === "string" ? input.runId : null,
            approvalId: typeof input.approvalId === "string" ? input.approvalId : null,
          });
        },
        readSkillResource: async (input: Record<string, unknown>) =>
          outboundMcpClient.resourcesRead({
            serverId: String(input.serverId ?? ""),
            uri: String(input.uri ?? ""),
          }),
      } as NonNullable<ExtensionHostOptions["ports"]>["skillGate"],
      fileBridge: {
        handleUpload: async (input) => {
          const payloadsRaw =
            input.payload && typeof input.payload === "object"
              ? (input.payload as Record<string, unknown>)
              : {};
          const payloadsByField: Record<string, Buffer> = {};
          for (const [key, value] of Object.entries(payloadsRaw)) {
            if (Buffer.isBuffer(value)) {
              payloadsByField[key] = value;
            } else if (typeof value === "string") {
              payloadsByField[key] = Buffer.from(value, "utf8");
            }
          }
          const serverIdStr = typeof input.serverId === "string" ? input.serverId : "";
          const registeredOrigin = serverIdStr ? mcpConnectorOrigins.get(serverIdStr) : undefined;
          const originalCall =
            typeof input.toolName === "string" && input.toolName.length > 0 && serverIdStr
              ? {
                  serverId: serverIdStr,
                  toolName: input.toolName,
                  arguments:
                    input.toolArguments &&
                    typeof input.toolArguments === "object" &&
                    !Array.isArray(input.toolArguments)
                      ? (input.toolArguments as Readonly<Record<string, unknown>>)
                      : {},
                  ...(input.taskMeta && typeof input.taskMeta === "object"
                    ? { taskMeta: input.taskMeta as Readonly<Record<string, unknown>> }
                    : {}),
                }
              : undefined;
          const res = await fileBridge.uploadRequiredFiles({
            botId: String(input.botId ?? ""),
            wire: input.uploadRequired as McpFileUploadRequiredWire,
            payloadsByField,
            ...(registeredOrigin ? { connectorOrigin: registeredOrigin } : {}),
            ...(originalCall ? { originalCall } : {}),
          });
          const totalBytes = res.uploaded.reduce((acc, item) => acc + item.bytes, 0);
          return {
            ok: true,
            code: "ok",
            statusClass: "2xx",
            bytes: totalBytes,
            uploaded: res.uploaded,
            ...(res.resumed !== undefined ? { resumed: res.resumed } : {}),
          };
        },
        handleDownload: async (input) => {
          const refs = Array.isArray(input.downloads)
            ? (input.downloads as McpFileDownloadRefWire[])
            : [];
          const downloaded = [];
          let totalBytes = 0;
          for (const ref of refs) {
            const item = await fileBridge.downloadFile({
              botId: String(input.botId ?? ""),
              ref,
            });
            totalBytes += item.size;
            downloaded.push({
              uri: item.uri,
              vaultRef: item.vaultRef,
              sha256: item.sha256,
              size: item.size,
              ...(item.mimeType ? { mimeType: item.mimeType } : {}),
            });
          }
          return {
            ok: true,
            code: "ok",
            statusClass: "2xx",
            bytes: totalBytes,
            downloaded,
          };
        },
      },
    },
  };
  const extensionHost = opts.extensionHost ?? new ExtensionHost(extensionHostOptions);
  extensionHostRef = extensionHost;

  const promoteAndActivateStagedSkill = (input: {
    readonly stagingId: string;
    readonly approvalId: string;
    readonly runId: string;
    readonly skillId: string;
    readonly gitCommit: string;
    readonly policyEpoch: number;
  }) =>
    runInSavepointTx(opts.db, () => {
      const staged = skillStaging.getStagedSkill(input.stagingId);
      const promoted = skillStaging.promoteStagedSkill(input);
      if (!promoted.ok) {
        return promoted;
      }
      if (!staged) {
        return { ok: false as const, code: "staging_not_found" };
      }
      const catalogStore = new SkillCatalogStore(opts.db, { skipSchemaInit: true });
      const catalogRecord = catalogStore.getSkill(staged.botId, promoted.skillId);
      catalogStore.appendActivation({
        runId: input.runId,
        botId: staged.botId,
        skillId: promoted.skillId,
        treeSha256: promoted.treeSha256,
        instructionsBytes: catalogRecord?.instructionsBytes ?? 0,
        activatedAt: Date.now(),
      });
      return {
        ok: true as const,
        skillId: promoted.skillId,
        treeSha256: promoted.treeSha256,
        isDynamic: promoted.isDynamic,
        activated: true,
      };
    });

  const formatMcpTaskWire = (
    task: {
      readonly taskId: string;
      readonly protocolVersion: string;
      readonly status: string;
      readonly statusMessage: string | null;
      readonly ttlMs: number | null;
      readonly remotePollIntervalMs: number | null;
      readonly createdAt: number;
      readonly updatedAt: number;
      readonly terminalAt: number | null;
    },
    requestedProtocol?: string,
  ) => {
    const version = requestedProtocol ?? task.protocolVersion;
    const createdAt = new Date(task.createdAt).toISOString();
    const lastUpdatedAt = new Date(task.updatedAt).toISOString();
    if (version === "2025-11-25") {
      return {
        taskId: task.taskId,
        status: task.status,
        ...(task.statusMessage ? { statusMessage: task.statusMessage } : {}),
        ...(task.ttlMs !== null ? { ttl: task.ttlMs } : {}),
        ...(task.remotePollIntervalMs !== null ? { pollInterval: task.remotePollIntervalMs } : {}),
        createdAt,
        lastUpdatedAt,
      };
    }
    const isTerminal =
      task.terminalAt !== null ||
      task.status === "completed" ||
      task.status === "failed" ||
      task.status === "stopped";
    return {
      protocolVersion: "2026-07-28" as const,
      resultType: (isTerminal ? "complete" : "task") as "complete" | "task",
      taskId: task.taskId,
      status: task.status,
      statusMessage: task.statusMessage,
      ttlMs: task.ttlMs,
      ...(task.remotePollIntervalMs !== null ? { pollIntervalMs: task.remotePollIntervalMs } : {}),
      createdAt,
      lastUpdatedAt,
    };
  };

  const lookupMcpTaskRecord = (serverId: string | undefined, taskId: string) => {
    if (serverId) {
      return mcpTasksRuntime.store.getTask(serverId, taskId);
    }
    const row = opts.db
      .prepare(
        "SELECT server_id, task_id FROM bot_mcp_tasks WHERE task_id = ? ORDER BY updated_at DESC LIMIT 1",
      )
      .get(taskId) as { readonly server_id?: string; readonly task_id?: string } | undefined;
    if (!row?.server_id || !row?.task_id) return null;
    return mcpTasksRuntime.store.getTask(row.server_id, row.task_id);
  };

  const listPromotedSkillFilesForBot = (
    scopedBotId: string | null,
  ): ReadonlyArray<{
    readonly botId: string;
    readonly files: readonly StagedSkillFile[];
  }> => {
    const hasStaging = Boolean(
      opts.db
        .prepare(
          "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_skill_staging'",
        )
        .get(),
    );
    if (!hasStaging) return [];
    const rows = (
      scopedBotId !== null
        ? opts.db
            .prepare(
              "SELECT bot_id, files_json FROM bot_skill_staging WHERE status = 'promoted' AND bot_id = ? ORDER BY updated_at DESC LIMIT 100",
            )
            .all(scopedBotId)
        : opts.db
            .prepare(
              "SELECT bot_id, files_json FROM bot_skill_staging WHERE status = 'promoted' ORDER BY updated_at DESC LIMIT 100",
            )
            .all()
    ) as Array<{ readonly bot_id: string; readonly files_json: string }>;
    const results: Array<{ readonly botId: string; readonly files: readonly StagedSkillFile[] }> =
      [];
    for (const row of rows) {
      try {
        const parsed = JSON.parse(row.files_json) as {
          readonly files?: readonly StagedSkillFile[];
        };
        if (Array.isArray(parsed.files)) {
          results.push({ botId: row.bot_id, files: parsed.files });
        }
      } catch (err) {
        console.error("Failed to parse bot_skill_staging files_json", err);
      }
    }
    return results;
  };

  type CallerBotScope =
    | { readonly kind: "loopback" }
    | { readonly kind: "bot"; readonly botId: string }
    | { readonly kind: "none" };

  const resolveCallerBotScope = (caller: {
    readonly role: string;
    readonly sessionId: string;
  }): CallerBotScope => {
    if (caller.role !== "agent") {
      return { kind: "none" };
    }
    if (caller.sessionId === "desk_mcp_loopback") {
      return { kind: "loopback" };
    }
    if (caller.sessionId.startsWith("bot:")) {
      const rest = caller.sessionId.slice("bot:".length);
      const colonIdx = rest.indexOf(":");
      const extracted = (colonIdx === -1 ? rest : rest.slice(0, colonIdx)).trim();
      if (extracted.length > 0) {
        return { kind: "bot", botId: extracted };
      }
    }
    if (hasSqliteTable(opts.db, "sessions")) {
      const row = opts.db
        .prepare("SELECT started_by, work_key FROM sessions WHERE id = ? LIMIT 1")
        .get(caller.sessionId) as
        | { readonly started_by?: string | null; readonly work_key?: string | null }
        | undefined;
      if (typeof row?.started_by === "string" && row.started_by.trim().startsWith("{")) {
        try {
          const parsed = JSON.parse(row.started_by) as {
            readonly kind?: unknown;
            readonly id?: unknown;
          };
          if (
            parsed.kind === "bot" &&
            typeof parsed.id === "string" &&
            parsed.id.trim().length > 0
          ) {
            return { kind: "bot", botId: parsed.id.trim() };
          }
        } catch (err) {
          console.error("Failed to parse session started_by", err);
        }
      }
      if (typeof row?.work_key === "string" && row.work_key.startsWith("bot:")) {
        const rest = row.work_key.slice("bot:".length);
        const colonIdx = rest.indexOf(":");
        const extracted = (colonIdx === -1 ? rest : rest.slice(0, colonIdx)).trim();
        if (extracted.length > 0) {
          return { kind: "bot", botId: extracted };
        }
      }
    }
    return { kind: "none" };
  };

  const forbiddenError = (): Error => Object.assign(new Error("forbidden"), { code: "forbidden" });

  const mcpExtensionDispatcher: McpExtensionMethodHandler = async (method, params, caller) => {
    if (method === "server/discover") {
      return {
        protocolVersion: caller.mcpProtocolVersion ?? "2026-07-28",
        resources: {},
        tools: { listChanged: false },
        extensions: {},
      };
    }

    const scope = resolveCallerBotScope(caller);
    if (scope.kind === "none") {
      throw forbiddenError();
    }
    const scopedBotId = scope.kind === "bot" ? scope.botId : null;

    if (method === "tasks/get") {
      const taskId = typeof params.taskId === "string" ? params.taskId : "";
      if (!taskId) return { ok: false, code: "invalid_params" };
      const serverId = typeof params.serverId === "string" ? params.serverId : undefined;
      const task = lookupMcpTaskRecord(serverId, taskId);
      if (!task) return { ok: false, code: "task_not_found" };
      if (scopedBotId !== null && task.botId !== scopedBotId) {
        throw forbiddenError();
      }
      return formatMcpTaskWire(task, caller.mcpProtocolVersion);
    }

    if (method === "tasks/result") {
      const taskId = typeof params.taskId === "string" ? params.taskId : "";
      if (!taskId) return { ok: false, code: "invalid_params" };
      const serverId = typeof params.serverId === "string" ? params.serverId : undefined;
      const task = lookupMcpTaskRecord(serverId, taskId);
      if (!task) return { ok: false, code: "task_not_found" };
      if (scopedBotId !== null && task.botId !== scopedBotId) {
        throw forbiddenError();
      }
      let errorPayload: unknown;
      if (task.errorJson) {
        try {
          errorPayload = JSON.parse(task.errorJson);
        } catch (err) {
          console.error("Failed to parse task errorJson", err);
          errorPayload = task.errorJson;
        }
      }
      return {
        ...formatMcpTaskWire(task, caller.mcpProtocolVersion),
        isError: task.resultIsError,
        ...(task.resultSha256 ? { resultSha256: task.resultSha256 } : {}),
        ...(errorPayload !== undefined ? { error: errorPayload } : {}),
      };
    }

    if (method === "tasks/list") {
      if (
        scopedBotId !== null &&
        typeof params.botId === "string" &&
        params.botId !== scopedBotId
      ) {
        throw forbiddenError();
      }
      const limitRaw = typeof params.limit === "number" ? Math.floor(params.limit) : 50;
      const limit = Math.max(1, Math.min(limitRaw, 200));
      const runId = typeof params.runId === "string" ? params.runId : undefined;
      const rows = runId
        ? mcpTasksRuntime.store
            .listTasksForRun(runId)
            .filter((item) => scopedBotId === null || item.botId === scopedBotId)
            .slice(0, limit)
        : (
            (scopedBotId !== null
              ? opts.db
                  .prepare(
                    "SELECT server_id, task_id FROM bot_mcp_tasks WHERE bot_id = ? ORDER BY created_at DESC LIMIT ?",
                  )
                  .all(scopedBotId, limit)
              : opts.db
                  .prepare(
                    "SELECT server_id, task_id FROM bot_mcp_tasks ORDER BY created_at DESC LIMIT ?",
                  )
                  .all(limit)) as Array<{ readonly server_id: string; readonly task_id: string }>
          )
            .map((r) => mcpTasksRuntime.store.getTask(r.server_id, r.task_id))
            .filter((item): item is NonNullable<typeof item> => item !== null);
      return { tasks: rows.map((row) => formatMcpTaskWire(row, caller.mcpProtocolVersion)) };
    }

    if (method === "tasks/update") {
      const taskId = typeof params.taskId === "string" ? params.taskId : "";
      const inputResponses =
        params.inputResponses &&
        typeof params.inputResponses === "object" &&
        !Array.isArray(params.inputResponses)
          ? (params.inputResponses as Readonly<Record<string, unknown>>)
          : {};
      if (!taskId) return { ok: false, code: "invalid_params" };
      const serverIdParam = typeof params.serverId === "string" ? params.serverId : undefined;
      const existing = lookupMcpTaskRecord(serverIdParam, taskId);
      if (existing && scopedBotId !== null && existing.botId !== scopedBotId) {
        throw forbiddenError();
      }
      const serverId = serverIdParam ?? existing?.serverId ?? "desk";
      const meta = caller.requestMeta ?? {};
      const approvalId =
        typeof params.approvalId === "string"
          ? params.approvalId
          : typeof meta.approvalId === "string"
            ? meta.approvalId
            : undefined;
      const policyEpoch =
        typeof params.policyEpoch === "number"
          ? params.policyEpoch
          : typeof meta.policyEpoch === "number"
            ? meta.policyEpoch
            : undefined;
      const requestedBotId =
        typeof params.botId === "string"
          ? params.botId
          : typeof meta.botId === "string"
            ? meta.botId
            : existing?.botId;
      if (scopedBotId !== null && requestedBotId !== undefined && requestedBotId !== scopedBotId) {
        throw forbiddenError();
      }
      const botId = requestedBotId ?? scopedBotId ?? undefined;
      const runId =
        typeof params.runId === "string"
          ? params.runId
          : typeof meta.runId === "string"
            ? meta.runId
            : existing?.runId;
      const stepId =
        typeof params.stepId === "string"
          ? params.stepId
          : typeof meta.stepId === "string"
            ? meta.stepId
            : existing?.stepId;
      const needsYouCardId =
        typeof params.needsYouCardId === "string"
          ? params.needsYouCardId
          : typeof meta.needsYouCardId === "string"
            ? meta.needsYouCardId
            : (existing?.needsYouCardId ?? undefined);
      const actionClass =
        params.actionClass === "bot_contact" || params.actionClass === "write_external"
          ? params.actionClass
          : undefined;
      const res = await mcpTasksRuntime.updateTaskGated({
        serverId,
        taskId,
        inputResponses,
        ...(approvalId !== undefined ? { approvalId } : {}),
        ...(policyEpoch !== undefined ? { policyEpoch } : {}),
        ...(botId !== undefined ? { botId } : {}),
        ...(runId !== undefined ? { runId } : {}),
        ...(stepId !== undefined ? { stepId } : {}),
        ...(needsYouCardId !== undefined ? { needsYouCardId } : {}),
        ...(typeof params.action === "string" ? { action: params.action } : {}),
        ...(actionClass !== undefined ? { actionClass } : {}),
      });
      return res as unknown as Record<string, unknown>;
    }

    if (method === "tasks/cancel") {
      const taskId = typeof params.taskId === "string" ? params.taskId : "";
      if (!taskId) return { ok: false, code: "invalid_params" };
      const serverId = typeof params.serverId === "string" ? params.serverId : undefined;
      const task = lookupMcpTaskRecord(serverId, taskId);
      if (!task) return { ok: false, code: "task_not_found" };
      if (scopedBotId !== null && task.botId !== scopedBotId) {
        throw forbiddenError();
      }
      const latest =
        (await mcpTasksRuntime.cancelTask({
          serverId: task.serverId,
          taskId: task.taskId,
        })) ?? task;
      return formatMcpTaskWire(latest, caller.mcpProtocolVersion);
    }

    if (method === "skills/list") {
      const hasCatalog = Boolean(
        opts.db
          .prepare(
            "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_skill_catalog'",
          )
          .get(),
      );
      if (!hasCatalog) return { skills: [] };
      const requestedBotId = typeof params.botId === "string" ? params.botId : undefined;
      if (scopedBotId !== null && requestedBotId !== undefined && requestedBotId !== scopedBotId) {
        throw forbiddenError();
      }
      const botIdFilter = scopedBotId ?? requestedBotId;
      const rows = (
        botIdFilter
          ? opts.db
              .prepare(
                "SELECT bot_id, skill_id, name, description, tree_sha256 FROM bot_skill_catalog WHERE bot_id = ? ORDER BY pinned_at DESC LIMIT 100",
              )
              .all(botIdFilter)
          : opts.db
              .prepare(
                "SELECT bot_id, skill_id, name, description, tree_sha256 FROM bot_skill_catalog ORDER BY pinned_at DESC LIMIT 100",
              )
              .all()
      ) as Array<{
        readonly bot_id: string;
        readonly skill_id: string;
        readonly name: string;
        readonly description: string;
        readonly tree_sha256: string;
      }>;
      return {
        skills: rows.map((row) => ({
          uri: `skill://${row.bot_id}/${row.skill_id}`,
          botId: row.bot_id,
          skillId: row.skill_id,
          name: row.name,
          description: row.description,
          treeSha256: row.tree_sha256,
        })),
      };
    }

    if (method === "skills/get") {
      const uri =
        typeof params.uri === "string"
          ? params.uri
          : typeof params.skillUri === "string"
            ? params.skillUri
            : "";
      let botId = typeof params.botId === "string" ? params.botId : "";
      let skillId = typeof params.skillId === "string" ? params.skillId : "";
      if (uri.startsWith("skill://")) {
        const rest = uri.slice("skill://".length);
        const parts = rest.split("/").filter(Boolean);
        if (parts.length >= 2) {
          botId = botId || parts[0] || "";
          skillId = skillId || parts[1] || "";
        }
      }
      if (!botId || !skillId) return { ok: false, code: "skill_not_found" };
      if (scopedBotId !== null && botId !== scopedBotId) {
        throw forbiddenError();
      }
      const catalogStore = new SkillCatalogStore(opts.db, { skipSchemaInit: true });
      const catalog = catalogStore.getSkill(botId, skillId);
      if (!catalog) return { ok: false, code: "skill_not_found" };
      return {
        uri: `skill://${catalog.botId}/${catalog.skillId}`,
        name: catalog.name,
        description: catalog.description,
        treeSha256: catalog.treeSha256,
        manifest: catalog.manifest,
      };
    }

    if (method === "resources/read") {
      const uri = typeof params.uri === "string" ? params.uri : "";
      if (!uri) return { ok: false, code: "resource_not_found" };
      for (const entry of listPromotedSkillFilesForBot(scopedBotId)) {
        const hit = entry.files.find((f) => f.uri === uri);
        if (hit) {
          return {
            contents: [
              {
                uri: hit.uri,
                mimeType: hit.relPath.endsWith(".json") ? "application/json" : "text/markdown",
                text: Buffer.from(hit.contentBase64, "base64").toString("utf8"),
              },
            ],
          };
        }
      }
      return { ok: false, code: "resource_not_found" };
    }

    if (method === "resources/directory/read") {
      const uri = typeof params.uri === "string" ? params.uri : "";
      if (!uri) return { ok: false, code: "resource_not_found" };
      const prefix = uri.endsWith("/") ? uri : `${uri}/`;
      const entries: Array<{
        readonly uri: string;
        readonly name: string;
        readonly bytes: number;
      }> = [];
      for (const item of listPromotedSkillFilesForBot(scopedBotId)) {
        for (const f of item.files) {
          if (f.uri === uri || f.uri.startsWith(prefix)) {
            entries.push({ uri: f.uri, name: f.relPath, bytes: f.bytes });
          }
        }
      }
      return entries.length > 0 ? { entries } : { ok: false, code: "resource_not_found" };
    }

    return undefined;
  };

  const mediaSlotLedger = new MediaSlotLedger({ db: opts.db });
  const mediaRegistry = opts.mediaRegistry ?? createDefaultMediaAdapterRegistry();
  const mediaJobPoller = opts.secrets
    ? createMediaJobPoller({
        db: opts.db,
        secrets: opts.secrets,
        vault: ports.vault,
        settings: () => opts.settings?.() ?? {},
        registry: mediaRegistry,
        ssrfOptions: opts.mediaSsrfOptions,
        transport: opts.mediaTransport,
      })
    : undefined;

  return {
    ports,
    jail,
    workflowRunner,
    resolveWorkflowDefinition,
    handoffConsumer,
    arbiter,
    takeover,
    credentialBroker,
    ticketStore,
    afBridge,
    delegationManager,
    worktreeStore,
    worktreeRunner,
    worktreeManager,
    followUpRouter,
    extensionHost,
    shimRegistry,
    outboundMcpClient,
    mcpTasksRuntime,
    skillStaging,
    fileBridge,
    triggerPipeline,
    subscriptions,
    mediaSlotLedger,
    mediaRegistry,
    ...(mediaJobPoller ? { mediaJobPoller } : {}),
    connectorVault,
    nativeSkillServerIds: mcpNativeSkillServerIds,
    mcpExtensionDispatcher,
    promoteAndActivateStagedSkill,
    setTriggerRunQueuedHandler: (handler) => {
      onTriggerRunQueued = handler;
    },
    registerMcpEndpoint,
    discoverAndRegisterMcpEndpoint,
    discoverBotConnectionMcpEndpoints,
    createOpaqueFillAdapter: createRealVaultOpaqueFillAdapter,
    scanWorkspaceNestedRepos: (params) => scanBotWorkspaceNestedRepos(opts.runners, params),
  };
}

export const createBotPlatformAdapters = createBotPlatformWiring;

export async function reconcileBotWorktreesOnBoot(opts: {
  readonly db: DatabaseSync;
  readonly homeDir: string;
  readonly worktreeStore?: WorktreeStore;
  readonly worktreeRunner?: InspectionWorktreeRunnerPort;
  readonly forbiddenCodingRepoRoots?: readonly string[];
  readonly pathExists?: (p: string) => boolean;
  readonly nowMs?: number;
}): Promise<BootReconcileReport> {
  const store =
    opts.worktreeStore ?? new WorktreeStore(opts.db, { clock: () => opts.nowMs ?? Date.now() });
  const runner =
    opts.worktreeRunner ??
    createLocalInspectionWorktreeRunner({
      forbiddenCodingRepoRoots: opts.forbiddenCodingRepoRoots,
    });
  return reconcileWorktreesOnBoot({
    deskHome: opts.homeDir,
    store,
    runner,
    pathExists: opts.pathExists,
  });
}

export function recoverBotPlatformOnBoot(opts: {
  readonly db: DatabaseSync;
  readonly homeDir?: string;
  readonly arbiter?: InputArbiter;
  readonly takeover?: TakeoverController;
  readonly worktreeStore?: WorktreeStore;
  readonly worktreeRunner?: InspectionWorktreeRunnerPort;
  readonly forbiddenCodingRepoRoots?: readonly string[];
  readonly pathExists?: (p: string) => boolean;
  readonly extensionHost?: ExtensionHost;
  readonly mcpTasksRuntime?: McpTasksRuntime;
  readonly mediaSlotLedger?: MediaSlotLedger;
  readonly nativeSkillServerIds?: ReadonlySet<string>;
  readonly nowMs?: number;
}): {
  readonly estopActive: boolean;
  readonly recoveredRuns: number;
  readonly markedUncertainSteps: number;
  readonly requeuedSteps: number;
  readonly arbiterOwner: string | null;
  readonly takeoverState: string | null;
  readonly worktreeReconcile: Promise<BootReconcileReport> | null;
  readonly unshipReconcile: UnshipReconcileResult | null;
  readonly mcpTaskRestoreReconcile: ReconcileRestoreMcpTasksResult | null;
  readonly mediaRestoreReconcile: MediaRecoveryReport | null;
} {
  const now = opts.nowMs ?? Date.now();
  const estopRow = opts.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
    | { value?: string }
    | undefined;
  const estopActive = estopRow?.value === "1";

  const hasBotRunsTable = Boolean(
    opts.db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_runs'")
      .get(),
  );

  let recoveredRuns = 0;
  let markedUncertainSteps = 0;
  let requeuedSteps = 0;
  let unshipReconcile: UnshipReconcileResult | null = null;
  const canReconcileUnshipped = Boolean(
    opts.extensionHost &&
      hasSqliteTable(opts.db, "bot_mcp_tasks") &&
      hasSqliteTable(opts.db, "bot_skill_staging"),
  );

  if (hasBotRunsTable) {
    const vault: ArtifactVault = opts.homeDir
      ? createDiskArtifactVault(opts.homeDir)
      : { get: () => null };
    const runtime = new BotRunRuntime(opts.db, {
      vault,
      now: () => now,
      skipSchemaInit: true,
      approvalConsumer: {
        consume(req) {
          const res = consumeApprovalRecord(opts.db, {
            approvalId: req.approvalId,
            botId: req.botId,
            runId: req.runId,
            actionClass: req.actionClass,
            payloadSha256: req.payloadSha256,
            policyEpoch: req.policyEpoch,
            nowMs: req.nowMs,
          });
          return res.consumed ? { consumed: true } : { consumed: false, reason: res.reason };
        },
      },
    });

    const crashReport = runtime.recoverAfterCrash();
    markedUncertainSteps = crashReport.markedUncertainStepIds.length;
    requeuedSteps = crashReport.requeuedStepIds.length;
    const transitionedIds = new Set<string>(crashReport.escalatedRunIds);

    if (estopActive) {
      const nonTerminalRows = opts.db
        .prepare(
          `SELECT run_id FROM bot_runs
           WHERE state NOT IN ('DONE','FAILED','CANCELLED','ESTOPPED','QUIET_SKIP')
           ORDER BY created_at ASC`,
        )
        .all() as unknown as Array<{ readonly run_id: string }>;
      for (const row of nonTerminalRows) {
        runtime.transitionRun(row.run_id, "ESTOPPED", { reasonCode: "boot_estop_active" });
        transitionedIds.add(row.run_id);
      }
      if (canReconcileUnshipped && opts.extensionHost) {
        unshipReconcile = opts.extensionHost.reconcileUnshipped(opts.db, {
          runtime,
          ...(opts.nativeSkillServerIds ? { nativeSkillServerIds: opts.nativeSkillServerIds } : {}),
        });
      }
    } else {
      if (canReconcileUnshipped && opts.extensionHost) {
        unshipReconcile = opts.extensionHost.reconcileUnshipped(opts.db, {
          runtime,
          ...(opts.nativeSkillServerIds ? { nativeSkillServerIds: opts.nativeSkillServerIds } : {}),
        });
        for (const runId of unshipReconcile.transitionedRunIds) {
          transitionedIds.add(runId);
        }
      }
      const interruptedRows = opts.db
        .prepare(
          `SELECT run_id FROM bot_runs
           WHERE state IN ('RUNNING', 'PRECHECK', 'VERIFYING')
           ORDER BY created_at ASC`,
        )
        .all() as unknown as Array<{ readonly run_id: string }>;
      for (const row of interruptedRows) {
        runtime.transitionRun(row.run_id, "NEEDS_YOU", { reasonCode: "boot_interrupted" });
        transitionedIds.add(row.run_id);
      }
    }
    recoveredRuns = transitionedIds.size;
  } else if (canReconcileUnshipped && opts.extensionHost) {
    unshipReconcile = opts.extensionHost.reconcileUnshipped(opts.db, {
      ...(opts.nativeSkillServerIds ? { nativeSkillServerIds: opts.nativeSkillServerIds } : {}),
    });
  }

  let arbiterOwner: string | null = null;
  if (opts.arbiter) {
    opts.arbiter.setOwner("none");
    arbiterOwner = opts.arbiter.getOwner();
  }
  if (opts.takeover && estopActive) {
    if (opts.takeover.getState() === "BLOCKED_RECOVERY") {
      opts.takeover.recoverToAutonomous({ persistedEstopped: true });
    } else if (opts.takeover.getState() !== "ESTOPPED") {
      opts.takeover.estop();
    }
  }
  const takeoverState = opts.takeover ? opts.takeover.getState() : null;

  let worktreeReconcile: Promise<BootReconcileReport> | null = null;
  if (opts.homeDir && (opts.worktreeStore || hasSqliteTable(opts.db, "bot_worktrees"))) {
    worktreeReconcile = reconcileBotWorktreesOnBoot({
      db: opts.db,
      homeDir: opts.homeDir,
      worktreeStore: opts.worktreeStore,
      worktreeRunner: opts.worktreeRunner,
      forbiddenCodingRepoRoots: opts.forbiddenCodingRepoRoots,
      pathExists: opts.pathExists,
      nowMs: now,
    }).catch(
      (err): BootReconcileReport => ({
        scanned: 0,
        retiredCount: 0,
        quarantinedCount: 0,
        recoveredFollowUps: 0,
        actions: [
          {
            worktreeId: "boot_reconcile",
            previousStatus: "UNKNOWN",
            outcome: "quarantined_error",
            reason: `Boot reconcile failed: ${err instanceof Error ? err.message : String(err)}`,
          },
        ],
      }),
    );
  }

  let mcpTaskRestoreReconcile: ReconcileRestoreMcpTasksResult | null = null;
  let mediaRestoreReconcile: MediaRecoveryReport | null = null;
  const mcpTasksRuntime = opts.mcpTasksRuntime;
  const canRestoreMcp = Boolean(mcpTasksRuntime && hasSqliteTable(opts.db, "bot_mcp_tasks"));
  const canRestoreMedia = Boolean(
    opts.mediaSlotLedger && hasSqliteTable(opts.db, "bot_external_effects"),
  );
  if ((canRestoreMcp || canRestoreMedia) && hasSqliteTable(opts.db, "desk_flags")) {
    const restoreResult = runInSavepointTx(opts.db, () => {
      const restoreRow = opts.db
        .prepare("SELECT value FROM desk_flags WHERE key = 'post_restore_sanitized'")
        .get() as { readonly value?: string } | undefined;
      if (restoreRow?.value !== "1") {
        return null;
      }
      const genRow = opts.db
        .prepare("SELECT value FROM desk_flags WHERE key = 'post_restore_generation'")
        .get() as { readonly value?: string } | undefined;
      const consumedGenRow = opts.db
        .prepare("SELECT value FROM desk_flags WHERE key = 'post_restore_consumed_generation'")
        .get() as { readonly value?: string } | undefined;
      const generation = genRow?.value ?? null;
      const alreadyConsumedSameGeneration =
        generation !== null && consumedGenRow?.value === generation;
      const cols = opts.db.prepare("PRAGMA table_info(desk_flags)").all() as Array<{
        name: string;
      }>;
      const hasUpdatedAt = cols.some((c) => c.name === "updated_at");
      const clearRes = hasUpdatedAt
        ? opts.db
            .prepare(
              "UPDATE desk_flags SET value = '0', updated_at = ? WHERE key = 'post_restore_sanitized' AND value = '1'",
            )
            .run(now)
        : opts.db
            .prepare(
              "UPDATE desk_flags SET value = '0' WHERE key = 'post_restore_sanitized' AND value = '1'",
            )
            .run();
      if (Number(clearRes.changes) !== 1 || alreadyConsumedSameGeneration) {
        return null;
      }
      if (generation !== null) {
        if (hasUpdatedAt) {
          opts.db
            .prepare(
              `INSERT INTO desk_flags (key, value, updated_at)
               VALUES ('post_restore_consumed_generation', ?, ?)
               ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at`,
            )
            .run(generation, now);
        } else {
          opts.db
            .prepare(
              `INSERT INTO desk_flags (key, value)
               VALUES ('post_restore_consumed_generation', ?)
               ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
            )
            .run(generation);
        }
      }
      const mcpRes = canRestoreMcp && mcpTasksRuntime ? mcpTasksRuntime.reconcileOnRestore() : null;
      const mediaRes =
        canRestoreMedia && opts.mediaSlotLedger
          ? new MediaRecovery(opts.mediaSlotLedger).reconcileAfterRestore({ nowMs: now })
          : null;
      return { mcpRes, mediaRes };
    });
    mcpTaskRestoreReconcile = restoreResult?.mcpRes ?? null;
    mediaRestoreReconcile = restoreResult?.mediaRes ?? null;
  }

  return {
    estopActive,
    recoveredRuns,
    markedUncertainSteps,
    requeuedSteps,
    arbiterOwner,
    takeoverState,
    worktreeReconcile,
    unshipReconcile,
    mcpTaskRestoreReconcile,
    mediaRestoreReconcile,
  };
}
