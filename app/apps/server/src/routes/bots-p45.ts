import { createHash, randomUUID } from "node:crypto";
import { lstat, mkdir, open, readdir } from "node:fs/promises";
import { basename, join, resolve } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import type { HostMode } from "@codeden/contracts";
import {
  ExternalEffectKeyInputSchema,
  type ExternalEffectRecord,
  LibraryCategorySchema,
  LibraryIntegrityStatusSchema,
  MAX_RENDERED_LIBRARY_ROWS,
  MAX_WALKTHROUGH_VISIBLE_NODES,
  P45_WORKFLOW_LIMITS,
  P45ExternalEffectKindSchema,
  P45ExternalEffectStateSchema,
  PageCompileInputSchema,
  SafeAbsolutePathSchema,
  SafeEntityIdSchema,
  SHA256_HEX_RE,
  type WalkthroughEdge,
  type WalkthroughGraph,
  WalkthroughGraphSchema,
  type WalkthroughNode,
  WatchSpecSchema,
  type WorkflowDefinition,
  WorkflowDefinitionSchema,
  type WorkflowRunRecord,
  WorkflowRunStatusSchema,
  WorkflowStepSpecSchema,
  WorkflowTriggerSchema,
  type WorktreeCockpitSnapshot,
  WorktreeCockpitSnapshotSchema,
} from "@codeden/contracts/bots";
import { type Context, Hono } from "hono";
import { z } from "zod";
import { readExact } from "../bots/backup/backup-archive-io";
import {
  type EncryptedBackupHeader,
  EncryptedBackupHeaderSchema,
  type LiveServerLockProof,
  MAGIC_HEADER,
  MIN_BACKUP_PASSPHRASE_LENGTH,
} from "../bots/backup/backup-constants-and-schemas";
import { lookupLiveServerContextForDb } from "../bots/backup/backup-path-guards";
import { readSafetyStateFromDb } from "../bots/backup/backup-sqlite-helpers";
import { createEncryptedBackup, restoreEncryptedBackup } from "../bots/backup/encrypted-backup";
import {
  type BotEffectBudgetSummary,
  DEFAULT_MEDIA_SLOTS_PER_RUN,
  HARD_MEDIA_SLOTS_PER_RUN,
  MediaSlotLedger,
} from "../bots/content/media-slot-ledger";
import type { BotPlatformWiring } from "../bots/p45-wiring/adapters";
import { BotLibraryIndex } from "../bots/pages/bot-library-index";
import { PageStore } from "../bots/pages/page-store";
import { RoomRouter } from "../bots/rooms/room-router";
import { type AutonomyLevel, RoomRouterError } from "../bots/rooms/room-types";
import { OccurrenceOutbox, type WatchCursorWithDisabled } from "../bots/watches/occurrence-outbox";
import { WatchEvaluator, type WatchFetchPort } from "../bots/watches/watch-evaluator";
import { WorkflowDefinitionStore } from "../bots/workflows/workflow-definition-store";
import { computeWorkflowDefinitionSha256 } from "../bots/workflows/workflow-runner";
import { WorkflowStore } from "../bots/workflows/workflow-store";
import { WorktreeStore } from "../bots/worktrees/worktree-store";
import {
  type BotComputerStreamHub,
  createBotComputerStreamHub,
  createComputerSseResponse,
} from "../bots-computer-stream";
import { isHostModeAutoTriggerBlocked } from "../host/host-mode";
import type { BotRealtimeBroadcaster } from "../realtime/bot-events";
import { ConnectorSecretVault } from "../security/connector-vault";
import { assertDestinationAllowed } from "../security/ssrf-policy";
import { cronError } from "../services/automations/cron";

export type BotsP45ActorKind = "desktop_owner" | "mobile_owner" | "mobile_readonly";

export interface BotsP45Actor {
  readonly kind: BotsP45ActorKind;
  readonly id: string;
  readonly readonly?: boolean;
  readonly scope?: string;
}

export interface BotsP45RoutesDeps {
  readonly db?: DatabaseSync;
  readonly homeDir?: string;
  readonly liveServerLock?: LiveServerLockProof;
  readonly botPlatform?: BotPlatformWiring;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly computerStream?: BotComputerStreamHub;
  readonly watchFetcher?: WatchFetchPort;
  readonly getWalkthroughGraph?: (
    botId: string,
    worktreeId?: string,
  ) => Promise<WalkthroughGraph | null> | WalkthroughGraph | null;
  readonly resolveActor: (c: Context) => BotsP45Actor | undefined;
  readonly hostMode?: () => HostMode;
  readonly nowMs?: () => number;
  readonly heartbeatIntervalMs?: number;
}

export interface RoomApiSummary {
  readonly roomId: string;
  readonly name: string;
  readonly mode: "pipeline" | "coordinator" | "standup";
  readonly state: string;
  readonly memberCount: number;
  readonly members: ReadonlyArray<{ readonly botId: string; readonly ordinal: number }>;
  readonly activeChainId: string | null;
  readonly activeChainStatus: "idle" | "running" | "halted_loop";
  readonly turnSeq: number;
  readonly policyEpoch: number;
  readonly maxHops: number;
  readonly chainTokenBudget: number;
}

export interface BackupListEntry {
  readonly fileName: string;
  readonly sizeBytes: number;
  readonly modifiedAt: number;
  readonly header: EncryptedBackupHeader;
}

const SAFE_BACKUP_FILENAME_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}\.afbk$/;
const SAFE_NODE_ID_CLEAN_RE = /[^a-zA-Z0-9._-]/g;

const SavePageBodySchema = PageCompileInputSchema.omit({ botId: true, version: true }).strict();

const CreateWorkflowBodySchema = z
  .object({
    definition: WorkflowDefinitionSchema,
    workflowRunId: z.string().trim().min(1).max(128).optional(),
    initialState: z.record(z.string(), z.unknown()).default({}),
    taint: z.union([z.literal(0), z.literal(1)]).default(0),
    authorityCeiling: z.number().int().min(0).max(3).default(3),
    policyEpoch: z.number().int().min(1).optional(),
    execute: z.boolean().default(true),
  })
  .strict();

const CreateWorkflowDefinitionBodySchema = z
  .object({
    workflowId: z
      .string()
      .trim()
      .min(1)
      .max(128)
      .regex(/^[a-zA-Z0-9][a-zA-Z0-9._:-]{0,127}$/)
      .optional(),
    name: z.string().trim().min(1).max(160),
    description: z.string().max(1_024).default(""),
    enabled: z.boolean().default(false),
    trigger: WorkflowTriggerSchema.default({ type: "manual" }),
    skillIds: z.array(z.string().trim().min(1).max(128)).max(24).default([]),
    steps: z.array(WorkflowStepSpecSchema).min(1).max(P45_WORKFLOW_LIMITS.maxWorkflowSteps),
  })
  .strict();

const PatchWorkflowDefinitionBodySchema = z
  .object({
    name: z.string().trim().min(1).max(160).optional(),
    description: z.string().max(1_024).optional(),
    enabled: z.boolean().optional(),
    trigger: WorkflowTriggerSchema.optional(),
    skillIds: z.array(z.string().trim().min(1).max(128)).max(24).optional(),
    steps: z
      .array(WorkflowStepSpecSchema)
      .min(1)
      .max(P45_WORKFLOW_LIMITS.maxWorkflowSteps)
      .optional(),
  })
  .strict()
  .refine((d) => Object.values(d).some((v) => v !== undefined), {
    message: "At least one workflow field is required",
  });

const RunWorkflowDefinitionBodySchema = z
  .object({
    workflowRunId: z.string().trim().min(1).max(128).optional(),
    initialState: z.record(z.string(), z.unknown()).default({}),
    taint: z.union([z.literal(0), z.literal(1)]).default(0),
    authorityCeiling: z.number().int().min(0).max(3).default(3),
    dryRun: z.boolean().default(false),
  })
  .strict();

const CompleteHandoffBodySchema = z
  .object({
    output: z.unknown(),
  })
  .strict();

const WatchMutationBodySchema = z.union([
  z
    .object({
      action: z.literal("set_disabled"),
      watchId: z.string().trim().min(1).max(128),
      disabled: z.boolean(),
    })
    .strict(),
  z
    .object({
      action: z.literal("evaluate").optional(),
      spec: WatchSpecSchema,
    })
    .strict(),
]);

const CreateRoomBodySchema = z
  .object({
    roomId: z.string().trim().min(1).max(128).optional(),
    name: z.string().trim().min(1).max(120),
    mode: z.enum(["pipeline", "coordinator", "standup"]),
    memberBotIds: z.array(z.string().trim().min(1).max(128)).min(1).max(32),
    coordinatorBotId: z.string().trim().min(1).max(128).nullable().optional(),
    maxHops: z.number().int().min(1).max(24).optional(),
    chainTokenBudget: z.number().int().min(1_000).max(10_000_000).optional(),
  })
  .strict();

const MediaSlotMutationBodySchema = z.discriminatedUnion("action", [
  z
    .object({
      action: z.literal("reserve"),
      botId: z.string().trim().min(1).max(128),
      runId: z.string().trim().min(1).max(128),
      slotIndex: z
        .number()
        .int()
        .min(0)
        .max(HARD_MEDIA_SLOTS_PER_RUN - 1),
      kind: P45ExternalEffectKindSchema,
      accountId: ExternalEffectKeyInputSchema.shape.accountId,
      targetChannelOrRecipient: ExternalEffectKeyInputSchema.shape.targetChannelOrRecipient,
      approvedIntentSha256: ExternalEffectKeyInputSchema.shape.approvedIntentSha256,
      artifactSha256: ExternalEffectKeyInputSchema.shape.artifactSha256,
      estimatedCostMicros: z.number().int().min(0),
      budgetCeilingMicros: z.number().int().min(0),
      maxSlotsPerRun: z
        .number()
        .int()
        .min(1)
        .max(HARD_MEDIA_SLOTS_PER_RUN)
        .default(DEFAULT_MEDIA_SLOTS_PER_RUN),
    })
    .strict(),
  z
    .object({
      action: z.literal("submit"),
      effectId: z.string().regex(/^[0-9a-f]{64}$/),
      remoteJobId: z.string().trim().min(1).max(256).nullable().optional(),
    })
    .strict(),
  z
    .object({
      action: z.literal("commit"),
      effectId: z.string().regex(/^[0-9a-f]{64}$/),
      remoteReceiptId: z.string().trim().min(1).max(256),
      confirmedCostMicros: z.number().int().min(0).optional(),
      remoteJobId: z.string().trim().min(1).max(256).nullable().optional(),
    })
    .strict(),
  z
    .object({
      action: z.literal("uncertain"),
      effectId: z.string().regex(/^[0-9a-f]{64}$/),
      remoteJobId: z.string().trim().min(1).max(256).nullable().optional(),
    })
    .strict(),
  z
    .object({
      action: z.literal("release"),
      effectId: z.string().regex(/^[0-9a-f]{64}$/),
    })
    .strict(),
]);

const CreateBackupBodySchema = z
  .object({
    passphrase: z.string().min(1).max(512),
    fileName: z.string().regex(SAFE_BACKUP_FILENAME_RE).optional(),
    includeVault: z.boolean().default(false),
    chunkSizeBytes: z
      .number()
      .int()
      .min(1024)
      .max(16 * 1024 * 1024)
      .optional(),
  })
  .strict();

const RestoreBackupBodySchema = z
  .object({
    fileName: z.string().regex(SAFE_BACKUP_FILENAME_RE),
    targetDir: SafeAbsolutePathSchema,
    passphrase: z.string().min(1).max(512),
    livePolicyEpochs: z.record(z.string(), z.number().int().min(0)).optional(),
    liveEstopActive: z.boolean().optional(),
  })
  .strict();

const PromoteStagedSkillBodySchema = z
  .object({
    approvalId: z.string().trim().min(1).max(128),
    runId: z.string().trim().min(1).max(128),
    skillId: z.string().trim().min(1).max(128),
    gitCommit: z.string().regex(/^[0-9a-f]{40}$/),
    policyEpoch: z.number().int().min(1).optional(),
  })
  .strict();

const RegisterMcpConnectorBodySchema = z
  .object({
    connectorId: z.string().trim().min(1).max(128),
    url: z
      .string()
      .trim()
      .url()
      .max(2048)
      .refine((value) => /^https?:\/\//i.test(value), {
        message: "MCP connector url must use http or https",
      }),
    headers: z.record(z.string(), z.string()).optional(),
    toolManifestSha256: z.string().regex(SHA256_HEX_RE).optional(),
    verifiedReadOnly: z.boolean().default(false),
    protocolVersion: z.enum(["2025-11-25", "2026-07-28"]).optional(),
  })
  .strict();

function isReadOnlyActor(actor: BotsP45Actor): boolean {
  if (actor.readonly === true) return true;
  if (actor.scope && actor.scope !== "mobile:standard" && actor.scope !== "desktop:attach") {
    return true;
  }
  return actor.kind !== "desktop_owner" && actor.kind !== "mobile_owner";
}

function hasTable(db: DatabaseSync, tableName: string): boolean {
  const row = db
    .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
    .get(tableName);
  return Boolean(row);
}

function isEstopActive(db: DatabaseSync): boolean {
  try {
    if (!hasTable(db, "desk_flags")) return false;
    const row = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
      | { value?: string }
      | undefined;
    return row?.value === "1";
  } catch {
    return true;
  }
}

function toSafeNodeId(prefix: string, raw: string): string {
  const cleaned = raw.replace(SAFE_NODE_ID_CLEAN_RE, "_").slice(0, 48);
  const candidate = `${prefix}_${cleaned || "item"}`.slice(0, 64);
  return /^[a-zA-Z0-9]/.test(candidate) ? candidate : `n_${candidate.slice(0, 62)}`;
}

function buildWalkthroughFromDb(
  db: DatabaseSync,
  botId: string,
  worktreeId?: string,
): WalkthroughGraph | null {
  const botRow = hasTable(db, "bots")
    ? (db
        .prepare("SELECT bot_id, slug, display_name, role, state FROM bots WHERE bot_id = ?")
        .get(botId) as
        | {
            readonly bot_id: string;
            readonly slug: string;
            readonly display_name: string;
            readonly role: string;
            readonly state: string;
          }
        | undefined)
    : undefined;

  const worktreeRows = hasTable(db, "bot_worktrees")
    ? ((worktreeId
        ? db
            .prepare(
              "SELECT worktree_id, repo_id, slug, status, commit_sha FROM bot_worktrees WHERE bot_id = ? AND worktree_id = ? ORDER BY updated_at DESC LIMIT 20",
            )
            .all(botId, worktreeId)
        : db
            .prepare(
              "SELECT worktree_id, repo_id, slug, status, commit_sha FROM bot_worktrees WHERE bot_id = ? ORDER BY updated_at DESC LIMIT 20",
            )
            .all(botId)) as unknown as Array<{
        readonly worktree_id: string;
        readonly repo_id: string;
        readonly slug: string;
        readonly status: string;
        readonly commit_sha: string;
      }>)
    : [];

  const guardRows = hasTable(db, "bot_guards")
    ? (db
        .prepare("SELECT guard, mode FROM bot_guards WHERE bot_id = ? ORDER BY guard ASC LIMIT 16")
        .all(botId) as unknown as Array<{ readonly guard: string; readonly mode: string }>)
    : [];

  const workflowRows = hasTable(db, "workflow_runs")
    ? (db
        .prepare(
          "SELECT workflow_run_id, workflow_id, status, step_count, completed_steps FROM workflow_runs WHERE bot_id = ? ORDER BY updated_at DESC LIMIT 16",
        )
        .all(botId) as unknown as Array<{
        readonly workflow_run_id: string;
        readonly workflow_id: string;
        readonly status: string;
        readonly step_count: number;
        readonly completed_steps: number;
      }>)
    : [];

  const pageRows = hasTable(db, "bot_pages")
    ? (db
        .prepare(
          "SELECT page_id, title, visibility, current_version FROM bot_pages WHERE bot_id = ? ORDER BY updated_at DESC LIMIT 16",
        )
        .all(botId) as unknown as Array<{
        readonly page_id: string;
        readonly title: string;
        readonly visibility: string;
        readonly current_version: number;
      }>)
    : [];

  const deliverableRows = hasTable(db, "bot_deliverables")
    ? (db
        .prepare(
          "SELECT deliverable_id, type, receipt_state FROM bot_deliverables WHERE bot_id = ? ORDER BY sealed_at DESC LIMIT 16",
        )
        .all(botId) as unknown as Array<{
        readonly deliverable_id: string;
        readonly type: string;
        readonly receipt_state: string;
      }>)
    : [];

  if (
    !botRow &&
    worktreeRows.length === 0 &&
    workflowRows.length === 0 &&
    pageRows.length === 0 &&
    deliverableRows.length === 0
  ) {
    return null;
  }

  const allNodes: WalkthroughNode[] = [];
  const allEdges: WalkthroughEdge[] = [];
  const seenIds = new Set<string>();

  const pushNode = (node: WalkthroughNode): string | null => {
    if (seenIds.has(node.nodeId)) return node.nodeId;
    seenIds.add(node.nodeId);
    allNodes.push(node);
    return node.nodeId;
  };

  const rootId = toSafeNodeId("bot", botId);
  pushNode({
    nodeId: rootId,
    label: (botRow?.display_name ?? botId).slice(0, 96),
    layer: 0,
    kind: "entry",
    filePaths: [`bots/${botId}/SOUL.md`],
    summary: botRow
      ? `${botRow.role} (${botRow.state})`.slice(0, 240)
      : `Bot ${botId} architecture graph`,
  });

  for (const g of guardRows) {
    const id = toSafeNodeId("guard", g.guard);
    pushNode({
      nodeId: id,
      label: g.guard.slice(0, 96),
      layer: 1,
      kind: "guard",
      filePaths: [`bots/${botId}/guards/${g.guard}`],
      summary: `Guard mode: ${g.mode}`.slice(0, 240),
    });
    allEdges.push({ from: rootId, to: id, relation: "enforces" });
  }

  for (const wt of worktreeRows) {
    const id = toSafeNodeId("wt", wt.worktree_id);
    pushNode({
      nodeId: id,
      label: `wt:${wt.slug}`.slice(0, 96),
      layer: 2,
      kind: "module",
      filePaths: [`repos/${wt.repo_id}/worktrees/${wt.slug}`],
      summary: `Worktree ${wt.status} @ ${wt.commit_sha.slice(0, 12)}`.slice(0, 240),
    });
    allEdges.push({ from: rootId, to: id, relation: "worktree" });
  }

  for (const wf of workflowRows) {
    const id = toSafeNodeId("wf", wf.workflow_run_id);
    pushNode({
      nodeId: id,
      label: wf.workflow_id.slice(0, 96),
      layer: 2,
      kind: "module",
      filePaths: [`bots/${botId}/workflows/${wf.workflow_id}`],
      summary: `${wf.status} (${wf.completed_steps}/${wf.step_count} steps)`.slice(0, 240),
    });
    allEdges.push({ from: rootId, to: id, relation: "runs" });
  }

  for (const del of deliverableRows) {
    const id = toSafeNodeId("del", del.deliverable_id);
    pushNode({
      nodeId: id,
      label: `${del.type}:${del.deliverable_id}`.slice(0, 96),
      layer: 3,
      kind: "store",
      filePaths: [`deliverables/${del.deliverable_id}`],
      summary: `Receipt state: ${del.receipt_state}`.slice(0, 240),
    });
    allEdges.push({ from: rootId, to: id, relation: "produces" });
  }

  for (const pg of pageRows) {
    const id = toSafeNodeId("page", pg.page_id);
    pushNode({
      nodeId: id,
      label: pg.title.slice(0, 96),
      layer: 4,
      kind: "ui",
      filePaths: [`bots/${botId}/pages/${pg.page_id}/v${pg.current_version}.json`],
      summary: `Page v${pg.current_version} (${pg.visibility})`.slice(0, 240),
    });
    allEdges.push({ from: rootId, to: id, relation: "renders" });
  }

  const visibleNodes = allNodes.slice(0, MAX_WALKTHROUGH_VISIBLE_NODES);
  const visibleSet = new Set(visibleNodes.map((n) => n.nodeId));
  const visibleEdges = allEdges.filter((e) => visibleSet.has(e.from) && visibleSet.has(e.to));

  return WalkthroughGraphSchema.parse({
    nodes: visibleNodes,
    edges: visibleEdges,
    totalNodeCount: allNodes.length,
  });
}

function mapRoomActiveChainStatus(state: string): "idle" | "running" | "halted_loop" {
  if (state === "HALTED_LOOP" || state === "HALTED_BUDGET") return "halted_loop";
  if (state === "ROUTING" || state === "TURN_ACTIVE" || state === "AWAITING_OWNER") {
    return "running";
  }
  return "idle";
}

function readRoomsFromDb(db: DatabaseSync, botIdFilter?: string): RoomApiSummary[] {
  if (!hasTable(db, "p4_rooms")) return [];
  const memberRows = hasTable(db, "p4_room_members")
    ? (db
        .prepare("SELECT room_id, bot_id, ordinal FROM p4_room_members ORDER BY ordinal ASC")
        .all() as unknown as Array<{
        readonly room_id: string;
        readonly bot_id: string;
        readonly ordinal: number;
      }>)
    : [];
  const membersByRoom = new Map<
    string,
    Array<{ readonly botId: string; readonly ordinal: number }>
  >();
  for (const row of memberRows) {
    const list = membersByRoom.get(row.room_id) ?? [];
    list.push({ botId: row.bot_id, ordinal: Number(row.ordinal) });
    membersByRoom.set(row.room_id, list);
  }
  const roomRows = db
    .prepare(
      `SELECT room_id, name, mode, state, active_chain_id, turn_seq, policy_epoch, max_hops, chain_token_budget
       FROM p4_rooms
       ORDER BY room_id ASC`,
    )
    .all() as unknown as Array<{
    readonly room_id: string;
    readonly name: string;
    readonly mode: "pipeline" | "coordinator" | "standup";
    readonly state: string;
    readonly active_chain_id: string | null;
    readonly turn_seq: number;
    readonly policy_epoch: number;
    readonly max_hops: number;
    readonly chain_token_budget: number;
  }>;

  const out: RoomApiSummary[] = [];
  for (const row of roomRows) {
    const members = membersByRoom.get(row.room_id) ?? [];
    if (botIdFilter && !members.some((m) => m.botId === botIdFilter)) {
      continue;
    }
    out.push({
      roomId: row.room_id,
      name: row.name,
      mode: row.mode,
      state: row.state,
      memberCount: members.length,
      members,
      activeChainId: row.active_chain_id,
      activeChainStatus: mapRoomActiveChainStatus(row.state),
      turnSeq: Number(row.turn_seq),
      policyEpoch: Number(row.policy_epoch),
      maxHops: Number(row.max_hops),
      chainTokenBudget: Number(row.chain_token_budget),
    });
  }
  return out;
}

function readBackupHeaderOnly(filePath: string): Promise<EncryptedBackupHeader | null> {
  return (async () => {
    const st = await lstat(filePath).catch(() => null);
    if (!st || st.isSymbolicLink() || !st.isFile() || st.size < MAGIC_HEADER.length + 4) {
      return null;
    }
    const fh = await open(filePath, "r");
    try {
      const magic = await readExact(fh, MAGIC_HEADER.length, 0);
      if (!magic.equals(MAGIC_HEADER)) return null;
      const lenBuf = await readExact(fh, 4, MAGIC_HEADER.length);
      const headerLen = lenBuf.readUInt32BE(0);
      if (headerLen <= 0 || headerLen > 64 * 1024) return null;
      const headerBuf = await readExact(fh, headerLen, MAGIC_HEADER.length + 4);
      const parsed = EncryptedBackupHeaderSchema.safeParse(JSON.parse(headerBuf.toString("utf8")));
      return parsed.success ? parsed.data : null;
    } catch {
      return null;
    } finally {
      await fh.close();
    }
  })();
}

const WATCH_FETCH_TIMEOUT_MS = 10_000;

function createSsrfSafeWatchFetcher(): WatchFetchPort {
  return {
    async fetchText(url: string): Promise<string> {
      const validated = await assertDestinationAllowed(url);
      const res = await fetch(validated.url.toString(), {
        method: "GET",
        redirect: "error",
        signal: AbortSignal.timeout(WATCH_FETCH_TIMEOUT_MS),
      });
      if (!res.ok) {
        throw new Error(`Watch upstream returned HTTP ${res.status}`);
      }
      const maxBytes = P45_WORKFLOW_LIMITS.maxWatchRawBytes;
      const contentLengthHeader = res.headers.get("content-length");
      if (contentLengthHeader) {
        const declared = Number.parseInt(contentLengthHeader, 10);
        if (Number.isFinite(declared) && declared > maxBytes) {
          await res.body?.cancel().catch(() => undefined);
          throw new Error("Watch response exceeds maximum allowed size");
        }
      }
      if (!res.body) {
        const text = await res.text();
        if (Buffer.byteLength(text, "utf8") > maxBytes) {
          throw new Error("Watch response exceeds maximum allowed size");
        }
        return text;
      }
      const reader = res.body.getReader();
      const chunks: Uint8Array[] = [];
      let totalBytes = 0;
      try {
        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          if (!value) continue;
          totalBytes += value.byteLength;
          if (totalBytes > maxBytes) {
            await reader.cancel().catch(() => undefined);
            throw new Error("Watch response exceeds maximum allowed size");
          }
          chunks.push(value);
        }
      } finally {
        reader.releaseLock();
      }
      return Buffer.concat(chunks.map((chunk) => Buffer.from(chunk))).toString("utf8");
    },
  };
}

function resolveWorktreeAfCompletion(
  db: DatabaseSync,
  worktree: { readonly botId: string; readonly runId: string; readonly repoId: string },
): {
  readonly afCompletionStatus: WorktreeCockpitSnapshot["afCompletionStatus"];
  readonly afRunId: string | null;
  readonly afRunDoneEventSha256: string | null;
} {
  if (!hasTable(db, "af_delegations")) {
    return {
      afCompletionStatus: "pending",
      afRunId: null,
      afRunDoneEventSha256: null,
    };
  }
  const row = db
    .prepare(
      `SELECT af_run_id, status, run_done_event_sha256, receipt_json
       FROM af_delegations
       WHERE bot_id = ? AND run_id = ? AND repo_id = ?
       ORDER BY COALESCE(observed_at, 0) DESC, delegation_id DESC
       LIMIT 1`,
    )
    .get(worktree.botId, worktree.runId, worktree.repoId) as
    | {
        readonly af_run_id: string | null;
        readonly status: string;
        readonly run_done_event_sha256: string | null;
        readonly receipt_json: string | null;
      }
    | undefined;
  if (!row) {
    return {
      afCompletionStatus: "pending",
      afRunId: null,
      afRunDoneEventSha256: null,
    };
  }
  const afRunId =
    typeof row.af_run_id === "string" && row.af_run_id.trim().length > 0 ? row.af_run_id : null;
  const runDoneSha =
    typeof row.run_done_event_sha256 === "string" && SHA256_HEX_RE.test(row.run_done_event_sha256)
      ? row.run_done_event_sha256
      : null;

  if (row.status === "DONE_VERIFIED" && afRunId && runDoneSha && row.receipt_json) {
    try {
      const receipt = JSON.parse(row.receipt_json) as {
        readonly type?: unknown;
        readonly afRunId?: unknown;
        readonly runDoneEventSha256?: unknown;
      };
      if (
        receipt.type === "af_run" &&
        receipt.afRunId === afRunId &&
        receipt.runDoneEventSha256 === runDoneSha
      ) {
        return {
          afCompletionStatus: "run_done_verified",
          afRunId,
          afRunDoneEventSha256: runDoneSha,
        };
      }
    } catch (err) {
      console.error("Failed to parse af_delegation receipt_json", err);
    }
  }

  if (row.status === "RUNNING" || row.status === "SUBMITTED") {
    return { afCompletionStatus: "running", afRunId, afRunDoneEventSha256: null };
  }
  if (row.status === "FAILED") {
    return { afCompletionStatus: "failed", afRunId, afRunDoneEventSha256: null };
  }
  if (row.status === "CANCELLED") {
    return { afCompletionStatus: "aborted", afRunId, afRunDoneEventSha256: null };
  }
  return { afCompletionStatus: "pending", afRunId, afRunDoneEventSha256: null };
}

function parseWatchCursorRow(row: {
  readonly watch_id: string;
  readonly bot_id: string;
  readonly routine_id: string;
  readonly baseline_recorded: number;
  readonly change_seq: number;
  readonly last_digest_sha256: string | null;
  readonly watermark_json: string;
  readonly consecutive_errors: number;
  readonly needs_you_card_id: string | null;
  readonly watch_disabled: number;
  readonly updated_at: number;
}): WatchCursorWithDisabled {
  const parsed = JSON.parse(row.watermark_json) as Record<string, unknown>;
  const safeWatermark: Record<string, string> = Object.create(null) as Record<string, string>;
  for (const [k, v] of Object.entries(parsed)) {
    if (k === "__proto__" || k === "constructor" || k === "prototype") continue;
    if (typeof v === "string") safeWatermark[k] = v;
  }
  return {
    watchId: row.watch_id,
    botId: row.bot_id,
    routineId: row.routine_id,
    baselineRecorded: Number(row.baseline_recorded) === 1,
    changeSeq: Number(row.change_seq),
    lastDigestSha256: row.last_digest_sha256,
    watermark: safeWatermark,
    consecutiveErrors: Number(row.consecutive_errors),
    needsYouCardId: row.needs_you_card_id,
    watchDisabled: Number(row.watch_disabled) === 1,
    updatedAt: Number(row.updated_at),
  };
}

export function createBotsP45Routes(deps: BotsP45RoutesDeps): Hono {
  const clock = deps.nowMs ?? (() => Date.now());
  const streamHub =
    deps.computerStream ??
    createBotComputerStreamHub({
      arbiter: deps.botPlatform?.arbiter,
      takeover: deps.botPlatform?.takeover,
      isEstopActive: () => (deps.db ? isEstopActive(deps.db) : false),
      clock,
    });

  const requireReadActor = (c: Context): BotsP45Actor | Response => {
    const actor = deps.resolveActor(c);
    if (!actor) {
      return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
    }
    return actor;
  };

  const requireMutationActor = (c: Context): BotsP45Actor | Response => {
    const actor = requireReadActor(c);
    if (actor instanceof Response) return actor;
    if (isReadOnlyActor(actor)) {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "Read-only mobile session cannot mutate bot resources",
          },
        },
        403,
      );
    }
    return actor;
  };

  const requireDesktopOwner = (c: Context): BotsP45Actor | Response => {
    const actor = requireReadActor(c);
    if (actor instanceof Response) return actor;
    if (actor.kind !== "desktop_owner" || isReadOnlyActor(actor)) {
      return c.json(
        {
          error: {
            code: "desktop_owner_required",
            message: "This privileged bot operation is restricted to the desktop owner",
          },
        },
        403,
      );
    }
    return actor;
  };

  const parseLibraryQuery = (c: Context, botId?: string) => {
    const rawCategory = c.req.query("category");
    const rawIntegrity = c.req.query("integrity");
    const rawSearch = c.req.query("search");
    const rawLimit = c.req.query("limit");

    const category =
      rawCategory !== undefined && rawCategory.length > 0
        ? LibraryCategorySchema.safeParse(rawCategory)
        : null;
    if (category && !category.success) {
      return { error: "Invalid library category filter" as const };
    }

    const integrity =
      rawIntegrity !== undefined && rawIntegrity.length > 0
        ? LibraryIntegrityStatusSchema.safeParse(rawIntegrity)
        : null;
    if (integrity && !integrity.success) {
      return { error: "Invalid library integrity filter" as const };
    }

    let limit: number | undefined;
    if (rawLimit !== undefined && rawLimit.length > 0) {
      const parsed = Number.parseInt(rawLimit, 10);
      if (!Number.isSafeInteger(parsed) || parsed < 1 || parsed > MAX_RENDERED_LIBRARY_ROWS) {
        return { error: `limit must be between 1 and ${MAX_RENDERED_LIBRARY_ROWS}` as const };
      }
      limit = parsed;
    }

    return {
      query: {
        botId,
        category: category?.success ? category.data : undefined,
        integrity: integrity?.success ? integrity.data : undefined,
        search: rawSearch && rawSearch.length > 0 ? rawSearch.slice(0, 128) : undefined,
        limit,
      },
    };
  };

  const requireHomeDir = (c: Context): string | Response => {
    if (!deps.homeDir) {
      return c.json(
        { error: { code: "home_dir_unavailable", message: "Bot home directory unavailable" } },
        503,
      );
    }
    return resolve(deps.homeDir);
  };

  const requireDb = (c: Context): DatabaseSync | Response => {
    if (!deps.db) {
      return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
    }
    return deps.db;
  };

  return new Hono()
    .get("/library", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const parsed = parseLibraryQuery(c);
      if ("error" in parsed) {
        return c.json({ error: { code: "invalid_library_query", message: parsed.error } }, 400);
      }
      if (!deps.db || !deps.homeDir) {
        return c.json({ entries: [], total: 0 });
      }
      const index = new BotLibraryIndex(deps.db, deps.homeDir);
      const entries = index.query(parsed.query);
      return c.json({ entries, total: entries.length });
    })
    .get("/:botId/library", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const botId = c.req.param("botId");
      const parsed = parseLibraryQuery(c, botId);
      if ("error" in parsed) {
        return c.json({ error: { code: "invalid_library_query", message: parsed.error } }, 400);
      }
      if (!deps.db || !deps.homeDir) {
        return c.json({ botId, entries: [], total: 0 });
      }
      const index = new BotLibraryIndex(deps.db, deps.homeDir);
      const entries = index.query(parsed.query);
      return c.json({ botId, entries, total: entries.length });
    })
    .get("/:botId/pages/:pageId/bundle", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      const homeDir = requireHomeDir(c);
      if (homeDir instanceof Response) return homeDir;

      if (!hasTable(db, "bot_pages")) {
        return c.json({ error: { code: "page_not_found", message: "Page not found" } }, 404);
      }

      const botId = c.req.param("botId");
      const pageId = c.req.param("pageId");
      const nowMs = clock();
      const store = new PageStore(db, homeDir, { ensureSchema: false });
      const record = store.getRecord(pageId);
      if (!record || record.botId !== botId) {
        return c.json({ error: { code: "page_not_found", message: "Page not found" } }, 404);
      }
      if (record.revokedAt !== null) {
        return c.json(
          {
            error: {
              code: "page_revoked",
              message: "Page has been revoked",
              revokedAt: record.revokedAt,
            },
          },
          410,
        );
      }
      if (record.expiresAt !== null && nowMs >= record.expiresAt) {
        return c.json(
          {
            error: {
              code: "page_expired",
              message: "Page has expired",
              expiresAt: record.expiresAt,
            },
          },
          410,
        );
      }

      const viewerIsOwner = actor.kind === "desktop_owner" && actor.id === record.ownerId;
      const readRes = store.readPageForViewer({
        pageId,
        viewerId: actor.id,
        isOwner: viewerIsOwner,
        nowMs,
      });
      if (!readRes.ok) {
        return c.json(
          {
            error: {
              code: readRes.reason,
              message: `Page bundle access rejected: ${readRes.reason}`,
            },
          },
          readRes.status,
        );
      }

      c.header("Content-Security-Policy", readRes.bundle.cspHeader);
      c.header("X-Content-Type-Options", "nosniff");
      return c.json({
        page: {
          pageId: readRes.record.pageId,
          botId: readRes.record.botId,
          ownerId: readRes.record.ownerId,
          title: readRes.record.title,
          sourceKind: readRes.record.sourceKind,
          currentVersion: readRes.record.currentVersion,
          approvedVersion: readRes.record.approvedVersion,
          visibility: readRes.record.visibility,
          expiresAt: readRes.record.expiresAt,
          revokedAt: readRes.record.revokedAt,
          compiledSha256: readRes.record.compiledSha256,
          updatedAt: readRes.record.updatedAt,
        },
        bundle: readRes.bundle,
      });
    })
    .post("/:botId/pages", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      const homeDir = requireHomeDir(c);
      if (homeDir instanceof Response) return homeDir;
      if (isEstopActive(db)) {
        return c.json(
          { error: { code: "E_ESTOP", message: "Page mutation blocked while estop is active" } },
          409,
        );
      }

      const botId = c.req.param("botId");
      if (!SafeEntityIdSchema.safeParse(botId).success) {
        return c.json({ error: { code: "invalid_bot_id", message: "Invalid bot ID" } }, 400);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = SavePageBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_page_request",
              message: parsed.error.issues[0]?.message ?? "Invalid page compile request",
            },
          },
          400,
        );
      }

      const nowMs = clock();
      const store = new PageStore(db, homeDir);
      const existed = Boolean(store.getRecord(parsed.data.pageId));
      try {
        const saved = store.saveCompiledPage({
          ownerId: actor.id,
          compileInput: {
            ...parsed.data,
            botId,
          },
          nowMs,
        });
        deps.broadcaster?.emitPageUpdated({
          pageId: saved.record.pageId,
          botId: saved.record.botId,
          title: saved.record.title,
          visibility: saved.record.visibility,
          action: existed ? "updated" : "created",
          bundleSha256: saved.record.compiledSha256,
          updatedAt: new Date(saved.record.updatedAt).toISOString(),
        });
        c.header("Content-Security-Policy", saved.bundle.cspHeader);
        c.header("X-Content-Type-Options", "nosniff");
        return c.json(
          {
            page: {
              pageId: saved.record.pageId,
              botId: saved.record.botId,
              ownerId: saved.record.ownerId,
              title: saved.record.title,
              sourceKind: saved.record.sourceKind,
              currentVersion: saved.record.currentVersion,
              approvedVersion: saved.record.approvedVersion,
              visibility: saved.record.visibility,
              expiresAt: saved.record.expiresAt,
              revokedAt: saved.record.revokedAt,
              compiledSha256: saved.record.compiledSha256,
              updatedAt: saved.record.updatedAt,
            },
            bundle: saved.bundle,
          },
          existed ? 200 : 201,
        );
      } catch (err) {
        const message = err instanceof Error ? err.message : "Failed to save compiled page";
        const status = message === "page_ownership_mismatch" ? 403 : 400;
        return c.json({ error: { code: "page_save_failed", message } }, status);
      }
    })
    .post("/:botId/pages/:pageId/revoke", (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      const homeDir = requireHomeDir(c);
      if (homeDir instanceof Response) return homeDir;

      if (!hasTable(db, "bot_pages")) {
        return c.json({ error: { code: "page_not_found", message: "Page not found" } }, 404);
      }

      const botId = c.req.param("botId");
      const pageId = c.req.param("pageId");
      const nowMs = clock();
      const store = new PageStore(db, homeDir, { ensureSchema: false });
      const existing = store.getRecord(pageId);
      if (!existing || existing.botId !== botId) {
        return c.json({ error: { code: "page_not_found", message: "Page not found" } }, 404);
      }
      const revoked = store.revokePageShare({
        pageId,
        ownerId: actor.id,
        nowMs,
      });
      if (!revoked) {
        return c.json(
          {
            error: {
              code: "page_ownership_mismatch",
              message: "Only the page owner can revoke this page",
            },
          },
          403,
        );
      }
      deps.broadcaster?.emitPageUpdated({
        pageId: revoked.pageId,
        botId: revoked.botId,
        title: revoked.title,
        visibility: revoked.visibility,
        action: "revoked",
        bundleSha256: revoked.compiledSha256,
        updatedAt: new Date(revoked.updatedAt).toISOString(),
      });
      return c.json({
        revoked: true as const,
        page: {
          pageId: revoked.pageId,
          botId: revoked.botId,
          visibility: revoked.visibility,
          revokedAt: revoked.revokedAt,
          updatedAt: revoked.updatedAt,
        },
      });
    })
    .get("/:botId/walkthrough", async (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const botId = c.req.param("botId");
      const worktreeId = c.req.query("worktreeId") || undefined;

      if (deps.getWalkthroughGraph) {
        const custom = await deps.getWalkthroughGraph(botId, worktreeId);
        if (custom) {
          const validated = WalkthroughGraphSchema.parse(custom);
          return c.json({ botId, worktreeId: worktreeId ?? null, graph: validated });
        }
      }

      if (!deps.db) {
        return c.json({
          botId,
          worktreeId: worktreeId ?? null,
          graph: { nodes: [], edges: [], totalNodeCount: 0 } satisfies WalkthroughGraph,
        });
      }

      const graph = buildWalkthroughFromDb(deps.db, botId, worktreeId);
      if (!graph) {
        return c.json(
          { error: { code: "bot_not_found", message: `Bot "${botId}" not found` } },
          404,
        );
      }
      return c.json({ botId, worktreeId: worktreeId ?? null, graph });
    })
    .get("/:botId/worktrees/:worktreeId/cockpit", async (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      if (!hasTable(db, "bot_worktrees")) {
        return c.json(
          { error: { code: "worktree_not_found", message: "Worktree not found" } },
          404,
        );
      }
      const botId = c.req.param("botId");
      const worktreeId = c.req.param("worktreeId");
      const store = new WorktreeStore(db);
      const worktree = store.getWorktree(worktreeId);
      if (!worktree || worktree.botId !== botId) {
        return c.json(
          { error: { code: "worktree_not_found", message: "Worktree not found" } },
          404,
        );
      }
      const graph = (deps.getWalkthroughGraph
        ? await deps.getWalkthroughGraph(botId, worktreeId)
        : null) ??
        buildWalkthroughFromDb(db, botId, worktreeId) ?? {
          nodes: [],
          edges: [],
          totalNodeCount: 0,
        };
      const followUps = store.listQueuedFollowUps(worktreeId);
      const afCompletion = resolveWorktreeAfCompletion(db, worktree);
      const snapshot: WorktreeCockpitSnapshot = WorktreeCockpitSnapshotSchema.parse({
        worktree,
        afCompletionStatus: afCompletion.afCompletionStatus,
        afRunId: afCompletion.afRunId,
        afRunDoneEventSha256: afCompletion.afRunDoneEventSha256,
        deskPreviewStatus: worktree.status === "RESTORE_QUARANTINE" ? "quarantined" : "none",
        conflictPreview: null,
        graph,
        followUps,
        activeCodingSessionId: null,
        ptyViewer: null,
      });
      return c.json({ snapshot });
    })
    .get("/workflows", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db || !hasTable(deps.db, "workflow_runs")) {
        return c.json({ workflows: [] });
      }
      const botId = c.req.query("botId");
      const rawStatus = c.req.query("status");
      const rawLimit = c.req.query("limit");
      if (rawStatus !== undefined && rawStatus.length > 0) {
        const parsedStatus = WorkflowRunStatusSchema.safeParse(rawStatus);
        if (!parsedStatus.success) {
          return c.json(
            {
              error: { code: "invalid_workflow_status", message: "Invalid workflow status filter" },
            },
            400,
          );
        }
      }
      let limit = 50;
      if (rawLimit !== undefined && rawLimit.length > 0) {
        const parsed = Number.parseInt(rawLimit, 10);
        if (!Number.isSafeInteger(parsed) || parsed < 1 || parsed > 200) {
          return c.json(
            { error: { code: "invalid_limit", message: "limit must be between 1 and 200" } },
            400,
          );
        }
        limit = parsed;
      }

      const clauses: string[] = [];
      const params: Array<string | number> = [];
      if (botId) {
        clauses.push("bot_id = ?");
        params.push(botId);
      }
      if (rawStatus) {
        clauses.push("status = ?");
        params.push(rawStatus);
      }
      const whereSql = clauses.length > 0 ? `WHERE ${clauses.join(" AND ")}` : "";
      const rows = deps.db
        .prepare(
          `SELECT workflow_run_id, workflow_id, definition_version, definition_sha256, bot_id, status,
                  step_count, completed_steps, current_step_index, state_seq, state_json, state_sha256,
                  taint, authority_ceiling, policy_epoch, created_at, updated_at
           FROM workflow_runs
           ${whereSql}
           ORDER BY updated_at DESC, workflow_run_id ASC
           LIMIT ?`,
        )
        .all(...params, limit) as unknown as Array<{
        readonly workflow_run_id: string;
        readonly workflow_id: string;
        readonly definition_version: number;
        readonly definition_sha256: string;
        readonly bot_id: string;
        readonly status: WorkflowRunRecord["status"];
        readonly step_count: number;
        readonly completed_steps: number;
        readonly current_step_index: number;
        readonly state_seq: number;
        readonly state_json: string;
        readonly state_sha256: string;
        readonly taint: 0 | 1;
        readonly authority_ceiling: number;
        readonly policy_epoch: number;
        readonly created_at: number;
        readonly updated_at: number;
      }>;
      const workflows: WorkflowRunRecord[] = rows.map((row) => ({
        workflowRunId: row.workflow_run_id,
        workflowId: row.workflow_id,
        definitionVersion: Number(row.definition_version),
        definitionSha256: row.definition_sha256,
        botId: row.bot_id,
        status: row.status,
        stepCount: Number(row.step_count),
        completedSteps: Number(row.completed_steps),
        currentStepIndex: Number(row.current_step_index),
        stateSeq: Number(row.state_seq),
        stateJson: row.state_json,
        stateSha256: row.state_sha256,
        taint: Number(row.taint) === 1 ? 1 : 0,
        authorityCeiling: Number(row.authority_ceiling),
        policyEpoch: Number(row.policy_epoch),
        createdAt: Number(row.created_at),
        updatedAt: Number(row.updated_at),
      }));
      return c.json({ workflows });
    })
    .post("/workflows", async (c) => {
      const actor = requireMutationActor(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      if (isEstopActive(db)) {
        return c.json(
          {
            error: { code: "E_ESTOP", message: "Workflow creation blocked while estop is active" },
          },
          409,
        );
      }

      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = CreateWorkflowBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_workflow_request",
              message: parsed.error.issues[0]?.message ?? "Invalid workflow request",
            },
          },
          400,
        );
      }

      const data = parsed.data;
      if (data.execute) {
        const hostMode = deps.hostMode?.();
        if (hostMode === "boot-hold") {
          return c.json(
            {
              error: {
                code: "host_boot_hold",
                message: "Host is in boot-hold mode; resume before executing workflows.",
              },
            },
            409,
          );
        }
        if (isHostModeAutoTriggerBlocked(hostMode)) {
          return c.json(
            {
              error: {
                code: "host_mode_blocked",
                message: `Workflow execution blocked while host is in ${hostMode}`,
              },
            },
            409,
          );
        }
      }
      const workflowRunId = data.workflowRunId ?? `wfr_${randomUUID().slice(0, 12)}`;
      const nowMs = clock();
      const effectiveCeiling =
        data.taint === 1 ? Math.min(data.authorityCeiling, 1) : data.authorityCeiling;
      let policyEpoch = data.policyEpoch ?? 1;
      if (data.policyEpoch === undefined && hasTable(db, "bots")) {
        const botRow = db
          .prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?")
          .get(data.definition.botId) as { policy_epoch?: number } | undefined;
        if (typeof botRow?.policy_epoch === "number" && botRow.policy_epoch >= 1) {
          policyEpoch = botRow.policy_epoch;
        }
      }

      try {
        const defStore = new WorkflowDefinitionStore(db);
        defStore.upsertRunDefinition(data.definition, nowMs);

        if (deps.botPlatform?.workflowRunner && data.execute) {
          const outcome = await deps.botPlatform.workflowRunner.startRun({
            workflowRunId,
            definition: data.definition,
            initialState: data.initialState,
            taint: data.taint,
            authorityCeiling: effectiveCeiling,
            policyEpoch,
            nowMs,
          });
          if (outcome.pendingHandoff) {
            deps.botPlatform.handoffConsumer.onHandoffDispatched({
              handoffId: outcome.pendingHandoff.handoffId,
              workflowRunId: outcome.run.workflowRunId,
              stepIndex: outcome.run.currentStepIndex,
              generation: outcome.pendingHandoff.generation,
              kind: outcome.pendingHandoff.kind,
              rawToken: outcome.pendingHandoff.rawToken,
            });
          }
          const sanitizedOutcome = outcome.pendingHandoff
            ? {
                ...outcome,
                pendingHandoff: {
                  handoffId: outcome.pendingHandoff.handoffId,
                  generation: outcome.pendingHandoff.generation,
                  kind: outcome.pendingHandoff.kind,
                },
              }
            : outcome;
          deps.broadcaster?.emitWorkflowUpdated({
            workflowId: outcome.run.workflowId,
            botId: outcome.run.botId,
            runId: outcome.run.workflowRunId,
            state: outcome.run.status,
            updatedAt: new Date(outcome.run.updatedAt).toISOString(),
          });
          return c.json({ workflowRun: outcome.run, outcome: sanitizedOutcome }, 201);
        }
        const store = new WorkflowStore(db);
        const definitionSha256 = computeWorkflowDefinitionSha256(data.definition);
        const workflowRun = store.createRun({
          workflowRunId,
          workflowId: data.definition.workflowId,
          definitionVersion: data.definition.version,
          definitionSha256,
          botId: data.definition.botId,
          stepCount: data.definition.steps.length,
          initialState: data.initialState,
          taint: data.taint,
          authorityCeiling: effectiveCeiling,
          policyEpoch,
          nowMs,
        });
        deps.broadcaster?.emitWorkflowUpdated({
          workflowId: workflowRun.workflowId,
          botId: workflowRun.botId,
          runId: workflowRun.workflowRunId,
          state: workflowRun.status,
          updatedAt: new Date(workflowRun.updatedAt).toISOString(),
        });
        return c.json({ workflowRun }, 201);
      } catch (err) {
        const message = err instanceof Error ? err.message : "Failed to create workflow run";
        if (/UNIQUE constraint/i.test(message)) {
          return c.json({ error: { code: "workflow_run_exists", message } }, 409);
        }
        return c.json({ error: { code: "workflow_execution_failed", message } }, 400);
      }
    })
    .get("/workflows/:runId/steps", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      const runId = c.req.param("runId");
      const store = new WorkflowStore(db);
      const run = store.getRun(runId);
      if (!run) {
        return c.json(
          { error: { code: "workflow_run_not_found", message: "Workflow run not found" } },
          404,
        );
      }
      const execRunId = `${runId}:exec`;
      const execRun = store.getRun(execRunId);
      const targetRunId = execRun ? execRunId : runId;
      const steps = store.listStepExecutionsDetailed(targetRunId);
      const handoffs = store.listHandoffsForRun(targetRunId).map((h) => ({
        handoffId: h.handoffId,
        workflowRunId: h.workflowRunId,
        stepIndex: h.stepIndex,
        generation: h.generation,
        kind: h.kind,
        goalJson: h.goalJson,
        deadlineAt: h.deadlineAt,
        state: h.state,
        escalationCardId: h.escalationCardId,
        resultJson: h.resultJson,
        createdAt: h.createdAt,
        updatedAt: h.updatedAt,
      }));
      return c.json({ workflowRun: run, steps, handoffs });
    })
    .post("/workflows/:runId/cancel", (c) => {
      const actor = requireMutationActor(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      const runId = c.req.param("runId");
      const nowMs = clock();
      const store = new WorkflowStore(db);
      const cancelled = store.cancelRun(runId, nowMs);
      if (!cancelled) {
        return c.json(
          { error: { code: "workflow_run_not_found", message: "Workflow run not found" } },
          404,
        );
      }
      store.cancelRun(`${runId}:exec`, nowMs);
      deps.broadcaster?.emitWorkflowUpdated({
        workflowId: cancelled.workflowId,
        botId: cancelled.botId,
        runId: cancelled.workflowRunId,
        state: cancelled.status,
        updatedAt: new Date(cancelled.updatedAt).toISOString(),
      });
      return c.json({ workflowRun: cancelled });
    })
    .post("/workflows/:runId/handoffs/:handoffId/complete", async (c) => {
      const actor = requireMutationActor(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      if (isEstopActive(db)) {
        return c.json(
          {
            error: { code: "E_ESTOP", message: "Handoff completion blocked while estop is active" },
          },
          409,
        );
      }
      if (!deps.botPlatform?.handoffConsumer) {
        return c.json(
          {
            error: {
              code: "workflow_runner_unavailable",
              message: "Workflow handoff consumer unavailable",
            },
          },
          503,
        );
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = CompleteHandoffBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_handoff_payload",
              message: "Invalid handoff completion payload",
            },
          },
          400,
        );
      }
      const handoffId = c.req.param("handoffId");
      const nowMs = clock();
      try {
        const outcome = await deps.botPlatform.handoffConsumer.completeHandoff({
          handoffId,
          output: parsed.data.output,
          nowMs,
        });
        deps.broadcaster?.emitWorkflowUpdated({
          workflowId: outcome.run.workflowId,
          botId: outcome.run.botId,
          runId: outcome.run.workflowRunId,
          state: outcome.run.status,
          updatedAt: new Date(outcome.run.updatedAt).toISOString(),
        });
        return c.json({ workflowRun: outcome.run, outcome });
      } catch (err) {
        const message = err instanceof Error ? err.message : "Handoff completion failed";
        if (message === "E_ESTOP_ACTIVE") {
          return c.json({ error: { code: "E_ESTOP", message } }, 409);
        }
        if (message === "E_HANDOFF_TOKEN_UNAVAILABLE" || message === "E_WORKFLOW_RUN_NOT_FOUND") {
          return c.json({ error: { code: "handoff_not_found", message } }, 404);
        }
        return c.json({ error: { code: "handoff_completion_failed", message } }, 400);
      }
    })
    .get("/:botId/workflows", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      const botId = c.req.param("botId");
      const defStore = new WorkflowDefinitionStore(db);
      return c.json({ workflows: defStore.list(botId) });
    })
    .post("/:botId/workflows", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      if (isEstopActive(db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "Workflow definition blocked while estop is active",
            },
          },
          409,
        );
      }
      const botId = c.req.param("botId");
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = CreateWorkflowDefinitionBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_workflow_definition",
              message: parsed.error.issues[0]?.message ?? "Invalid workflow definition",
            },
          },
          400,
        );
      }
      if (parsed.data.trigger.type === "schedule") {
        const invalid = cronError(parsed.data.trigger.cron, parsed.data.trigger.timezone);
        if (invalid) {
          return c.json({ error: { code: "invalid_workflow_definition", message: invalid } }, 400);
        }
      }
      const workflowId = parsed.data.workflowId ?? `wf_${randomUUID().slice(0, 12)}`;
      const defParsed = WorkflowDefinitionSchema.safeParse({
        workflowId,
        version: 1,
        botId,
        name: parsed.data.name,
        description: parsed.data.description,
        enabled: parsed.data.enabled,
        trigger: parsed.data.trigger,
        skillIds: parsed.data.skillIds,
        steps: parsed.data.steps,
      } satisfies WorkflowDefinition);
      if (!defParsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_workflow_definition",
              message: defParsed.error.issues[0]?.message ?? "Invalid workflow steps",
            },
          },
          400,
        );
      }
      const defStore = new WorkflowDefinitionStore(db);
      try {
        const created = defStore.create({
          definition: defParsed.data,
          name: parsed.data.name,
          description: parsed.data.description,
          enabled: parsed.data.enabled,
          trigger: parsed.data.trigger,
          skillIds: parsed.data.skillIds,
          nowMs: clock(),
        });
        return c.json({ workflow: created }, 201);
      } catch (err) {
        const message = err instanceof Error ? err.message : "Failed to save workflow definition";
        if (/UNIQUE constraint/i.test(message)) {
          return c.json({ error: { code: "workflow_definition_exists", message } }, 409);
        }
        return c.json({ error: { code: "workflow_definition_failed", message } }, 400);
      }
    })
    .get("/:botId/workflows/:workflowId", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      const botId = c.req.param("botId");
      const workflowId = c.req.param("workflowId");
      const defStore = new WorkflowDefinitionStore(db);
      const record = defStore.get(workflowId);
      if (!record || record.botId !== botId) {
        return c.json(
          { error: { code: "workflow_not_found", message: "Workflow not found" } },
          404,
        );
      }
      return c.json({ workflow: record });
    })
    .patch("/:botId/workflows/:workflowId", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      const botId = c.req.param("botId");
      const workflowId = c.req.param("workflowId");
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = PatchWorkflowDefinitionBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_workflow_definition",
              message: parsed.error.issues[0]?.message ?? "Invalid workflow patch",
            },
          },
          400,
        );
      }
      if (parsed.data.enabled === true && isEstopActive(db)) {
        return c.json(
          { error: { code: "E_ESTOP", message: "Cannot enable workflow while estop is active" } },
          409,
        );
      }
      if (parsed.data.trigger?.type === "schedule") {
        const invalid = cronError(parsed.data.trigger.cron, parsed.data.trigger.timezone);
        if (invalid) {
          return c.json({ error: { code: "invalid_workflow_definition", message: invalid } }, 400);
        }
      }
      const defStore = new WorkflowDefinitionStore(db);
      const existing = defStore.get(workflowId);
      if (!existing || existing.botId !== botId) {
        return c.json(
          { error: { code: "workflow_not_found", message: "Workflow not found" } },
          404,
        );
      }
      try {
        const updated = defStore.update(workflowId, {
          ...parsed.data,
          nowMs: clock(),
        });
        return c.json({ workflow: updated });
      } catch (err) {
        const message = err instanceof Error ? err.message : "Failed to update workflow";
        return c.json({ error: { code: "invalid_workflow_definition", message } }, 400);
      }
    })
    .delete("/:botId/workflows/:workflowId", (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      const botId = c.req.param("botId");
      const workflowId = c.req.param("workflowId");
      const defStore = new WorkflowDefinitionStore(db);
      const existing = defStore.get(workflowId);
      if (!existing || existing.botId !== botId) {
        return c.json(
          { error: { code: "workflow_not_found", message: "Workflow not found" } },
          404,
        );
      }
      defStore.delete(workflowId);
      return c.json({ ok: true as const, workflowId });
    })
    .post("/:botId/workflows/:workflowId/run", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      const hostMode = deps.hostMode?.();
      if (hostMode === "boot-hold") {
        return c.json(
          {
            error: {
              code: "host_boot_hold",
              message: "Host is in boot-hold mode; resume before running workflows.",
            },
          },
          409,
        );
      }
      if (isHostModeAutoTriggerBlocked(hostMode)) {
        return c.json(
          {
            error: {
              code: "host_mode_blocked",
              message: `Workflow run blocked while host is in ${hostMode}`,
            },
          },
          409,
        );
      }
      if (isEstopActive(db)) {
        return c.json(
          { error: { code: "E_ESTOP", message: "Workflow run blocked while estop is active" } },
          409,
        );
      }
      const botId = c.req.param("botId");
      const workflowId = c.req.param("workflowId");
      const defStore = new WorkflowDefinitionStore(db);
      const record = defStore.get(workflowId);
      if (!record || record.botId !== botId) {
        return c.json(
          { error: { code: "workflow_not_found", message: "Workflow not found" } },
          404,
        );
      }
      const rawBody = (await c.req.json().catch(() => ({}))) as unknown;
      const parsed = RunWorkflowDefinitionBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_workflow_run",
              message: parsed.error.issues[0]?.message ?? "Invalid workflow run payload",
            },
          },
          400,
        );
      }
      const nowMs = clock();
      if (parsed.data.dryRun) {
        const stepsPlanned = record.definition.steps.map((step, index) => ({
          stepIndex: index,
          stepName: step.stepName,
          kind: step.kind,
          requiresApproval:
            step.kind === "ask_owner" || step.kind === "review" || step.kind === "delegate_af",
          approvalLabel:
            "approvalLabel" in step && typeof step.approvalLabel === "string"
              ? step.approvalLabel
              : step.kind === "ask_owner"
                ? "승인/거절 필요"
                : step.kind === "delegate_af"
                  ? "코딩 작업 위임 (run.done 완료 검증)"
                  : null,
        }));
        return c.json({
          dryRun: true as const,
          workflowId,
          botId,
          stepsPlanned,
          wouldRequireApproval: stepsPlanned.filter((s) => s.requiresApproval),
        });
      }
      const workflowRunId = parsed.data.workflowRunId ?? `wfr_${randomUUID().slice(0, 12)}`;
      const effectiveCeiling =
        parsed.data.taint === 1
          ? Math.min(parsed.data.authorityCeiling, 1)
          : parsed.data.authorityCeiling;
      let policyEpoch = 1;
      if (hasTable(db, "bots")) {
        const botRow = db.prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?").get(botId) as
          | { policy_epoch?: number }
          | undefined;
        if (typeof botRow?.policy_epoch === "number" && botRow.policy_epoch >= 1) {
          policyEpoch = botRow.policy_epoch;
        }
      }
      if (deps.botPlatform?.workflowRunner) {
        const outcome = await deps.botPlatform.workflowRunner.startRun({
          workflowRunId,
          definition: record.definition,
          initialState: parsed.data.initialState,
          taint: parsed.data.taint,
          authorityCeiling: effectiveCeiling,
          policyEpoch,
          nowMs,
        });
        if (outcome.pendingHandoff) {
          deps.botPlatform.handoffConsumer.onHandoffDispatched({
            handoffId: outcome.pendingHandoff.handoffId,
            workflowRunId: outcome.run.workflowRunId,
            stepIndex: outcome.run.currentStepIndex,
            generation: outcome.pendingHandoff.generation,
            kind: outcome.pendingHandoff.kind,
            rawToken: outcome.pendingHandoff.rawToken,
          });
        }
        const sanitizedOutcome = outcome.pendingHandoff
          ? {
              ...outcome,
              pendingHandoff: {
                handoffId: outcome.pendingHandoff.handoffId,
                generation: outcome.pendingHandoff.generation,
                kind: outcome.pendingHandoff.kind,
              },
            }
          : outcome;
        deps.broadcaster?.emitWorkflowUpdated({
          workflowId: outcome.run.workflowId,
          botId: outcome.run.botId,
          runId: outcome.run.workflowRunId,
          state: outcome.run.status,
          updatedAt: new Date(outcome.run.updatedAt).toISOString(),
        });
        return c.json({ workflowRun: outcome.run, outcome: sanitizedOutcome }, 201);
      }
      const store = new WorkflowStore(db);
      const workflowRun = store.createRun({
        workflowRunId,
        workflowId: record.workflowId,
        definitionVersion: record.version,
        definitionSha256: record.definitionSha256,
        botId,
        stepCount: record.definition.steps.length,
        initialState: parsed.data.initialState,
        taint: parsed.data.taint,
        authorityCeiling: effectiveCeiling,
        policyEpoch,
        nowMs,
      });
      deps.broadcaster?.emitWorkflowUpdated({
        workflowId: workflowRun.workflowId,
        botId: workflowRun.botId,
        runId: workflowRun.workflowRunId,
        state: workflowRun.status,
        updatedAt: new Date(workflowRun.updatedAt).toISOString(),
      });
      return c.json({ workflowRun }, 201);
    })
    .get("/watches", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db || !hasTable(deps.db, "bot_watch_cursors")) {
        return c.json({ watches: [] });
      }
      const botId = c.req.query("botId");
      const routineId = c.req.query("routineId");
      const rawLimit = c.req.query("limit");
      let limit = 100;
      if (rawLimit !== undefined && rawLimit.length > 0) {
        const parsed = Number.parseInt(rawLimit, 10);
        if (!Number.isSafeInteger(parsed) || parsed < 1 || parsed > 200) {
          return c.json(
            { error: { code: "invalid_limit", message: "limit must be between 1 and 200" } },
            400,
          );
        }
        limit = parsed;
      }

      const clauses: string[] = [];
      const params: Array<string | number> = [];
      if (botId) {
        clauses.push("bot_id = ?");
        params.push(botId);
      }
      if (routineId) {
        clauses.push("routine_id = ?");
        params.push(routineId);
      }
      const whereSql = clauses.length > 0 ? `WHERE ${clauses.join(" AND ")}` : "";
      const rows = deps.db
        .prepare(
          `SELECT watch_id, bot_id, routine_id, baseline_recorded, change_seq, last_digest_sha256,
                  watermark_json, consecutive_errors, needs_you_card_id, watch_disabled, updated_at
           FROM bot_watch_cursors
           ${whereSql}
           ORDER BY updated_at DESC, watch_id ASC
           LIMIT ?`,
        )
        .all(...params, limit) as unknown as Array<{
        readonly watch_id: string;
        readonly bot_id: string;
        readonly routine_id: string;
        readonly baseline_recorded: number;
        readonly change_seq: number;
        readonly last_digest_sha256: string | null;
        readonly watermark_json: string;
        readonly consecutive_errors: number;
        readonly needs_you_card_id: string | null;
        readonly watch_disabled: number;
        readonly updated_at: number;
      }>;
      const watches = rows.map(parseWatchCursorRow);
      return c.json({ watches });
    })
    .post("/watches", async (c) => {
      const actor = requireMutationActor(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      if (isEstopActive(db)) {
        return c.json(
          { error: { code: "E_ESTOP", message: "Watch mutation blocked while estop is active" } },
          409,
        );
      }

      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = WatchMutationBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_watch_request",
              message: parsed.error.issues[0]?.message ?? "Invalid watch request",
            },
          },
          400,
        );
      }

      const outbox = new OccurrenceOutbox(db);
      const nowMs = clock();
      if (parsed.data.action === "set_disabled") {
        const updated = outbox.setWatchDisabled(parsed.data.watchId, parsed.data.disabled, nowMs);
        if (!updated) {
          return c.json(
            { error: { code: "watch_not_found", message: "Watch cursor not found" } },
            404,
          );
        }
        const watchCursor = outbox.getWatchCursor(parsed.data.watchId);
        if (watchCursor) {
          deps.broadcaster?.emitBotUpdated({
            botId: watchCursor.botId,
            action: "updated",
          });
        }
        return c.json({
          watchId: parsed.data.watchId,
          watchDisabled: parsed.data.disabled,
          updated: true as const,
        });
      }

      const evaluator = new WatchEvaluator({
        outbox,
        fetcher: deps.watchFetcher ?? createSsrfSafeWatchFetcher(),
        onCreateNeedsYouCard: () => undefined,
        ...(deps.botPlatform
          ? {
              subscriptions: deps.botPlatform.subscriptions,
              pipeline: deps.botPlatform.triggerPipeline,
            }
          : {}),
      });
      const hostMode = deps.hostMode?.();
      if (hostMode === "boot-hold") {
        return c.json(
          {
            error: {
              code: "host_boot_hold",
              message: "Host is in boot-hold mode; resume before evaluating watches.",
            },
          },
          409,
        );
      }
      if (isHostModeAutoTriggerBlocked(hostMode)) {
        return c.json(
          {
            error: {
              code: "host_mode_blocked",
              message: `Watch evaluation blocked while host is in ${hostMode}`,
            },
          },
          409,
        );
      }
      const result = await evaluator.evaluateTick(parsed.data.spec, nowMs);
      const cursor = outbox.getWatchCursor(parsed.data.spec.watchId);
      deps.broadcaster?.emitBotUpdated({
        botId: parsed.data.spec.botId,
        action: "updated",
      });
      const statusCode = result.outcome === "baseline_recorded" ? 201 : 200;
      return c.json({ result, cursor }, statusCode);
    })
    .get("/rooms", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) return c.json({ rooms: [] });
      const botId = c.req.query("botId") || undefined;
      const rooms = readRoomsFromDb(deps.db, botId);
      return c.json({ rooms });
    })
    .post("/rooms", async (c) => {
      const actor = requireMutationActor(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      if (isEstopActive(db)) {
        return c.json(
          { error: { code: "E_ESTOP", message: "Room creation blocked while estop is active" } },
          409,
        );
      }

      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = CreateRoomBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_room_request",
              message: parsed.error.issues[0]?.message ?? "Invalid room creation request",
            },
          },
          400,
        );
      }

      const data = parsed.data;
      const roomId = data.roomId ?? `room_${randomUUID().slice(0, 12)}`;
      const router = new RoomRouter({ db, now: clock });

      if (hasTable(db, "bots")) {
        for (const memberBotId of data.memberBotIds) {
          const existingRoomBot = db
            .prepare("SELECT 1 AS hit FROM p4_room_bots WHERE bot_id = ?")
            .get(memberBotId);
          if (existingRoomBot) continue;
          const botRow = db
            .prepare("SELECT bot_id, slug, autonomy_level, kind FROM bots WHERE bot_id = ?")
            .get(memberBotId) as
            | {
                readonly bot_id: string;
                readonly slug: string;
                readonly autonomy_level: number;
                readonly kind: string;
              }
            | undefined;
          if (botRow) {
            const clampedLevel = (
              botRow.autonomy_level >= 0 && botRow.autonomy_level <= 3 ? botRow.autonomy_level : 0
            ) as AutonomyLevel;
            router.registerBot({
              botId: botRow.bot_id,
              slug: botRow.slug,
              autonomyLevel: clampedLevel,
              isPrimary: botRow.kind === "primary",
            });
          }
        }
      }

      try {
        const snapshot = router.createRoom({
          roomId,
          name: data.name,
          mode: data.mode,
          coordinatorBotId: data.coordinatorBotId ?? null,
          maxHops: data.maxHops,
          chainTokenBudget: data.chainTokenBudget,
          members: data.memberBotIds.map((botId, ordinal) => ({ botId, ordinal })),
        });
        const room: RoomApiSummary = {
          roomId: snapshot.roomId,
          name: snapshot.name,
          mode: snapshot.mode,
          state: snapshot.state,
          memberCount: data.memberBotIds.length,
          members: data.memberBotIds.map((botId, ordinal) => ({ botId, ordinal })),
          activeChainId: snapshot.activeChainId,
          activeChainStatus: mapRoomActiveChainStatus(snapshot.state),
          turnSeq: snapshot.turnSeq,
          policyEpoch: snapshot.policyEpoch,
          maxHops: snapshot.maxHops,
          chainTokenBudget: snapshot.chainTokenBudget,
        };
        for (const memberBotId of new Set(data.memberBotIds)) {
          deps.broadcaster?.emitBotUpdated({
            botId: memberBotId,
            action: "updated",
          });
        }
        return c.json({ room }, 201);
      } catch (err) {
        if (err instanceof RoomRouterError) {
          const status = err.code === "room_exists" ? 409 : 400;
          return c.json({ error: { code: err.code, message: err.message } }, status);
        }
        throw err;
      }
    })
    .get("/media-slots", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db || !hasTable(deps.db, "bot_external_effects")) {
        return c.json({ slots: [], budget: null });
      }
      const botId = c.req.query("botId") || undefined;
      const runId = c.req.query("runId") || undefined;
      const rawState = c.req.query("state");

      const ledger = new MediaSlotLedger({ db: deps.db, nowMs: clock });
      let slots: ExternalEffectRecord[];
      if (runId) {
        slots = ledger.listByRun(runId);
        if (botId) {
          slots = slots.filter((item) => item.botId === botId);
        }
        if (rawState) {
          const parsedState = P45ExternalEffectStateSchema.safeParse(rawState);
          if (!parsedState.success) {
            return c.json(
              { error: { code: "invalid_media_slot_state", message: "Invalid media slot state" } },
              400,
            );
          }
          slots = slots.filter((item) => item.state === parsedState.data);
        }
      } else {
        let states: ReadonlyArray<ExternalEffectRecord["state"]> = [
          "reserved",
          "submitted",
          "committed",
          "uncertain",
          "released",
        ];
        if (rawState) {
          const parsedState = P45ExternalEffectStateSchema.safeParse(rawState);
          if (!parsedState.success) {
            return c.json(
              { error: { code: "invalid_media_slot_state", message: "Invalid media slot state" } },
              400,
            );
          }
          states = [parsedState.data];
        }
        slots = ledger.listByStates(states, botId);
      }
      const budget: BotEffectBudgetSummary | null = botId ? ledger.getBudgetUsage(botId) : null;
      return c.json({ slots, budget });
    })
    .post("/media-slots", async (c) => {
      const actor = requireMutationActor(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      if (isEstopActive(db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "Media slot mutation blocked while estop is active",
            },
          },
          409,
        );
      }

      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = MediaSlotMutationBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_media_slot_request",
              message: parsed.error.issues[0]?.message ?? "Invalid media slot request",
            },
          },
          400,
        );
      }

      const ledger = new MediaSlotLedger({ db, nowMs: clock });
      const body = parsed.data;
      try {
        if (body.action === "reserve") {
          const res = ledger.reserveEffect({
            botId: body.botId,
            runId: body.runId,
            slotIndex: body.slotIndex,
            kind: body.kind,
            accountId: body.accountId,
            targetChannelOrRecipient: body.targetChannelOrRecipient,
            approvedIntentSha256: body.approvedIntentSha256,
            artifactSha256: body.artifactSha256,
            estimatedCostMicros: body.estimatedCostMicros,
            budgetCeilingMicros: body.budgetCeilingMicros,
            maxSlotsPerRun: body.maxSlotsPerRun,
            nowMs: clock(),
          });
          const budget = ledger.getBudgetUsage(body.botId);
          if (res.status === "reserved") {
            return c.json({ status: res.status, record: res.record, budget }, 201);
          }
          if (res.status === "already_reserved" || res.status === "already_committed") {
            return c.json({ status: res.status, record: res.record, budget }, 200);
          }
          return c.json(
            {
              error: {
                code: res.status,
                message:
                  "message" in res
                    ? res.message
                    : `Effect ${res.record.effectId} is blocked in state ${res.record.state}`,
              },
              status: res.status,
              budget,
            },
            409,
          );
        }

        if (body.action === "submit") {
          const record = ledger.markSubmitted(body.effectId, {
            remoteJobId: body.remoteJobId,
            nowMs: clock(),
          });
          return c.json({
            status: "submitted" as const,
            record,
            budget: ledger.getBudgetUsage(record.botId),
          });
        }
        if (body.action === "commit") {
          const record = ledger.markCommitted(body.effectId, {
            remoteReceiptId: body.remoteReceiptId,
            confirmedCostMicros: body.confirmedCostMicros,
            remoteJobId: body.remoteJobId,
            nowMs: clock(),
          });
          return c.json({
            status: "committed" as const,
            record,
            budget: ledger.getBudgetUsage(record.botId),
          });
        }
        if (body.action === "uncertain") {
          const record = ledger.markUncertain(body.effectId, {
            remoteJobId: body.remoteJobId,
            nowMs: clock(),
          });
          return c.json({
            status: "uncertain" as const,
            record,
            budget: ledger.getBudgetUsage(record.botId),
          });
        }
        const record = ledger.releaseReservation(body.effectId, clock());
        return c.json({
          status: "released" as const,
          record,
          budget: ledger.getBudgetUsage(record.botId),
        });
      } catch (err) {
        const message = err instanceof Error ? err.message : "Media slot state transition failed";
        return c.json({ error: { code: "media_slot_transition_failed", message } }, 409);
      }
    })
    .get("/backups", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const homeDir = requireHomeDir(c);
      if (homeDir instanceof Response) return homeDir;

      const backupsDir = resolve(homeDir, "backups");
      const dirStat = await lstat(backupsDir).catch(() => null);
      if (!dirStat || dirStat.isSymbolicLink() || !dirStat.isDirectory()) {
        return c.json({ backups: [] });
      }
      const names = await readdir(backupsDir);
      const entries: BackupListEntry[] = [];
      for (const name of names.sort()) {
        if (!SAFE_BACKUP_FILENAME_RE.test(name)) continue;
        const abs = join(backupsDir, name);
        const st = await lstat(abs).catch(() => null);
        if (!st || st.isSymbolicLink() || !st.isFile()) continue;
        const header = await readBackupHeaderOnly(abs);
        if (!header) continue;
        entries.push({
          fileName: name,
          sizeBytes: st.size,
          modifiedAt: Math.floor(st.mtimeMs),
          header,
        });
      }
      entries.sort((a, b) => b.modifiedAt - a.modifiedAt || a.fileName.localeCompare(b.fileName));
      return c.json({ backups: entries });
    })
    .post("/backups", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const homeDir = requireHomeDir(c);
      if (homeDir instanceof Response) return homeDir;

      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = CreateBackupBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_backup_request",
              message: parsed.error.issues[0]?.message ?? "Invalid backup creation request",
            },
          },
          400,
        );
      }
      if ([...parsed.data.passphrase].length < MIN_BACKUP_PASSPHRASE_LENGTH) {
        return c.json(
          {
            error: {
              code: "passphrase_too_short",
              message: `Passphrase must be at least ${MIN_BACKUP_PASSPHRASE_LENGTH} characters`,
            },
          },
          400,
        );
      }

      const backupsDir = resolve(homeDir, "backups");
      await mkdir(backupsDir, { recursive: true, mode: 0o700 });
      const fileName =
        parsed.data.fileName ??
        `agentflow-backup-${new Date(clock()).toISOString().replace(/[:.]/g, "-")}-${randomUUID().slice(0, 6)}.afbk`;
      const outputFilePath = join(backupsDir, basename(fileName));

      try {
        const result = await createEncryptedBackup({
          sourceDir: homeDir,
          outputFilePath,
          passphrase: parsed.data.passphrase,
          includeVault: parsed.data.includeVault,
          chunkSizeBytes: parsed.data.chunkSizeBytes,
          now: () => new Date(clock()),
        });
        return c.json(
          {
            fileName: basename(outputFilePath),
            header: result.header,
            fileCount: result.manifest.files.length,
            bundleBytes: result.bundleBytes,
            excludedCount: result.excludedPaths.length,
          },
          201,
        );
      } catch (err) {
        const message = err instanceof Error ? err.message : "Failed to create encrypted backup";
        const status = /already exists/i.test(message) ? 409 : 400;
        return c.json({ error: { code: "backup_create_failed", message } }, status);
      }
    })
    .post("/backups/restore", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const homeDir = requireHomeDir(c);
      if (homeDir instanceof Response) return homeDir;

      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = RestoreBackupBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_restore_request",
              message: parsed.error.issues[0]?.message ?? "Invalid backup restore request",
            },
          },
          400,
        );
      }

      const backupsDir = resolve(homeDir, "backups");
      const bundleFilePath = join(backupsDir, basename(parsed.data.fileName));
      const bundleStat = await lstat(bundleFilePath).catch(() => null);
      if (!bundleStat || bundleStat.isSymbolicLink() || !bundleStat.isFile()) {
        return c.json(
          { error: { code: "backup_not_found", message: "Encrypted backup file not found" } },
          404,
        );
      }

      try {
        const liveDb = deps.db;
        const liveContext = liveDb ? lookupLiveServerContextForDb(liveDb) : undefined;
        const liveServerLock = deps.liveServerLock ?? liveContext?.proof;
        const liveSafetyStateReader = liveDb
          ? () => readSafetyStateFromDb(liveDb)
          : liveContext?.readSafetyState;
        const result = await restoreEncryptedBackup({
          bundleFilePath,
          targetDir: parsed.data.targetDir,
          passphrase: parsed.data.passphrase,
          liveHomeDir: homeDir,
          ...(liveServerLock ? { liveServerLock } : {}),
          ...(liveSafetyStateReader ? { liveSafetyStateReader } : {}),
          livePolicyEpochs: parsed.data.livePolicyEpochs,
          liveEstopActive: liveDb ? isEstopActive(liveDb) : undefined,
        });
        return c.json({
          header: result.header,
          restoredFileCount: result.restoredFileCount,
          sqliteSanitization: result.sqliteSanitization ?? null,
          postRestoreState: result.postRestoreState ?? null,
        });
      } catch (err) {
        const message = err instanceof Error ? err.message : "Failed to restore encrypted backup";
        const status = /passphrase|decrypt|auth|integrity|mismatch/i.test(message)
          ? 403
          : /non-empty|lock|running/i.test(message)
            ? 409
            : 400;
        return c.json({ error: { code: "backup_restore_failed", message } }, status);
      }
    })
    .post("/:botId/skills/staged/:stagingId/promote", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      if (isEstopActive(db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "Staged skill promotion blocked while estop is active",
            },
          },
          409,
        );
      }
      const botPlatform = deps.botPlatform;
      if (!botPlatform) {
        return c.json(
          { error: { code: "platform_unavailable", message: "Bot platform wiring unavailable" } },
          503,
        );
      }
      const botId = c.req.param("botId");
      const stagingId = c.req.param("stagingId");
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = PromoteStagedSkillBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_skill_promote_request",
              message: parsed.error.issues[0]?.message ?? "Invalid skill promotion request",
            },
          },
          400,
        );
      }
      const staged = botPlatform.skillStaging.getStagedSkill(stagingId);
      if (!staged || staged.botId !== botId) {
        return c.json(
          { error: { code: "staging_not_found", message: "Staged skill not found" } },
          404,
        );
      }
      const botRow = db.prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?").get(botId) as
        | { readonly policy_epoch: number }
        | undefined;
      if (!botRow) {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      const policyEpoch = parsed.data.policyEpoch ?? botRow.policy_epoch;
      const promoted = botPlatform.promoteAndActivateStagedSkill({
        stagingId,
        approvalId: parsed.data.approvalId,
        runId: parsed.data.runId,
        skillId: parsed.data.skillId,
        gitCommit: parsed.data.gitCommit,
        policyEpoch,
      });
      if (!promoted.ok) {
        const status =
          promoted.code === "staging_not_found"
            ? 404
            : promoted.code === "estop_active" || promoted.code === "staging_not_verified"
              ? 409
              : 403;
        return c.json(
          {
            error: {
              code: promoted.code,
              message: `Staged skill promotion failed: ${promoted.code}`,
            },
          },
          status,
        );
      }
      deps.broadcaster?.emitApprovalResolved({
        approvalId: parsed.data.approvalId,
        botId,
        runId: parsed.data.runId,
        status: "consumed",
        channel: "desktop",
        resolvedBy: actor.id,
        policyEpoch,
      });
      deps.broadcaster?.emitBotUpdated({
        botId,
        action: "updated",
      });
      return c.json({
        promoted: true as const,
        botId,
        stagingId,
        skillId: promoted.skillId,
        treeSha256: promoted.treeSha256,
        isDynamic: promoted.isDynamic,
        activated: promoted.activated,
      });
    })
    .post("/:botId/mcp-connectors", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      const db = requireDb(c);
      if (db instanceof Response) return db;
      if (isEstopActive(db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "MCP connector registration blocked while estop is active",
            },
          },
          409,
        );
      }
      const botPlatform = deps.botPlatform;
      if (!botPlatform) {
        return c.json(
          { error: { code: "platform_unavailable", message: "Bot platform wiring unavailable" } },
          503,
        );
      }
      const botId = c.req.param("botId");
      const botRow = db.prepare("SELECT bot_id FROM bots WHERE bot_id = ?").get(botId) as
        | { readonly bot_id: string }
        | undefined;
      if (!botRow) {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = RegisterMcpConnectorBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_mcp_connector",
              message: parsed.error.issues[0]?.message ?? "Invalid MCP connector request",
            },
          },
          400,
        );
      }
      const { connectorId, url, headers, verifiedReadOnly, protocolVersion } = parsed.data;
      if (connectorId === "desk") {
        return c.json(
          {
            error: {
              code: "reserved_connector_id",
              message: "Connector id 'desk' is reserved for the local Desk MCP server",
            },
          },
          400,
        );
      }
      const configPayloadObj = {
        serverId: connectorId,
        url,
        ...(headers ? { headers } : {}),
        ...(protocolVersion ? { protocolVersion } : {}),
      };
      const configPayload = JSON.stringify(configPayloadObj);
      const connectorVault =
        botPlatform.connectorVault ??
        (deps.homeDir ? new ConnectorSecretVault({ homeDir: deps.homeDir }) : undefined);
      let storedVaultRef: string;
      if (connectorVault) {
        const sealed = await connectorVault.putJson(
          `mcp.${botId}.${connectorId}`,
          configPayloadObj,
        );
        storedVaultRef = sealed.vaultRef;
      } else {
        const vaultPut = botPlatform.ports.vault.put(Buffer.from(configPayload, "utf8"));
        storedVaultRef = vaultPut.vaultRef.startsWith("vault:")
          ? vaultPut.vaultRef
          : `vault:${vaultPut.vaultRef}`;
      }
      const manifestSha =
        parsed.data.toolManifestSha256 ??
        createHash("sha256").update(configPayload, "utf8").digest("hex");
      db.prepare(
        `INSERT INTO bot_connections (bot_id, connector_id, tool_manifest_sha256, verified_read_only, vault_ref)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(bot_id, connector_id) DO UPDATE SET
           tool_manifest_sha256 = excluded.tool_manifest_sha256,
           verified_read_only = excluded.verified_read_only,
           vault_ref = excluded.vault_ref`,
      ).run(botId, connectorId, manifestSha, verifiedReadOnly ? 1 : 0, storedVaultRef);

      try {
        const capabilities = await botPlatform.discoverAndRegisterMcpEndpoint(connectorId, {
          url,
          ...(headers ? { headers } : {}),
          ...(protocolVersion ? { protocolVersion } : {}),
        });
        deps.broadcaster?.emitBotUpdated({ botId, action: "updated" });
        return c.json(
          {
            ok: true as const,
            botId,
            connectorId,
            vaultRef: storedVaultRef,
            discovered: true as const,
            capabilities,
          },
          201,
        );
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        console.warn(`MCP connector discovery failed for '${connectorId}': ${message}`);
        deps.broadcaster?.emitBotUpdated({ botId, action: "updated" });
        return c.json(
          {
            ok: true as const,
            botId,
            connectorId,
            vaultRef: storedVaultRef,
            discovered: false as const,
            discoveryError: message,
          },
          201,
        );
      }
    })
    .get("/:botId/computer/stream", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const botId = c.req.param("botId");
      const once = c.req.query("once") === "1" || c.req.query("once") === "true";
      return createComputerSseResponse({
        hub: streamHub,
        botId,
        signal: c.req.raw.signal,
        heartbeatIntervalMs: deps.heartbeatIntervalMs,
        once,
      });
    });
}

export function registerBotsP45Routes(
  app: Hono,
  deps: BotsP45RoutesDeps,
  basePath = "/bots",
): Hono {
  app.route(basePath, createBotsP45Routes(deps));
  return app;
}
