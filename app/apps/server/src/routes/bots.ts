import { createHash, randomUUID } from "node:crypto";
import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import {
  BotOneShotTimeoutMs,
  type HostMode,
  RoutineSafeDryRunResultSchema,
} from "@codeden/contracts";
import {
  ActionClassSchema,
  ActionTicketSchema,
  AutonomyLevelSchema,
  BotKindSchema,
  BotSlugSchema,
  CommitInstallRequestSchema,
  CreateBotRoutineRequestSchema,
  ExecTierSchema,
  GuardKeySchema,
  GuardModeSchema,
  ImportBundleFileSchema,
  ImportFormatSchema,
  P45_SKILL_LIMITS,
  P45DeliverableTypeSchema,
  PatchBotRoutineRequestSchema,
  ProviderBindingSchema,
  type RegisteredTool,
  Sha256HexSchema,
  SkillIdSchema,
  VaultRefSchema,
  validateProviderEndpoint,
} from "@codeden/contracts/bots";
import { scopeTierForProvider } from "@codeden/providers";
import {
  buildSkillManifestFromBuffers,
  getReviewedRelease,
  validateDeskSkillDocument,
} from "@codeden/skill-bundle";
import { type Context, Hono } from "hono";
import { z } from "zod";
import type { ProjectionDb } from "../af/projection-db";
import {
  AF_SCOPED_WORKER_PROVIDERS,
  DEFAULT_AF_DELEGATION_COMPOSITION,
} from "../bots/af-delegation/af-delegation";
import {
  type AfDelegationHostCapabilities,
  type HostContainmentMechanism,
  probeDelegationHostCapabilities,
} from "../bots/af-delegation/delegation-capabilities";
import { isNonExternalAgentProvider } from "../bots/board/work-board-service";
import { SqliteEstopStore } from "../bots/box/harness-gate";
import type { BotBrowserManager } from "../bots/browser/manager";
import { TakeoverTransitionError } from "../bots/computer/takeover-fsm";
import {
  BiometricChallenges,
  estopReleaseSubject,
  NO_PAYLOAD_SHA,
  ticketSubject,
  verifyBiometricSignature,
} from "../bots/core/biometric-signing";
import {
  type ApprovalSummaryView,
  composeApprovalSummaryView,
  readApprovalSummaries,
} from "../bots/core/bot-approval-summary";
import {
  approveRequestRecord,
  consumeApprovalRecord,
  createApprovalRequestRecord,
} from "../bots/core/bot-approvals-store";
import {
  ensureBotConversation,
  getBotPendingActionByApprovalId,
  listBotChatMessages,
} from "../bots/core/bot-chat-store";
import { loadBotCapabilities, loadBotConnections, loadBotGuards } from "../bots/core/bot-snapshot";
import { BotStore } from "../bots/core/bot-store";
import {
  BotStoreError,
  isEstopFlagActive as isBotEstopFlagActive,
} from "../bots/core/bot-validation";
import { consumeGenUiSubmission } from "../bots/genui/genui-store";
import { validateSelectableExecHost } from "../bots/hosts/exec-hosts";
import type { LinkFetchFn } from "../bots/import/from-link";
import {
  type ActionRiskClass,
  ActionTicketActionSchema,
} from "../bots/omnichannel/omnichannel-tickets";
import { type BotPlatformWiring, engageBotPlatformEstop } from "../bots/p45-wiring/adapters";
import { type P45RunDriver, pollDueScheduledBotRoutines } from "../bots/p45-wiring/run-driver";
import { MemoryArtifactVault } from "../bots/receipts/receipt-validators";
import {
  type BotActionExecutor,
  consumeAndExecutePendingAction,
} from "../bots/runtime/action-policy-gate";
import { executeBotChatTurn } from "../bots/runtime/bot-chat-runtime";
import {
  type BotMediaExecutionOptions,
  BotModelExecutionError,
  type BotModelExecutor,
  type CreateRunnerBotModelExecutorOptions,
  createCompositeBotModelExecutor,
  createRunnerBotModelExecutor,
  executeBotRunLive,
  listBotRuns,
  loadBotRoutinesSummary,
  toggleBotRoutine,
} from "../bots/runtime/bot-dispatch";
import {
  finalizeCodingDelegationOutcome,
  readBotProviderPreferenceFromDb,
  reconstructPersistedPrompt,
  resolveBotInstructionsMd,
} from "../bots/runtime/bot-live-run";
import {
  appendPromptChunks,
  buildPromptPreview,
  createBotRunRuntime,
  mapRoleToRunDomain,
  storeDeliverableArtifact,
} from "../bots/runtime/bot-run-shared";
import { createHttpTextBotModelExecutor } from "../bots/runtime/http-text-executor";
import { applyUiLocaleInstructions } from "../bots/runtime/locale-instructions";
import type { ProjectCatalogPort } from "../bots/runtime/project-discovery";
import {
  type SkillReleaseBinding,
  verifyDeskReleaseBinding,
} from "../bots/runtime/qa-summary-tool";
import { recordReworkInstruction } from "../bots/runtime/rework-instruction";
import {
  BotRunRuntime,
  computeNeedsYouResumePayloadSha256,
  InvalidRunTransitionError,
  runInSavepointTx,
} from "../bots/runtime/run-fsm";
import { resumeRunWithOwnerInput } from "../bots/runtime/run-resume";
import { BUILTIN_SCENARIO_PACK_IDS, BUILTIN_SCENARIO_PACKS } from "../bots/scenarios/builtin-packs";
import {
  autoPinBuiltinPackSkills,
  BuiltinSkillAutoPinError,
  readVerifiedBuiltinSkillMd,
} from "../bots/scenarios/builtin-skill-autopin";
import {
  BUILTIN_SKILL_EXPECTED_TREES,
  BUILTIN_SKILL_GIT_COMMIT,
  type BuiltinSkillId,
  CONNECTOR_REQUIRED_CAPABILITIES,
  getBuiltinTemplate,
  getFirstChatOnboardingProposal,
  loadPinnedBuiltinSkill,
} from "../bots/scenarios/builtin-template-catalog";
import { ProgressiveSkillLoader } from "../bots/scenarios/progressive-skill-loader";
import {
  approveOwnerInstallApproval,
  consumeOwnerInstallApproval,
  createOwnerInstallApproval,
  ScenarioImporter,
} from "../bots/scenarios/scenario-importer";
import { defaultP45SecretScanner, sha256Hex } from "../bots/scenarios/scenario-ports";
import { ScenarioStore } from "../bots/scenarios/scenario-store";
import {
  type BotSkillCatalogRecord,
  SkillCatalogStore,
  SkillPinConflictError,
} from "../bots/scenarios/skill-catalog-store";
import { parseSkillMarkdown } from "../bots/scenarios/skill-frontmatter";
import { createFsSkillTreeReader } from "../bots/scenarios/skill-tree-verify";
import {
  type BotWorktreeManager,
  BotWorktreeManagerError,
} from "../bots/worktrees/bot-worktree-manager";
import { WorktreeStore, WorktreeStoreError } from "../bots/worktrees/worktree-store";
import { ConnectorStore } from "../channels/connector-store";
import { isHostModeAutoTriggerBlocked } from "../host/host-mode";
import type { McpTokenStore } from "../mcp/tokens";
import type { QaSummaryReadPort } from "../qa/service";
import type { BotRealtimeBroadcaster } from "../realtime/bot-events";
import type { PinnedHttpTransport } from "../security/pinned-https-stream";
import type { SsrfPolicyOptions } from "../security/ssrf-policy";
import { cronError, machineTimezone, nextOccurrence } from "../services/automations/cron";
import type { RunnerPort, RunnerRouter } from "../services/runner-port";
import type { SecretStore } from "../services/secrets";
import type { SettingsStore } from "../settings-store";
import { createBotsTemplatesRoutes } from "./bots-templates";

export interface BotRouteActor {
  readonly kind: "desktop_owner" | "mobile_owner" | "mobile_readonly";
  readonly id: string;
}

export interface RoutineScheduleEntry {
  readonly botId: string;
  readonly routineId: string;
  readonly cron: string | null;
  readonly timezone: string;
  readonly nextRunAtMs: number | null;
  readonly paused: boolean;
}

export interface BotsRoutesDeps {
  /** The biometric-bound public key a paired device registered (base64 SPKI), if any. */
  readonly biometricKeyFor?: (deviceId: string) => string | undefined;
  /** Model executor for the turn that follows owner input; built from the runner when absent. */
  readonly ownerInputExecutor?: BotModelExecutor;
  readonly db?: DatabaseSync;
  readonly runDriver?: P45RunDriver;
  readonly botBrowserManager?: BotBrowserManager;
  readonly botPlatform?: BotPlatformWiring;
  readonly worktreeManager?: BotWorktreeManager;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly runner?: RunnerPort;
  readonly runners?: RunnerRouter;
  readonly mcpTokens?: Pick<McpTokenStore, "mint" | "revoke">;
  readonly secrets?: SecretStore;
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly linkFetchFn?: LinkFetchFn;
  readonly linkSsrfOptions?: SsrfPolicyOptions;
  readonly transport?: PinnedHttpTransport;
  readonly mediaOptions?: Partial<BotMediaExecutionOptions>;
  readonly resolveHostRunner?: (hostId: string) => RunnerPort | null | undefined;
  readonly onRoutineScheduleUpdated?: (entry: RoutineScheduleEntry) => void;
  readonly settings?: Pick<SettingsStore, "get">;
  readonly quotaFailover?: CreateRunnerBotModelExecutorOptions["quotaFailover"];
  readonly resolveAccountEnv?: CreateRunnerBotModelExecutorOptions["resolveAccountEnv"];
  readonly projectionDb?: ProjectionDb | null | (() => ProjectionDb | null | undefined);
  readonly projectCatalog?: ProjectCatalogPort;
  readonly qaSummaryReadPort?: QaSummaryReadPort;
  readonly getReviewedSkillRelease?: typeof getReviewedRelease;
  readonly actionExecutor?: BotActionExecutor;
  readonly registeredTools?: readonly RegisteredTool[];
  readonly homeDir?: string;
  readonly hostMode?: () => HostMode;
  readonly headlessHost?: boolean;
  readonly getDoctorScope?: () =>
    | {
        readonly grade?: string;
        readonly containment?: string;
        readonly landlockAbi?: number | null;
        readonly landlock_abi?: number | null;
      }
    | undefined;
  readonly probeDelegationCapabilities?: () => AfDelegationHostCapabilities;
  readonly dryRunPrecheck?: (input: {
    readonly botId: string;
    readonly routineId: string;
    readonly promptText: string;
  }) => Promise<{ readonly ok: boolean; readonly summary?: string }>;
  readonly dryRunHarness?: (input: {
    readonly botId: string;
    readonly routineId: string;
    readonly promptText: string;
    readonly autonomyLevel: number;
  }) => Promise<{
    readonly summary: string;
    readonly requestedWriteAction?: {
      readonly actionId: string;
      readonly actionClass: "write_external" | "send" | "write_scoped" | "draft_local";
      readonly reversible: boolean;
      readonly reason: string;
    } | null;
  }>;
  readonly resolveActor: (c: Context) => BotRouteActor | undefined;
}

const RESERVED_BOT_SUBPATHS = new Set<string>([
  "status",
  "packs",
  "templates",
  "role-packs",
  "create-options",
  "draft",
  "import",
  "hosts",
  "board",
  "approvals",
  "estop",
  "tickets",
  "delegation",
  "delegations",
  "workspace",
  "library",
  "workflows",
  "watches",
  "rooms",
  "media-slots",
  "backups",
  "provider-bindings",
]);

const PutBotRouteStepsBodySchema = z
  .object({
    routineKey: z.string().trim().max(128).optional(),
    steps: z.array(
      z
        .object({
          seq: z.number().int().min(1),
          stepKey: z.string().trim().min(1).max(128),
          slot: z.enum(["bot_turn", "bot_draft", "bot_polish", "bot_media"]),
          bindingId: z.string().trim().min(1).max(128),
          requiredCaps: z.array(z.string().trim().min(1).max(128)).optional(),
          paramsJson: z.string().max(16384).optional(),
        })
        .strict(),
    ),
  })
  .strict();

const TWENTY_FOUR_HOURS_MS = 24 * 60 * 60 * 1000;

const CapabilityInputSchema = z
  .object({
    capability: z.string().trim().min(1).max(128),
    scopeJson: z.string().min(2).max(16384).default("{}"),
  })
  .strict();

const GuardInputSchema = z
  .object({
    guard: GuardKeySchema,
    mode: GuardModeSchema,
    dailyCap: z.number().int().positive().nullable().default(null),
    perActionCapMinor: z.number().int().nonnegative().nullable().default(null),
    tz: z.string().min(1).max(64).default("UTC"),
  })
  .strict();

const ConnectionInputSchema = z
  .object({
    connectorId: z.string().trim().min(1).max(128),
    toolManifestSha256: Sha256HexSchema,
    verifiedReadOnly: z.boolean().default(false),
    vaultRef: VaultRefSchema.nullable().default(null),
    endpointUrl: z.string().trim().url().max(2048).optional(),
    headers: z.record(z.string(), z.string()).optional(),
  })
  .strict();

const CreateBotBodySchema = z
  .object({
    botId: z.string().trim().min(1).max(128).optional(),
    slug: BotSlugSchema,
    displayName: z.string().trim().min(1).max(120),
    kind: BotKindSchema.default("specialist"),
    role: z.string().trim().min(1).max(400),
    soulSha256: Sha256HexSchema.optional(),
    instructionsMd: z.string().max(65536).optional(),
    autonomyLevel: AutonomyLevelSchema.default(0),
    execTier: ExecTierSchema.default(1),
    bindingId: z.string().trim().min(1).max(128).nullable().optional(),
    parentBotId: z.string().trim().min(1).max(128).nullable().optional(),
    expiresAt: z.number().int().positive().nullable().optional(),
    avatarSeed: z.string().trim().min(1).max(64).optional(),
    execHostId: z.string().trim().min(1).max(128).default("local"),
    agentHarness: z.string().trim().min(1).max(128).optional(),
    model: z.string().trim().min(1).max(160).optional(),
    originTemplateId: z.string().trim().min(1).max(128).nullable().optional(),
    capabilities: z.array(CapabilityInputSchema).optional(),
    guards: z.array(GuardInputSchema).optional(),
  })
  .strict();

const PatchBotBodySchema = z
  .object({
    displayName: z.string().trim().min(1).max(120).optional(),
    role: z.string().trim().min(1).max(400).optional(),
    soulSha256: Sha256HexSchema.optional(),
    autonomyLevel: AutonomyLevelSchema.optional(),
    execTier: ExecTierSchema.optional(),
    bindingId: z.string().trim().min(1).max(128).nullable().optional(),
    avatarSeed: z.string().trim().min(1).max(64).optional(),
    agentHarness: z.string().trim().min(1).max(64).nullable().optional(),
    model: z.string().trim().min(1).max(160).nullable().optional(),
    state: z.enum(["active", "paused"]).optional(),
    capabilities: z.array(CapabilityInputSchema).optional(),
    guards: z.array(GuardInputSchema).optional(),
    connections: z.array(ConnectionInputSchema).optional(),
  })
  .strict();

const EstopToggleBodySchema = z
  .object({
    active: z.boolean(),
    reason: z.string().trim().max(500).optional(),
    biometricChallengeId: z.string().trim().min(1).max(128).optional(),
    biometricSignature: z.string().trim().min(1).max(256).optional(),
  })
  .strict();

const IssueDesktopTicketBodySchema = z
  .object({
    approvalId: z.string().trim().min(1).max(128),
    cardId: z.string().trim().min(1).max(128).optional(),
    action: ActionTicketActionSchema,
    payloadSha256: Sha256HexSchema,
    policyEpoch: z.number().int().min(1),
    /** Accepted from older phones and ignored: issuing a ticket is harmless, dispatch is gated. */
    biometricVerified: z.boolean().optional(),
  })
  .strict();

const PreviewInstallBodySchema = z.object({
  format: ImportFormatSchema,
  files: z.array(ImportBundleFileSchema).min(1),
  gitCommit: z.string().optional(),
  botId: z.string().trim().min(1).max(128).optional(),
});

const CreateInstallApprovalBodySchema = z.object({
  intentId: z.string().trim().min(1).max(128),
  payloadSha256: z.string().regex(/^[0-9a-f]{64}$/),
  approvalId: z.string().trim().min(1).max(128).optional(),
  policyEpoch: z.number().int().min(1).optional(),
  ttlMs: z.number().int().min(1_000).max(3_600_000).optional(),
});

class TicketDispatchRollbackError extends Error {
  readonly status: 403 | 404 | 409;
  readonly code: string;

  constructor(status: 403 | 404 | 409, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

function hasTable(db: DatabaseSync, tableName: string): boolean {
  return Boolean(
    db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName),
  );
}

function hasTableColumn(db: DatabaseSync, tableName: string, columnName: string): boolean {
  if (!hasTable(db, tableName)) return false;
  const cols = db.prepare(`PRAGMA table_info(${tableName})`).all() as Array<{
    readonly name: string;
  }>;
  return cols.some((c) => c.name === columnName);
}

function hasOtherBotRoutineOwnership(db: DatabaseSync, botId: string, routineId: string): boolean {
  if (hasTable(db, "bot_watch_cursors")) {
    const otherCursor = db
      .prepare(
        "SELECT 1 AS hit FROM bot_watch_cursors WHERE routine_id = ? AND bot_id != ? LIMIT 1",
      )
      .get(routineId, botId);
    if (otherCursor) return true;
  }
  if (
    hasTable(db, "trigger_routine_state") &&
    hasTableColumn(db, "trigger_routine_state", "bot_id")
  ) {
    const otherState = db
      .prepare(
        "SELECT 1 AS hit FROM trigger_routine_state WHERE routine_id = ? AND bot_id IS NOT NULL AND bot_id != ? LIMIT 1",
      )
      .get(routineId, botId);
    if (otherState) return true;
  }
  return false;
}

function hasBotOwnedOccurrenceOrCursor(
  db: DatabaseSync,
  botId: string,
  routineId: string,
): boolean {
  if (hasTable(db, "bot_watch_cursors")) {
    const cursor = db
      .prepare("SELECT 1 AS hit FROM bot_watch_cursors WHERE bot_id = ? AND routine_id = ? LIMIT 1")
      .get(botId, routineId);
    if (cursor) return true;
  }
  if (hasTable(db, "bot_occurrences")) {
    const occ = db
      .prepare("SELECT 1 AS hit FROM bot_occurrences WHERE bot_id = ? AND routine_id = ? LIMIT 1")
      .get(botId, routineId);
    if (occ) return true;
  }
  return false;
}

function resolveBotRoutineId(db: DatabaseSync, botId: string, routineId: string): string | null {
  const candidates = routineId.startsWith(`${botId}:`)
    ? [routineId, routineId.slice(botId.length + 1)]
    : [routineId, `${botId}:${routineId}`];
  if (hasTable(db, "bot_watch_cursors")) {
    for (const candidate of candidates) {
      const hit = db
        .prepare(
          "SELECT routine_id FROM bot_watch_cursors WHERE bot_id = ? AND routine_id = ? LIMIT 1",
        )
        .get(botId, candidate) as { readonly routine_id: string } | undefined;
      if (hit) return hit.routine_id;
    }
  }
  if (hasTable(db, "trigger_routine_state")) {
    const hasBotIdCol = hasTableColumn(db, "trigger_routine_state", "bot_id");
    for (const candidate of candidates) {
      if (hasBotIdCol) {
        const ownedHit = db
          .prepare(
            "SELECT routine_id FROM trigger_routine_state WHERE bot_id = ? AND routine_id = ? LIMIT 1",
          )
          .get(botId, candidate) as { readonly routine_id: string } | undefined;
        if (ownedHit) return ownedHit.routine_id;

        const legacyHit = db
          .prepare(
            "SELECT routine_id FROM trigger_routine_state WHERE bot_id IS NULL AND routine_id = ? LIMIT 1",
          )
          .get(candidate) as { readonly routine_id: string } | undefined;
        if (
          legacyHit &&
          !hasOtherBotRoutineOwnership(db, botId, candidate) &&
          (candidate.startsWith(`${botId}:`) || hasBotOwnedOccurrenceOrCursor(db, botId, candidate))
        ) {
          return legacyHit.routine_id;
        }
      } else if (
        candidate.startsWith(`${botId}:`) ||
        (!hasOtherBotRoutineOwnership(db, botId, candidate) &&
          hasBotOwnedOccurrenceOrCursor(db, botId, candidate))
      ) {
        const hit = db
          .prepare("SELECT routine_id FROM trigger_routine_state WHERE routine_id = ? LIMIT 1")
          .get(candidate) as { readonly routine_id: string } | undefined;
        if (hit) return hit.routine_id;
      }
    }
  }
  return null;
}

function parseWatermarkRoutineMeta(rawJson: string | null | undefined): Record<string, unknown> {
  if (!rawJson) return {};
  try {
    const parsed = JSON.parse(rawJson) as Record<string, unknown>;
    const meta = parsed.routineMeta;
    return typeof meta === "object" && meta !== null && !Array.isArray(meta)
      ? (meta as Record<string, unknown>)
      : {};
  } catch {
    return {};
  }
}

function mapActionClassToRiskClass(
  actionClass: string,
  reversible: number,
  tainted: number,
): ActionRiskClass {
  if (actionClass === "deliverable_signoff") return "signoff";
  if (actionClass === "resume_run" || actionClass === "bot_contact") return "governance";
  if (actionClass === "af_delegate") return "af_delegate_tainted";
  if (
    actionClass === "read_local" ||
    actionClass === "read_remote_verified" ||
    actionClass === "read_remote"
  ) {
    return "read";
  }
  if (actionClass === "draft_local" || actionClass === "write_scoped") {
    return reversible === 1 && tainted === 0 ? "reversible_l2" : "write_external";
  }
  if (actionClass === "write_external") return "write_external";
  if (actionClass === "send") return "send";
  if (actionClass === "financial") return "financial";
  if (actionClass === "destructive") return "destructive";
  if (actionClass === "credential_fill") return "credential_fill";
  return "destructive";
}

function isTicketRiskCompatibleWithActionClass(
  riskClass: ActionRiskClass | undefined,
  actionClass: string,
  reversible: number,
  tainted: number,
): boolean {
  if (!riskClass) return false;
  if (riskClass === actionClass) return true;
  if (riskClass === "read") {
    return (
      actionClass === "read_local" ||
      actionClass === "read_remote_verified" ||
      actionClass === "read_remote"
    );
  }
  if (riskClass === "reversible_l2") {
    return (
      reversible === 1 &&
      tainted === 0 &&
      (actionClass === "draft_local" || actionClass === "write_scoped")
    );
  }
  if (riskClass === "write_external") {
    return actionClass === "draft_local" || actionClass === "write_scoped";
  }
  if (riskClass === "signoff") return actionClass === "deliverable_signoff";
  if (riskClass === "governance") {
    return actionClass === "resume_run" || actionClass === "bot_contact";
  }
  if (riskClass === "af_delegate_tainted") return actionClass === "af_delegate";
  return false;
}

function mapBotStoreErrorStatus(code: string): 400 | 404 | 409 {
  if (code === "bot_not_found" || code === "binding_not_found") return 404;
  if (
    code === "primary_bot_already_exists" ||
    code === "specialist_hard_cap_exceeded" ||
    code === "ephemeral_cap_exceeded" ||
    code === "estop_active"
  ) {
    return 409;
  }
  return 400;
}

function deriveComputerState(
  takeoverState: string | null,
): "idle" | "bot_control" | "wall_wait" | "human_control" {
  if (takeoverState === "HUMAN_CONTROL") return "human_control";
  if (takeoverState === "WAITING_HUMAN_WALL") return "wall_wait";
  if (takeoverState === "AUTONOMOUS") return "bot_control";
  return "idle";
}

function readEstopEpoch(db: DatabaseSync): number {
  try {
    const row = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop_epoch'").get() as
      | { value?: string }
      | undefined;
    const parsed = row?.value ? Number.parseInt(row.value, 10) : 0;
    return Number.isInteger(parsed) && parsed >= 0 ? parsed : 0;
  } catch {
    return 0;
  }
}

const WEEKDAY_TOKEN_TO_CRON: Readonly<Record<string, string>> = {
  sun: "0",
  sunday: "0",
  "0": "0",
  "7": "0",
  일: "0",
  mon: "1",
  monday: "1",
  "1": "1",
  월: "1",
  tue: "2",
  tuesday: "2",
  "2": "2",
  화: "2",
  wed: "3",
  wednesday: "3",
  "3": "3",
  수: "3",
  thu: "4",
  thursday: "4",
  "4": "4",
  목: "4",
  fri: "5",
  friday: "5",
  "5": "5",
  금: "5",
  sat: "6",
  saturday: "6",
  "6": "6",
  토: "6",
};

function buildCronFromScheduleInput(
  prevMeta: Record<string, unknown>,
  patch: {
    readonly cron?: string;
    readonly cronExpr?: string;
    readonly scheduleMode?: string;
    readonly timeOfDay?: string;
    readonly daysOfWeek?: readonly string[];
    readonly dayOfMonth?: number;
    readonly intervalMinutes?: number;
    readonly intervalHours?: number;
  },
): string | null {
  const explicitCron = patch.cronExpr ?? patch.cron;
  if (explicitCron !== undefined) {
    return explicitCron.trim() || null;
  }
  const mode =
    patch.scheduleMode ??
    (typeof prevMeta.scheduleMode === "string" ? prevMeta.scheduleMode : undefined);
  if (!mode) {
    return typeof prevMeta.cron === "string" ? prevMeta.cron : null;
  }
  if (mode === "off" || mode === "first_chat") {
    return null;
  }
  if (mode === "interval") {
    const mins =
      patch.intervalMinutes ??
      (typeof prevMeta.intervalMinutes === "number" ? prevMeta.intervalMinutes : undefined);
    if (typeof mins === "number" && Number.isFinite(mins) && mins >= 1) {
      const clamped = Math.min(59, Math.max(1, Math.trunc(mins)));
      return `*/${clamped} * * * *`;
    }
    const hrs =
      patch.intervalHours ??
      (typeof prevMeta.intervalHours === "number" ? prevMeta.intervalHours : undefined);
    if (typeof hrs === "number" && Number.isFinite(hrs) && hrs >= 1) {
      const clamped = Math.min(23, Math.max(1, Math.trunc(hrs)));
      return `0 */${clamped} * * *`;
    }
    return typeof prevMeta.cron === "string" && prevMeta.cron.trim()
      ? prevMeta.cron.trim()
      : "0 * * * *";
  }
  const rawTime =
    patch.timeOfDay ?? (typeof prevMeta.timeOfDay === "string" ? prevMeta.timeOfDay : "09:00");
  const timeMatch = /^(\d{1,2}):(\d{2})$/.exec(rawTime.trim());
  const hour = timeMatch ? Math.min(23, Math.max(0, Number.parseInt(timeMatch[1] ?? "9", 10))) : 9;
  const minute = timeMatch
    ? Math.min(59, Math.max(0, Number.parseInt(timeMatch[2] ?? "0", 10)))
    : 0;
  if (mode === "daily") {
    return `${minute} ${hour} * * *`;
  }
  if (mode === "monthly") {
    const dom =
      patch.dayOfMonth ?? (typeof prevMeta.dayOfMonth === "number" ? prevMeta.dayOfMonth : 1);
    const clampedDom = Math.min(31, Math.max(1, Math.trunc(dom)));
    return `${minute} ${hour} ${clampedDom} * *`;
  }
  if (mode === "weekly") {
    const rawDays =
      patch.daysOfWeek ??
      (Array.isArray(prevMeta.daysOfWeek)
        ? prevMeta.daysOfWeek.filter((d): d is string => typeof d === "string")
        : []);
    const cronDays = [
      ...new Set(
        rawDays
          .map((d) => WEEKDAY_TOKEN_TO_CRON[d.trim().toLowerCase()])
          .filter((v): v is string => typeof v === "string"),
      ),
    ];
    const dow = cronDays.length > 0 ? cronDays.join(",") : "1-5";
    return `${minute} ${hour} * * ${dow}`;
  }
  return typeof prevMeta.cron === "string" ? prevMeta.cron : null;
}

function writeBotDeskFlagValue(db: DatabaseSync, key: string, value: string): void {
  if (!hasTable(db, "desk_flags")) return;
  db.prepare(
    `INSERT INTO desk_flags (key, value, updated_at) VALUES (?, ?, ?)
     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at`,
  ).run(key, value, Date.now());
}

function readBotDeskFlagValue(db: DatabaseSync, key: string): string | null {
  if (!hasTable(db, "desk_flags")) return null;
  const row = db.prepare("SELECT value FROM desk_flags WHERE key = ?").get(key) as
    | { readonly value?: string }
    | undefined;
  return typeof row?.value === "string" ? row.value : null;
}

function normalizeEpochMs(value: unknown): number | null {
  if (typeof value !== "number" || !Number.isFinite(value) || value < 0) return null;
  if (value === 0) return 0;
  return value < 1e11 ? Math.round(value * 1000) : Math.round(value);
}

function readPolicyEpoch(db?: DatabaseSync): number {
  if (!db || !hasTable(db, "desk_flags")) return 1;
  const row = db
    .prepare(
      "SELECT value FROM desk_flags WHERE key IN ('policy_epoch', 'estop_epoch') ORDER BY CASE key WHEN 'policy_epoch' THEN 0 ELSE 1 END LIMIT 1",
    )
    .get() as { readonly value?: string } | undefined;
  const parsed = row?.value ? Number.parseInt(row.value, 10) : 1;
  return Number.isInteger(parsed) && parsed >= 1 ? parsed : 1;
}

function resolveSavedBotInstructionsMd(db: DatabaseSync, botId: string): string | undefined {
  const soulFlag = readBotDeskFlagValue(db, `bot_soul:${botId}`);
  if (soulFlag && soulFlag.trim().length > 0) {
    return soulFlag.trim();
  }
  return resolveBotInstructionsMd(db, botId);
}

function resolveBotExecHostId(db: DatabaseSync, botId: string): string {
  if (!hasTableColumn(db, "bots", "exec_host_id")) return "local";
  const row = db.prepare("SELECT exec_host_id FROM bots WHERE bot_id = ?").get(botId) as
    | { readonly exec_host_id?: string | null }
    | undefined;
  return row?.exec_host_id?.trim() || "local";
}

function resolveBotExecRunner(
  db: DatabaseSync,
  botId: string,
  deps: BotsRoutesDeps,
):
  | { readonly ok: true; readonly hostId: string; readonly runner: RunnerPort | undefined }
  | {
      readonly ok: false;
      readonly status: 409;
      readonly code: "host_unavailable";
      readonly message: string;
    } {
  const hostId = resolveBotExecHostId(db, botId);
  if (hostId === "local" || hostId === "local-mac") {
    return { ok: true, hostId: "local", runner: deps.runners?.home() ?? deps.runner };
  }
  const hostCheck = validateSelectableExecHost(db, hostId);
  if (!hostCheck.ok) {
    return {
      ok: false,
      status: 409,
      code: "host_unavailable",
      message: `Execution host '${hostId}' is not ready`,
    };
  }
  const fromResolver = deps.resolveHostRunner?.(hostId) ?? undefined;
  const fromRouter = deps.runners ? deps.runners.forRunnerId(hostId) : undefined;
  const matchedRouter = fromRouter && fromRouter.runnerId() === hostId ? fromRouter : undefined;
  const matchedDefault = deps.runner && deps.runner.runnerId() === hostId ? deps.runner : undefined;
  const hostRunner = fromResolver ?? matchedRouter ?? matchedDefault;
  if (!hostRunner?.isConnected()) {
    return {
      ok: false,
      status: 409,
      code: "host_unavailable",
      message: `Execution host '${hostId}' runner is not connected`,
    };
  }
  return { ok: true, hostId, runner: hostRunner };
}

function isCapabilityScopeGranted(scopeJson: string): boolean {
  try {
    const parsed = JSON.parse(scopeJson) as Record<string, unknown> | null;
    if (!parsed || typeof parsed !== "object") return false;
    if (
      parsed.allowed === false ||
      parsed.granted === false ||
      parsed.enabled === false ||
      parsed.revoked === true
    ) {
      return false;
    }
    return true;
  } catch {
    return false;
  }
}

function listVerifiedConnectorSlots(
  db: DatabaseSync,
  targetBotId?: string | null,
): Array<{ readonly slot: string; readonly credentialed: boolean }> {
  const cleanBotId = targetBotId?.trim();
  if (!cleanBotId || !hasTable(db, "bot_connections")) return [];
  const capByBot = new Map<string, Set<string>>();
  if (hasTable(db, "bot_capabilities")) {
    const capRows = db
      .prepare("SELECT bot_id, capability, scope_json FROM bot_capabilities WHERE bot_id = ?")
      .all(cleanBotId) as Array<{
      readonly bot_id: string;
      readonly capability: string;
      readonly scope_json: string;
    }>;
    for (const r of capRows) {
      if (!isCapabilityScopeGranted(r.scope_json)) continue;
      let set = capByBot.get(r.bot_id);
      if (!set) {
        set = new Set<string>();
        capByBot.set(r.bot_id, set);
      }
      set.add(r.capability);
    }
  }
  const connRows = db
    .prepare("SELECT bot_id, connector_id, vault_ref FROM bot_connections WHERE bot_id = ?")
    .all(cleanBotId) as Array<{
    readonly bot_id: string;
    readonly connector_id: string;
    readonly vault_ref: string | null;
  }>;
  const slotStatus = new Map<string, boolean>();
  for (const row of connRows) {
    const caps = capByBot.get(row.bot_id);
    const reqCaps = CONNECTOR_REQUIRED_CAPABILITIES[row.connector_id] ?? [];
    const hasCaps = Boolean(
      caps && caps.size > 0 && reqCaps.every((requiredCap) => caps.has(requiredCap)),
    );
    const verified = row.vault_ref !== null && hasCaps;
    slotStatus.set(row.connector_id, Boolean(slotStatus.get(row.connector_id) || verified));
  }
  return [...slotStatus.entries()].map(([slot, credentialed]) => ({ slot, credentialed }));
}

function listBotRoutineIdsForAbort(db: DatabaseSync, botId: string): string[] {
  const ids = new Set<string>();
  if (hasTable(db, "bot_watch_cursors")) {
    const rows = db
      .prepare("SELECT routine_id FROM bot_watch_cursors WHERE bot_id = ?")
      .all(botId) as Array<{ readonly routine_id: string }>;
    for (const r of rows) ids.add(r.routine_id);
  }
  if (hasTable(db, "trigger_routine_state")) {
    const hasBotIdCol = hasTableColumn(db, "trigger_routine_state", "bot_id");
    const rows = hasBotIdCol
      ? (db
          .prepare(
            "SELECT routine_id FROM trigger_routine_state WHERE bot_id = ? OR (bot_id IS NULL AND routine_id LIKE ?)",
          )
          .all(botId, `${botId}:%`) as Array<{ readonly routine_id: string }>)
      : (db
          .prepare("SELECT routine_id FROM trigger_routine_state WHERE routine_id LIKE ?")
          .all(`${botId}:%`) as Array<{ readonly routine_id: string }>);
    for (const r of rows) ids.add(r.routine_id);
  }
  return [...ids];
}

function resolveProjectionDbDep(
  dep?: ProjectionDb | null | (() => ProjectionDb | null | undefined),
): ProjectionDb | null {
  const resolved = typeof dep === "function" ? dep() : dep;
  return resolved?.isInitialized() ? resolved : null;
}

function resolveServerGuaranteeGrade(
  deps: BotsRoutesDeps,
  _db?: DatabaseSync,
): {
  readonly grade: "A" | "B" | "C" | "D";
  readonly containment: string;
  readonly labelKo: string;
} {
  const doctor = deps.getDoctorScope?.();
  const projectionDb = resolveProjectionDbDep(deps.projectionDb);
  let projGrade: string | undefined;
  let projContainment: string | undefined;
  if (projectionDb) {
    const dump = projectionDb.dumpSnapshot();
    for (const p of dump.projects) {
      const meta = projectionDb.getBoardMeta(p.id);
      if (meta?.scope?.grade) {
        projGrade = meta.scope.grade;
        projContainment =
          typeof meta.scope.containment === "string" ? meta.scope.containment : undefined;
        break;
      }
    }
  }
  const rawGrade = (doctor?.grade ?? projGrade ?? "D").trim().toUpperCase();
  const grade: "A" | "B" | "C" | "D" =
    rawGrade === "A" || rawGrade === "B" || rawGrade === "C" || rawGrade === "D" ? rawGrade : "D";
  const containment = doctor?.containment ?? projContainment ?? "none";
  const osPrefix = process.platform === "darwin" ? "macOS" : process.platform;
  const labelKo =
    grade === "D" ? `Grade D · ${osPrefix} 격리 없음` : `Grade ${grade} · ${containment}`;
  return { grade, containment, labelKo };
}

function resolveBotActiveStopReason(
  db: DatabaseSync,
  bot: { readonly botId: string; readonly state: string },
  estopActive: boolean,
  estopEpoch: number,
  projectionDb: ProjectionDb | null,
) {
  if (estopActive || bot.state === "estopped") {
    return { kind: "estop" as const, estopEpoch };
  }
  if (hasTable(db, "bot_runs")) {
    const latestRun = db
      .prepare(
        `SELECT run_id, state, tokens_used, token_budget
           FROM bot_runs
          WHERE bot_id = ?
          ORDER BY updated_at DESC, rowid DESC
          LIMIT 1`,
      )
      .get(bot.botId) as
      | {
          readonly run_id: string;
          readonly state: string;
          readonly tokens_used: number;
          readonly token_budget: number;
        }
      | undefined;
    if (latestRun) {
      let reasonCode: string | null = null;
      let retryAt: number | null = null;
      let capability: string | null = null;
      if (hasTable(db, "bot_run_events")) {
        const ev = db
          .prepare(
            `SELECT payload_json FROM bot_run_events
              WHERE run_id = ? AND type = 'run.state_changed'
              ORDER BY seq DESC LIMIT 1`,
          )
          .get(latestRun.run_id) as { readonly payload_json?: string } | undefined;
        if (ev?.payload_json) {
          try {
            const parsed = JSON.parse(ev.payload_json) as {
              reasonCode?: unknown;
              metadata?: { retryAt?: unknown; capability?: unknown };
            };
            if (typeof parsed.reasonCode === "string") reasonCode = parsed.reasonCode;
            if (typeof parsed.metadata?.retryAt === "number") {
              retryAt = normalizeEpochMs(parsed.metadata.retryAt);
            }
            if (typeof parsed.metadata?.capability === "string") {
              capability = parsed.metadata.capability;
            }
          } catch {
            reasonCode = null;
          }
        }
      }
      if (capability) {
        return { kind: "capability_unavailable" as const, capability };
      }
      if (
        reasonCode === "budget_halt" ||
        reasonCode === "token_budget_exceeded" ||
        (latestRun.token_budget > 0 && latestRun.tokens_used >= latestRun.token_budget)
      ) {
        return {
          kind: "budget_halt" as const,
          messageKo: "설정된 작업 토큰 예산 한도에 도달했습니다.",
        };
      }
      if (reasonCode === "provider_backoff") {
        return {
          kind: "provider_backoff" as const,
          retryAt,
          autoResumeEligible: retryAt !== null,
        };
      }
    }
  }
  if (projectionDb && hasTable(db, "af_delegations")) {
    const del = db
      .prepare(
        `SELECT repo_id, af_run_id FROM af_delegations
          WHERE bot_id = ? ORDER BY COALESCE(observed_at, 0) DESC LIMIT 1`,
      )
      .get(bot.botId) as
      | { readonly repo_id: string; readonly af_run_id: string | null }
      | undefined;
    if (del) {
      const meta = projectionDb.getBoardMeta(del.repo_id);
      if (meta?.control?.hold?.mode === "pause") {
        return { kind: "human_hold" as const, mode: "paused" as const };
      }
      if (del.af_run_id) {
        const dump = projectionDb.dumpSnapshot();
        const afRun = dump.runs.find((r) => r.project === del.repo_id && r.run === del.af_run_id);
        if (afRun?.row.waiting?.kind === "provider_backoff") {
          const retryAt = normalizeEpochMs(afRun.row.waiting.retry_at);
          return {
            kind: "provider_backoff" as const,
            retryAt,
            autoResumeEligible: retryAt !== null,
          };
        }
        if (afRun?.row.waiting_on === "budget") {
          return {
            kind: "budget_halt" as const,
            messageKo: "설정된 작업 토큰 예산 한도에 도달했습니다.",
          };
        }
      }
    }
  }
  if (bot.state === "paused") {
    return { kind: "human_hold" as const, mode: "paused" as const };
  }
  return null;
}

function resolveBotReviewReceipt(
  db: DatabaseSync,
  botId: string,
  deliverables: ReadonlyArray<{
    readonly deliverableId: string;
    readonly runId: string;
    readonly type: string;
    readonly artifactSha256: string;
    readonly receiptState: string;
    readonly signoffRequired: boolean;
    readonly signoffApprovalId: string | null;
  }>,
  projectionDb: ProjectionDb | null,
) {
  const verifiedScope: Array<{
    readonly check: string;
    readonly gitSha: string;
    readonly artifactSha256?: string;
    readonly environment: string;
    readonly result: string;
  }> = [];
  const unverifiedScope: Array<{
    readonly check: string;
    readonly reason: string;
    readonly artifactSha256?: string;
  }> = [];

  const receiptGitShaByDeliverableId = new Map<string, string>();
  const receiptGitShaByRunId = new Map<string, string>();
  if (hasTable(db, "bot_verification_receipts")) {
    const receiptRows = db
      .prepare(
        `SELECT run_id, deliverable_id, git_sha, verified_scope_json, unverified_scope_json
           FROM bot_verification_receipts
          WHERE bot_id = ?
          ORDER BY created_at DESC
          LIMIT 10`,
      )
      .all(botId) as Array<{
      readonly run_id: string;
      readonly deliverable_id: string | null;
      readonly git_sha: string;
      readonly verified_scope_json: string;
      readonly unverified_scope_json: string;
    }>;
    for (const r of receiptRows) {
      if (/^[0-9a-f]{7,40}$/.test(r.git_sha)) {
        if (r.deliverable_id && !receiptGitShaByDeliverableId.has(r.deliverable_id)) {
          receiptGitShaByDeliverableId.set(r.deliverable_id, r.git_sha);
        }
        if (!receiptGitShaByRunId.has(r.run_id)) {
          receiptGitShaByRunId.set(r.run_id, r.git_sha);
        }
      }
      try {
        const parsedVerified = JSON.parse(r.verified_scope_json) as Array<Record<string, unknown>>;
        if (Array.isArray(parsedVerified)) {
          for (const entry of parsedVerified) {
            if (
              typeof entry?.check === "string" &&
              typeof entry?.gitSha === "string" &&
              typeof entry?.environment === "string" &&
              typeof entry?.result === "string"
            ) {
              verifiedScope.push({
                check: entry.check,
                gitSha: entry.gitSha,
                environment: entry.environment,
                result: entry.result,
              });
            }
          }
        }
      } catch (err) {
        console.error("Failed to parse verified_scope_json", err);
      }
      try {
        const parsedUnverified = JSON.parse(r.unverified_scope_json) as Array<
          Record<string, unknown>
        >;
        if (Array.isArray(parsedUnverified)) {
          for (const entry of parsedUnverified) {
            if (typeof entry?.check === "string" && typeof entry?.reason === "string") {
              unverifiedScope.push({ check: entry.check, reason: entry.reason });
            }
          }
        }
      } catch (err) {
        console.error("Failed to parse unverified_scope_json", err);
      }
    }
  }

  const worktreeShaByRunId = new Map<string, string>();
  if (hasTable(db, "bot_worktrees")) {
    const wtRows = db
      .prepare(
        "SELECT run_id, commit_sha FROM bot_worktrees WHERE bot_id = ? ORDER BY updated_at DESC LIMIT 20",
      )
      .all(botId) as Array<{ readonly run_id: string; readonly commit_sha?: string | null }>;
    for (const wt of wtRows) {
      if (
        !worktreeShaByRunId.has(wt.run_id) &&
        typeof wt.commit_sha === "string" &&
        /^[0-9a-f]{7,40}$/.test(wt.commit_sha)
      ) {
        worktreeShaByRunId.set(wt.run_id, wt.commit_sha);
      }
    }
  }

  for (const d of deliverables) {
    if (d.receiptState === "SEALED") {
      const ownGitSha =
        receiptGitShaByDeliverableId.get(d.deliverableId) ??
        receiptGitShaByRunId.get(d.runId) ??
        worktreeShaByRunId.get(d.runId) ??
        null;
      const validArtifactSha256 = /^[0-9a-f]{64}$/i.test(d.artifactSha256)
        ? d.artifactSha256
        : undefined;
      if (ownGitSha) {
        const deliverableCheck = `deliverable:${d.deliverableId}`;
        if (!verifiedScope.some((entry) => entry.check === deliverableCheck)) {
          verifiedScope.push({
            check: deliverableCheck,
            gitSha: ownGitSha.slice(0, 12),
            ...(validArtifactSha256 ? { artifactSha256: validArtifactSha256 } : {}),
            environment: d.type,
            result: d.signoffRequired && !d.signoffApprovalId ? "sealed_pending_signoff" : "sealed",
          });
        }
      } else if (d.type === "af_run") {
        unverifiedScope.push({
          check: `deliverable:${d.deliverableId}`,
          reason: "변경 검증 대기",
          ...(validArtifactSha256 ? { artifactSha256: validArtifactSha256 } : {}),
        });
      }
      if (d.signoffRequired && !d.signoffApprovalId) {
        unverifiedScope.push({
          check: `signoff:${d.deliverableId}`,
          reason: "소유자 서명 확인 대기 중",
        });
      }
    } else {
      unverifiedScope.push({
        check: `deliverable:${d.deliverableId}`,
        reason: `아직 봉인되지 않음 (${d.receiptState})`,
      });
    }
  }

  if (hasTable(db, "af_delegations")) {
    const delegations = db
      .prepare("SELECT repo_id, af_run_id, status FROM af_delegations WHERE bot_id = ? LIMIT 10")
      .all(botId) as Array<{
      readonly repo_id: string;
      readonly af_run_id: string | null;
      readonly status: string;
    }>;
    for (const del of delegations) {
      const meta = projectionDb?.getBoardMeta(del.repo_id);
      const pr = del.af_run_id ? meta?.prs?.find((p) => p.run === del.af_run_id) : undefined;
      if (pr && pr.merged === true && /^[0-9a-f]{7,40}$/.test(pr.sha)) {
        verifiedScope.push({
          check: `review:${del.repo_id}`,
          gitSha: pr.sha.slice(0, 12),
          environment: "merged_pr",
          result: del.status,
        });
      } else if (pr && !pr.merged) {
        unverifiedScope.push({
          check: `review:${del.repo_id}`,
          reason: `열린 PR 검증 대기 (${del.status})`,
        });
      } else {
        unverifiedScope.push({
          check: `review:${del.repo_id}`,
          reason: `AF 위임 상태 (${del.status})`,
        });
      }
    }
  }

  if (verifiedScope.length === 0 && unverifiedScope.length === 0) {
    return null;
  }
  return { verifiedScope, unverifiedScope };
}

const HandbackObservationSchema = z.object({
  url: z.string().trim().min(1).max(2048),
  title: z.string().max(512).optional(),
  bodyText: z.string().max(4096).optional(),
  httpStatus: z.number().int().min(100).max(599).optional(),
});

const TicketDispatchBodySchema = z.discriminatedUnion("kind", [
  z.object({
    kind: z.literal("control"),
    action: z.enum(["take_control", "hand_back", "recover_autonomous"]),
    site: z.string().trim().min(1).max(255).optional(),
  }),
  z.object({
    kind: z.literal("verify_handback"),
    observation: HandbackObservationSchema,
    pinnedOrigins: z.array(z.string().trim().min(1).max(512)).min(1).max(32),
    requireExplicitMaskRegistration: z.boolean().optional(),
  }),
  z.object({
    kind: z.literal("ticket"),
    ticket: ActionTicketSchema,
    reason: z.string().trim().min(1).max(2000).optional(),
    biometricChallengeId: z.string().min(8).max(128).optional(),
    biometricSignature: z.string().min(1).max(256).optional(),
  }),
  z
    .object({
      kind: z.literal("answer"),
      cardId: z.string().trim().min(1).max(128),
      approvalId: z.string().trim().min(1).max(128).optional(),
      botId: z.string().trim().min(1).max(128),
      runId: z.string().trim().min(1).max(128),
      selectedOption: z.string().trim().min(1).max(512),
      payloadSha256: Sha256HexSchema,
      policyEpoch: z.number().int().min(1),
    })
    .strict(),
]);

const WorkspaceScanBodySchema = z.object({
  workspaceRoot: z.string().trim().min(1).max(1024),
  forbiddenCodingRoots: z.array(z.string().trim().min(1)).optional(),
  maxDepth: z.number().int().min(1).max(32).optional(),
});

const RunBotCodingDelegationSchema = z
  .object({
    repoId: z.string().trim().min(1).max(128),
    task: z
      .string()
      .min(1)
      .max(10_000)
      .refine((s) => s.trim().length > 0, { message: "Delegation task cannot be blank" })
      .optional(),
    acceptance: z.string().max(10_000).optional(),
    composition: z.string().trim().min(1).max(128).optional(),
    workerProvider: z.enum(["claude", "codex"]).optional(),
    workerModel: z.string().trim().min(1).max(160).optional(),
    workerEffort: z.string().trim().min(1).max(64).optional(),
    managed: z.boolean().optional(),
    ownerApprovalId: z.string().trim().min(1).max(128).optional(),
  })
  .strict();

const IMPORT_ORIGIN_TEMPLATE_RE = /^import:[a-z0-9][a-z0-9._-]{0,63}$/;

function isValidOriginTemplateId(originTemplateId: string): boolean {
  return (
    (BUILTIN_SCENARIO_PACK_IDS as readonly string[]).includes(originTemplateId) ||
    getBuiltinTemplate(originTemplateId) !== null ||
    IMPORT_ORIGIN_TEMPLATE_RE.test(originTemplateId)
  );
}

function matchesCanonicalBuiltinPack(pack: {
  readonly packId: string;
  readonly title: string;
  readonly instructionsMd: string;
  readonly skills: ReadonlyArray<{
    readonly skillId: string;
    readonly gitCommit: string;
    readonly treeSha256?: string | null;
  }>;
}): boolean {
  const canonical =
    BUILTIN_SCENARIO_PACKS.find((candidate) => candidate.packId === pack.packId) ??
    getBuiltinTemplate(pack.packId)?.pack;
  if (!canonical) return false;
  if (canonical.title !== pack.title || canonical.instructionsMd !== pack.instructionsMd) {
    return false;
  }
  if (canonical.skills.length !== pack.skills.length) return false;
  for (let i = 0; i < canonical.skills.length; i += 1) {
    const expected = canonical.skills[i];
    const actual = pack.skills[i];
    if (
      !expected ||
      !actual ||
      expected.skillId !== actual.skillId ||
      expected.gitCommit !== actual.gitCommit ||
      expected.treeSha256 !== actual.treeSha256
    ) {
      return false;
    }
  }
  return true;
}

const DELEGATION_REPO_CAPABILITY_KEYS = new Set<string>([
  "af_delegate",
  "af.delegate",
  "code.delegate",
  "*",
]);

function extractRepoIdsFromScopeField(target: Set<string>, value: unknown): boolean {
  let found = false;
  if (Array.isArray(value)) {
    found = true;
    for (const item of value) {
      if (typeof item === "string" && item.trim().length > 0) {
        target.add(item.trim());
      }
    }
  } else if (typeof value === "string" && value.trim().length > 0) {
    found = true;
    target.add(value.trim());
  }
  return found;
}

function resolveBotAllowedDelegationRepoIds(db: DatabaseSync, botId: string): string[] {
  const activeProjectIds = new Set<string>();
  if (hasTable(db, "projects")) {
    const projectRows = db
      .prepare("SELECT id FROM projects WHERE archived_at IS NULL")
      .all() as Array<{ readonly id: string }>;
    for (const row of projectRows) {
      activeProjectIds.add(row.id);
    }
  }
  if (activeProjectIds.size === 0) {
    return [];
  }

  const explicitAllowRepoIds = new Set<string>();
  const explicitDenyRepoIds = new Set<string>();
  let hasExplicitAllowPolicy = false;
  let denyAll = false;
  if (hasTable(db, "bot_capabilities")) {
    const capRows = db
      .prepare("SELECT capability, scope_json FROM bot_capabilities WHERE bot_id = ?")
      .all(botId) as Array<{
      readonly capability: string;
      readonly scope_json: string;
    }>;
    for (const row of capRows) {
      if (!DELEGATION_REPO_CAPABILITY_KEYS.has(row.capability)) continue;
      let parsed: Record<string, unknown> | null = null;
      try {
        const raw = JSON.parse(row.scope_json) as unknown;
        parsed =
          raw && typeof raw === "object" && !Array.isArray(raw)
            ? (raw as Record<string, unknown>)
            : null;
      } catch {
        denyAll = true;
        continue;
      }
      if (!parsed) continue;
      const isDenyRule =
        parsed.allowed === false ||
        parsed.granted === false ||
        parsed.enabled === false ||
        parsed.revoked === true ||
        parsed.effect === "deny" ||
        parsed.mode === "deny";
      const rowDeniedRepos = new Set<string>();
      extractRepoIdsFromScopeField(rowDeniedRepos, parsed.deniedRepos);
      extractRepoIdsFromScopeField(rowDeniedRepos, parsed.deniedRepoIds);
      extractRepoIdsFromScopeField(rowDeniedRepos, parsed.blockedRepos);
      if (isDenyRule) {
        extractRepoIdsFromScopeField(rowDeniedRepos, parsed.allowedRepos);
        extractRepoIdsFromScopeField(rowDeniedRepos, parsed.allowedRepoIds);
        extractRepoIdsFromScopeField(rowDeniedRepos, parsed.repos);
        extractRepoIdsFromScopeField(rowDeniedRepos, parsed.repoId);
        extractRepoIdsFromScopeField(rowDeniedRepos, parsed.projectId);
        for (const repoId of rowDeniedRepos) {
          explicitDenyRepoIds.add(repoId);
        }
        if (rowDeniedRepos.size === 0) {
          denyAll = true;
        }
        continue;
      }
      for (const repoId of rowDeniedRepos) {
        explicitDenyRepoIds.add(repoId);
      }
      const allowHit =
        extractRepoIdsFromScopeField(explicitAllowRepoIds, parsed.allowedRepos) ||
        extractRepoIdsFromScopeField(explicitAllowRepoIds, parsed.allowedRepoIds) ||
        extractRepoIdsFromScopeField(explicitAllowRepoIds, parsed.repos) ||
        extractRepoIdsFromScopeField(explicitAllowRepoIds, parsed.repoId) ||
        extractRepoIdsFromScopeField(explicitAllowRepoIds, parsed.projectId);
      if (allowHit) {
        hasExplicitAllowPolicy = true;
      }
    }
  }

  if (denyAll) {
    return [];
  }
  const candidates = hasExplicitAllowPolicy ? explicitAllowRepoIds : activeProjectIds;
  return [...candidates].filter((id) => activeProjectIds.has(id) && !explicitDenyRepoIds.has(id));
}

const RunBotBodySchema = z.object({
  prompt: z.string().trim().min(1).max(10_000),
  projectId: z.string().trim().min(1).max(128).optional(),
  skillName: z.string().trim().min(1).max(128).optional(),
  dryRun: z.boolean().optional(),
  timeoutMs: BotOneShotTimeoutMs.optional(),
  codingDelegation: RunBotCodingDelegationSchema.optional(),
  mode: z.enum(["chat", "run"]).optional(),
  conversationId: z.string().trim().min(1).max(128).optional(),
  clientMessageId: z.string().trim().min(1).max(128).optional(),
});

const BotChatProposedActionSchema = z.object({
  tool: z.string().trim().min(1).max(128),
  actionClass: ActionClassSchema,
  reversible: z.boolean().nullable(),
  target: z.object({
    kind: z.enum(["path", "origin", "connector", "recipient", "bot", "repo"]),
    value: z.string().min(1).max(1024),
  }),
  args: z.record(z.string(), z.unknown()).default({}),
  tainted: z.boolean().optional(),
  connectorId: z.string().trim().min(1).max(128).optional(),
  toolManifestSha256: Sha256HexSchema.optional(),
  guardKey: GuardKeySchema.optional(),
});

const BotChatMessageBodySchema = z
  .object({
    prompt: z.string().trim().min(1).max(10_000).optional(),
    content: z.string().trim().min(1).max(10_000).optional(),
    conversationId: z.string().trim().min(1).max(128).optional(),
    clientMessageId: z.string().trim().min(1).max(128).optional(),
    projectId: z.string().trim().min(1).max(128).optional(),
    skillName: z.string().trim().min(1).max(128).optional(),
    timeoutMs: BotOneShotTimeoutMs.optional(),
    proposedAction: BotChatProposedActionSchema.optional(),
  })
  .refine((data) => Boolean(data.prompt || data.content), {
    message: "Message content or prompt is required",
  });

const ExecutePendingApprovalBodySchema = z
  .object({
    expectedPayloadSha256: Sha256HexSchema.optional(),
    expectedPolicyEpoch: z.number().int().min(1).optional(),
  })
  .default({});

const InstallSkillReleaseBodySchema = z
  .object({
    id: SkillIdSchema,
    version: z.string().trim().min(1).max(64),
    expectedTreeSha256: Sha256HexSchema,
  })
  .strict();

const PatchRoutineBodySchema = PatchBotRoutineRequestSchema;

interface ResolvedPinnedSkillRun {
  readonly catalog: BotSkillCatalogRecord;
  readonly instructionsMd: string;
  readonly instructionsBytes: number;
  readonly releaseBinding: SkillReleaseBinding | null;
}

function parseSkillInvocation(input: {
  readonly prompt: string;
  readonly skillName?: string;
  readonly defaultPromptPrefix: string;
}):
  | {
      readonly ok: true;
      readonly prompt: string;
      readonly skillName: string | undefined;
    }
  | {
      readonly ok: false;
      readonly status: 400;
      readonly code: "skill_mismatch";
      readonly message: string;
    } {
  let workingPrompt = input.prompt.trim();
  let requestedSkillName = input.skillName?.trim() || undefined;
  const skillSlashMatch = /^\/skill:([^\s]+)(?:\s+([\s\S]*))?$/i.exec(workingPrompt);
  if (skillSlashMatch) {
    const slashSkill = skillSlashMatch[1]?.trim() ?? "";
    if (requestedSkillName && requestedSkillName !== slashSkill) {
      return {
        ok: false,
        status: 400,
        code: "skill_mismatch",
        message: `Requested skillName '${requestedSkillName}' does not match '/skill:${slashSkill}'`,
      };
    }
    requestedSkillName = slashSkill;
    workingPrompt =
      (skillSlashMatch[2] ?? "").trim() || `${input.defaultPromptPrefix} '${slashSkill}'`;
  }
  return { ok: true, prompt: workingPrompt, skillName: requestedSkillName };
}

function normalizeSkillLookupKey(raw: string): string {
  return raw
    .trim()
    .toLowerCase()
    .replace(/[\s_]+/g, "-");
}

function tryResolveBuiltinSkillFallback(query: string): ResolvedPinnedSkillRun | null {
  const normalized = normalizeSkillLookupKey(query);
  const builtinIds = Object.keys(BUILTIN_SKILL_EXPECTED_TREES) as BuiltinSkillId[];
  const matchedId = builtinIds.find(
    (id) => id === query || normalizeSkillLookupKey(id) === normalized,
  );
  if (!matchedId) return null;
  let pin: ReturnType<typeof loadPinnedBuiltinSkill>;
  try {
    pin = loadPinnedBuiltinSkill(matchedId);
  } catch {
    return null;
  }
  const skillMdEntry = pin.files.find((e) => e.relPath === "SKILL.md" && e.role === "skill_md");
  if (!skillMdEntry || !pin.treeSha256) return null;
  const builtinRead = readVerifiedBuiltinSkillMd({
    skillId: matchedId,
    expectedTreeSha256: pin.treeSha256,
    expectedSkillMdSha256: skillMdEntry.sha256,
  });
  if (!builtinRead.ok) return null;
  let parsed: ReturnType<typeof parseSkillMarkdown>;
  try {
    parsed = parseSkillMarkdown(builtinRead.bytes.toString("utf8"));
  } catch {
    return null;
  }
  return {
    catalog: {
      botId: "builtin",
      skillId: matchedId,
      gitCommit: pin.gitCommit,
      treeSha256: pin.treeSha256,
      version: parsed.metadata.version ?? "1.0.0",
      name: pin.name,
      description: pin.description,
      triggers: pin.triggers,
      allowedTools: [],
      manifest: pin.files,
      instructionsBytes: pin.instructionsBytes,
      origin: "owner",
      pinnedBy: "owner",
      pinnedAt: 0,
    },
    instructionsMd: parsed.instructionsMd,
    instructionsBytes: parsed.instructionsBytes,
    releaseBinding: null,
  };
}

function resolvePinnedBotSkillForRun(opts: {
  readonly db: DatabaseSync;
  readonly botId: string;
  readonly skillQuery: string;
  readonly homeDir?: string;
  readonly hostMode?: () => HostMode;
  readonly headlessHost?: boolean;
  readonly skillTreeFs?: ReturnType<typeof createFsSkillTreeReader>;
  readonly getReviewedSkillRelease?: typeof getReviewedRelease;
}):
  | { readonly ok: true; readonly skill: ResolvedPinnedSkillRun }
  | {
      readonly ok: false;
      readonly status: 404 | 409;
      readonly code: string;
      readonly message: string;
    } {
  const query = opts.skillQuery.trim();
  if (!query) {
    return {
      ok: false,
      status: 404,
      code: "skill_not_pinned",
      message: `Skill '${opts.skillQuery}' is not pinned for bot '${opts.botId}'`,
    };
  }
  const allSkills = hasTable(opts.db, "bot_skill_catalog")
    ? new SkillCatalogStore(opts.db, { skipSchemaInit: true }).listSkillsForBot(opts.botId)
    : [];
  const normalizedQuery = normalizeSkillLookupKey(query);
  const exactIdMatch = allSkills.find((s) => s.skillId === query);
  let catalog: BotSkillCatalogRecord | undefined = exactIdMatch;
  if (!catalog) {
    const nameMatches = allSkills.filter(
      (s) =>
        s.name.toLowerCase() === query.toLowerCase() ||
        normalizeSkillLookupKey(s.skillId) === normalizedQuery ||
        normalizeSkillLookupKey(s.name) === normalizedQuery,
    );
    if (nameMatches.length > 1) {
      return {
        ok: false,
        status: 409,
        code: "skill_ambiguous",
        message: `Multiple pinned skills match '${query}' for bot '${opts.botId}'`,
      };
    }
    catalog = nameMatches[0];
  }
  if (!catalog) {
    const builtinSkill = tryResolveBuiltinSkillFallback(query);
    if (builtinSkill) {
      return { ok: true, skill: builtinSkill };
    }
    return {
      ok: false,
      status: 404,
      code: "skill_not_pinned",
      message: `Skill '${opts.skillQuery}' is not pinned for bot '${opts.botId}'`,
    };
  }
  const skillMdEntry = catalog.manifest.find(
    (e) => e.relPath === "SKILL.md" && e.role === "skill_md",
  );
  if (!skillMdEntry) {
    return {
      ok: false,
      status: 409,
      code: "skill_pin_mismatch",
      message: `Pinned skill '${catalog.skillId}' is missing SKILL.md manifest entry`,
    };
  }

  let skillMdBytes: Buffer | null = null;
  const fsReader =
    opts.skillTreeFs ??
    (opts.homeDir ? createFsSkillTreeReader(join(opts.homeDir, "bots")) : undefined);
  const skillRoot = fsReader?.resolveSkillRoot(opts.botId, catalog.skillId) ?? null;
  if (fsReader && skillRoot) {
    const treeCheck = fsReader.verifyTree(skillRoot, catalog.treeSha256, catalog.manifest);
    if (treeCheck.ok) {
      const readRes = fsReader.readFileNoFollow(
        skillRoot,
        "SKILL.md",
        P45_SKILL_LIMITS.maxFrontmatterBytes + P45_SKILL_LIMITS.maxInstructionsBytes + 1024,
      );
      if (!readRes.ok || readRes.sha256 !== skillMdEntry.sha256) {
        return {
          ok: false,
          status: 409,
          code: "skill_pin_mismatch",
          message: `Pinned skill '${catalog.skillId}' digest mismatch`,
        };
      }
      skillMdBytes = readRes.bytes;
    } else if (treeCheck.reason !== "skill_root_missing") {
      return {
        ok: false,
        status: 409,
        code: "skill_pin_mismatch",
        message: `Pinned skill '${catalog.skillId}' failed tree verification (${treeCheck.reason})`,
      };
    }
  }

  if (!skillMdBytes && hasTable(opts.db, "bot_skill_staging")) {
    const stagedRow = opts.db
      .prepare(
        `SELECT files_json
           FROM bot_skill_staging
          WHERE bot_id = ? AND tree_sha256 = ? AND status = 'promoted'
          ORDER BY updated_at DESC
          LIMIT 1`,
      )
      .get(opts.botId, catalog.treeSha256) as { readonly files_json?: string } | undefined;
    if (stagedRow?.files_json) {
      try {
        const parsedEnv = JSON.parse(stagedRow.files_json) as {
          readonly files?: ReadonlyArray<{
            readonly relPath?: unknown;
            readonly sha256?: unknown;
            readonly contentBase64?: unknown;
          }>;
        };
        const fileEntry = parsedEnv.files?.find((f) => f.relPath === "SKILL.md");
        if (typeof fileEntry?.contentBase64 === "string") {
          const buf = Buffer.from(fileEntry.contentBase64, "base64");
          if (sha256Hex(buf) !== skillMdEntry.sha256) {
            return {
              ok: false,
              status: 409,
              code: "skill_pin_mismatch",
              message: `Promoted skill '${catalog.skillId}' SKILL.md digest mismatch`,
            };
          }
          skillMdBytes = buf;
        }
      } catch {
        skillMdBytes = null;
      }
    }
  }

  if (!skillMdBytes) {
    const builtinRead = readVerifiedBuiltinSkillMd({
      skillId: catalog.skillId,
      expectedTreeSha256: catalog.treeSha256,
      expectedSkillMdSha256: skillMdEntry.sha256,
    });
    if (builtinRead.ok) {
      skillMdBytes = builtinRead.bytes;
    }
  }

  if (!skillMdBytes) {
    return {
      ok: false,
      status: 409,
      code: "skill_instructions_unavailable",
      message: `Verified instructions for pinned skill '${catalog.skillId}' are unavailable`,
    };
  }

  let parsedMd: ReturnType<typeof parseSkillMarkdown>;
  try {
    parsedMd = parseSkillMarkdown(skillMdBytes);
  } catch {
    return {
      ok: false,
      status: 409,
      code: "skill_pin_mismatch",
      message: `Pinned skill '${catalog.skillId}' has invalid SKILL.md`,
    };
  }
  if (!defaultP45SecretScanner.scan(parsedMd.instructionsMd).clean) {
    return {
      ok: false,
      status: 409,
      code: "skill_secret_detected",
      message: `Pinned skill '${catalog.skillId}' contains blocked secret content`,
    };
  }
  const releaseBinding = verifyDeskReleaseBinding(
    {
      skillId: catalog.skillId,
      version: catalog.version,
      treeSha256: catalog.treeSha256,
      skillMdBytes,
      instructionsMd: parsedMd.instructionsMd,
      allowedTools: catalog.allowedTools,
    },
    opts.getReviewedSkillRelease ? { getRelease: opts.getReviewedSkillRelease } : undefined,
  );
  return {
    ok: true,
    skill: {
      catalog,
      instructionsMd: parsedMd.instructionsMd,
      instructionsBytes: parsedMd.instructionsBytes,
      releaseBinding,
    },
  };
}

function routineEnableHostBlock(
  hostMode: HostMode | undefined,
): { readonly code: "host_boot_hold" | "host_mode_blocked"; readonly message: string } | null {
  if (hostMode === "boot-hold") {
    return {
      code: "host_boot_hold",
      message: "Host is in boot-hold mode; resume before enabling schedules.",
    };
  }
  if (isHostModeAutoTriggerBlocked(hostMode)) {
    return {
      code: "host_mode_blocked",
      message: `Blocked while host is in ${hostMode}`,
    };
  }
  return null;
}

export function createBotsRoutes(deps: BotsRoutesDeps) {
  const biometricChallenges = new BiometricChallenges();
  const buildCompositeModelExecutor = (
    db: DatabaseSync,
    runner: RunnerPort | undefined,
  ): BotModelExecutor | undefined => {
    const runnerExecutor = createRunnerBotModelExecutor(runner, {
      ...(deps.settings ? { settings: () => deps.settings?.get() ?? {} } : {}),
      ...(deps.mcpTokens ? { mcpTokens: deps.mcpTokens } : {}),
      ...(deps.quotaFailover ? { quotaFailover: deps.quotaFailover } : {}),
      ...(deps.resolveAccountEnv ? { resolveAccountEnv: deps.resolveAccountEnv } : {}),
    });
    const httpTextExecutor = deps.secrets
      ? createHttpTextBotModelExecutor({
          secrets: deps.secrets,
          settings: () => deps.settings?.get() ?? {},
          getBinding: (bindingId) =>
            new BotStore(db, { skipSchemaInit: true }).getProviderBinding(bindingId),
          ...(deps.ssrfOptions ? { ssrfOptions: deps.ssrfOptions } : {}),
          ...(deps.transport ? { transport: deps.transport } : {}),
        })
      : undefined;
    return createCompositeBotModelExecutor({ runnerExecutor, httpTextExecutor });
  };
  const buildMediaExecutionOptions = (): BotMediaExecutionOptions | undefined => {
    if (!deps.secrets && !deps.botPlatform && !deps.mediaOptions) {
      return undefined;
    }
    return {
      ...(deps.secrets ? { secrets: deps.secrets } : {}),
      ...(deps.settings ? { settings: () => deps.settings?.get() ?? {} } : {}),
      ...(deps.botPlatform?.mediaRegistry ? { registry: deps.botPlatform.mediaRegistry } : {}),
      ...(deps.botPlatform?.mediaSlotLedger ? { ledger: deps.botPlatform.mediaSlotLedger } : {}),
      ...(deps.ssrfOptions ? { ssrfOptions: deps.ssrfOptions } : {}),
      ...(deps.transport ? { transport: deps.transport } : {}),
      ...(deps.mediaOptions ?? {}),
    };
  };
  /**
   * The owner answered a run that was waiting on them (a submitted form, a denied approval with a
   * reason): give it its next turn in the background, so the dispatch response is not held for a
   * model call. A run that is not waiting simply ignores the input until its next turn.
   */
  const resumeRunWithOwnerInputInBackground = (botId: string, runId: string, actorId: string) => {
    const db = deps.db;
    if (!db) return;
    let modelExecutor = deps.ownerInputExecutor;
    if (!modelExecutor) {
      const host = resolveBotExecRunner(db, botId, deps);
      if (!host.ok) return;
      modelExecutor = buildCompositeModelExecutor(db, host.runner);
    }
    if (!modelExecutor) return;
    const instructionsMd = resolveSavedBotInstructionsMd(db, botId);
    void resumeRunWithOwnerInput({
      db,
      botId,
      runId,
      actorId,
      modelExecutor,
      vault: deps.botPlatform?.ports.vault,
      broadcaster: deps.broadcaster,
      ...(instructionsMd !== undefined ? { instructionsMd } : {}),
    }).catch((err: unknown) => {
      console.error("owner-input resume failed", err instanceof Error ? err.name : "error");
    });
  };
  /** Consumes the challenge, then checks the device key's signature over the issued bytes. */
  const biometricSignatureValid = (
    deviceId: string,
    challengeId: string,
    subject: string,
    signature: string,
  ): boolean => {
    const outcome = biometricChallenges.consume(challengeId, deviceId, subject, Date.now());
    if (outcome.verdict !== "ok") return false;
    const key = deps.biometricKeyFor?.(deviceId);
    return key !== undefined && verifyBiometricSignature(key, outcome.signingPayload, signature);
  };
  const biometricKeyMissing = (c: Context) =>
    c.json(
      {
        error: {
          code: "biometric_key_missing",
          message: "Register this device's biometric key before approving from mobile",
        },
      },
      403,
    );
  const isEstopActive = (db: DatabaseSync): boolean => {
    try {
      const row = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
        | { value?: string }
        | undefined;
      return row?.value === "1";
    } catch {
      return true;
    }
  };
  let schedulePollTimer: ReturnType<typeof setInterval> | null = null;
  let schedulePolling = false;
  const stopSchedulePoller = (): void => {
    if (schedulePollTimer) {
      clearInterval(schedulePollTimer);
      schedulePollTimer = null;
    }
  };
  const hasEnabledCronSchedules = (db: DatabaseSync): boolean => {
    if (!hasTable(db, "bot_watch_cursors") || !hasTable(db, "bots")) return false;
    const rows = db
      .prepare(
        `SELECT c.watermark_json
           FROM bot_watch_cursors c
           JOIN bots b ON b.bot_id = c.bot_id
          WHERE b.state = 'active' AND c.watch_disabled = 0
          LIMIT 50`,
      )
      .all() as Array<{ readonly watermark_json: string }>;
    for (const row of rows) {
      try {
        const parsed = JSON.parse(row.watermark_json) as {
          readonly routineMeta?: { readonly cron?: unknown; readonly cronExpr?: unknown };
        };
        const cron = parsed?.routineMeta?.cron ?? parsed?.routineMeta?.cronExpr;
        if (typeof cron === "string" && cron.trim().length > 0) {
          return true;
        }
      } catch (err) {
        console.error("Failed to parse bot_watch_cursors watermark_json", err);
      }
    }
    return false;
  };
  const runSchedulePollTick = async (): Promise<void> => {
    if (schedulePolling || !deps.db || !deps.botPlatform) return;
    if (
      isHostModeAutoTriggerBlocked(deps.hostMode?.()) ||
      isEstopActive(deps.db) ||
      !hasEnabledCronSchedules(deps.db)
    ) {
      stopSchedulePoller();
      return;
    }
    schedulePolling = true;
    try {
      await pollDueScheduledBotRoutines({
        db: deps.db,
        subscriptions: deps.botPlatform.subscriptions,
        triggerPipeline: deps.botPlatform.triggerPipeline,
        nowMs: Date.now(),
        isEstopped: () => (deps.db ? isEstopActive(deps.db) : true),
        hostMode: deps.hostMode,
        headlessHost: deps.headlessHost,
      });
    } finally {
      schedulePolling = false;
    }
  };
  const ensureSchedulePoller = (): void => {
    if (deps.runDriver || !deps.db || !deps.botPlatform) return;
    if (
      isHostModeAutoTriggerBlocked(deps.hostMode?.()) ||
      isEstopActive(deps.db) ||
      !hasEnabledCronSchedules(deps.db)
    ) {
      stopSchedulePoller();
      return;
    }
    if (schedulePollTimer) return;
    schedulePollTimer = setInterval(() => {
      void runSchedulePollTick().catch((err) => {
        console.error("Bot routine schedule poll failed", err);
      });
    }, 5_000);
    schedulePollTimer.unref?.();
  };
  if (deps.db && deps.botPlatform && !deps.runDriver) {
    ensureSchedulePoller();
  }
  const requireReadActor = (c: Context): BotRouteActor | Response => {
    const actor = deps.resolveActor(c);
    if (!actor) {
      return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
    }
    return actor;
  };

  const requireMutatingActor = (c: Context): BotRouteActor | Response => {
    const actor = deps.resolveActor(c);
    if (!actor) {
      return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
    }
    if (actor.kind === "mobile_readonly") {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "Read-only mobile session cannot perform bot mutations",
          },
        },
        403,
      );
    }
    return actor;
  };

  const requireDesktopOwner = (c: Context): BotRouteActor | Response => {
    const actor = requireMutatingActor(c);
    if (actor instanceof Response) return actor;
    if (actor.kind !== "desktop_owner") {
      return c.json(
        {
          error: {
            code: "desktop_owner_required",
            message: "This privileged bot operation is blocked on mobile sessions",
          },
        },
        403,
      );
    }
    return actor;
  };

  const buildImporter = (
    db: DatabaseSync,
    _explicitBindingId: string | null = null,
    targetBotId: string | null = null,
  ): ScenarioImporter => {
    const scenarioStore = new ScenarioStore(db, { skipSchemaInit: true });
    const botStore = new BotStore(db, { skipSchemaInit: true });
    return new ScenarioImporter({
      db,
      store: scenarioStore,
      approvals: {
        consume(req) {
          if (req.botId.startsWith("install:")) {
            return consumeOwnerInstallApproval(db, {
              approvalId: req.approvalId,
              ownerId: req.ownerId,
              intentId: req.runId,
              payloadSha256: req.payloadSha256,
              policyEpoch: req.policyEpoch,
              nowMs: req.nowMs,
            });
          }
          if (deps.botPlatform?.ports.approvals) {
            return deps.botPlatform.ports.approvals.consume(req);
          }
          const res = consumeApprovalRecord(db, {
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
      },
      provision: {
        provisionFromPack(req) {
          const packRec = scenarioStore.getPackBySha256(req.packSha256);
          if (!packRec) {
            throw new Error(`Scenario pack not found: ${req.packSha256}`);
          }
          const botId = `bot_${randomUUID().slice(0, 12)}`;
          const slugBase = packRec.pack.packId.slice(0, 24).replace(/[^a-z0-9-]/gi, "-");
          const uniqueSlug = `${slugBase}-${botId.slice(-6)}`.toLowerCase();
          const soulSha256 = createHash("sha256")
            .update(packRec.pack.instructionsMd || packRec.pack.title, "utf8")
            .digest("hex");
          const created = botStore.createBot({
            botId,
            slug: uniqueSlug,
            displayName: packRec.pack.title.slice(0, 64),
            kind: "specialist",
            role: packRec.pack.category,
            soulSha256,
            autonomyLevel: 0,
            execTier: packRec.pack.execTier,
            bindingId: null,
          });
          const nowMs = Date.now();
          const installOriginKey = `install_origin:${req.idempotencyKey}`;
          const installOriginRow = hasTable(db, "desk_flags")
            ? (db.prepare("SELECT value FROM desk_flags WHERE key = ?").get(installOriginKey) as
                | { readonly value?: string }
                | undefined)
            : undefined;
          if (installOriginRow && hasTable(db, "desk_flags")) {
            db.prepare("DELETE FROM desk_flags WHERE key = ?").run(installOriginKey);
          }
          const intentFormatRow = hasTable(db, "p45_install_intents")
            ? (db
                .prepare("SELECT format FROM p45_install_intents WHERE intent_id = ?")
                .get(req.idempotencyKey) as { readonly format?: string } | undefined)
            : undefined;
          const isCanonicalBuiltinPack = matchesCanonicalBuiltinPack(packRec.pack);
          const claimsBuiltinCommit = packRec.pack.skills.some(
            (skill) => skill.gitCommit === BUILTIN_SKILL_GIT_COMMIT,
          );
          const isVerifiedBuiltinOrigin =
            installOriginRow?.value === "builtin_catalog" ||
            (installOriginRow?.value !== "external_link" &&
              intentFormatRow?.format === "native_recipe_v2" &&
              isCanonicalBuiltinPack);
          const shouldAutoPinBuiltin =
            isVerifiedBuiltinOrigin ||
            (installOriginRow?.value !== "external_link" &&
              intentFormatRow?.format === "native_recipe_v2" &&
              claimsBuiltinCommit);
          if (shouldAutoPinBuiltin) {
            autoPinBuiltinPackSkills({
              db,
              botId: created.bot.botId,
              skills: packRec.pack.skills,
              nowMs,
            });
          }
          if (hasTableColumn(db, "bots", "origin_template_id")) {
            db.prepare("UPDATE bots SET origin_template_id = ? WHERE bot_id = ?").run(
              isVerifiedBuiltinOrigin ? packRec.pack.packId : null,
              created.bot.botId,
            );
          }
          writeBotDeskFlagValue(
            db,
            `bot_soul:${created.bot.botId}`,
            packRec.pack.instructionsMd || packRec.pack.summary,
          );
          const routineStateHasBotId = hasTableColumn(db, "trigger_routine_state", "bot_id");
          for (const routine of packRec.pack.routines) {
            const scopedRoutineId = `${created.bot.botId}:${routine.routineId}`;
            const routineMetaJson = JSON.stringify({
              routineMeta: {
                catalogRoutineId: routine.routineId,
                title: routine.title,
                promptMd: routine.promptMd,
                triggerKind: routine.triggerKind,
                cron: routine.cron ?? null,
                timezone: routine.timezone ?? null,
              },
            });
            if (hasTable(db, "bot_watch_cursors")) {
              db.prepare(
                `INSERT OR IGNORE INTO bot_watch_cursors (
                   watch_id, bot_id, routine_id, baseline_recorded, change_seq,
                   last_digest_sha256, watermark_json, consecutive_errors,
                   needs_you_card_id, watch_disabled, updated_at
                 ) VALUES (?, ?, ?, 0, 0, NULL, ?, 0, NULL, ?, ?)`,
              ).run(
                `rt_${created.bot.botId}_${routine.routineId}`,
                created.bot.botId,
                scopedRoutineId,
                routineMetaJson,
                routine.paused ? 1 : 0,
                nowMs,
              );
            }
            if (hasTable(db, "trigger_routine_state")) {
              if (routineStateHasBotId) {
                db.prepare(
                  `INSERT OR IGNORE INTO trigger_routine_state (
                     routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state
                   ) VALUES (?, ?, NULL, 0, ?)`,
                ).run(scopedRoutineId, created.bot.botId, routine.paused ? "paused" : "enabled");
              } else {
                db.prepare(
                  `INSERT OR IGNORE INTO trigger_routine_state (
                     routine_id, last_precheck_sha256, consecutive_precheck_failures, state
                   ) VALUES (?, NULL, 0, ?)`,
                ).run(scopedRoutineId, routine.paused ? "paused" : "enabled");
              }
            }
          }
          return { botId: created.bot.botId, replayed: false };
        },
        listConnectorSlots() {
          return listVerifiedConnectorSlots(db, targetBotId);
        },
      },
      estop: deps.botPlatform?.ports.estop ?? { isEstopped: () => isEstopActive(db) },
      clock: { nowMs: () => Date.now() },
      secretScanner: deps.botPlatform?.ports.secrets,
    });
  };

  return new Hono()
    .use("*", async (c, next) => {
      const method = c.req.method.toUpperCase();
      if (method !== "GET" && method !== "HEAD") {
        const actor = deps.resolveActor(c);
        if (actor?.kind === "mobile_readonly") {
          return c.json(
            {
              error: {
                code: "mobile_scope_denied",
                message: "Read-only mobile session cannot perform bot mutations",
              },
            },
            403,
          );
        }
      }
      await next();
    })
    .get("/status", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const estop = deps.db ? isEstopActive(deps.db) : false;
      const estopEpoch = deps.db ? readEstopEpoch(deps.db) : 0;
      const policyEpoch = readPolicyEpoch(deps.db);
      const guaranteeGrade = resolveServerGuaranteeGrade(deps, deps.db);
      return c.json({
        estop,
        estopEpoch,
        policyEpoch,
        guaranteeGrade,
        runDriverRunning: deps.runDriver?.isRunning() ?? false,
        classBEnabled: deps.runDriver?.isClassBEnabled() ?? false,
        classBDisabled:
          deps.botPlatform?.extensionHost.isClassBDisabled ?? process.env.AFDESK_B_OFF === "1",
        loadedExtensions:
          deps.botPlatform?.extensionHost.listLoaded().map((ext) => ext.manifest.id) ?? [],
        arbiterOwner: deps.botPlatform?.arbiter.getOwner() ?? null,
        takeoverState: deps.botPlatform?.takeover.getState() ?? null,
        activeBrokerGrants: deps.botPlatform?.credentialBroker.activeGrantCount() ?? 0,
        afBridgeReady: Boolean(deps.botPlatform?.afBridge),
      });
    })
    .get("/delegation/capabilities", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const doctor = deps.getDoctorScope?.();
      const doctorContainment: HostContainmentMechanism | null =
        doctor?.containment === "landlock" ||
        doctor?.containment === "seatbelt" ||
        doctor?.containment === "none"
          ? doctor.containment
          : null;
      const doctorLandlockAbi =
        typeof doctor?.landlockAbi === "number"
          ? doctor.landlockAbi
          : typeof doctor?.landlock_abi === "number"
            ? doctor.landlock_abi
            : null;
      const capabilities = deps.probeDelegationCapabilities
        ? deps.probeDelegationCapabilities()
        : probeDelegationHostCapabilities({
            doctorContainment,
            ...(doctorLandlockAbi !== null ? { readLandlockAbi: () => doctorLandlockAbi } : {}),
          });
      return c.json({
        managed: capabilities.managed,
        reviewer: capabilities.reviewer,
        allowedCodingProviders: [...AF_SCOPED_WORKER_PROVIDERS],
        defaultComposition: DEFAULT_AF_DELEGATION_COMPOSITION,
      });
    })
    .route(
      "/",
      createBotsTemplatesRoutes({
        db: deps.db,
        runner: deps.runner,
        homeDir: deps.homeDir,
        projectionDb: deps.projectionDb ?? undefined,
        resolveActor: deps.resolveActor,
        buildImporter: (database, targetBotId) =>
          buildImporter(database, null, targetBotId ?? null),
        ...(deps.linkFetchFn ? { linkFetchFn: deps.linkFetchFn } : {}),
        ...(deps.linkSsrfOptions ? { linkSsrfOptions: deps.linkSsrfOptions } : {}),
      }),
    )
    .get("/", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) return c.json({ bots: [] });
      const includeArchived = c.req.query("includeArchived") === "true";
      const hasExecHost = hasTableColumn(deps.db, "bots", "exec_host_id");
      const extraCols = hasExecHost
        ? ", exec_host_id AS execHostId, origin_template_id AS originTemplateId, avatar_seed AS avatarSeed"
        : "";
      const sql = includeArchived
        ? `SELECT bot_id AS botId, slug, display_name AS displayName, kind, role, soul_sha256 AS soulSha256, autonomy_level AS autonomyLevel, exec_tier AS execTier, binding_id AS bindingId, policy_epoch AS policyEpoch, state, parent_bot_id AS parentBotId, expires_at AS expiresAt, created_at AS createdAt, updated_at AS updatedAt${extraCols} FROM bots ORDER BY created_at ASC LIMIT 200`
        : `SELECT bot_id AS botId, slug, display_name AS displayName, kind, role, soul_sha256 AS soulSha256, autonomy_level AS autonomyLevel, exec_tier AS execTier, binding_id AS bindingId, policy_epoch AS policyEpoch, state, parent_bot_id AS parentBotId, expires_at AS expiresAt, created_at AS createdAt, updated_at AS updatedAt${extraCols} FROM bots WHERE state != 'archived' ORDER BY created_at ASC LIMIT 200`;
      const bots = deps.db.prepare(sql).all();
      return c.json({ bots });
    })
    .post("/", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      if (isEstopActive(deps.db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "Bot creation blocked while E-Stop is active",
            },
          },
          409,
        );
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = CreateBotBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_bot_create",
              message: parsed.error.issues[0]?.message ?? "Invalid bot creation payload",
            },
          },
          400,
        );
      }
      if (parsed.data.botId && RESERVED_BOT_SUBPATHS.has(parsed.data.botId)) {
        return c.json(
          { error: { code: "invalid_bot_id", message: "Reserved botId is not allowed" } },
          400,
        );
      }
      const effectiveOriginTemplateId = parsed.data.originTemplateId?.trim() || null;
      if (effectiveOriginTemplateId && !isValidOriginTemplateId(effectiveOriginTemplateId)) {
        return c.json(
          {
            error: {
              code: "invalid_origin_template_id",
              message: `Unknown originTemplateId '${effectiveOriginTemplateId}'`,
            },
          },
          400,
        );
      }
      const enforcedAutonomyLevel = effectiveOriginTemplateId ? 0 : parsed.data.autonomyLevel;
      const enforcedBindingId = effectiveOriginTemplateId ? null : (parsed.data.bindingId ?? null);
      const enforcedCapabilities = effectiveOriginTemplateId ? [] : parsed.data.capabilities;
      if (
        parsed.data.agentHarness &&
        (!isNonExternalAgentProvider(parsed.data.agentHarness) ||
          scopeTierForProvider(parsed.data.agentHarness) === "external")
      ) {
        return c.json(
          {
            error: {
              code: "external_only_policy",
              message: "외부 에이전트는 봇 실행기로 선택할 수 없습니다",
            },
          },
          403,
        );
      }
      const hostCheck = validateSelectableExecHost(deps.db, parsed.data.execHostId);
      if (!hostCheck.ok) {
        return c.json(
          {
            error: {
              code: hostCheck.code,
              message: "선택한 실행 컴퓨터를 사용할 수 없습니다.",
            },
          },
          400,
        );
      }
      const instructionsText = parsed.data.instructionsMd;
      const soulSha256 =
        parsed.data.soulSha256 ??
        createHash("sha256")
          .update(instructionsText ?? `${parsed.data.displayName}:${parsed.data.role}`, "utf8")
          .digest("hex");
      const botStore = new BotStore(deps.db, { skipSchemaInit: true });
      try {
        const result = botStore.createBot({
          botId: parsed.data.botId,
          slug: parsed.data.slug,
          displayName: parsed.data.displayName,
          kind: parsed.data.kind,
          role: parsed.data.role,
          soulSha256,
          autonomyLevel: enforcedAutonomyLevel,
          execTier: parsed.data.execTier,
          bindingId: enforcedBindingId,
          parentBotId: parsed.data.parentBotId ?? null,
          expiresAt: parsed.data.expiresAt ?? null,
          capabilities: enforcedCapabilities,
          guards: parsed.data.guards,
        });
        if (instructionsText !== undefined) {
          writeBotDeskFlagValue(deps.db, `bot_soul:${result.bot.botId}`, instructionsText);
        }
        if (parsed.data.agentHarness !== undefined || parsed.data.model !== undefined) {
          writeBotDeskFlagValue(
            deps.db,
            `bot_pref:${result.bot.botId}`,
            JSON.stringify({
              harness: parsed.data.agentHarness ?? null,
              model: parsed.data.model ?? null,
            }),
          );
        }
        const avatarSeed = parsed.data.avatarSeed ?? result.bot.slug;
        if (hasTableColumn(deps.db, "bots", "exec_host_id")) {
          deps.db
            .prepare(
              "UPDATE bots SET exec_host_id = ?, origin_template_id = ?, avatar_seed = ? WHERE bot_id = ?",
            )
            .run(parsed.data.execHostId, effectiveOriginTemplateId, avatarSeed, result.bot.botId);
        }
        deps.broadcaster?.emitBotUpdated({
          botId: result.bot.botId,
          slug: result.bot.slug,
          displayName: result.bot.displayName,
          state: result.bot.state,
          policyEpoch: result.bot.policyEpoch,
          action: "created",
        });
        return c.json(
          {
            bot: {
              ...result.bot,
              execHostId: parsed.data.execHostId,
              originTemplateId: effectiveOriginTemplateId,
              avatarSeed,
              ...(instructionsText !== undefined ? { instructionsMd: instructionsText } : {}),
              providerPreference:
                parsed.data.agentHarness || parsed.data.model
                  ? {
                      harness: parsed.data.agentHarness ?? null,
                      model: parsed.data.model ?? null,
                    }
                  : null,
            },
            warnings: result.warnings,
          },
          201,
        );
      } catch (err) {
        if (err instanceof BotStoreError) {
          return c.json(
            { error: { code: err.code, message: err.message } },
            mapBotStoreErrorStatus(err.code),
          );
        }
        if (err instanceof z.ZodError) {
          return c.json(
            {
              error: {
                code: "invalid_bot_create",
                message: err.issues[0]?.message ?? "Invalid bot configuration",
              },
            },
            400,
          );
        }
        const msg = err instanceof Error ? err.message : String(err);
        if (msg.includes("UNIQUE constraint failed")) {
          return c.json(
            { error: { code: "bot_already_exists", message: "Bot slug or ID already exists" } },
            409,
          );
        }
        throw err;
      }
    })
    .get("/packs", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const packs = BUILTIN_SCENARIO_PACKS.map((pack) => ({ ...pack }));
      return c.json({ packs });
    })
    .get("/provider-bindings", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const botStore = new BotStore(deps.db, { skipSchemaInit: true });
      return c.json({ bindings: botStore.listProviderBindings() });
    })
    .put("/provider-bindings/:bindingId", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const paramBindingId = c.req.param("bindingId").trim();
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      if (!rawBody || typeof rawBody !== "object" || Array.isArray(rawBody)) {
        return c.json(
          { error: { code: "invalid_provider_binding", message: "Expected a JSON object" } },
          400,
        );
      }
      const rawRecord = rawBody as Record<string, unknown>;
      if (
        rawRecord.bindingId !== undefined &&
        String(rawRecord.bindingId).trim() !== paramBindingId
      ) {
        return c.json(
          {
            error: {
              code: "binding_id_mismatch",
              message: "Body bindingId must match URL bindingId parameter",
            },
          },
          400,
        );
      }
      const parsed = ProviderBindingSchema.safeParse({
        ...rawRecord,
        bindingId: paramBindingId,
      });
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_provider_binding",
              message: parsed.error.issues[0]?.message ?? "Invalid provider binding payload",
            },
          },
          400,
        );
      }
      const allowedHosts = deps.settings?.get().providers?.httpEndpointHosts ?? [];
      const endpointErr = validateProviderEndpoint(
        parsed.data.harness,
        parsed.data.endpoint,
        allowedHosts,
      );
      if (endpointErr !== null) {
        return c.json({ error: { code: "invalid_provider_endpoint", message: endpointErr } }, 400);
      }
      const botStore = new BotStore(deps.db, {
        skipSchemaInit: true,
        allowedEndpointHosts: allowedHosts,
      });
      try {
        const binding = botStore.upsertProviderBinding(parsed.data);
        return c.json({ binding });
      } catch (err) {
        if (err instanceof BotStoreError) {
          return c.json({ error: { code: err.code, message: err.message } }, 400);
        }
        throw err;
      }
    })
    .get("/:botId/route-steps", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const botId = c.req.param("botId");
      const botStore = new BotStore(deps.db, { skipSchemaInit: true });
      if (!botStore.getBot(botId)) {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      const routineKey = c.req.query("routineKey") ?? "";
      return c.json({ steps: botStore.listBotRouteSteps(botId, routineKey) });
    })
    .put("/:botId/route-steps", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const botId = c.req.param("botId");
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = PutBotRouteStepsBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_route_steps",
              message: parsed.error.issues[0]?.message ?? "Invalid route steps payload",
            },
          },
          400,
        );
      }
      const botStore = new BotStore(deps.db, { skipSchemaInit: true });
      try {
        const steps = botStore.setBotRouteSteps(
          botId,
          parsed.data.steps,
          parsed.data.routineKey ?? "",
        );
        return c.json({ steps });
      } catch (err) {
        if (err instanceof BotStoreError) {
          const status =
            err.code === "bot_not_found" || err.code === "binding_not_found" ? 404 : 400;
          return c.json({ error: { code: err.code, message: err.message } }, status);
        }
        throw err;
      }
    })
    .get("/approvals", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const filterBotId = c.req.query("botId")?.trim() || null;
      const statusFilter = c.req.query("status") === "all" ? "all" : "pending";
      const estop = deps.db ? isEstopActive(deps.db) : false;
      const nowMs = Date.now();

      const approvals: Array<{
        approvalId: string;
        cardId: string;
        botId: string;
        botName: string;
        runId: string;
        actionId: string;
        actionClass: string;
        riskClass: ActionRiskClass;
        reversible: boolean;
        tainted: boolean;
        payloadSha256: string;
        policyEpoch: number;
        status: string;
        createdAt: number;
        expiresAt: string;
        expiresAtMs: number;
        summary?: ApprovalSummaryView;
      }> = [];

      const cards: Array<{
        cardId: string;
        approvalId: string;
        kind: "approval" | "question" | "takeover" | "signoff" | "delegation" | "governance";
        botId: string;
        botName: string;
        runId: string;
        descriptor: {
          tool: string;
          actionClass: string;
          target: string;
          wallKind?: string;
        };
        payloadSha256: string;
        summary?: ApprovalSummaryView;
        policyEpoch: number;
        expiresAt: string;
        actions: Array<{
          id: string;
          action:
            | "approve"
            | "deny"
            | "skip"
            | "signoff"
            | "pause_routine"
            | "run_less_often"
            | "take_control"
            | "hand_back"
            | "answer";
          label: string;
          variant?: "primary" | "danger" | "secondary";
        }>;
        source:
          | "bot_approval"
          | "takeover_card"
          | "signoff_deliverable"
          | "needs_you_run"
          | "af_workflow";
        isAfItem?: boolean;
        afWorkflowHref?: string;
        questionOptions?: string[];
      }> = [];

      const seenApprovalIds = new Set<string>();
      const seenRunIdsWithApproval = new Set<string>();
      const botNameById = new Map<string, string>();

      if (deps.db && hasTable(deps.db, "bots")) {
        const botRows = deps.db
          .prepare("SELECT bot_id, display_name FROM bots")
          .all() as unknown as Array<{ readonly bot_id: string; readonly display_name: string }>;
        for (const row of botRows) {
          botNameById.set(row.bot_id, row.display_name);
        }
      }

      const ticketMetaByApprovalId = new Map<
        string,
        { cardId: string; riskClass: ActionRiskClass }
      >();
      if (deps.db && hasTable(deps.db, "action_ticket_approvals")) {
        const ticketMetaRows = deps.db
          .prepare(
            "SELECT approval_id, card_id, risk_class FROM action_ticket_approvals WHERE status = 'pending'",
          )
          .all() as unknown as Array<{
          readonly approval_id: string;
          readonly card_id: string;
          readonly risk_class: ActionRiskClass;
        }>;
        for (const row of ticketMetaRows) {
          ticketMetaByApprovalId.set(row.approval_id, {
            cardId: row.card_id,
            riskClass: row.risk_class,
          });
        }
      }

      if (deps.db && hasTable(deps.db, "bot_approvals")) {
        const whereClauses: string[] = [];
        const params: Array<string | number> = [];
        if (statusFilter === "pending") {
          whereClauses.push("status = 'pending' AND expires_at > ?");
          params.push(nowMs);
        }
        if (filterBotId) {
          whereClauses.push("bot_id = ?");
          params.push(filterBotId);
        }
        const whereSql = whereClauses.length > 0 ? `WHERE ${whereClauses.join(" AND ")}` : "";
        const rows = deps.db
          .prepare(
            `SELECT approval_id, bot_id, run_id, action_id, action_class, reversible, tainted,
                    payload_sha256, policy_epoch, status, created_at, expires_at
               FROM bot_approvals
               ${whereSql}
              ORDER BY created_at DESC
              LIMIT 200`,
          )
          .all(...params) as unknown as Array<{
          readonly approval_id: string;
          readonly bot_id: string;
          readonly run_id: string;
          readonly action_id: string;
          readonly action_class: string;
          readonly reversible: number;
          readonly tainted: number;
          readonly payload_sha256: string;
          readonly policy_epoch: number;
          readonly status: string;
          readonly created_at: number;
          readonly expires_at: number;
        }>;

        const summaries = readApprovalSummaries(
          deps.db,
          rows.map((r) => r.approval_id),
        );
        const sendPreviews = new ConnectorStore(deps.db, {
          skipSchemaInit: true,
        }).readSendPreviewsMap(rows.map((r) => r.approval_id));
        for (const row of rows) {
          const ticketMeta = ticketMetaByApprovalId.get(row.approval_id);
          const cardId = ticketMeta?.cardId ?? `apr:${row.approval_id}`;
          const riskClass =
            ticketMeta?.riskClass ??
            mapActionClassToRiskClass(row.action_class, row.reversible, row.tainted);
          const botName = botNameById.get(row.bot_id) ?? row.bot_id;
          const summary = composeApprovalSummaryView(summaries.get(row.approval_id), {
            actionClass: row.action_class,
            sha256: row.payload_sha256,
            epoch: row.policy_epoch,
            botName,
            createdAt: row.created_at,
          });
          const sendPreview = sendPreviews.get(row.approval_id);
          const expiresAtIso = new Date(row.expires_at).toISOString();

          seenApprovalIds.add(row.approval_id);
          if (row.status === "pending") {
            seenRunIdsWithApproval.add(row.run_id);
          }

          approvals.push({
            approvalId: row.approval_id,
            cardId,
            botId: row.bot_id,
            botName,
            runId: row.run_id,
            actionId: row.action_id,
            actionClass: row.action_class,
            riskClass,
            reversible: row.reversible === 1,
            tainted: row.tainted === 1,
            payloadSha256: row.payload_sha256,
            policyEpoch: row.policy_epoch,
            status: row.status,
            createdAt: row.created_at,
            expiresAt: expiresAtIso,
            expiresAtMs: row.expires_at,
            summary,
            ...(sendPreview ? { sendPreview } : {}),
          });

          if (row.status === "pending") {
            const isSignoff = row.action_class === "deliverable_signoff";
            const isDelegation = row.action_class === "af_delegate";
            cards.push({
              cardId,
              approvalId: row.approval_id,
              kind: isSignoff ? "signoff" : isDelegation ? "delegation" : "approval",
              botId: row.bot_id,
              botName,
              runId: row.run_id,
              descriptor: {
                tool: row.action_id,
                actionClass: row.action_class,
                target: sendPreview ? sendPreview.recipientsOrTarget.join(", ") : row.run_id,
              },
              payloadSha256: row.payload_sha256,
              summary,
              ...(sendPreview ? { sendPreview } : {}),
              policyEpoch: row.policy_epoch,
              expiresAt: expiresAtIso,
              actions: isSignoff
                ? [
                    { id: "signoff", action: "signoff", label: "Sign off", variant: "primary" },
                    { id: "deny", action: "deny", label: "Reject", variant: "danger" },
                  ]
                : [
                    { id: "approve", action: "approve", label: "Approve", variant: "primary" },
                    { id: "deny", action: "deny", label: "Deny", variant: "danger" },
                    { id: "skip", action: "skip", label: "Skip", variant: "secondary" },
                  ],
              source: isSignoff
                ? "signoff_deliverable"
                : isDelegation
                  ? "af_workflow"
                  : "bot_approval",
              ...(isDelegation ? { isAfItem: true, afWorkflowHref: "/af" } : {}),
            });
          }
        }
      }

      if (deps.db && hasTable(deps.db, "action_ticket_approvals")) {
        const whereClauses: string[] = [];
        const params: string[] = [];
        if (statusFilter === "pending") {
          whereClauses.push("status = 'pending'");
        }
        if (filterBotId) {
          whereClauses.push("bot_id = ?");
          params.push(filterBotId);
        }
        const whereSql = whereClauses.length > 0 ? `WHERE ${whereClauses.join(" AND ")}` : "";
        const rows = deps.db
          .prepare(
            `SELECT approval_id, card_id, bot_id, payload_sha256, policy_epoch, risk_class, status
               FROM action_ticket_approvals
               ${whereSql}
              LIMIT 200`,
          )
          .all(...params) as unknown as Array<{
          readonly approval_id: string;
          readonly card_id: string;
          readonly bot_id: string;
          readonly payload_sha256: string;
          readonly policy_epoch: number;
          readonly risk_class: ActionRiskClass;
          readonly status: string;
        }>;
        const fallbackExpMs = nowMs + 600_000;
        const fallbackExpIso = new Date(fallbackExpMs).toISOString();
        for (const row of rows) {
          if (seenApprovalIds.has(row.approval_id)) continue;
          const botName = botNameById.get(row.bot_id) ?? row.bot_id;
          approvals.push({
            approvalId: row.approval_id,
            cardId: row.card_id,
            botId: row.bot_id,
            botName,
            runId: row.card_id,
            actionId: row.card_id,
            actionClass: row.risk_class,
            riskClass: row.risk_class,
            reversible: row.risk_class === "reversible_l2" || row.risk_class === "read",
            tainted: row.risk_class === "af_delegate_tainted",
            payloadSha256: row.payload_sha256,
            policyEpoch: row.policy_epoch,
            status: row.status,
            createdAt: nowMs,
            expiresAt: fallbackExpIso,
            expiresAtMs: fallbackExpMs,
          });
          if (row.status === "pending") {
            const isGovernance = row.risk_class === "governance";
            cards.push({
              cardId: row.card_id,
              approvalId: row.approval_id,
              kind: isGovernance ? "governance" : "approval",
              botId: row.bot_id,
              botName,
              runId: row.card_id,
              descriptor: {
                tool: row.card_id,
                actionClass: row.risk_class,
                target: row.bot_id,
              },
              payloadSha256: row.payload_sha256,
              policyEpoch: row.policy_epoch,
              expiresAt: fallbackExpIso,
              actions: isGovernance
                ? [
                    {
                      id: "pause_routine",
                      action: "pause_routine",
                      label: "Pause routine",
                      variant: "danger",
                    },
                    {
                      id: "run_less_often",
                      action: "run_less_often",
                      label: "Run less often",
                      variant: "secondary",
                    },
                    { id: "skip", action: "skip", label: "Skip", variant: "secondary" },
                  ]
                : [
                    { id: "approve", action: "approve", label: "Approve", variant: "primary" },
                    { id: "deny", action: "deny", label: "Deny", variant: "danger" },
                    { id: "skip", action: "skip", label: "Skip", variant: "secondary" },
                  ],
              source: "bot_approval",
            });
          }
        }
      }

      if (deps.botPlatform) {
        const openTakeovers = deps.botPlatform.takeover
          .listCards()
          .filter(
            (card) =>
              card.status === "open" &&
              card.expiresAt > nowMs &&
              (!filterBotId || card.botId === filterBotId),
          );
        for (const card of openTakeovers) {
          const botName = botNameById.get(card.botId) ?? card.botId;
          const payloadSha256 = createHash("sha256")
            .update(JSON.stringify(["takeover", card.cardId, card.runId, card.siteEtld1]), "utf8")
            .digest("hex");
          cards.push({
            cardId: card.cardId,
            approvalId: card.cardId,
            kind: "takeover",
            botId: card.botId,
            botName,
            runId: card.runId,
            descriptor: {
              tool: "browser",
              actionClass: "take_control",
              target: card.siteEtld1,
              wallKind: card.kind,
            },
            payloadSha256,
            policyEpoch: deps.botPlatform.ticketStore.getBotPolicyEpoch(card.botId),
            expiresAt: new Date(card.expiresAt).toISOString(),
            actions: [
              {
                id: "take_control",
                action: "take_control",
                label: "Take control",
                variant: "primary",
              },
              { id: "skip", action: "skip", label: "Skip", variant: "secondary" },
            ],
            source: "takeover_card",
          });
        }
      }

      if (deps.db && hasTable(deps.db, "bot_runs")) {
        const needsYouRows = (filterBotId
          ? deps.db
              .prepare(
                `SELECT r.run_id, r.bot_id, r.domain, r.policy_epoch, r.last_event_seq, r.last_event_sha256, r.updated_at
                     FROM bot_runs r
                     INNER JOIN bots b ON b.bot_id = r.bot_id
                    WHERE r.state = 'NEEDS_YOU'
                      AND b.state != 'archived'
                      AND r.policy_epoch = b.policy_epoch
                      AND r.bot_id = ?
                    ORDER BY r.updated_at DESC
                    LIMIT 100`,
              )
              .all(filterBotId)
          : deps.db
              .prepare(
                `SELECT r.run_id, r.bot_id, r.domain, r.policy_epoch, r.last_event_seq, r.last_event_sha256, r.updated_at
                     FROM bot_runs r
                     INNER JOIN bots b ON b.bot_id = r.bot_id
                    WHERE r.state = 'NEEDS_YOU'
                      AND b.state != 'archived'
                      AND r.policy_epoch = b.policy_epoch
                    ORDER BY r.updated_at DESC
                    LIMIT 100`,
              )
              .all()) as unknown as Array<{
          readonly run_id: string;
          readonly bot_id: string;
          readonly domain: string;
          readonly policy_epoch: number;
          readonly last_event_seq: number;
          readonly last_event_sha256: string;
          readonly updated_at: number;
        }>;
        for (const row of needsYouRows) {
          if (seenRunIdsWithApproval.has(row.run_id)) continue;
          const botName = botNameById.get(row.bot_id) ?? row.bot_id;
          const payloadSha256 = computeNeedsYouResumePayloadSha256({
            runId: row.run_id,
            to: "RUNNING",
            lastEventSeq: Number(row.last_event_seq),
            lastEventSha256: row.last_event_sha256,
          });
          const cardId = `needs_you:${row.run_id}`;
          cards.push({
            cardId,
            approvalId: cardId,
            kind: "question",
            botId: row.bot_id,
            botName,
            runId: row.run_id,
            descriptor: {
              tool: row.domain,
              actionClass: "resume_run",
              target: row.run_id,
            },
            payloadSha256,
            policyEpoch: Number(row.policy_epoch),
            expiresAt: new Date(row.updated_at + TWENTY_FOUR_HOURS_MS).toISOString(),
            actions: [
              { id: "answer", action: "answer", label: "Answer & Resume", variant: "primary" },
              { id: "skip", action: "skip", label: "Skip", variant: "secondary" },
            ],
            source: "needs_you_run",
            questionOptions: ["Resume run", "Cancel run"],
          });
        }
      }

      return c.json({ estop, approvals, cards });
    })
    .post("/tickets/biometric-challenge", async (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      if (actor.kind !== "mobile_owner") {
        return c.json(
          {
            error: {
              code: "biometric_challenge_mobile_only",
              message: "Biometric challenges are for paired mobile sessions",
            },
          },
          409,
        );
      }
      const parsed = z
        .object({ ticketId: z.string().min(8).max(128) })
        .strict()
        .safeParse(await c.req.json().catch(() => null));
      if (!parsed.success) {
        return c.json(
          { error: { code: "invalid_biometric_challenge", message: "ticketId is required" } },
          400,
        );
      }
      if (!deps.biometricKeyFor?.(actor.id)) return biometricKeyMissing(c);
      const ticket = deps.botPlatform?.ticketStore.getIssuedTicket(parsed.data.ticketId);
      if (!ticket || ticket.deviceBinding !== actor.id) {
        return c.json(
          { error: { code: "ticket_not_found", message: "No such ticket for this device" } },
          404,
        );
      }
      const issued = biometricChallenges.issue(
        actor.id,
        ticketSubject(ticket.ticketId),
        ticket.payloadSha256,
        Date.now(),
      );
      return c.json({
        biometricChallengeId: issued.id,
        expiresAt: new Date(issued.expiresAtMs).toISOString(),
        signingPayload: issued.signingPayload,
      });
    })
    .post("/estop/release-challenge", (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      if (actor.kind !== "mobile_owner") {
        return c.json(
          {
            error: {
              code: "release_challenge_mobile_only",
              message:
                "Release challenges are for paired mobile sessions; desktop releases directly",
            },
          },
          409,
        );
      }
      if (!isEstopActive(deps.db)) {
        return c.json(
          { error: { code: "estop_not_active", message: "E-Stop is not engaged" } },
          409,
        );
      }
      if (!deps.biometricKeyFor?.(actor.id)) return biometricKeyMissing(c);
      const issued = biometricChallenges.issue(
        actor.id,
        estopReleaseSubject(readEstopEpoch(deps.db)),
        NO_PAYLOAD_SHA,
        Date.now(),
      );
      return c.json({
        biometricChallengeId: issued.id,
        expiresAt: new Date(issued.expiresAtMs).toISOString(),
        signingPayload: issued.signingPayload,
      });
    })
    .post("/estop", async (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = EstopToggleBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_estop_request",
              message: parsed.error.issues[0]?.message ?? "Invalid estop payload",
            },
          },
          400,
        );
      }
      const db = deps.db;
      const nowMs = Date.now();

      if (!parsed.data.active) {
        let releaseChannel: "desktop" | "mobile_biometric" = "desktop";
        if (actor.kind !== "desktop_owner") {
          const { biometricChallengeId, biometricSignature } = parsed.data;
          if (biometricChallengeId === undefined && biometricSignature === undefined) {
            return c.json(
              {
                error: {
                  code: "desktop_owner_required",
                  message:
                    "Releasing E-Stop requires desktop owner verification, or a mobile release challenge signed with the device's biometric key",
                },
              },
              403,
            );
          }
          if (biometricChallengeId === undefined) {
            return c.json(
              {
                error: {
                  code: "release_challenge_required",
                  message: "Request a release challenge before confirming the release",
                },
              },
              403,
            );
          }
          if (biometricSignature === undefined) {
            return c.json(
              {
                error: {
                  code: "biometric_verification_required",
                  message: "Sign the release challenge with the biometric key",
                },
              },
              403,
            );
          }
          const outcome = biometricChallenges.consume(
            biometricChallengeId,
            actor.id,
            estopReleaseSubject(readEstopEpoch(db)),
            nowMs,
          );
          if (outcome.verdict !== "ok") {
            return c.json(
              {
                error: {
                  code: "release_challenge_invalid",
                  message: `Release challenge rejected (${outcome.verdict}); start the release again`,
                },
              },
              outcome.verdict === "expired" || outcome.verdict === "subject_mismatch" ? 409 : 403,
            );
          }
          const releaseKey = deps.biometricKeyFor?.(actor.id);
          if (!releaseKey) return biometricKeyMissing(c);
          if (!verifyBiometricSignature(releaseKey, outcome.signingPayload, biometricSignature)) {
            return c.json(
              {
                error: {
                  code: "biometric_required",
                  message: "The biometric signature did not verify",
                },
              },
              403,
            );
          }
          releaseChannel = "mobile_biometric";
        }
        const cleared = runInSavepointTx(db, () => {
          const estopStore = new SqliteEstopStore(db, { now: () => nowMs });
          let currentEpoch = 0;
          try {
            currentEpoch = estopStore.readEstopState().estopEpoch;
          } catch {
            currentEpoch = 0;
          }
          const estoppedBefore = hasTable(db, "bots")
            ? Number(
                (
                  db.prepare("SELECT COUNT(*) AS cnt FROM bots WHERE state = 'estopped'").get() as {
                    cnt: number;
                  }
                ).cnt,
              )
            : 0;
          const botStore = new BotStore(db, { skipSchemaInit: true });
          botStore.clearEstop({ clearedBy: actor.id, channel: releaseChannel });
          estopStore.writeEstopState({ estopped: false, estopEpoch: currentEpoch });
          return { estopEpoch: currentEpoch, pausedBots: estoppedBefore };
        });
        deps.broadcaster?.emitEstopChanged({
          active: false,
          estopEpoch: cleared.estopEpoch,
          channel: releaseChannel,
          reason: parsed.data.reason ? parsed.data.reason.slice(0, 256) : null,
        });
        return c.json({
          estop: false as const,
          estopEpoch: cleared.estopEpoch,
          clearedBy: actor.id,
          channel: releaseChannel,
          pausedBots: cleared.pausedBots,
          actorKind: actor.kind,
        });
      }

      if (deps.botPlatform) {
        stopSchedulePoller();
        const botPlatform = deps.botPlatform;
        const engagedOutcome = runInSavepointTx(db, () => {
          const preQuarantinedMediaEffects = hasTable(db, "bot_external_effects")
            ? botPlatform.mediaSlotLedger
                .listByStates(["reserved", "submitted"])
                .filter((effect) => effect.targetChannelOrRecipient.startsWith("http-media:"))
            : [];
          const result = engageBotPlatformEstop({ db, botPlatform, nowMs });
          if (hasTable(db, "bots")) {
            db.prepare(
              "UPDATE bots SET state = 'estopped', updated_at = ? WHERE state != 'archived'",
            ).run(nowMs);
          }
          return { result, preQuarantinedMediaEffects };
        });
        const engaged = engagedOutcome.result;
        const mcpTaskEstop = deps.runDriver
          ? await deps.runDriver.handleEstop({
              preQuarantinedMediaEffects: engagedOutcome.preQuarantinedMediaEffects,
            })
          : await botPlatform.mcpTasksRuntime.handleEstop();
        await deps.botBrowserManager?.killAll("E_ESTOP");
        void botPlatform.credentialBroker.isEstopped;
        deps.broadcaster?.emitEstopChanged({
          active: true,
          estopEpoch: engaged.estopEpoch,
          channel: actor.kind === "desktop_owner" ? "desktop" : "mobile",
          reason: parsed.data.reason ? parsed.data.reason.slice(0, 256) : null,
        });
        return c.json({
          estop: true as const,
          ...engaged,
          ...(mcpTaskEstop ? { mcpTaskEstop } : {}),
          actorKind: actor.kind,
        });
      }

      stopSchedulePoller();
      const engaged = runInSavepointTx(db, () => {
        const estopStore = new SqliteEstopStore(db, { now: () => nowMs });
        let beforeEpoch = 0;
        try {
          beforeEpoch = estopStore.readEstopState().estopEpoch;
        } catch {
          beforeEpoch = 0;
        }
        const estopEpoch = beforeEpoch + 1;
        const botStore = new BotStore(db, { skipSchemaInit: true });
        const triggered = botStore.triggerEstop();
        estopStore.writeEstopState({ estopped: true, estopEpoch });

        let voidedInstallApprovals = 0;
        if (hasTable(db, "owner_install_approvals")) {
          const res = db
            .prepare(
              "UPDATE owner_install_approvals SET status = 'void' WHERE status IN ('pending', 'approved')",
            )
            .run();
          voidedInstallApprovals = Number(res.changes);
        }

        let updatedSteps = 0;
        if (hasTable(db, "bot_run_steps") && hasTable(db, "bot_runs")) {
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
        if (hasTable(db, "bot_runs")) {
          const res = db
            .prepare(
              `UPDATE bot_runs
                  SET state = 'ESTOPPED', updated_at = ?, finished_at = ?
                WHERE state NOT IN ('QUIET_SKIP','DONE','FAILED','CANCELLED','ESTOPPED')`,
            )
            .run(nowMs, nowMs);
          estoppedRuns = Number(res.changes);
        }

        if (hasTable(db, "bot_external_effects")) {
          db.prepare(
            `UPDATE bot_external_effects
                SET state = 'uncertain',
                    pending_cost_micros = estimated_cost_micros,
                    updated_at = ?
              WHERE state IN ('reserved', 'submitted')
                AND substr(target_channel, 1, 11) = 'http-media:'`,
          ).run(nowMs);
        }

        return {
          estopEpoch,
          bumpedBots: triggered.estoppedBots,
          voidedApprovals: triggered.voidedApprovals,
          voidedInstallApprovals,
          estoppedRuns,
          updatedSteps,
        };
      });

      await deps.runDriver?.handleEstop();
      await deps.botBrowserManager?.killAll("E_ESTOP");
      deps.broadcaster?.emitEstopChanged({
        active: true,
        estopEpoch: engaged.estopEpoch,
        channel: actor.kind === "desktop_owner" ? "desktop" : "mobile",
        reason: parsed.data.reason ? parsed.data.reason.slice(0, 256) : null,
      });

      return c.json({
        estop: true as const,
        ...engaged,
        actorKind: actor.kind,
      });
    })
    .get("/:botId/pages", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) return c.json({ pages: [] });
      const botId = c.req.param("botId");
      const nowMs = Date.now();
      const rows = deps.db
        .prepare(
          "SELECT page_id AS pageId, bot_id AS botId, owner_id AS ownerId, title, source_kind AS sourceKind, current_version AS currentVersion, approved_version AS approvedVersion, visibility, allowed_readers_json AS allowedReadersJson, expires_at AS expiresAt, revoked_at AS revokedAt, updated_at AS updatedAt FROM bot_pages WHERE bot_id = ? ORDER BY updated_at DESC LIMIT 50",
        )
        .all(botId) as unknown as Array<{
        readonly pageId: string;
        readonly botId: string;
        readonly ownerId: string;
        readonly title: string;
        readonly sourceKind: string;
        readonly currentVersion: number;
        readonly approvedVersion: number | null;
        readonly visibility: string;
        readonly allowedReadersJson: string;
        readonly expiresAt: number | null;
        readonly revokedAt: number | null;
        readonly updatedAt: number;
      }>;
      const pages = rows
        .filter((row) => {
          if (row.ownerId === actor.id) return true;
          if (row.visibility === "private") return false;
          if (row.revokedAt !== null) return false;
          if (row.expiresAt !== null && row.expiresAt <= nowMs) return false;
          if (row.visibility === "link") return true;
          if (row.visibility === "people") {
            try {
              const readers = JSON.parse(row.allowedReadersJson) as unknown;
              return Array.isArray(readers) && readers.includes(actor.id);
            } catch {
              return false;
            }
          }
          return false;
        })
        .map((row) => ({
          pageId: row.pageId,
          botId: row.botId,
          title: row.title,
          sourceKind: row.sourceKind,
          currentVersion: row.currentVersion,
          approvedVersion: row.approvedVersion,
          visibility: row.visibility,
          updatedAt: row.updatedAt,
        }));
      return c.json({ pages });
    })
    .get("/:botId/worktrees", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) return c.json({ worktrees: [] });
      const botId = c.req.param("botId");
      const worktrees = deps.db
        .prepare(
          "SELECT worktree_id AS worktreeId, bot_id AS botId, repo_id AS repoId, slug, status, commit_sha AS commitSha, updated_at AS updatedAt FROM bot_worktrees WHERE bot_id = ? ORDER BY updated_at DESC LIMIT 50",
        )
        .all(botId);
      return c.json({ worktrees });
    })
    .get("/:botId/skills", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) return c.json({ skills: [] });
      const botId = c.req.param("botId");
      const skills = deps.db
        .prepare(
          "SELECT skill_id AS skillId, name, description, git_commit AS gitCommit, tree_sha256 AS treeSha256, origin, pinned_at AS pinnedAt FROM bot_skill_catalog WHERE bot_id = ? ORDER BY skill_id ASC LIMIT 256",
        )
        .all(botId);
      return c.json({ skills });
    })
    .post("/:botId/skills/install-release", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = InstallSkillReleaseBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_install_release",
              message: parsed.error.issues[0]?.message ?? "Invalid install-release payload",
            },
          },
          400,
        );
      }

      const botId = c.req.param("botId");
      const nowMs = Date.now();
      const db = deps.db;
      if (isBotEstopFlagActive(db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "Skill release installation blocked while estop is active",
            },
          },
          409,
        );
      }
      const botStore = new BotStore(db, { skipSchemaInit: true, now: () => nowMs });
      const bot = botStore.getBot(botId);
      if (!bot) {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      if (bot.state === "archived") {
        return c.json(
          { error: { code: "bot_archived", message: "Archived bots cannot install skills" } },
          409,
        );
      }

      const lookupRelease = deps.getReviewedSkillRelease ?? getReviewedRelease;
      const candidate = lookupRelease(parsed.data.id, parsed.data.version, {
        includeRevoked: true,
      });
      if (!candidate) {
        return c.json(
          {
            error: {
              code: "skill_release_not_found",
              message: `Reviewed skill release '${parsed.data.id}@${parsed.data.version}' was not found`,
            },
          },
          404,
        );
      }
      if (candidate.revoked) {
        return c.json(
          {
            error: {
              code: "skill_release_revoked",
              message: `Reviewed skill release '${parsed.data.id}@${parsed.data.version}' has been revoked`,
            },
          },
          409,
        );
      }
      if (candidate.tier !== "desk" || candidate.tree.algo !== "desk-tree-v1") {
        return c.json(
          {
            error: {
              code: "invalid_skill_release",
              message: `Release '${parsed.data.id}@${parsed.data.version}' is not a valid desk release`,
            },
          },
          409,
        );
      }
      if (candidate.tree.sha256 !== parsed.data.expectedTreeSha256) {
        return c.json(
          {
            error: {
              code: "skill_tree_sha256_mismatch",
              message: "expectedTreeSha256 does not match the reviewed release tree",
            },
          },
          409,
        );
      }

      const skillMdEntry =
        candidate.files.length === 1 && candidate.files[0]?.relPath === "SKILL.md"
          ? candidate.files[0]
          : null;
      if (!skillMdEntry) {
        return c.json(
          {
            error: {
              code: "invalid_skill_release",
              message: "Desk skill release must contain exactly one SKILL.md file",
            },
          },
          409,
        );
      }

      const skillMdBytes = candidate.rawBytes;
      const actualFileSha = sha256Hex(skillMdBytes);
      const built = buildSkillManifestFromBuffers([{ relPath: "SKILL.md", bytes: skillMdBytes }]);
      if (
        actualFileSha !== skillMdEntry.sha256 ||
        skillMdBytes.byteLength !== skillMdEntry.bytes ||
        built.treeSha256 !== candidate.tree.sha256
      ) {
        return c.json(
          {
            error: {
              code: "skill_pin_mismatch",
              message: "Reviewed release bytes failed integrity verification",
            },
          },
          409,
        );
      }

      let validatedDoc: ReturnType<typeof validateDeskSkillDocument>;
      try {
        validatedDoc = validateDeskSkillDocument(skillMdBytes, candidate.id, candidate.version);
        parseSkillMarkdown(skillMdBytes);
      } catch (err) {
        return c.json(
          {
            error: {
              code: "invalid_skill_markdown",
              message: err instanceof Error ? err.message : "Invalid desk skill document",
            },
          },
          409,
        );
      }

      if (
        validatedDoc.body.algo !== candidate.body.algo ||
        validatedDoc.body.sha256 !== candidate.body.sha256 ||
        validatedDoc.body.bytes !== candidate.body.bytes
      ) {
        return c.json(
          {
            error: {
              code: "skill_pin_mismatch",
              message: "Reviewed release body digest failed verification",
            },
          },
          409,
        );
      }

      if (
        !defaultP45SecretScanner.scan(validatedDoc.instructionsMd).clean ||
        !defaultP45SecretScanner.scan(
          `${validatedDoc.metadata.name}\n${validatedDoc.metadata.description}`,
        ).clean
      ) {
        return c.json(
          {
            error: {
              code: "skill_secret_detected",
              message: "Reviewed release contains blocked secret material",
            },
          },
          409,
        );
      }

      const catalogStore = new SkillCatalogStore(db);
      let existingPin: BotSkillCatalogRecord | null = null;
      try {
        existingPin = catalogStore.getSkill(botId, candidate.id);
      } catch (err) {
        if (err instanceof SkillPinConflictError) {
          return c.json(
            {
              error: {
                code: "skill_id_conflict",
                message: `Existing pin conflict for '${candidate.id}' on bot '${botId}'`,
              },
            },
            409,
          );
        }
        throw err;
      }

      if (existingPin) {
        const existingReviewed = existingPin.version
          ? lookupRelease(existingPin.skillId, existingPin.version, { includeRevoked: true })
          : null;
        if (!existingReviewed || existingReviewed.tree.sha256 !== existingPin.treeSha256) {
          return c.json(
            {
              error: {
                code: "skill_id_conflict",
                message: `Bot '${botId}' already has a non-reviewed skill pinned as '${candidate.id}'`,
              },
            },
            409,
          );
        }
      }

      const fsReader =
        deps.botPlatform?.ports.skillTreeFs ??
        (deps.homeDir ? createFsSkillTreeReader(join(deps.homeDir, "bots")) : undefined);
      const skillRoot = fsReader?.resolveSkillRoot(botId, candidate.id) ?? null;
      if (!skillRoot) {
        return c.json(
          {
            error: {
              code: "skill_fs_unconfigured",
              message: "Bot skill filesystem root is unavailable on this host",
            },
          },
          503,
        );
      }

      const skillsParentDir = dirname(skillRoot);
      mkdirSync(skillsParentDir, { recursive: true });
      if (existsSync(skillRoot)) {
        const existingStat = lstatSync(skillRoot);
        if (existingStat.isSymbolicLink() || !existingStat.isDirectory()) {
          return c.json(
            {
              error: {
                code: "skill_pin_mismatch",
                message: "Existing bot skill path is not a regular directory",
              },
            },
            409,
          );
        }
      }

      const stageDir = mkdtempSync(join(skillsParentDir, `.install-${candidate.id}-`));
      let pinnedRecord: BotSkillCatalogRecord;
      try {
        writeFileSync(join(stageDir, "SKILL.md"), skillMdBytes);
        pinnedRecord = catalogStore.pinSkillMetadata({
          botId,
          skillId: candidate.id,
          gitCommit: candidate.source.baseCommit,
          treeSha256: candidate.tree.sha256,
          name: validatedDoc.metadata.name,
          description: validatedDoc.metadata.description,
          triggers: [],
          allowedTools: candidate.toolPolicy,
          version: candidate.version,
          manifest: built.manifest,
          instructionsBytes: validatedDoc.instructionsBytes,
          origin: "owner",
          pinnedAt: nowMs,
        });

        if (existsSync(skillRoot)) {
          const backupDir = join(
            skillsParentDir,
            `.backup-${candidate.id}-${randomUUID().slice(0, 8)}`,
          );
          renameSync(skillRoot, backupDir);
          try {
            renameSync(stageDir, skillRoot);
          } catch (swapErr) {
            renameSync(backupDir, skillRoot);
            throw swapErr;
          }
          rmSync(backupDir, { recursive: true, force: true });
        } else {
          renameSync(stageDir, skillRoot);
        }
      } catch (err) {
        rmSync(stageDir, { recursive: true, force: true });
        throw err;
      }

      return c.json({ ok: true, skill: pinnedRecord }, 200);
    })
    .get("/:botId/playbooks", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) return c.json({ playbooks: [] });
      const botId = c.req.param("botId");
      const playbooks = deps.db
        .prepare(
          "SELECT playbook_id AS playbookId, name, revision, status, updated_at AS updatedAt FROM bot_playbooks WHERE bot_id = ? ORDER BY updated_at DESC LIMIT 100",
        )
        .all(botId);
      return c.json({ playbooks });
    })
    .get("/:botId/runs", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) return c.json({ runs: [] });
      const botId = c.req.param("botId");
      return c.json({ runs: listBotRuns(deps.db, botId, 50) });
    })
    .get("/:botId/messages", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const botId = c.req.param("botId");
      const botStore = new BotStore(deps.db, { skipSchemaInit: true });
      const bot = botStore.getBot(botId);
      if (!bot) {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      const conversationId = c.req.query("conversationId")?.trim() || undefined;
      const afterSeqRaw = Number(c.req.query("afterSeq") ?? "0");
      const limitRaw = Number(c.req.query("limit") ?? "200");
      const conversation = ensureBotConversation(deps.db, {
        botId,
        conversationId,
        title: bot.displayName,
      });
      const messages = listBotChatMessages(deps.db, conversation.conversationId, {
        afterSeq: Number.isFinite(afterSeqRaw) && afterSeqRaw >= 0 ? Math.floor(afterSeqRaw) : 0,
        limit: Number.isFinite(limitRaw) && limitRaw > 0 ? Math.floor(limitRaw) : 200,
      });
      return c.json({
        ok: true,
        conversation,
        conversationId: conversation.conversationId,
        botId,
        messages,
      });
    })
    .post("/:botId/messages", async (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = BotChatMessageBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_bot_message",
              message: parsed.error.issues[0]?.message ?? "Invalid bot message payload",
            },
          },
          400,
        );
      }
      const botId = c.req.param("botId");
      const skillParsed = parseSkillInvocation({
        prompt: parsed.data.prompt ?? parsed.data.content ?? "",
        skillName: parsed.data.skillName,
        defaultPromptPrefix: "Execute skill",
      });
      if (!skillParsed.ok) {
        return c.json(
          { error: { code: skillParsed.code, message: skillParsed.message } },
          skillParsed.status,
        );
      }
      const workingPrompt = skillParsed.prompt;
      const requestedSkillName = skillParsed.skillName;
      let resolvedSkill: ResolvedPinnedSkillRun | undefined;
      if (requestedSkillName) {
        const skillRes = resolvePinnedBotSkillForRun({
          db: deps.db,
          botId,
          skillQuery: requestedSkillName,
          homeDir: deps.homeDir,
          skillTreeFs: deps.botPlatform?.ports.skillTreeFs,
          getReviewedSkillRelease: deps.getReviewedSkillRelease,
        });
        if (!skillRes.ok) {
          return c.json(
            { error: { code: skillRes.code, message: skillRes.message } },
            skillRes.status,
          );
        }
        resolvedSkill = skillRes.skill;
      }
      const hostResolution = resolveBotExecRunner(deps.db, botId, deps);
      if (!hostResolution.ok) {
        return c.json(
          { error: { code: hostResolution.code, message: hostResolution.message } },
          hostResolution.status,
        );
      }
      const modelExecutor =
        deps.ownerInputExecutor ?? buildCompositeModelExecutor(deps.db, hostResolution.runner);
      const baseInstructionsMd = resolveSavedBotInstructionsMd(deps.db, botId);
      const skillInstructionsBlock = resolvedSkill
        ? `## Skill: ${resolvedSkill.catalog.name} (${resolvedSkill.catalog.skillId})\n${resolvedSkill.instructionsMd}`
        : undefined;
      const combinedInstructionsMd =
        baseInstructionsMd && skillInstructionsBlock
          ? `${baseInstructionsMd}\n\n${skillInstructionsBlock}`
          : (skillInstructionsBlock ?? baseInstructionsMd);
      const allowedMcpTools =
        resolvedSkill && resolvedSkill.catalog.allowedTools.length > 0
          ? resolvedSkill.catalog.allowedTools.includes("*")
            ? undefined
            : resolvedSkill.catalog.allowedTools
          : undefined;
      const chatResult = await executeBotChatTurn({
        db: deps.db,
        botId,
        prompt: workingPrompt,
        actorId: actor.id,
        conversationId: parsed.data.conversationId,
        clientMessageId: parsed.data.clientMessageId,
        projectId: parsed.data.projectId,
        ...(combinedInstructionsMd !== undefined ? { instructionsMd: combinedInstructionsMd } : {}),
        ...(allowedMcpTools !== undefined ? { allowedMcpTools } : {}),
        ...(resolvedSkill?.releaseBinding
          ? {
              skillReleaseBinding: resolvedSkill.releaseBinding,
              verifiedSkillInstructionsMd: resolvedSkill.instructionsMd,
              qaSummaryReadPort: deps.qaSummaryReadPort,
              homeDir: deps.homeDir,
              skillTreeFs: deps.botPlatform?.ports.skillTreeFs,
              getReviewedSkillRelease: deps.getReviewedSkillRelease,
            }
          : {}),
        language: deps.settings?.get().appearance?.language,
        modelExecutor,
        projectCatalog: deps.projectCatalog,
        actionExecutor: deps.actionExecutor,
        ...(deps.registeredTools ? { extraRegisteredTools: deps.registeredTools } : {}),
        proposedAction: parsed.data.proposedAction,
        broadcaster: deps.broadcaster,
        vault: deps.botPlatform?.ports.vault,
        ...(parsed.data.timeoutMs !== undefined ? { timeoutMs: parsed.data.timeoutMs } : {}),
      });
      if (!chatResult.ok) {
        return c.json(
          {
            error: {
              code: chatResult.code,
              statusCode: chatResult.statusCode,
              reasonCode: chatResult.reasonCode,
              message: chatResult.message,
            },
            ...(chatResult.conversationId ? { conversationId: chatResult.conversationId } : {}),
            ...(chatResult.userMessage ? { userMessage: chatResult.userMessage } : {}),
          },
          chatResult.status,
        );
      }
      return c.json(
        {
          ok: true,
          conversationId: chatResult.conversationId,
          duplicate: chatResult.duplicate,
          deduplicated: chatResult.duplicate,
          userMessage: chatResult.userMessage,
          assistantMessage: chatResult.assistantMessage,
          statusCode: chatResult.statusCode,
          reasonCode: chatResult.reasonCode,
          pendingApprovals: chatResult.pendingApproval ? [chatResult.pendingApproval] : [],
          toolEvents: chatResult.assistantMessage.toolEvents,
          ...(chatResult.pendingApproval ? { pendingApproval: chatResult.pendingApproval } : {}),
        },
        chatResult.duplicate ? 200 : 201,
      );
    })
    .post("/:botId/approvals/:approvalId/execute", async (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const botId = c.req.param("botId");
      const approvalId = c.req.param("approvalId");
      const rawBody = (await c.req.json().catch(() => ({}))) as unknown;
      const parsed = ExecutePendingApprovalBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_approval_execute",
              message: parsed.error.issues[0]?.message ?? "Invalid approval execution payload",
            },
          },
          400,
        );
      }
      let res: Awaited<ReturnType<typeof consumeAndExecutePendingAction>>;
      try {
        res = await consumeAndExecutePendingAction({
          db: deps.db,
          approvalId,
          actorId: actor.id,
          channel: actor.kind === "desktop_owner" ? "desktop" : "mobile",
          expectedBotId: botId,
          paired: true,
          biometricVerified: false,
          expectedPayloadSha256: parsed.data.expectedPayloadSha256,
          expectedPolicyEpoch: parsed.data.expectedPolicyEpoch,
          projectCatalog: deps.projectCatalog,
          actionExecutor: deps.actionExecutor,
          broadcaster: deps.broadcaster,
          vault: deps.botPlatform?.ports.vault,
        });
      } catch (err) {
        if (err instanceof BotStoreError) {
          return c.json({ error: { code: err.code, message: err.message } }, 403);
        }
        throw err;
      }
      if (!res.ok) {
        return c.json({ error: { code: res.code, message: res.message } }, res.status);
      }
      return c.json(res, 200);
    })
    .post("/:botId/runs", async (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = RunBotBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_bot_run",
              message: parsed.error.issues[0]?.message ?? "Invalid bot run payload",
            },
          },
          400,
        );
      }
      const botId = c.req.param("botId");
      let workingPrompt = parsed.data.prompt.trim();
      let isDryRun = parsed.data.dryRun === true;
      const dryRunMatch = /^\/dry-run(?:\s+([\s\S]*))?$/i.exec(workingPrompt);
      if ((isDryRun || dryRunMatch) && parsed.data.codingDelegation) {
        return c.json(
          {
            error: {
              code: "dry_run_delegation_forbidden",
              message: "Read-only dry-run cannot execute coding delegation",
            },
          },
          400,
        );
      }
      if (dryRunMatch) {
        isDryRun = true;
        workingPrompt = (dryRunMatch[1] ?? "").trim();
        if (!workingPrompt) {
          return c.json(
            {
              error: {
                code: "invalid_bot_run",
                message: "Dry-run task prompt is required after /dry-run",
              },
            },
            400,
          );
        }
      }
      if (/^\/(?:pause|resume|status|skills)(?:\s|$)/i.test(workingPrompt)) {
        return c.json(
          {
            error: {
              code: "slash_command_not_runnable",
              message: "Slash control commands must invoke their dedicated bot endpoints",
            },
          },
          400,
        );
      }
      const skillParsed = parseSkillInvocation({
        prompt: workingPrompt,
        skillName: parsed.data.skillName,
        defaultPromptPrefix: "Execute pinned skill",
      });
      if (!skillParsed.ok) {
        return c.json(
          { error: { code: skillParsed.code, message: skillParsed.message } },
          skillParsed.status,
        );
      }
      workingPrompt = skillParsed.prompt;
      const requestedSkillName = skillParsed.skillName;

      let resolvedSkill: ResolvedPinnedSkillRun | undefined;
      if (requestedSkillName) {
        const skillRes = resolvePinnedBotSkillForRun({
          db: deps.db,
          botId,
          skillQuery: requestedSkillName,
          homeDir: deps.homeDir,
          skillTreeFs: deps.botPlatform?.ports.skillTreeFs,
          getReviewedSkillRelease: deps.getReviewedSkillRelease,
        });
        if (!skillRes.ok) {
          return c.json(
            { error: { code: skillRes.code, message: skillRes.message } },
            skillRes.status,
          );
        }
        resolvedSkill = skillRes.skill;
      }

      const isChatMode = parsed.data.mode === "chat" && !isDryRun && !parsed.data.codingDelegation;
      if (resolvedSkill?.releaseBinding && !isChatMode) {
        return c.json(
          {
            error: {
              code: "skill_requires_chat_mode",
              message: `Skill '${resolvedSkill.catalog.skillId}' requires chat mode`,
            },
          },
          409,
        );
      }

      if (isDryRun) {
        const routeCheckStore = new BotStore(deps.db, { skipSchemaInit: true });
        if (routeCheckStore.resolveBotRouteSteps(botId).some((step) => step.slot === "bot_media")) {
          return c.json(
            {
              error: {
                code: "dry_run_media_step_forbidden",
                message: "Read-only dry-run cannot execute paid bot_media route steps",
              },
            },
            400,
          );
        }
      }

      const hostResolution = resolveBotExecRunner(deps.db, botId, deps);
      if (!hostResolution.ok) {
        return c.json(
          { error: { code: hostResolution.code, message: hostResolution.message } },
          hostResolution.status,
        );
      }
      const modelExecutor =
        (isChatMode ? deps.ownerInputExecutor : undefined) ??
        buildCompositeModelExecutor(deps.db, hostResolution.runner);
      if (isDryRun && !modelExecutor) {
        return c.json(
          {
            error: {
              code: "runner_unavailable",
              message: "No connected runner is available for safe dry-run",
            },
          },
          503,
        );
      }
      const baseInstructionsMd = resolveSavedBotInstructionsMd(deps.db, botId);
      const skillInstructionsBlock = resolvedSkill
        ? `## Pinned Skill: ${resolvedSkill.catalog.name} (${resolvedSkill.catalog.skillId})\n${resolvedSkill.instructionsMd}`
        : undefined;
      const combinedInstructionsMd =
        baseInstructionsMd && skillInstructionsBlock
          ? `${baseInstructionsMd}\n\n${skillInstructionsBlock}`
          : (skillInstructionsBlock ?? baseInstructionsMd);
      const { instructionsMd } = applyUiLocaleInstructions(
        combinedInstructionsMd,
        deps.settings?.get().appearance?.language,
      );
      const effectivePrompt = isDryRun
        ? `[READ-ONLY DRY-RUN] Never perform external writes; propose writes if required.\n\n${workingPrompt}`
        : workingPrompt;
      const allowedMcpTools = isDryRun
        ? []
        : resolvedSkill && resolvedSkill.catalog.allowedTools.length > 0
          ? resolvedSkill.catalog.allowedTools.includes("*")
            ? undefined
            : resolvedSkill.catalog.allowedTools
          : undefined;
      if (isChatMode) {
        const chatResult = await executeBotChatTurn({
          db: deps.db,
          botId,
          prompt: workingPrompt,
          actorId: actor.id,
          conversationId: parsed.data.conversationId,
          clientMessageId: parsed.data.clientMessageId,
          projectId: parsed.data.projectId,
          ...(combinedInstructionsMd !== undefined
            ? { instructionsMd: combinedInstructionsMd }
            : {}),
          ...(allowedMcpTools !== undefined ? { allowedMcpTools } : {}),
          ...(resolvedSkill?.releaseBinding
            ? {
                skillReleaseBinding: resolvedSkill.releaseBinding,
                verifiedSkillInstructionsMd: resolvedSkill.instructionsMd,
                qaSummaryReadPort: deps.qaSummaryReadPort,
                homeDir: deps.homeDir,
                skillTreeFs: deps.botPlatform?.ports.skillTreeFs,
                getReviewedSkillRelease: deps.getReviewedSkillRelease,
              }
            : {}),
          language: deps.settings?.get().appearance?.language,
          modelExecutor,
          projectCatalog: deps.projectCatalog,
          actionExecutor: deps.actionExecutor,
          broadcaster: deps.broadcaster,
          vault: deps.botPlatform?.ports.vault,
          ...(parsed.data.timeoutMs !== undefined ? { timeoutMs: parsed.data.timeoutMs } : {}),
        });
        if (!chatResult.ok) {
          return c.json(
            {
              error: {
                code: chatResult.code,
                statusCode: chatResult.statusCode,
                reasonCode: chatResult.reasonCode,
                message: chatResult.message,
              },
            },
            chatResult.status,
          );
        }
        return c.json(
          {
            conversationId: chatResult.conversationId,
            duplicate: chatResult.duplicate,
            userMessage: chatResult.userMessage,
            assistantMessage: chatResult.assistantMessage,
            statusCode: chatResult.statusCode,
            reasonCode: chatResult.reasonCode,
            ...(chatResult.pendingApproval ? { pendingApproval: chatResult.pendingApproval } : {}),
          },
          chatResult.duplicate ? 200 : 201,
        );
      }
      const mediaOptions = buildMediaExecutionOptions();
      const delegationPayload = parsed.data.codingDelegation;
      if (delegationPayload && !deps.botPlatform?.delegationManager) {
        return c.json(
          { error: { code: "af_bridge_unavailable", message: "AF delegation bridge unavailable" } },
          503,
        );
      }
      const allowedDelegationRepoIds = delegationPayload
        ? resolveBotAllowedDelegationRepoIds(deps.db, botId)
        : [];
      const codingDelegationArg =
        delegationPayload && deps.botPlatform?.delegationManager
          ? {
              manager: deps.botPlatform.delegationManager,
              repoId: delegationPayload.repoId,
              allowedRepoIds: allowedDelegationRepoIds,
              task: delegationPayload.task ?? workingPrompt,
              acceptance: delegationPayload.acceptance ?? "",
              ...(delegationPayload.composition !== undefined
                ? { composition: delegationPayload.composition }
                : {}),
              ...(delegationPayload.workerProvider !== undefined
                ? { workerProvider: delegationPayload.workerProvider }
                : {}),
              ...(delegationPayload.workerModel !== undefined
                ? { workerModel: delegationPayload.workerModel }
                : {}),
              ...(delegationPayload.workerEffort !== undefined
                ? { workerEffort: delegationPayload.workerEffort }
                : {}),
              ...(delegationPayload.managed !== undefined
                ? { managed: delegationPayload.managed }
                : {}),
              ...(delegationPayload.ownerApprovalId !== undefined
                ? { ownerApprovalId: delegationPayload.ownerApprovalId }
                : {}),
            }
          : undefined;
      const result = await executeBotRunLive({
        db: deps.db,
        botId,
        prompt: effectivePrompt,
        projectId: parsed.data.projectId,
        actorId: actor.id,
        vault: deps.botPlatform?.ports.vault,
        broadcaster: deps.broadcaster,
        modelExecutor,
        ...(isDryRun ? { dryRun: true } : {}),
        ...(mediaOptions ? { media: mediaOptions } : {}),
        ...(codingDelegationArg ? { codingDelegation: codingDelegationArg } : {}),
        ...(parsed.data.timeoutMs !== undefined ? { timeoutMs: parsed.data.timeoutMs } : {}),
        ...(instructionsMd !== undefined ? { instructionsMd } : {}),
        ...(allowedMcpTools !== undefined ? { allowedMcpTools } : {}),
      });
      if (!result.ok) {
        return c.json({ error: { code: result.code, message: result.message } }, result.status);
      }
      if (delegationPayload && result.run.state === "WAITING_APPROVAL") {
        writeBotDeskFlagValue(
          deps.db,
          `coding_delegation_req:${result.run.runId}`,
          JSON.stringify({
            prompt: effectivePrompt,
            repoId: delegationPayload.repoId,
            task: delegationPayload.task ?? workingPrompt,
            acceptance: delegationPayload.acceptance ?? "",
            ...(delegationPayload.composition !== undefined
              ? { composition: delegationPayload.composition }
              : {}),
            ...(delegationPayload.workerProvider !== undefined
              ? { workerProvider: delegationPayload.workerProvider }
              : {}),
            ...(delegationPayload.workerModel !== undefined
              ? { workerModel: delegationPayload.workerModel }
              : {}),
            ...(delegationPayload.workerEffort !== undefined
              ? { workerEffort: delegationPayload.workerEffort }
              : {}),
            ...(delegationPayload.managed !== undefined
              ? { managed: delegationPayload.managed }
              : {}),
          }),
        );
      }
      if (resolvedSkill && hasTable(deps.db, "bot_run_skill_activations")) {
        const catalogStore = new SkillCatalogStore(deps.db, { skipSchemaInit: true });
        catalogStore.appendActivation({
          runId: result.run.runId,
          botId,
          skillId: resolvedSkill.catalog.skillId,
          treeSha256: resolvedSkill.catalog.treeSha256,
          instructionsBytes: resolvedSkill.instructionsBytes,
          activatedAt: Date.now(),
        });
      }
      return c.json({ run: result.run }, 201);
    })
    .post("/:botId/routines", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = CreateBotRoutineRequestSchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_routine_create",
              message: parsed.error.issues[0]?.message ?? "Invalid routine create payload",
            },
          },
          400,
        );
      }
      const db = deps.db;
      const botId = c.req.param("botId");
      const nowMs = Date.now();
      const botStore = new BotStore(db, { skipSchemaInit: true, now: () => nowMs });
      const bot = botStore.getBot(botId);
      if (!bot) {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      if (bot.state === "archived") {
        return c.json(
          { error: { code: "bot_archived", message: "Archived bots cannot add routines" } },
          409,
        );
      }
      const paused = parsed.data.paused ?? true;
      if (!paused) {
        const hostBlock = routineEnableHostBlock(deps.hostMode?.());
        if (hostBlock) {
          return c.json({ error: hostBlock }, 409);
        }
        if (isBotEstopFlagActive(db) || isEstopActive(db)) {
          return c.json(
            {
              error: {
                code: "E_ESTOP",
                message: "Cannot create unpaused routine while E-Stop is active",
              },
            },
            409,
          );
        }
      }
      const resolvedTimezone = parsed.data.timezone?.trim() || machineTimezone();
      const scheduleMode =
        parsed.data.scheduleMode ?? (parsed.data.cronExpr || parsed.data.cron ? "custom" : "daily");
      const computedCron = buildCronFromScheduleInput({}, { ...parsed.data, scheduleMode });
      if (computedCron) {
        const invalidCron = cronError(computedCron, resolvedTimezone);
        if (invalidCron) {
          return c.json({ error: { code: "invalid_routine_create", message: invalidCron } }, 400);
        }
      } else if (scheduleMode !== "off" && scheduleMode !== "first_chat") {
        return c.json(
          {
            error: {
              code: "invalid_routine_create",
              message: "Cron expression or schedule preset is required",
            },
          },
          400,
        );
      }
      const nextRunAtMs = computedCron
        ? (nextOccurrence(computedCron, resolvedTimezone, new Date(nowMs))?.getTime() ?? null)
        : null;
      const rawId = parsed.data.routineId?.trim() || `rt_${randomUUID().slice(0, 12)}`;
      const scopedRoutineId = rawId.startsWith(`${botId}:`) ? rawId : `${botId}:${rawId}`;
      const existingRoutine = resolveBotRoutineId(db, botId, scopedRoutineId);
      if (existingRoutine) {
        return c.json(
          { error: { code: "routine_exists", message: `Routine '${scopedRoutineId}' exists` } },
          409,
        );
      }
      const promptMd = parsed.data.promptMd?.trim() || parsed.data.title;
      const routineMeta: Record<string, unknown> = {
        title: parsed.data.title,
        promptMd,
        triggerKind: computedCron
          ? "cron"
          : scheduleMode === "first_chat"
            ? "first_chat"
            : "manual",
        cron: computedCron,
        cronExpr: computedCron,
        timezone: resolvedTimezone,
        nextRunAtMs,
        scheduleMode,
        ...(parsed.data.timeOfDay !== undefined ? { timeOfDay: parsed.data.timeOfDay } : {}),
        ...(parsed.data.daysOfWeek !== undefined ? { daysOfWeek: parsed.data.daysOfWeek } : {}),
        ...(parsed.data.dayOfMonth !== undefined ? { dayOfMonth: parsed.data.dayOfMonth } : {}),
        ...(parsed.data.intervalMinutes !== undefined
          ? { intervalMinutes: parsed.data.intervalMinutes }
          : {}),
        ...(parsed.data.intervalHours !== undefined
          ? { intervalHours: parsed.data.intervalHours }
          : {}),
        missedPolicy: parsed.data.missedPolicy ?? "run_once_on_wake",
        maxCatchUp: parsed.data.maxCatchUp ?? 1,
        overlapPolicy: parsed.data.overlapPolicy ?? "skip",
        ...(parsed.data.quietHours !== undefined ? { quietHours: parsed.data.quietHours } : {}),
        critical: parsed.data.critical ?? false,
        ...(parsed.data.skillIds !== undefined ? { skillIds: parsed.data.skillIds } : {}),
        ...(parsed.data.workflowId !== undefined ? { workflowId: parsed.data.workflowId } : {}),
      };
      const watermarkJson = JSON.stringify({ routineMeta });
      const watchDisabled = paused ? 1 : 0;
      const pipelineState = paused ? "paused" : "enabled";

      runInSavepointTx(db, () => {
        if (hasTable(db, "bot_watch_cursors")) {
          db.prepare(
            `INSERT INTO bot_watch_cursors (
               watch_id, bot_id, routine_id, baseline_recorded, change_seq,
               last_digest_sha256, watermark_json, consecutive_errors,
               needs_you_card_id, watch_disabled, updated_at
             ) VALUES (?, ?, ?, 0, 0, NULL, ?, 0, NULL, ?, ?)`,
          ).run(
            `rt_${botId}_${rawId}`.slice(0, 128),
            botId,
            scopedRoutineId,
            watermarkJson,
            watchDisabled,
            nowMs,
          );
        }
        if (hasTable(db, "trigger_routine_state")) {
          const hasBotIdCol = hasTableColumn(db, "trigger_routine_state", "bot_id");
          if (hasBotIdCol) {
            db.prepare(
              `INSERT OR REPLACE INTO trigger_routine_state (
                 routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state
               ) VALUES (?, ?, NULL, 0, ?)`,
            ).run(scopedRoutineId, botId, pipelineState);
          } else {
            db.prepare(
              `INSERT OR REPLACE INTO trigger_routine_state (
                 routine_id, last_precheck_sha256, consecutive_precheck_failures, state
               ) VALUES (?, NULL, 0, ?)`,
            ).run(scopedRoutineId, pipelineState);
          }
        }
      });

      deps.onRoutineScheduleUpdated?.({
        botId,
        routineId: scopedRoutineId,
        cron: computedCron,
        timezone: resolvedTimezone,
        nextRunAtMs,
        paused,
      });
      if (deps.botPlatform?.triggerPipeline) {
        deps.botPlatform.triggerPipeline.registerRoutine({
          botId,
          routineId: scopedRoutineId,
          instruction: promptMd,
          authorityCeiling: Math.min(3, Math.max(0, Number(bot.autonomyLevel) || 0)),
          state: pipelineState,
          precheckRef: parsed.data.title,
        });
      }
      ensureSchedulePoller();
      deps.broadcaster?.emitBotUpdated({
        botId: bot.botId,
        slug: bot.slug,
        displayName: bot.displayName,
        state: bot.state,
        policyEpoch: bot.policyEpoch,
        action: "updated",
      });
      return c.json(
        {
          routine: {
            routineId: scopedRoutineId,
            title: parsed.data.title,
            promptMd,
            triggerKind: routineMeta.triggerKind,
            state: pipelineState,
            paused,
            watchDisabled: paused,
            cron: computedCron,
            timezone: resolvedTimezone,
            scheduleMode,
            nextRunAtMs,
            missedPolicy: routineMeta.missedPolicy,
            maxCatchUp: routineMeta.maxCatchUp,
            overlapPolicy: routineMeta.overlapPolicy,
            quietHours: parsed.data.quietHours ?? null,
            critical: Boolean(routineMeta.critical),
            skillIds: parsed.data.skillIds ?? [],
            workflowId: parsed.data.workflowId ?? null,
          },
        },
        201,
      );
    })
    .patch("/:botId/routines/:routineId", async (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = PatchRoutineBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_routine_patch",
              message: parsed.error.issues[0]?.message ?? "Invalid routine patch payload",
            },
          },
          400,
        );
      }
      const db = deps.db;
      const botId = c.req.param("botId");
      const rawRoutineId = c.req.param("routineId");
      const resolvedRoutineId = resolveBotRoutineId(db, botId, rawRoutineId);
      if (!resolvedRoutineId) {
        return c.json(
          {
            error: {
              code: "routine_not_found",
              message: `Routine '${rawRoutineId}' not found for bot '${botId}'`,
            },
          },
          404,
        );
      }

      const hasMetaUpdate =
        parsed.data.title !== undefined ||
        parsed.data.promptMd !== undefined ||
        parsed.data.cron !== undefined ||
        parsed.data.cronExpr !== undefined ||
        parsed.data.timezone !== undefined ||
        parsed.data.scheduleMode !== undefined ||
        parsed.data.timeOfDay !== undefined ||
        parsed.data.daysOfWeek !== undefined ||
        parsed.data.dayOfMonth !== undefined ||
        parsed.data.intervalMinutes !== undefined ||
        parsed.data.intervalHours !== undefined ||
        parsed.data.missedPolicy !== undefined ||
        parsed.data.maxCatchUp !== undefined ||
        parsed.data.overlapPolicy !== undefined ||
        parsed.data.quietHours !== undefined ||
        parsed.data.critical !== undefined ||
        parsed.data.skillIds !== undefined ||
        parsed.data.workflowId !== undefined;

      if (hasMetaUpdate && actor.kind !== "desktop_owner") {
        return c.json(
          {
            error: {
              code: "desktop_owner_required",
              message: "Editing routine schedule or prompt is restricted to desktop owner",
            },
          },
          403,
        );
      }

      if (parsed.data.paused === false) {
        const hostBlock = routineEnableHostBlock(deps.hostMode?.());
        if (hostBlock) {
          return c.json({ error: hostBlock }, 409);
        }
      }

      if (
        hasTable(db, "trigger_routine_state") &&
        hasTableColumn(db, "trigger_routine_state", "bot_id")
      ) {
        db.prepare(
          "UPDATE trigger_routine_state SET bot_id = ? WHERE routine_id = ? AND bot_id IS NULL",
        ).run(botId, resolvedRoutineId);
      }

      let computedCron: string | null = null;
      let nextRunAtMs: number | null = null;
      let resolvedTimezone = parsed.data.timezone ?? machineTimezone();
      let updatedMeta: Record<string, unknown> = {};
      if (hasMetaUpdate && hasTable(db, "bot_watch_cursors")) {
        const cursorRow = db
          .prepare(
            "SELECT watermark_json, watch_disabled FROM bot_watch_cursors WHERE bot_id = ? AND routine_id = ?",
          )
          .get(botId, resolvedRoutineId) as
          | { readonly watermark_json?: string; readonly watch_disabled?: number }
          | undefined;
        let existingWatermark: Record<string, unknown> = {};
        if (cursorRow?.watermark_json) {
          try {
            existingWatermark = JSON.parse(cursorRow.watermark_json) as Record<string, unknown>;
          } catch {
            existingWatermark = {};
          }
        }
        const prevMeta = parseWatermarkRoutineMeta(cursorRow?.watermark_json);
        if (
          parsed.data.timezone === undefined &&
          typeof prevMeta.timezone === "string" &&
          prevMeta.timezone.trim()
        ) {
          resolvedTimezone = prevMeta.timezone.trim();
        }
        computedCron = buildCronFromScheduleInput(prevMeta, parsed.data);
        if (computedCron) {
          const invalidCron = cronError(computedCron, resolvedTimezone);
          if (invalidCron) {
            return c.json({ error: { code: "invalid_routine_patch", message: invalidCron } }, 400);
          }
          nextRunAtMs =
            nextOccurrence(computedCron, resolvedTimezone, new Date())?.getTime() ?? null;
        }
        updatedMeta = {
          ...prevMeta,
          ...(parsed.data.title !== undefined ? { title: parsed.data.title } : {}),
          ...(parsed.data.promptMd !== undefined ? { promptMd: parsed.data.promptMd } : {}),
          cron: computedCron,
          cronExpr: computedCron,
          timezone: resolvedTimezone,
          nextRunAtMs,
          ...(parsed.data.scheduleMode !== undefined
            ? { scheduleMode: parsed.data.scheduleMode }
            : {}),
          ...(parsed.data.timeOfDay !== undefined ? { timeOfDay: parsed.data.timeOfDay } : {}),
          ...(parsed.data.daysOfWeek !== undefined ? { daysOfWeek: parsed.data.daysOfWeek } : {}),
          ...(parsed.data.dayOfMonth !== undefined ? { dayOfMonth: parsed.data.dayOfMonth } : {}),
          ...(parsed.data.intervalMinutes !== undefined
            ? { intervalMinutes: parsed.data.intervalMinutes }
            : {}),
          ...(parsed.data.intervalHours !== undefined
            ? { intervalHours: parsed.data.intervalHours }
            : {}),
          ...(parsed.data.missedPolicy !== undefined
            ? { missedPolicy: parsed.data.missedPolicy }
            : {}),
          ...(parsed.data.maxCatchUp !== undefined ? { maxCatchUp: parsed.data.maxCatchUp } : {}),
          ...(parsed.data.overlapPolicy !== undefined
            ? { overlapPolicy: parsed.data.overlapPolicy }
            : {}),
          ...(parsed.data.quietHours !== undefined ? { quietHours: parsed.data.quietHours } : {}),
          ...(parsed.data.critical !== undefined ? { critical: parsed.data.critical } : {}),
          ...(parsed.data.skillIds !== undefined ? { skillIds: parsed.data.skillIds } : {}),
          ...(parsed.data.workflowId !== undefined ? { workflowId: parsed.data.workflowId } : {}),
        };
        const nextWatermarkJson = JSON.stringify({
          ...existingWatermark,
          routineMeta: updatedMeta,
        });
        if (cursorRow) {
          db.prepare(
            "UPDATE bot_watch_cursors SET watermark_json = ?, updated_at = ? WHERE bot_id = ? AND routine_id = ?",
          ).run(nextWatermarkJson, Date.now(), botId, resolvedRoutineId);
        } else {
          db.prepare(
            `INSERT INTO bot_watch_cursors (
               watch_id, bot_id, routine_id, baseline_recorded, change_seq,
               last_digest_sha256, watermark_json, consecutive_errors,
               needs_you_card_id, watch_disabled, updated_at
             ) VALUES (?, ?, ?, 0, 0, NULL, ?, 0, NULL, 1, ?)`,
          ).run(
            `rt_${botId}_${resolvedRoutineId}`.slice(0, 128),
            botId,
            resolvedRoutineId,
            nextWatermarkJson,
            Date.now(),
          );
        }

        const currentWatchPaused = cursorRow ? Number(cursorRow.watch_disabled) === 1 : true;
        const effectivePaused =
          parsed.data.paused !== undefined ? parsed.data.paused : currentWatchPaused;
        const scheduleEntry: RoutineScheduleEntry = {
          botId,
          routineId: resolvedRoutineId,
          cron: computedCron,
          timezone: resolvedTimezone,
          nextRunAtMs,
          paused: effectivePaused,
        };
        deps.onRoutineScheduleUpdated?.(scheduleEntry);

        if (deps.botPlatform?.triggerPipeline) {
          const existingPipeline = deps.botPlatform.triggerPipeline.getRoutine(resolvedRoutineId);
          const pipelineState: "enabled" | "paused" | "needs_you" = effectivePaused
            ? "paused"
            : "enabled";
          deps.botPlatform.triggerPipeline.registerRoutine({
            botId,
            routineId: resolvedRoutineId,
            instruction:
              typeof updatedMeta.promptMd === "string"
                ? updatedMeta.promptMd
                : (existingPipeline?.instruction ?? resolvedRoutineId),
            authorityCeiling: existingPipeline?.authorityCeiling ?? 0,
            state: pipelineState,
            ...(existingPipeline?.hasPrecheck ? { hasPrecheck: existingPipeline.hasPrecheck } : {}),
            ...(typeof updatedMeta.title === "string"
              ? { precheckRef: updatedMeta.title }
              : existingPipeline?.precheckRef
                ? { precheckRef: existingPipeline.precheckRef }
                : {}),
          });
          deps.botPlatform.triggerPipeline.setRoutineState(resolvedRoutineId, pipelineState);
        }
        ensureSchedulePoller();
      }

      if (parsed.data.paused !== undefined) {
        const result = toggleBotRoutine({
          db,
          botId,
          routineId: resolvedRoutineId,
          paused: parsed.data.paused,
          broadcaster: deps.broadcaster,
        });
        if (!result.ok) {
          return c.json({ error: { code: result.code, message: result.message } }, result.status);
        }
        deps.botPlatform?.triggerPipeline.setRoutineState(
          resolvedRoutineId,
          result.paused ? "paused" : "enabled",
        );
        if (result.paused) {
          deps.botPlatform?.subscriptions.abortRoutine(resolvedRoutineId, "routine_paused");
        }
        if (!hasMetaUpdate && hasTable(db, "bot_watch_cursors")) {
          const cursorAfter = db
            .prepare(
              "SELECT watermark_json FROM bot_watch_cursors WHERE bot_id = ? AND routine_id = ?",
            )
            .get(botId, resolvedRoutineId) as { readonly watermark_json?: string } | undefined;
          const metaAfter = parseWatermarkRoutineMeta(cursorAfter?.watermark_json);
          const cronAfter =
            typeof metaAfter.cron === "string" && metaAfter.cron.trim()
              ? metaAfter.cron.trim()
              : typeof metaAfter.cronExpr === "string" && metaAfter.cronExpr.trim()
                ? metaAfter.cronExpr.trim()
                : null;
          const tzAfter =
            typeof metaAfter.timezone === "string" && metaAfter.timezone.trim()
              ? metaAfter.timezone.trim()
              : machineTimezone();
          const nextAfter =
            typeof metaAfter.nextRunAtMs === "number"
              ? metaAfter.nextRunAtMs
              : cronAfter
                ? (nextOccurrence(cronAfter, tzAfter, new Date())?.getTime() ?? null)
                : null;
          deps.onRoutineScheduleUpdated?.({
            botId,
            routineId: resolvedRoutineId,
            cron: cronAfter,
            timezone: tzAfter,
            nextRunAtMs: nextAfter,
            paused: result.paused,
          });
        }
        ensureSchedulePoller();
        return c.json({
          routineId: result.routineId,
          state: result.state,
          paused: result.paused,
          ...(hasMetaUpdate ? { cron: computedCron, nextRunAtMs } : {}),
        });
      }

      const row = hasTable(db, "bot_watch_cursors")
        ? (db
            .prepare(
              "SELECT watch_disabled FROM bot_watch_cursors WHERE bot_id = ? AND routine_id = ?",
            )
            .get(botId, resolvedRoutineId) as { readonly watch_disabled: number } | undefined)
        : undefined;
      const paused = row ? Number(row.watch_disabled) === 1 : true;
      return c.json({
        routineId: resolvedRoutineId,
        state: paused ? "paused" : "active",
        paused,
        ...(hasMetaUpdate ? { cron: computedCron, nextRunAtMs } : {}),
      });
    })
    .delete("/:botId/routines/:routineId", (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const db = deps.db;
      const botId = c.req.param("botId");
      const rawRoutineId = c.req.param("routineId");
      const botStore = new BotStore(db, { skipSchemaInit: true });
      const bot = botStore.getBot(botId);
      if (!bot) {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      const resolvedRoutineId = resolveBotRoutineId(db, botId, rawRoutineId);
      if (!resolvedRoutineId) {
        return c.json(
          {
            error: {
              code: "routine_not_found",
              message: `Routine '${rawRoutineId}' not found for bot '${botId}'`,
            },
          },
          404,
        );
      }
      deps.botPlatform?.subscriptions.abortRoutine(resolvedRoutineId, "routine_deleted");
      deps.botPlatform?.triggerPipeline.setRoutineState(resolvedRoutineId, "paused");
      runInSavepointTx(db, () => {
        if (hasTable(db, "bot_watch_cursors")) {
          db.prepare("DELETE FROM bot_watch_cursors WHERE bot_id = ? AND routine_id = ?").run(
            botId,
            resolvedRoutineId,
          );
        }
        if (hasTable(db, "trigger_routine_state")) {
          if (hasTableColumn(db, "trigger_routine_state", "bot_id")) {
            db.prepare(
              "DELETE FROM trigger_routine_state WHERE routine_id = ? AND (bot_id = ? OR bot_id IS NULL)",
            ).run(resolvedRoutineId, botId);
          } else {
            db.prepare("DELETE FROM trigger_routine_state WHERE routine_id = ?").run(
              resolvedRoutineId,
            );
          }
        }
        if (hasTable(db, "bot_routines")) {
          db.prepare("DELETE FROM bot_routines WHERE bot_id = ? AND routine_id = ?").run(
            botId,
            resolvedRoutineId,
          );
        }
      });
      ensureSchedulePoller();
      deps.broadcaster?.emitBotUpdated({
        botId: bot.botId,
        slug: bot.slug,
        displayName: bot.displayName,
        state: bot.state,
        policyEpoch: bot.policyEpoch,
        action: "updated",
      });
      return c.json({ ok: true as const, routineId: resolvedRoutineId });
    })
    .post("/:botId/onboarding/first-chat/accept", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const db = deps.db;
      const nowMs = Date.now();
      if (isBotEstopFlagActive(db) || isEstopActive(db)) {
        return c.json(
          { error: { code: "E_ESTOP", message: "Onboarding blocked while E-Stop is active" } },
          409,
        );
      }
      const botId = c.req.param("botId");
      const botStore = new BotStore(db, { skipSchemaInit: true, now: () => nowMs });
      const bot = botStore.getBot(botId);
      if (!bot) {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      if (bot.state === "archived") {
        return c.json({ error: { code: "bot_archived", message: "Bot is archived" } }, 409);
      }

      const rawBody = (await c.req.json().catch(() => ({}))) as { templateId?: unknown } | null;
      let originTemplateId: string | null =
        typeof rawBody?.templateId === "string" && rawBody.templateId.trim()
          ? rawBody.templateId.trim()
          : null;
      if (!originTemplateId && hasTableColumn(db, "bots", "origin_template_id")) {
        const extra = db
          .prepare("SELECT origin_template_id FROM bots WHERE bot_id = ?")
          .get(botId) as { readonly origin_template_id?: string | null } | undefined;
        originTemplateId = extra?.origin_template_id ?? null;
      }
      const proposal = getFirstChatOnboardingProposal(originTemplateId);
      if (!proposal) {
        return c.json(
          { error: { code: "proposal_not_found", message: "First chat proposal unavailable" } },
          404,
        );
      }
      const scopedRoutineId = `${botId}:${proposal.suggestedRoutine.routineId}`;
      const cron = buildCronFromScheduleInput(
        {},
        {
          cron: proposal.suggestedRoutine.cron ?? undefined,
          scheduleMode: proposal.suggestedRoutine.cron ? "weekly" : "first_chat",
          timeOfDay: "09:00",
          daysOfWeek: ["mon", "tue", "wed", "thu", "fri"],
        },
      );
      const routineMetaJson = JSON.stringify({
        routineMeta: {
          catalogRoutineId: proposal.suggestedRoutine.routineId,
          title: proposal.suggestedRoutine.title,
          promptMd: proposal.suggestedRoutine.promptMd,
          triggerKind: proposal.suggestedRoutine.triggerKind,
          cron,
          scheduleMode: proposal.suggestedRoutine.cron ? "weekly" : "first_chat",
          timeOfDay: "09:00",
          daysOfWeek: ["mon", "tue", "wed", "thu", "fri"],
        },
      });
      runInSavepointTx(db, () => {
        if (hasTable(db, "bot_watch_cursors")) {
          db.prepare(
            `INSERT OR IGNORE INTO bot_watch_cursors (
               watch_id, bot_id, routine_id, baseline_recorded, change_seq,
               last_digest_sha256, watermark_json, consecutive_errors,
               needs_you_card_id, watch_disabled, updated_at
             ) VALUES (?, ?, ?, 0, 0, NULL, ?, 0, NULL, 1, ?)`,
          ).run(
            `rt_${botId}_${proposal.suggestedRoutine.routineId}`,
            botId,
            scopedRoutineId,
            routineMetaJson,
            nowMs,
          );
        }
        if (hasTable(db, "trigger_routine_state")) {
          const hasBotIdCol = hasTableColumn(db, "trigger_routine_state", "bot_id");
          if (hasBotIdCol) {
            db.prepare(
              `INSERT OR IGNORE INTO trigger_routine_state (
                 routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state
               ) VALUES (?, ?, NULL, 0, 'paused')`,
            ).run(scopedRoutineId, botId);
          } else {
            db.prepare(
              `INSERT OR IGNORE INTO trigger_routine_state (
                 routine_id, last_precheck_sha256, consecutive_precheck_failures, state
               ) VALUES (?, NULL, 0, 'paused')`,
            ).run(scopedRoutineId);
          }
        }
      });
      deps.broadcaster?.emitBotUpdated({
        botId: bot.botId,
        slug: bot.slug,
        displayName: bot.displayName,
        state: bot.state,
        policyEpoch: bot.policyEpoch,
        action: "updated",
      });
      return c.json(
        {
          accepted: true as const,
          botId,
          routineId: scopedRoutineId,
          paused: true as const,
          state: "paused" as const,
          cron,
          title: proposal.suggestedRoutine.title,
        },
        201,
      );
    })
    .post("/:botId/routines/:routineId/run", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const db = deps.db;
      const nowMs = Date.now();
      if (isBotEstopFlagActive(db) || isEstopActive(db)) {
        return c.json(
          { error: { code: "E_ESTOP", message: "Safe dry-run blocked while E-Stop is active" } },
          409,
        );
      }
      const botId = c.req.param("botId");
      const rawRoutineId = c.req.param("routineId");
      const botStore = new BotStore(db, { skipSchemaInit: true, now: () => nowMs });
      const bot = botStore.getBot(botId);
      if (!bot) {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      if (bot.state === "archived") {
        return c.json(
          { error: { code: "bot_archived", message: "Archived bot routines cannot run" } },
          409,
        );
      }
      if (bot.state === "estopped") {
        return c.json({ error: { code: "E_ESTOP", message: "Bot is estopped" } }, 409);
      }
      const resolvedRoutineId = resolveBotRoutineId(db, botId, rawRoutineId);
      if (!resolvedRoutineId) {
        return c.json(
          {
            error: {
              code: "routine_not_found",
              message: `Routine '${rawRoutineId}' not found for bot '${botId}'`,
            },
          },
          404,
        );
      }
      if (
        botStore
          .resolveBotRouteSteps(botId, resolvedRoutineId)
          .some((step) => step.slot === "bot_media")
      ) {
        return c.json(
          {
            error: {
              code: "dry_run_media_step_forbidden",
              message: "Read-only dry-run cannot execute paid bot_media route steps",
            },
          },
          400,
        );
      }

      const cursorRow = hasTable(db, "bot_watch_cursors")
        ? (db
            .prepare(
              "SELECT watch_disabled, watermark_json FROM bot_watch_cursors WHERE bot_id = ? AND routine_id = ?",
            )
            .get(botId, resolvedRoutineId) as
            | { readonly watch_disabled: number; readonly watermark_json: string }
            | undefined)
        : undefined;
      const triggerRow = hasTable(db, "trigger_routine_state")
        ? ((hasTableColumn(db, "trigger_routine_state", "bot_id")
            ? db
                .prepare(
                  "SELECT state FROM trigger_routine_state WHERE routine_id = ? AND (bot_id = ? OR bot_id IS NULL) LIMIT 1",
                )
                .get(resolvedRoutineId, botId)
            : db
                .prepare("SELECT state FROM trigger_routine_state WHERE routine_id = ?")
                .get(resolvedRoutineId)) as { readonly state: string } | undefined)
        : undefined;
      const wasPaused = cursorRow
        ? Number(cursorRow.watch_disabled) === 1
        : triggerRow?.state === "paused";
      const meta = parseWatermarkRoutineMeta(cursorRow?.watermark_json);
      const routineTitle =
        typeof meta.title === "string" && meta.title.trim() ? meta.title.trim() : resolvedRoutineId;
      const promptText =
        typeof meta.promptMd === "string" && meta.promptMd.trim()
          ? meta.promptMd.trim()
          : `[안전 테스트 실행] ${routineTitle}`;

      if (deps.dryRunPrecheck) {
        const pre = await deps.dryRunPrecheck({
          botId: bot.botId,
          routineId: resolvedRoutineId,
          promptText,
        });
        if (!pre.ok) {
          const skipRunId = `run_dry_${randomUUID().replace(/-/g, "").slice(0, 12)}`;
          const payload = RoutineSafeDryRunResultSchema.parse({
            ok: true,
            botId: bot.botId,
            routineId: resolvedRoutineId,
            runId: skipRunId,
            routineRemainedPaused: wasPaused,
            externalWritesAttempted: 0,
            state: "DONE",
            summary: pre.summary ?? `사전 확인 변화 없음 (${routineTitle})`,
          });
          return c.json(payload, 201);
        }
      }

      let harnessOutcome: {
        readonly summary: string;
        readonly interceptedWriteCount?: number;
        readonly requestedWriteAction?: {
          readonly actionId: string;
          readonly actionClass: "write_external" | "send" | "write_scoped" | "draft_local";
          readonly reversible: boolean;
          readonly reason: string;
        } | null;
      };
      if (deps.dryRunHarness) {
        harnessOutcome = await deps.dryRunHarness({
          botId: bot.botId,
          routineId: resolvedRoutineId,
          promptText,
          autonomyLevel: bot.autonomyLevel,
        });
      } else {
        const hostResolution = resolveBotExecRunner(db, bot.botId, deps);
        if (!hostResolution.ok) {
          return c.json(
            { error: { code: hostResolution.code, message: hostResolution.message } },
            hostResolution.status,
          );
        }
        const executor = buildCompositeModelExecutor(db, hostResolution.runner);
        if (!executor) {
          return c.json(
            {
              error: {
                code: "runner_unavailable",
                message: "No connected runner executor is available for safe dry-run",
              },
            },
            503,
          );
        }
        const binding = bot.bindingId ? botStore.getProviderBinding(bot.bindingId) : null;
        const instructionsMd = resolveSavedBotInstructionsMd(db, bot.botId);
        try {
          const liveOut = await executor.execute({
            bot,
            binding: binding
              ? {
                  bindingId: binding.bindingId,
                  harness: binding.harness,
                  model: binding.model,
                  authMode: binding.authMode,
                  endpoint: binding.endpoint ?? null,
                  vaultRef: binding.vaultRef,
                  adapter: binding.adapter ?? null,
                }
              : null,
            prompt: `[READ-ONLY DRY-RUN] Never perform external writes; propose writes if required.\n\n${promptText}`,
            allowedMcpTools: [],
            ...(instructionsMd !== undefined ? { instructionsMd } : {}),
          });
          const outputText = liveOut.trim() || buildPromptPreview(promptText, 120);
          harnessOutcome = {
            summary: `읽기 전용 테스트 실행 완료 (${routineTitle}): "${buildPromptPreview(outputText, 120)}". 외부 쓰기·발송 0건.`,
            interceptedWriteCount: 0,
            requestedWriteAction: null,
          };
        } catch (err) {
          const errCode =
            err instanceof BotModelExecutionError
              ? err.code
              : typeof (err as { code?: unknown })?.code === "string"
                ? (err as { code: string }).code
                : "";
          if (
            errCode === "capability_unavailable" ||
            errCode === "tool_blocked" ||
            errCode === "external_write_blocked"
          ) {
            const errMsg = err instanceof Error ? err.message : String(err);
            harnessOutcome = {
              summary: `안전 테스트 실행 중 외부 작업 도구가 차단되어 확인 요청을 생성했습니다 (${routineTitle}): ${errMsg}`,
              interceptedWriteCount: 1,
              requestedWriteAction: {
                actionId: `dry_run:${resolvedRoutineId}`,
                actionClass: "write_external",
                reversible: true,
                reason: errMsg,
              },
            };
          } else {
            throw err;
          }
        }
      }

      const writeAttempt = harnessOutcome.requestedWriteAction ?? null;
      const interceptedWriteRequests =
        harnessOutcome.interceptedWriteCount ?? (writeAttempt ? 1 : 0);
      const finalState = writeAttempt ? ("NEEDS_YOU" as const) : ("DONE" as const);
      const runId = `run_dry_${randomUUID().replace(/-/g, "").slice(0, 12)}`;
      const chainId = `dry:${resolvedRoutineId}:${nowMs}`;
      const summary = harnessOutcome.summary;

      if (hasTable(db, "bot_runs")) {
        const dryVault = new MemoryArtifactVault();
        const runtime = createBotRunRuntime(db, dryVault, () => nowMs);
        runInSavepointTx(db, () => {
          runtime.createRun({
            runId,
            botId: bot.botId,
            domain: mapRoleToRunDomain(bot.role),
            chainId,
            rootPrincipal: actor.id,
            taint: false,
            authorityCeiling: bot.autonomyLevel,
            policyEpoch: bot.policyEpoch,
          });
          appendPromptChunks(runtime, runId, promptText);
          runtime.transitionRun(runId, "PRECHECK", { reasonCode: "routine_dry_run_precheck" });
          runtime.transitionRun(runId, "RUNNING", { reasonCode: "routine_dry_run_execute" });
          if (finalState === "DONE") {
            const sourceSha256 = createHash("sha256").update(promptText, "utf8").digest("hex");
            const quote = promptText.slice(0, Math.min(promptText.length, 160));
            const deliverableId = `deliv_${randomUUID().replaceAll("-", "")}`;
            const stored = storeDeliverableArtifact(
              dryVault,
              deliverableId,
              JSON.stringify({
                title: `Dry-run report for ${routineTitle}`,
                summary,
                citations: [{ sourceSha256, quote }],
              }),
            );
            runtime.registerDeliverableDraft({
              deliverableId,
              runId,
              type: "research_report",
              vaultRef: stored.vaultRef,
              artifactSha256: stored.sha256,
              required: true,
              signoffRequired: false,
            });
            runtime.validateDeliverable(deliverableId, {
              minSources: 1,
              sourceLedger: { [sourceSha256]: promptText },
            });
            runtime.sealDeliverable(deliverableId);
            runtime.transitionRun(runId, "VERIFYING", { reasonCode: "routine_dry_run_verify" });
          }
          runtime.transitionRun(runId, finalState, {
            reasonCode: writeAttempt
              ? "routine_dry_run_write_intercepted"
              : "routine_dry_run_readonly_done",
            metadata: {
              routineId: resolvedRoutineId,
              dryRun: true,
              externalWritesAttempted: 0,
              interceptedWriteRequests,
              summary,
            },
          });
          runtime.appendEvent(runId, "run.outcome", {
            state: finalState,
            summary,
            dryRun: true,
            externalWritesAttempted: 0,
            interceptedWriteRequests,
            routineId: resolvedRoutineId,
          });
          if (writeAttempt && bot.state === "active" && hasTable(db, "bot_approvals")) {
            createApprovalRequestRecord(
              db,
              {
                botId: bot.botId,
                runId,
                actionId: writeAttempt.actionId,
                actionClass: writeAttempt.actionClass,
                reversible: writeAttempt.reversible,
                tainted: false,
                payloadSha256: createHash("sha256").update(summary, "utf8").digest("hex"),
                ttlSec: 600,
              },
              nowMs,
            );
          }
        });
      }

      deps.broadcaster?.emitBotStatusChanged({
        botId: bot.botId,
        runId,
        previousState: bot.state,
        state: finalState,
        reason: writeAttempt
          ? "routine_dry_run_write_intercepted"
          : "routine_dry_run_readonly_done",
      });

      const payload = RoutineSafeDryRunResultSchema.parse({
        ok: true,
        botId: bot.botId,
        routineId: resolvedRoutineId,
        runId,
        routineRemainedPaused: wasPaused,
        externalWritesAttempted: 0,
        state: finalState,
        summary,
      });
      return c.json(payload, 201);
    })
    .get("/:botId", async (c, next) => {
      const botId = c.req.param("botId");
      if (RESERVED_BOT_SUBPATHS.has(botId)) {
        return next();
      }
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const db = deps.db;
      const botStore = new BotStore(db, { skipSchemaInit: true });
      const bot = botStore.getBot(botId);
      if (!bot) {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }

      const providerBinding = bot.bindingId ? botStore.getProviderBinding(bot.bindingId) : null;
      const guards = hasTable(db, "bot_guards") ? loadBotGuards(db, botId) : [];
      const capabilities = hasTable(db, "bot_capabilities") ? loadBotCapabilities(db, botId) : [];
      const connections = hasTable(db, "bot_connections") ? loadBotConnections(db, botId) : [];

      const ephemeralSessions = db
        .prepare(
          `SELECT bot_id AS botId, slug, display_name AS displayName, expires_at AS expiresAt, state
             FROM bots
            WHERE parent_bot_id = ? AND kind = 'ephemeral' AND state != 'archived'
            ORDER BY created_at DESC
            LIMIT 20`,
        )
        .all(botId);

      const memoryNotes = hasTable(db, "p4_bot_memory_notes")
        ? (
            db
              .prepare(
                `SELECT note_id, title, body, body_sha256, provenance, status, source_run_id,
                        source_taint, source_ref, pinned, priority, expires_at, created_at, updated_at
                   FROM p4_bot_memory_notes
                  WHERE bot_id = ?
                  ORDER BY pinned DESC, priority DESC, updated_at DESC, note_id ASC
                  LIMIT 100`,
              )
              .all(botId) as unknown as Array<{
              readonly note_id: string;
              readonly title: string;
              readonly body: string;
              readonly body_sha256: string;
              readonly provenance: string;
              readonly status: string;
              readonly source_run_id: string | null;
              readonly source_taint: number;
              readonly source_ref: string | null;
              readonly pinned: number;
              readonly priority: number;
              readonly expires_at: number | null;
              readonly created_at: number;
              readonly updated_at: number;
            }>
          ).map((row) => ({
            noteId: row.note_id,
            title: row.title,
            body: row.body,
            bodySha256: row.body_sha256,
            provenance: row.provenance,
            status: row.status,
            sourceRunId: row.source_run_id,
            sourceTaint: row.source_taint === 1,
            sourceRef: row.source_ref,
            pinned: row.pinned === 1,
            priority: Number(row.priority),
            expiresAt: row.expires_at,
            createdAt: Number(row.created_at),
            updatedAt: Number(row.updated_at),
          }))
        : [];

      const baseRoutines = loadBotRoutinesSummary(db, botId);
      const watermarkMetaByRoutine = new Map<string, Record<string, unknown>>();
      if (hasTable(db, "bot_watch_cursors")) {
        const cursorRows = db
          .prepare("SELECT routine_id, watermark_json FROM bot_watch_cursors WHERE bot_id = ?")
          .all(botId) as Array<{ readonly routine_id: string; readonly watermark_json?: string }>;
        for (const row of cursorRows) {
          watermarkMetaByRoutine.set(row.routine_id, parseWatermarkRoutineMeta(row.watermark_json));
        }
      }
      const routines = baseRoutines.map((r) => {
        const meta = watermarkMetaByRoutine.get(r.routineId);
        return {
          ...r,
          ...(typeof meta?.title === "string" ? { title: meta.title } : {}),
          ...(typeof meta?.promptMd === "string" ? { promptMd: meta.promptMd } : {}),
          ...(typeof meta?.cron === "string" || meta?.cron === null ? { cron: meta.cron } : {}),
          ...(typeof meta?.timezone === "string" ? { timezone: meta.timezone } : {}),
          ...(typeof meta?.scheduleMode === "string" ? { scheduleMode: meta.scheduleMode } : {}),
          ...(typeof meta?.timeOfDay === "string" ? { timeOfDay: meta.timeOfDay } : {}),
          ...(Array.isArray(meta?.daysOfWeek)
            ? {
                daysOfWeek: meta.daysOfWeek.filter((d): d is string => typeof d === "string"),
              }
            : {}),
          ...(typeof meta?.dayOfMonth === "number" ? { dayOfMonth: meta.dayOfMonth } : {}),
          ...(typeof meta?.intervalMinutes === "number"
            ? { intervalMinutes: meta.intervalMinutes }
            : {}),
          ...(typeof meta?.intervalHours === "number" ? { intervalHours: meta.intervalHours } : {}),
          ...(typeof meta?.missedPolicy === "string" ? { missedPolicy: meta.missedPolicy } : {}),
          ...(typeof meta?.maxCatchUp === "number" ? { maxCatchUp: meta.maxCatchUp } : {}),
          ...(typeof meta?.overlapPolicy === "string" ? { overlapPolicy: meta.overlapPolicy } : {}),
          ...(meta?.quietHours !== undefined ? { quietHours: meta.quietHours } : {}),
          ...(typeof meta?.critical === "boolean" ? { critical: meta.critical } : {}),
          ...(Array.isArray(meta?.skillIds) ? { skillIds: meta.skillIds } : {}),
          ...(typeof meta?.workflowId === "string" || meta?.workflowId === null
            ? { workflowId: meta.workflowId }
            : {}),
          ...(typeof meta?.nextRunAtMs === "number" || meta?.nextRunAtMs === null
            ? { nextRunAtMs: meta.nextRunAtMs }
            : {}),
        };
      });

      const deliverables = hasTable(db, "bot_deliverables")
        ? (
            db
              .prepare(
                `SELECT deliverable_id, run_id, step_id, issuer, type, artifact_sha256, bytes,
                        vault_ref, receipt_state, required, signoff_required, signoff_approval_id,
                        sealed_sha256, sealed_at
                   FROM bot_deliverables
                  WHERE bot_id = ?
                  ORDER BY COALESCE(sealed_at, 0) DESC, deliverable_id DESC
                  LIMIT 100`,
              )
              .all(botId) as unknown as Array<{
              readonly deliverable_id: string;
              readonly run_id: string;
              readonly step_id: string | null;
              readonly issuer: string;
              readonly type: string;
              readonly artifact_sha256: string;
              readonly bytes: number;
              readonly vault_ref: string;
              readonly receipt_state: string;
              readonly required: number;
              readonly signoff_required: number;
              readonly signoff_approval_id: string | null;
              readonly sealed_sha256: string | null;
              readonly sealed_at: number | null;
            }>
          ).map((row) => ({
            deliverableId: row.deliverable_id,
            runId: row.run_id,
            stepId: row.step_id,
            issuer: row.issuer,
            type: row.type,
            artifactSha256: row.artifact_sha256,
            bytes: Number(row.bytes),
            vaultRef: row.vault_ref,
            receiptState: row.receipt_state,
            required: row.required === 1,
            signoffRequired: row.signoff_required === 1,
            signoffApprovalId: row.signoff_approval_id,
            sealedSha256: row.sealed_sha256,
            sealedAt: row.sealed_at === null ? null : Number(row.sealed_at),
          }))
        : [];

      const vaultCredentialRefs = connections
        .filter((conn) => conn.vaultRef !== null)
        .map((conn) => ({
          refId: conn.vaultRef as string,
          connectorId: conn.connectorId,
          verifiedReadOnly: conn.verifiedReadOnly,
          toolManifestSha256: conn.toolManifestSha256,
        }));
      if (providerBinding?.vaultRef) {
        vaultCredentialRefs.push({
          refId: providerBinding.vaultRef,
          connectorId: `provider:${providerBinding.bindingId}`,
          verifiedReadOnly: false,
          toolManifestSha256: "",
        });
      }

      let currentRunId: string | null = null;
      let tokens24h = 0;
      let runCount24h = 0;
      let activeRunCount = 0;
      let failedRunCount24h = 0;
      if (hasTable(db, "bot_runs")) {
        const activeRow = db
          .prepare(
            `SELECT run_id
               FROM bot_runs
              WHERE bot_id = ?
                AND state NOT IN ('QUIET_SKIP','DONE','FAILED','CANCELLED','ESTOPPED')
              ORDER BY updated_at DESC
              LIMIT 1`,
          )
          .get(botId) as { readonly run_id?: string } | undefined;
        currentRunId = activeRow?.run_id ?? null;

        const cutoffMs = Date.now() - TWENTY_FOUR_HOURS_MS;
        const usageRow = db
          .prepare(
            `SELECT COALESCE(SUM(tokens_used), 0) AS tokens24h,
                    COUNT(*) AS runCount24h,
                    SUM(CASE WHEN state = 'FAILED' THEN 1 ELSE 0 END) AS failedRunCount24h
               FROM bot_runs
              WHERE bot_id = ? AND updated_at >= ?`,
          )
          .get(botId, cutoffMs) as
          | {
              readonly tokens24h: number;
              readonly runCount24h: number;
              readonly failedRunCount24h: number | null;
            }
          | undefined;
        const activeCountRow = db
          .prepare(
            `SELECT COUNT(*) AS cnt
               FROM bot_runs
              WHERE bot_id = ?
                AND state NOT IN ('QUIET_SKIP','DONE','FAILED','CANCELLED','ESTOPPED')`,
          )
          .get(botId) as { readonly cnt: number } | undefined;
        tokens24h = Number(usageRow?.tokens24h ?? 0);
        runCount24h = Number(usageRow?.runCount24h ?? 0);
        failedRunCount24h = Number(usageRow?.failedRunCount24h ?? 0);
        activeRunCount = Number(activeCountRow?.cnt ?? 0);
      }

      let enrichedBot: Record<string, unknown> = { ...bot };
      if (hasTableColumn(db, "bots", "exec_host_id")) {
        const extraRow = db
          .prepare(
            "SELECT exec_host_id AS execHostId, origin_template_id AS originTemplateId, avatar_seed AS avatarSeed FROM bots WHERE bot_id = ?",
          )
          .get(botId) as
          | {
              readonly execHostId?: string;
              readonly originTemplateId?: string | null;
              readonly avatarSeed?: string | null;
            }
          | undefined;
        if (extraRow) {
          enrichedBot = {
            ...bot,
            execHostId: extraRow.execHostId ?? "local",
            originTemplateId: extraRow.originTemplateId ?? null,
            avatarSeed: extraRow.avatarSeed ?? bot.slug,
          };
        }
      }

      const estopActive = isEstopActive(db);
      const estopEpoch = readEstopEpoch(db);
      const projectionDb = resolveProjectionDbDep(deps.projectionDb);
      const guaranteeGrade = resolveServerGuaranteeGrade(deps, db);
      const activeStopReason = resolveBotActiveStopReason(
        db,
        bot,
        estopActive,
        estopEpoch,
        projectionDb,
      );
      const reviewReceipt = resolveBotReviewReceipt(db, botId, deliverables, projectionDb);
      const instructionsMd = readBotDeskFlagValue(db, `bot_soul:${botId}`);
      const providerPreference = readBotProviderPreferenceFromDb(db, botId);
      const originTemplateId =
        typeof enrichedBot.originTemplateId === "string" ? enrichedBot.originTemplateId : null;
      const proposal = getFirstChatOnboardingProposal(originTemplateId);
      const firstChatProposal = proposal
        ? {
            templateId: proposal.templateId,
            routineId: proposal.suggestedRoutine.routineId,
            title: proposal.suggestedRoutine.title,
            promptMd: proposal.suggestedRoutine.promptMd,
            cron: proposal.suggestedRoutine.cron ?? "0 9 * * 1-5",
            scheduleMode: "weekly" as const,
            timeOfDay: "09:00",
            daysOfWeek: ["mon", "tue", "wed", "thu", "fri"] as const,
            summaryKo: proposal.whenKo,
            accepted: routines.some(
              (r) =>
                r.routineId === `${botId}:${proposal.suggestedRoutine.routineId}` ||
                r.routineId === proposal.suggestedRoutine.routineId,
            ),
          }
        : null;

      return c.json({
        bot: enrichedBot,
        providerBinding,
        providerPreference,
        instructionsMd,
        currentRunId,
        computerState: deriveComputerState(deps.botPlatform?.takeover.getState() ?? null),
        guaranteeGrade,
        estopActive,
        estopEpoch,
        activeStopReason,
        reviewReceipt,
        firstChatProposal,
        ephemeralSessions,
        memoryNotes,
        guards,
        capabilities,
        connections,
        routines,
        deliverables,
        vaultCredentialRefs,
        usageSummary: {
          windowHours: 24,
          tokens24h,
          runCount24h,
          activeRunCount,
          failedRunCount24h,
          costUsd24h: 0,
        },
      });
    })
    .patch("/:botId", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = PatchBotBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_bot_patch",
              message: parsed.error.issues[0]?.message ?? "Invalid bot update payload",
            },
          },
          400,
        );
      }
      const patch = parsed.data;
      if (Object.keys(patch).length === 0) {
        return c.json(
          { error: { code: "empty_patch", message: "At least one update field is required" } },
          400,
        );
      }

      const db = deps.db;
      const botId = c.req.param("botId");
      const nowMs = Date.now();
      const botStore = new BotStore(db, { skipSchemaInit: true, now: () => nowMs });
      const existing = botStore.getBot(botId);
      if (!existing) {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      if (existing.state === "archived") {
        return c.json(
          { error: { code: "bot_archived", message: "Archived bots cannot be modified" } },
          409,
        );
      }
      if (patch.state === "active" && isEstopActive(db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "Cannot activate bot while E-Stop is active",
            },
          },
          409,
        );
      }
      if (patch.bindingId !== undefined && patch.bindingId !== null) {
        const binding = botStore.getProviderBinding(patch.bindingId);
        if (!binding) {
          return c.json(
            {
              error: {
                code: "binding_not_found",
                message: `Provider binding '${patch.bindingId}' not found`,
              },
            },
            404,
          );
        }
      }

      try {
        const updated = runInSavepointTx(db, () => {
          const hasPermissionChange =
            patch.autonomyLevel !== undefined ||
            patch.capabilities !== undefined ||
            patch.guards !== undefined ||
            patch.connections !== undefined;
          let epochBumped = false;
          if (hasPermissionChange) {
            const normalizedConnections = patch.connections?.map((conn) => {
              let vaultRef = conn.vaultRef;
              if (!vaultRef && conn.endpointUrl && deps.botPlatform) {
                const payload = JSON.stringify({
                  serverId: conn.connectorId,
                  url: conn.endpointUrl,
                  ...(conn.headers ? { headers: conn.headers } : {}),
                });
                const rawRef = deps.botPlatform.ports.vault.put(
                  Buffer.from(payload, "utf8"),
                ).vaultRef;
                vaultRef = rawRef.startsWith("vault:") ? rawRef : `vault:${rawRef}`;
              }
              return {
                connectorId: conn.connectorId,
                toolManifestSha256: conn.toolManifestSha256,
                verifiedReadOnly: conn.verifiedReadOnly,
                vaultRef,
              };
            });
            botStore.updatePermissions(botId, {
              autonomyLevel: patch.autonomyLevel,
              capabilities: patch.capabilities,
              guards: patch.guards,
              connections: normalizedConnections,
            });
            epochBumped = true;
          }

          const metadataSets: string[] = [];
          const metadataVals: Array<string | number | null> = [];
          let securityRelevantMetaChanged = false;

          if (patch.displayName !== undefined) {
            metadataSets.push("display_name = ?");
            metadataVals.push(patch.displayName);
          }
          if (patch.role !== undefined) {
            metadataSets.push("role = ?");
            metadataVals.push(patch.role);
          }
          if (patch.soulSha256 !== undefined) {
            metadataSets.push("soul_sha256 = ?");
            metadataVals.push(patch.soulSha256);
            if (patch.soulSha256 !== existing.soulSha256) securityRelevantMetaChanged = true;
          }
          if (patch.execTier !== undefined) {
            metadataSets.push("exec_tier = ?");
            metadataVals.push(patch.execTier);
            if (patch.execTier !== existing.execTier) securityRelevantMetaChanged = true;
          }
          if (patch.bindingId !== undefined) {
            metadataSets.push("binding_id = ?");
            metadataVals.push(patch.bindingId);
            if (patch.bindingId !== existing.bindingId) securityRelevantMetaChanged = true;
          }
          if (patch.state !== undefined) {
            metadataSets.push("state = ?");
            metadataVals.push(patch.state);
          }
          if (patch.avatarSeed !== undefined) {
            metadataSets.push("avatar_seed = ?");
            metadataVals.push(patch.avatarSeed);
          }

          const prevPref =
            patch.agentHarness !== undefined || patch.model !== undefined
              ? readBotProviderPreferenceFromDb(db, botId)
              : null;
          const nextHarness =
            patch.agentHarness !== undefined
              ? patch.agentHarness?.trim() || null
              : (prevPref?.harness ?? null);
          const nextModel =
            patch.model !== undefined ? patch.model?.trim() || null : (prevPref?.model ?? null);
          const prefChanged =
            (patch.agentHarness !== undefined || patch.model !== undefined) &&
            (nextHarness !== (prevPref?.harness ?? null) ||
              nextModel !== (prevPref?.model ?? null));

          if (metadataSets.length > 0 || prefChanged) {
            if ((securityRelevantMetaChanged || prefChanged) && !epochBumped) {
              metadataSets.push("policy_epoch = policy_epoch + 1");
              epochBumped = true;
            }
            if (metadataSets.length > 0) {
              metadataSets.push("updated_at = ?");
              metadataVals.push(nowMs, botId);
              db.prepare(`UPDATE bots SET ${metadataSets.join(", ")} WHERE bot_id = ?`).run(
                ...metadataVals,
              );
            }
            if (securityRelevantMetaChanged || prefChanged) {
              db.prepare(
                "UPDATE bot_approvals SET status = 'void' WHERE bot_id = ? AND status IN ('pending', 'approved')",
              ).run(botId);
            }
          }

          const latest = botStore.getBot(botId);
          if (!latest) {
            throw new BotStoreError("bot_not_found", `Bot '${botId}' not found`);
          }
          if (patch.agentHarness !== undefined || patch.model !== undefined) {
            if (!nextHarness && !nextModel) {
              if (hasTable(db, "desk_flags")) {
                db.prepare("DELETE FROM desk_flags WHERE key = ?").run(`bot_pref:${botId}`);
              }
            } else {
              writeBotDeskFlagValue(
                db,
                `bot_pref:${botId}`,
                JSON.stringify({
                  harness: nextHarness,
                  model: nextModel,
                }),
              );
            }
          }
          if (epochBumped && hasTable(db, "bot_runs")) {
            db.prepare(
              "UPDATE bot_runs SET state = 'CANCELLED', updated_at = ? WHERE bot_id = ? AND state = 'NEEDS_YOU' AND policy_epoch < ?",
            ).run(nowMs, botId, latest.policyEpoch);
          }
          if (epochBumped && deps.botPlatform) {
            deps.botPlatform.ticketStore.bumpPolicyEpoch(botId, latest.policyEpoch);
          }
          return latest;
        });

        deps.broadcaster?.emitBotUpdated({
          botId: updated.botId,
          slug: updated.slug,
          displayName: updated.displayName,
          state: updated.state,
          policyEpoch: updated.policyEpoch,
          action: "updated",
        });
        if (updated.state !== existing.state) {
          deps.broadcaster?.emitBotStatusChanged({
            botId: updated.botId,
            previousState: existing.state,
            state: updated.state,
          });
        }
        if (updated.state !== "active" || patch.capabilities !== undefined) {
          await deps.botBrowserManager?.closeBot(botId, "bot_updated");
        }

        if (patch.connections && patch.connections.length > 0 && deps.botPlatform) {
          for (const conn of patch.connections) {
            if (conn.endpointUrl) {
              try {
                await deps.botPlatform.discoverAndRegisterMcpEndpoint(conn.connectorId, {
                  url: conn.endpointUrl,
                  ...(conn.headers ? { headers: conn.headers } : {}),
                });
              } catch (err) {
                console.warn(
                  `MCP connector discovery failed for '${conn.connectorId}': ${err instanceof Error ? err.message : String(err)}`,
                );
              }
            }
          }
          await deps.botPlatform.discoverBotConnectionMcpEndpoints({
            botId,
            log: (msg) => console.warn(msg),
          });
        }

        const providerPreference = readBotProviderPreferenceFromDb(db, botId);
        return c.json({
          bot: {
            ...updated,
            providerPreference,
          },
        });
      } catch (err) {
        if (err instanceof BotStoreError) {
          return c.json(
            { error: { code: err.code, message: err.message } },
            mapBotStoreErrorStatus(err.code),
          );
        }
        if (err instanceof z.ZodError) {
          return c.json(
            {
              error: {
                code: "invalid_bot_patch",
                message: err.issues[0]?.message ?? "Invalid bot permission update",
              },
            },
            400,
          );
        }
        throw err;
      }
    })
    .delete("/:botId", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const db = deps.db;
      const botId = c.req.param("botId");
      const botStore = new BotStore(db, { skipSchemaInit: true });
      try {
        const routineIdsToAbort = listBotRoutineIdsForAbort(db, botId);
        const archivedOutcome = runInSavepointTx(db, () => {
          const prior = botStore.getBot(botId);
          const result = botStore.archiveBot(botId);
          if (deps.botPlatform) {
            deps.botPlatform.ticketStore.bumpPolicyEpoch(botId, result.policyEpoch);
          }
          return { previousState: prior?.state ?? null, bot: result };
        });
        for (const rid of routineIdsToAbort) {
          deps.botPlatform?.subscriptions.abortRoutine(rid, "bot_archived");
        }
        deps.broadcaster?.emitBotUpdated({
          botId: archivedOutcome.bot.botId,
          slug: archivedOutcome.bot.slug,
          displayName: archivedOutcome.bot.displayName,
          state: archivedOutcome.bot.state,
          policyEpoch: archivedOutcome.bot.policyEpoch,
          action: "archived",
        });
        deps.broadcaster?.emitBotStatusChanged({
          botId: archivedOutcome.bot.botId,
          previousState: archivedOutcome.previousState,
          state: archivedOutcome.bot.state,
        });
        await deps.botBrowserManager?.closeBot(botId, "bot_archived");
        return c.json({ archived: true as const, bot: archivedOutcome.bot });
      } catch (err) {
        if (err instanceof BotStoreError) {
          return c.json(
            { error: { code: err.code, message: err.message } },
            mapBotStoreErrorStatus(err.code),
          );
        }
        throw err;
      }
    })
    .post("/packs/preview", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = PreviewInstallBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_preview_request",
              message: parsed.error.issues[0]?.message ?? "Invalid pack preview payload",
            },
          },
          400,
        );
      }
      const importer = buildImporter(deps.db, null, parsed.data.botId ?? null);
      const policyEpoch = readPolicyEpoch(deps.db);
      const preview = importer.previewInstall({
        ownerId: actor.id,
        format: parsed.data.format,
        files: parsed.data.files,
        gitCommit: parsed.data.gitCommit,
        policyEpoch,
      });
      return c.json({ ...preview, policyEpoch });
    })
    .post("/packs/install-approvals", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      if (isEstopActive(deps.db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "Pack install approval blocked while estop is active",
            },
          },
          409,
        );
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = CreateInstallApprovalBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_install_approval_request",
              message: parsed.error.issues[0]?.message ?? "Invalid install approval payload",
            },
          },
          400,
        );
      }
      const livePolicyEpoch = readPolicyEpoch(deps.db);
      const requestedPolicyEpoch = parsed.data.policyEpoch ?? livePolicyEpoch;
      if (requestedPolicyEpoch < livePolicyEpoch) {
        return c.json(
          {
            error: {
              code: "E_POLICY_EPOCH_STALE",
              message: `Install approval policyEpoch (${requestedPolicyEpoch}) is older than live policyEpoch (${livePolicyEpoch})`,
            },
          },
          409,
        );
      }
      const approval = createOwnerInstallApproval(deps.db, {
        ownerId: actor.id,
        intentId: parsed.data.intentId,
        payloadSha256: parsed.data.payloadSha256,
        approvalId: parsed.data.approvalId,
        policyEpoch: requestedPolicyEpoch,
        ttlMs: parsed.data.ttlMs,
        nowMs: Date.now(),
      });
      deps.broadcaster?.emitApprovalCreated({
        approvalId: approval.approvalId,
        botId: `install:${approval.intentId}`.slice(0, 128),
        runId: approval.intentId,
        actionId: "pack_install",
        actionClass: "write_scoped",
        reversible: false,
        tainted: false,
        policyEpoch: approval.policyEpoch,
        expiresAt: new Date(approval.expiresAt).toISOString(),
      });
      return c.json({ approval }, 201);
    })
    .post("/packs/install-approvals/:approvalId/approve", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      if (isEstopActive(deps.db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "Pack install approval blocked while estop is active",
            },
          },
          409,
        );
      }
      const approvalId = c.req.param("approvalId");
      const approved = approveOwnerInstallApproval(deps.db, {
        approvalId,
        ownerId: actor.id,
        approvedBy: actor.id,
        channel: "desktop",
        nowMs: Date.now(),
      });
      if (!approved) {
        return c.json(
          {
            error: {
              code: "approval_not_approvable",
              message: "Install approval not found, expired, or already processed",
            },
          },
          409,
        );
      }
      if (hasTable(deps.db, "owner_install_approvals")) {
        const installRow = deps.db
          .prepare(
            "SELECT intent_id, policy_epoch FROM owner_install_approvals WHERE approval_id = ?",
          )
          .get(approvalId) as
          | { readonly intent_id: string; readonly policy_epoch: number }
          | undefined;
        if (installRow) {
          deps.broadcaster?.emitApprovalResolved({
            approvalId,
            botId: `install:${installRow.intent_id}`.slice(0, 128),
            runId: installRow.intent_id,
            status: "approved",
            channel: "desktop",
            resolvedBy: actor.id,
            policyEpoch: installRow.policy_epoch,
          });
        }
      }
      return c.json({ approved: true as const, approvalId });
    })
    .post("/packs/commit", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as Record<string, unknown> | null;
      if (!rawBody || typeof rawBody !== "object") {
        return c.json({ error: { code: "invalid_request", message: "JSON body required" } }, 400);
      }
      const { bindingId: _ignoredBindingId, ...commitBody } = rawBody;
      void _ignoredBindingId;
      const parsed = CommitInstallRequestSchema.safeParse({
        ...commitBody,
        ownerId: actor.id,
      });
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_commit_request",
              message: parsed.error.issues[0]?.message ?? "Invalid pack commit payload",
            },
          },
          400,
        );
      }
      const importer = buildImporter(deps.db, null);
      let result: ReturnType<ScenarioImporter["commitInstall"]>;
      try {
        result = importer.commitInstall(parsed.data);
      } catch (err) {
        if (err instanceof BuiltinSkillAutoPinError) {
          return c.json({ error: { code: err.code, message: err.message } }, 409);
        }
        throw err;
      }
      if (result.status === "rejected") {
        const status = result.code === "E_INTENT_NOT_FOUND" ? 404 : 409;
        return c.json(
          { error: { code: result.code, message: `Pack commit rejected: ${result.code}` } },
          status,
        );
      }
      if (result.botId) {
        const botStore = new BotStore(deps.db, { skipSchemaInit: true });
        const provisioned = botStore.getBot(result.botId);
        deps.broadcaster?.emitBotUpdated({
          botId: result.botId,
          ...(provisioned
            ? {
                slug: provisioned.slug,
                displayName: provisioned.displayName,
                state: provisioned.state,
                policyEpoch: provisioned.policyEpoch,
              }
            : {}),
          action: "created",
        });
      }
      return c.json(result);
    })
    .post("/:botId/skills/:skillId/approve-script", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const body = (await c.req.json().catch(() => null)) as {
        relPath?: string;
        approvalId?: string;
        runId?: string;
      } | null;
      if (
        !body ||
        typeof body.relPath !== "string" ||
        typeof body.approvalId !== "string" ||
        !body.approvalId.trim()
      ) {
        return c.json(
          { error: { code: "invalid_request", message: "relPath and approvalId are required" } },
          400,
        );
      }
      const botId = c.req.param("botId");
      const skillId = c.req.param("skillId");
      const db = deps.db;
      const botRow = db.prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?").get(botId) as
        | { policy_epoch?: number }
        | undefined;
      if (!botRow || typeof botRow.policy_epoch !== "number") {
        return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
      }
      const skillLoader =
        deps.runDriver?.getSkillLoader() ??
        new ProgressiveSkillLoader({
          store: new SkillCatalogStore(db, { skipSchemaInit: true }),
          fs: {
            resolveSkillRoot: () => null,
            verifyTree: () => ({ ok: false, reason: "skill_fs_unconfigured" }),
            readFileNoFollow: () => ({ ok: false, code: "not_found" }),
          },
          scratchRoot: join(tmpdir(), "afdesk-skill-scratch"),
          approvals: deps.botPlatform?.ports.approvals ?? {
            consume(req) {
              const res = consumeApprovalRecord(db, {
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
          },
          policy: deps.botPlatform?.ports.policy ?? {
            decide: (req) => ({
              verdict: "deny",
              policyEpoch: req.policyEpoch,
              reason: "unconfigured",
            }),
          },
          jail: {
            run: async () => ({ exitCode: 1, stdoutRef: "", closed: true, timedOut: false }),
          },
          estop: deps.botPlatform?.ports.estop ?? { isEstopped: () => isEstopActive(db) },
          clock: { nowMs: () => Date.now() },
        });

      const resolvedRunId = body.runId?.trim() || `skill-approve:${botId}:${skillId}`;
      const res = skillLoader.approveSkillScript({
        ownerId: actor.id,
        botId,
        runId: resolvedRunId,
        skillId,
        relPath: body.relPath,
        approvalId: body.approvalId.trim(),
        policyEpoch: botRow.policy_epoch,
      });
      if (!res.ok) {
        const status =
          res.code === "E_SCRIPT_OUTSIDE_SCRIPTS_DIR"
            ? 400
            : res.code === "E_SKILL_NOT_PINNED" || res.code === "E_SCRIPT_NOT_IN_MANIFEST"
              ? 404
              : res.code === "E_ESTOP"
                ? 409
                : 403;
        return c.json(
          { error: { code: res.code, message: `Script approval rejected: ${res.code}` } },
          status,
        );
      }
      deps.broadcaster?.emitApprovalResolved({
        approvalId: body.approvalId.trim(),
        botId,
        runId: resolvedRunId,
        status: "consumed",
        channel: "desktop",
        resolvedBy: actor.id,
        policyEpoch: botRow.policy_epoch,
      });
      return c.json({
        approved: true as const,
        botId,
        skillId,
        relPath: body.relPath,
        scriptSha256: res.scriptSha256,
      });
    })
    .post("/:botId/worktrees/:worktreeId/force-delete", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const botId = c.req.param("botId");
      const worktreeId = c.req.param("worktreeId");
      const store = new WorktreeStore(deps.db);
      const existing = store.getWorktree(worktreeId);
      if (!existing || existing.botId !== botId) {
        return c.json(
          { error: { code: "worktree_not_found", message: "Worktree not found" } },
          404,
        );
      }
      if (existing.status === "RELEASED") {
        return c.json(
          { error: { code: "worktree_already_retired", message: "Worktree is already retired" } },
          409,
        );
      }
      try {
        if (deps.worktreeManager) {
          const outcome = await deps.worktreeManager.retireInspectionWorktree(
            worktreeId,
            "owner_force_delete",
          );
          if (!outcome.retired) {
            return c.json(
              {
                error: {
                  code: "worktree_quarantined",
                  message: "Worktree cleanup blocked and quarantined",
                },
                inspection: outcome.inspection,
              },
              409,
            );
          }
          deps.broadcaster?.emitBotUpdated({
            botId,
            action: "updated",
          });
          return c.json({
            retired: true as const,
            worktreeId,
            tombstone: outcome.tombstone,
            inspection: outcome.inspection,
          });
        }
        if (existing.status !== "RELEASING") {
          store.transitionWorktreeStatus(worktreeId, [existing.status], "RELEASING");
        }
        const tombstone = store.retireWorktree(worktreeId, "owner_force_delete");
        deps.broadcaster?.emitBotUpdated({
          botId,
          action: "updated",
        });
        return c.json({ retired: true as const, worktreeId, tombstone });
      } catch (err) {
        if (err instanceof WorktreeStoreError || err instanceof BotWorktreeManagerError) {
          const status = err.code === "E_WORKTREE_NOT_FOUND" ? 404 : 409;
          return c.json({ error: { code: err.code, message: err.message } }, status);
        }
        throw err;
      }
    })
    .post("/tickets/issue", async (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.botPlatform) {
        return c.json(
          { error: { code: "platform_unavailable", message: "Bot platform wiring unavailable" } },
          503,
        );
      }
      if (deps.db && isEstopActive(deps.db)) {
        return c.json(
          {
            error: {
              code: "E_ESTOP",
              message: "ActionTicket issuance blocked while E-Stop is active",
            },
          },
          409,
        );
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = IssueDesktopTicketBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_ticket_issue",
              message: parsed.error.issues[0]?.message ?? "Invalid ticket issue payload",
            },
          },
          400,
        );
      }

      const botPlatform = deps.botPlatform;
      const reqData = parsed.data;
      const ticketChannel = actor.kind === "desktop_owner" ? "desktop" : "mobile";
      const nowMs = Date.now();

      const issue = () => {
        let approval = botPlatform.ticketStore.getApproval(reqData.approvalId);
        if (deps.db && hasTable(deps.db, "bot_approvals")) {
          const dbRow = deps.db
            .prepare(
              `SELECT approval_id, bot_id, action_class, reversible, tainted, payload_sha256,
                      policy_epoch, status, expires_at
                 FROM bot_approvals
                WHERE approval_id = ?`,
            )
            .get(reqData.approvalId) as
            | {
                readonly approval_id: string;
                readonly bot_id: string;
                readonly action_class: string;
                readonly reversible: number;
                readonly tainted: number;
                readonly payload_sha256: string;
                readonly policy_epoch: number;
                readonly status: string;
                readonly expires_at: number;
              }
            | undefined;
          if (dbRow) {
            if (dbRow.status !== "pending" || dbRow.expires_at <= nowMs) {
              throw new TicketDispatchRollbackError(
                409,
                "approval_not_pending",
                "Approval is expired or no longer pending",
              );
            }
            if (dbRow.payload_sha256 !== reqData.payloadSha256) {
              throw new TicketDispatchRollbackError(
                409,
                "payload_sha256_mismatch",
                "payloadSha256 does not match pending approval",
              );
            }
            const currentEpoch = botPlatform.ticketStore.getBotPolicyEpoch(dbRow.bot_id);
            if (dbRow.policy_epoch !== reqData.policyEpoch || dbRow.policy_epoch !== currentEpoch) {
              throw new TicketDispatchRollbackError(
                409,
                "policy_epoch_mismatch",
                "policyEpoch is stale",
              );
            }
            if (!approval) {
              const riskClass = mapActionClassToRiskClass(
                dbRow.action_class,
                dbRow.reversible,
                dbRow.tainted,
              );
              approval = botPlatform.ticketStore.registerApproval({
                approvalId: dbRow.approval_id,
                cardId: reqData.cardId ?? `apr:${dbRow.approval_id}`,
                botId: dbRow.bot_id,
                payloadSha256: dbRow.payload_sha256,
                policyEpoch: dbRow.policy_epoch,
                riskClass,
              });
            } else if (
              approval.botId !== dbRow.bot_id ||
              !isTicketRiskCompatibleWithActionClass(
                approval.riskClass,
                dbRow.action_class,
                dbRow.reversible,
                dbRow.tainted,
              )
            ) {
              throw new TicketDispatchRollbackError(
                403,
                "ticket_approval_mismatch",
                "ActionTicket approval binding does not match bot_approvals record",
              );
            }
          }
        }

        if (!approval) {
          throw new TicketDispatchRollbackError(
            404,
            "approval_not_found",
            "Approval record not found",
          );
        }
        if (approval.status !== "pending") {
          throw new TicketDispatchRollbackError(
            409,
            "approval_not_pending",
            `Approval is ${approval.status} and cannot issue a ticket`,
          );
        }
        if (approval.payloadSha256 !== reqData.payloadSha256) {
          throw new TicketDispatchRollbackError(
            409,
            "payload_sha256_mismatch",
            "payloadSha256 does not match pending approval",
          );
        }
        if (reqData.cardId !== undefined && reqData.cardId !== approval.cardId) {
          throw new TicketDispatchRollbackError(
            409,
            "card_mismatch",
            "cardId does not match pending approval",
          );
        }
        const currentEpoch = botPlatform.ticketStore.getBotPolicyEpoch(approval.botId);
        if (approval.policyEpoch !== reqData.policyEpoch || approval.policyEpoch !== currentEpoch) {
          throw new TicketDispatchRollbackError(
            409,
            "policy_epoch_mismatch",
            "policyEpoch is stale",
          );
        }

        return botPlatform.ticketStore.issueTicket({
          approvalId: approval.approvalId,
          action: reqData.action,
          channel: ticketChannel,
          deviceBinding: actor.id,
        });
      };

      try {
        const ticket = deps.db ? runInSavepointTx(deps.db, issue) : issue();
        return c.json({ ticket }, 201);
      } catch (err) {
        if (err instanceof TicketDispatchRollbackError) {
          return c.json({ error: { code: err.code, message: err.message } }, err.status);
        }
        throw err;
      }
    })
    .post("/tickets/dispatch", async (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.botPlatform) {
        return c.json(
          { error: { code: "platform_unavailable", message: "Bot platform wiring unavailable" } },
          503,
        );
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = TicketDispatchBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_ticket_dispatch",
              message: parsed.error.issues[0]?.message ?? "Invalid ticket dispatch payload",
            },
          },
          400,
        );
      }
      if (parsed.data.kind === "control" || parsed.data.kind === "verify_handback") {
        if (actor.kind !== "desktop_owner") {
          return c.json(
            {
              error: {
                code: "desktop_owner_required",
                message: "Control handoff requires desktop owner",
              },
            },
            403,
          );
        }
        if (deps.db && isEstopActive(deps.db)) {
          return c.json(
            {
              error: { code: "E_ESTOP", message: "Control handoff blocked while estop is active" },
            },
            409,
          );
        }
        try {
          const previousTakeoverState = deps.botPlatform.takeover.getState();
          const resolveControlTargetBotId = (): string => {
            const openCard = deps.botPlatform?.takeover
              .listCards()
              .find((card) => card.status === "open");
            if (openCard) return openCard.botId;
            if (deps.db && hasTable(deps.db, "bots")) {
              const row = deps.db
                .prepare(
                  "SELECT bot_id FROM bots WHERE state != 'archived' ORDER BY CASE WHEN kind = 'primary' THEN 0 ELSE 1 END, created_at ASC LIMIT 1",
                )
                .get() as { readonly bot_id?: string } | undefined;
              if (row?.bot_id) return row.bot_id;
            }
            return "platform";
          };
          if (parsed.data.kind === "verify_handback") {
            const verified = deps.botPlatform.takeover.completeHandbackVerification({
              observation: parsed.data.observation,
              pinnedOrigins: parsed.data.pinnedOrigins,
              requireExplicitMaskRegistration: parsed.data.requireExplicitMaskRegistration,
            });
            const nextTakeoverState = deps.botPlatform.takeover.getState();
            deps.broadcaster?.emitBotStatusChanged({
              botId: resolveControlTargetBotId(),
              previousState: previousTakeoverState,
              state: nextTakeoverState,
              computerState: deriveComputerState(nextTakeoverState),
              reason: "verify_handback",
            });
            return c.json({
              dispatched: true as const,
              kind: "verify_handback" as const,
              verified,
              arbiterOwner: deps.botPlatform.arbiter.getOwner(),
              takeoverState: nextTakeoverState,
            });
          }
          if (parsed.data.action === "take_control") {
            deps.botPlatform.takeover.humanTake({
              source: "desktop_local",
              site: parsed.data.site,
            });
          } else if (parsed.data.action === "recover_autonomous") {
            deps.botPlatform.takeover.recoverToAutonomous({ persistedEstopped: false });
          } else {
            deps.botPlatform.takeover.humanHandback();
          }
          const nextTakeoverState = deps.botPlatform.takeover.getState();
          deps.broadcaster?.emitBotStatusChanged({
            botId: resolveControlTargetBotId(),
            previousState: previousTakeoverState,
            state: nextTakeoverState,
            computerState: deriveComputerState(nextTakeoverState),
            reason: parsed.data.action,
          });
          return c.json({
            dispatched: true as const,
            kind: "control" as const,
            action: parsed.data.action,
            arbiterOwner: deps.botPlatform.arbiter.getOwner(),
            takeoverState: nextTakeoverState,
          });
        } catch (err) {
          if (err instanceof TakeoverTransitionError) {
            return c.json({ error: { code: err.code, message: err.message } }, 409);
          }
          throw err;
        }
      }

      if (parsed.data.kind === "answer") {
        if (actor.kind !== "desktop_owner") {
          return c.json(
            {
              error: {
                code: "desktop_owner_required",
                message: "Answering NEEDS_YOU cards requires desktop owner",
              },
            },
            403,
          );
        }
        if (!deps.db) {
          return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
        }
        if (isEstopActive(deps.db)) {
          return c.json(
            {
              error: { code: "E_ESTOP", message: "Answer dispatch blocked while estop is active" },
            },
            409,
          );
        }
        const db = deps.db;
        const answer = parsed.data;
        const nowMs = Date.now();
        try {
          const outcome = runInSavepointTx(db, () => {
            if (!hasTable(db, "bot_runs")) {
              throw new TicketDispatchRollbackError(404, "run_not_found", "Bot run not found");
            }
            const runtime = new BotRunRuntime(db, {
              vault: { get: () => null },
              now: () => nowMs,
              skipSchemaInit: true,
              approvalConsumer: {
                consume(req) {
                  const res = consumeApprovalRecord(db, {
                    approvalId: req.approvalId,
                    botId: req.botId,
                    runId: req.runId,
                    actionClass: req.actionClass,
                    payloadSha256: req.payloadSha256,
                    policyEpoch: req.policyEpoch,
                    nowMs: req.nowMs,
                  });
                  return res.consumed
                    ? { consumed: true }
                    : { consumed: false, reason: res.reason };
                },
              },
            });
            const run = runtime.getRun(answer.runId);
            if (!run || run.botId !== answer.botId) {
              throw new TicketDispatchRollbackError(404, "run_not_found", "Bot run not found");
            }
            if (run.state !== "NEEDS_YOU") {
              throw new TicketDispatchRollbackError(
                409,
                "run_not_needs_you",
                `Run '${answer.runId}' is in state '${run.state}', not NEEDS_YOU`,
              );
            }
            const wantsCancel = /\bcancel\b/i.test(answer.selectedOption);
            const botRow = db
              .prepare("SELECT policy_epoch, state FROM bots WHERE bot_id = ?")
              .get(answer.botId) as
              | { readonly policy_epoch: number; readonly state: string }
              | undefined;
            if (!wantsCancel && botRow?.state !== "active") {
              throw new TicketDispatchRollbackError(409, "bot_not_active", "Bot is not active");
            }
            if (
              run.policyEpoch !== answer.policyEpoch ||
              (!wantsCancel && botRow?.policy_epoch !== answer.policyEpoch)
            ) {
              throw new TicketDispatchRollbackError(
                409,
                "policy_epoch_mismatch",
                "Answer policyEpoch does not match bot or run epoch",
              );
            }
            const expectedSha = computeNeedsYouResumePayloadSha256({
              runId: run.runId,
              to: "RUNNING",
              lastEventSeq: run.lastEventSeq,
              lastEventSha256: run.lastEventSha256,
            });
            if (answer.payloadSha256 !== expectedSha) {
              throw new TicketDispatchRollbackError(
                409,
                "payload_sha256_mismatch",
                "Answer payloadSha256 does not match NEEDS_YOU run digest",
              );
            }
            if (wantsCancel) {
              const updated = runtime.transitionRun(run.runId, "CANCELLED", {
                reasonCode: "owner_answered_cancel",
                metadata: { selectedOption: answer.selectedOption, cardId: answer.cardId },
              });
              return {
                nextState: updated.state,
                approvalId: null as string | null,
                approvalCreatedExpiresAt: null as number | null,
                wantsCancel: true,
              };
            }

            const approvalId =
              answer.approvalId && !answer.approvalId.startsWith("needs_you:")
                ? answer.approvalId
                : `apr_ans_${randomUUID().replaceAll("-", "")}`;
            const existingApproval = db
              .prepare("SELECT status FROM bot_approvals WHERE approval_id = ?")
              .get(approvalId) as { readonly status: string } | undefined;
            let approvalCreatedExpiresAt: number | null = null;
            if (!existingApproval) {
              const createdApproval = createApprovalRequestRecord(
                db,
                {
                  approvalId,
                  botId: answer.botId,
                  runId: answer.runId,
                  actionId: answer.cardId,
                  actionClass: "resume_run",
                  reversible: true,
                  tainted: false,
                  payloadSha256: expectedSha,
                  ttlSec: 300,
                },
                nowMs,
              );
              approvalCreatedExpiresAt = createdApproval.expiresAt;
            }
            const approved = approveRequestRecord(db, approvalId, {
              approvedBy: actor.id,
              channel: "desktop",
              paired: true,
              biometricVerified: false,
              nowMs,
            });
            if (!approved) {
              throw new TicketDispatchRollbackError(
                409,
                "approval_not_approvable",
                "Could not approve resume_run record",
              );
            }
            const updated = runtime.transitionRun(run.runId, "RUNNING", {
              approvalId,
              reasonCode: "owner_answered",
              metadata: { selectedOption: answer.selectedOption, cardId: answer.cardId },
            });
            return {
              nextState: updated.state,
              approvalId,
              approvalCreatedExpiresAt,
              wantsCancel: false,
            };
          });
          if (outcome.approvalId && outcome.approvalCreatedExpiresAt !== null) {
            deps.broadcaster?.emitApprovalCreated({
              approvalId: outcome.approvalId,
              botId: answer.botId,
              runId: answer.runId,
              actionId: answer.cardId,
              actionClass: "bot_contact",
              reversible: true,
              tainted: false,
              policyEpoch: answer.policyEpoch,
              expiresAt: new Date(outcome.approvalCreatedExpiresAt).toISOString(),
            });
          }
          if (outcome.approvalId) {
            deps.broadcaster?.emitApprovalResolved({
              approvalId: outcome.approvalId,
              botId: answer.botId,
              runId: answer.runId,
              status: "consumed",
              channel: "desktop",
              resolvedBy: actor.id,
              policyEpoch: answer.policyEpoch,
            });
          }
          deps.broadcaster?.emitBotStatusChanged({
            botId: answer.botId,
            runId: answer.runId,
            previousState: "NEEDS_YOU",
            state: outcome.nextState,
            reason: outcome.wantsCancel ? "owner_answered_cancel" : "owner_answered",
          });
          let resumedRunSummary: ReturnType<typeof listBotRuns>[number] | undefined;
          let finalState: string = outcome.nextState;
          if (!outcome.wantsCancel && outcome.nextState === "RUNNING") {
            const host = resolveBotExecRunner(db, answer.botId, deps);
            const resumeExecutor = host.ok
              ? (deps.ownerInputExecutor ?? buildCompositeModelExecutor(db, host.runner))
              : deps.ownerInputExecutor;
            if (resumeExecutor) {
              const resumeRuntime = createBotRunRuntime(
                db,
                deps.botPlatform?.ports.vault ?? new MemoryArtifactVault(),
                () => Date.now(),
              );
              const persistedPrompt = reconstructPersistedPrompt(resumeRuntime, answer.runId);
              if (persistedPrompt.length > 0) {
                const resumeInstructions = resolveSavedBotInstructionsMd(db, answer.botId);
                const { instructionsMd: localizedResume } = applyUiLocaleInstructions(
                  resumeInstructions,
                  deps.settings?.get().appearance?.language,
                );
                const resumed = await executeBotRunLive({
                  db,
                  botId: answer.botId,
                  resumeRunId: answer.runId,
                  prompt: persistedPrompt,
                  actorId: actor.id,
                  vault: deps.botPlatform?.ports.vault,
                  broadcaster: deps.broadcaster,
                  modelExecutor: resumeExecutor,
                  ...(localizedResume !== undefined ? { instructionsMd: localizedResume } : {}),
                });
                if (resumed.ok) {
                  finalState = resumed.run.state;
                  resumedRunSummary = resumed.run;
                }
              }
            }
          }
          return c.json({
            dispatched: true as const,
            kind: "answer" as const,
            cardId: answer.cardId,
            runId: answer.runId,
            selectedOption: answer.selectedOption,
            nextState: finalState,
            ...(resumedRunSummary ? { run: resumedRunSummary } : {}),
          });
        } catch (err) {
          if (err instanceof TicketDispatchRollbackError) {
            return c.json({ error: { code: err.code, message: err.message } }, err.status);
          }
          if (err instanceof InvalidRunTransitionError) {
            return c.json({ error: { code: "invalid_run_transition", message: err.message } }, 409);
          }
          throw err;
        }
      }

      const botPlatform = deps.botPlatform;
      const ticket = parsed.data.ticket;
      const channel = actor.kind === "desktop_owner" ? "desktop" : "mobile";
      const denyReason = parsed.data.reason;
      // Counts only when the device's biometric-bound key signed a fresh server-issued challenge
      // for this ticket. A client-sent boolean never authorizes anything.
      const biometricAttested =
        channel === "mobile" &&
        parsed.data.biometricChallengeId !== undefined &&
        parsed.data.biometricSignature !== undefined &&
        biometricSignatureValid(
          actor.id,
          parsed.data.biometricChallengeId,
          ticketSubject(ticket.ticketId),
          parsed.data.biometricSignature,
        );
      let reworkInstructionRecorded = false;
      let genUiDeliveredRunId: string | null = null;
      let reworkRunId: string | null = null;
      let signoffCompletedRunId: string | null = null;
      const approvalBefore = botPlatform.ticketStore.getApproval(ticket.approvalId);

      const executeTicketDispatch = () => {
        const consumed = botPlatform.ticketStore.consumeTicket(ticket, {
          channel,
          deviceBinding: actor.id,
          paired: true,
          biometricVerified: biometricAttested,
        });
        if (!consumed.ok) {
          return {
            consumed,
            domainEffect: null as string | null,
            resolvedRunId: null as string | null,
            resolvedPolicyEpoch: null as number | null,
            mediaApprovedRun: null as { readonly botId: string; readonly runId: string } | null,
            delegationApprovedRun: null as {
              readonly botId: string;
              readonly runId: string;
              readonly stepId: string;
              readonly approvalId: string;
            } | null,
          };
        }
        const approvalId = consumed.approvalId ?? ticket.approvalId;
        const cardId = consumed.cardId ?? ticket.cardId;
        const botId = consumed.botId ?? ticket.botId;
        const nowMs = Date.now();
        let domainEffect = "none";
        let resolvedRunId: string | null = null;
        let resolvedPolicyEpoch: number | null = null;
        let mediaApprovedRun: { readonly botId: string; readonly runId: string } | null = null;
        let delegationApprovedRun: {
          readonly botId: string;
          readonly runId: string;
          readonly stepId: string;
          readonly approvalId: string;
        } | null = null;
        if (deps.db) {
          const db = deps.db;
          const isEstopTicket =
            approvalBefore?.riskClass === "estop_engage" || cardId.startsWith("estop:");
          if (isEstopTicket) {
            engageBotPlatformEstop({ db, botPlatform, nowMs });
            domainEffect = "estop_engaged";
          } else if (consumed.action === "approve" || consumed.action === "signoff") {
            if (hasTable(db, "bot_approvals")) {
              const approvalRow = db
                .prepare(
                  `SELECT approval_id, bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, reversible, tainted
                     FROM bot_approvals
                    WHERE approval_id = ?`,
                )
                .get(approvalId) as
                | {
                    readonly approval_id: string;
                    readonly bot_id: string;
                    readonly run_id: string;
                    readonly action_id: string;
                    readonly action_class: string;
                    readonly payload_sha256: string;
                    readonly policy_epoch: number;
                    readonly reversible: number;
                    readonly tainted: number;
                  }
                | undefined;
              if (approvalRow) {
                resolvedRunId = approvalRow.run_id;
                resolvedPolicyEpoch = approvalRow.policy_epoch;
                if (
                  approvalRow.bot_id !== botId ||
                  approvalRow.payload_sha256 !== ticket.payloadSha256 ||
                  approvalRow.policy_epoch !== ticket.policyEpoch ||
                  !isTicketRiskCompatibleWithActionClass(
                    approvalBefore?.riskClass,
                    approvalRow.action_class,
                    approvalRow.reversible,
                    approvalRow.tainted,
                  )
                ) {
                  throw new TicketDispatchRollbackError(
                    403,
                    "ticket_approval_mismatch",
                    "ActionTicket binding does not match target bot_approvals record",
                  );
                }
                let approvedRecord: ReturnType<typeof approveRequestRecord>;
                try {
                  approvedRecord = approveRequestRecord(db, approvalId, {
                    approvedBy: actor.id,
                    channel,
                    paired: true,
                    biometricVerified: biometricAttested,
                    nowMs,
                  });
                } catch (err) {
                  if (err instanceof BotStoreError) {
                    const status =
                      err.code === "channel_requires_biometric" ||
                      err.code === "channel_not_authorized_for_class" ||
                      err.code === "unpaired_guest_sender" ||
                      err.code === "E_CHANNEL_FORBIDDEN" ||
                      err.code === "E_BIOMETRIC_REQUIRED"
                        ? 403
                        : 409;
                    throw new TicketDispatchRollbackError(status, err.code, err.message);
                  }
                  throw err;
                }
                if (!approvedRecord) {
                  throw new TicketDispatchRollbackError(
                    409,
                    "approval_not_approvable",
                    "Approval could not be approved due to bot state, epoch, expiration, or estop",
                  );
                }
                domainEffect = "approval_approved";
                if (
                  approvalRow.action_class === "deliverable_signoff" &&
                  hasTable(db, "bot_deliverables") &&
                  hasTable(db, "bot_runs")
                ) {
                  const targetDeliverable = db
                    .prepare(
                      `SELECT deliverable_id
                         FROM bot_deliverables
                        WHERE run_id = ?
                          AND bot_id = ?
                          AND receipt_state = 'VALIDATED'
                          AND signoff_required = 1
                          AND (deliverable_id = ? OR artifact_sha256 = ?)
                        ORDER BY CASE WHEN deliverable_id = ? THEN 0 ELSE 1 END, deliverable_id ASC
                        LIMIT 1`,
                    )
                    .get(
                      approvalRow.run_id,
                      botId,
                      approvalRow.action_id,
                      approvalRow.payload_sha256,
                      approvalRow.action_id,
                    ) as { readonly deliverable_id: string } | undefined;
                  if (targetDeliverable) {
                    try {
                      const signoffRuntime = createBotRunRuntime(
                        db,
                        botPlatform.ports.vault,
                        () => nowMs,
                      );
                      signoffRuntime.signOffDeliverable(
                        targetDeliverable.deliverable_id,
                        approvalId,
                      );
                      const sealed = signoffRuntime.sealDeliverable(
                        targetDeliverable.deliverable_id,
                      );
                      const runRecord = signoffRuntime.getRun(approvalRow.run_id);
                      if (runRecord?.state === "AWAITING_SIGNOFF") {
                        const allRequiredSealed = signoffRuntime
                          .listDeliverables(runRecord.runId)
                          .filter((item) => item.required)
                          .every((item) => item.receiptState === "SEALED");
                        if (allRequiredSealed) {
                          signoffRuntime.transitionRun(runRecord.runId, "DONE", {
                            reasonCode: "deliverable_signed_off",
                            metadata: {
                              deliverableId: sealed.deliverableId,
                              approvalId,
                              sealedSha256: sealed.sealedSha256,
                            },
                          });
                          signoffRuntime.appendEvent(runRecord.runId, "run.outcome", {
                            state: "DONE",
                            deliverableId: sealed.deliverableId,
                            sealedSha256: sealed.sealedSha256,
                            summary: `Deliverable ${sealed.deliverableId} signed off and sealed`,
                          });
                          signoffCompletedRunId = runRecord.runId;
                        }
                      }
                    } catch (err) {
                      const message =
                        err instanceof Error ? err.message : "Deliverable signoff failed";
                      throw new TicketDispatchRollbackError(
                        409,
                        "deliverable_signoff_failed",
                        message,
                      );
                    }
                  }
                }
                const genUi = consumeGenUiSubmission(db, { approvalId, nowMs });
                if (genUi.delivered) genUiDeliveredRunId = genUi.runId;
                else if (genUi.reason !== "not_a_genui_approval") {
                  console.error("genui submission not delivered", genUi.reason);
                }
                if (approvalRow.action_id.startsWith("media:") && hasTable(db, "bot_runs")) {
                  const waitingRunRow = db
                    .prepare("SELECT state FROM bot_runs WHERE run_id = ? LIMIT 1")
                    .get(approvalRow.run_id) as { readonly state?: string } | undefined;
                  if (waitingRunRow?.state === "WAITING_APPROVAL") {
                    mediaApprovedRun = {
                      botId: approvalRow.bot_id,
                      runId: approvalRow.run_id,
                    };
                  }
                }
                if (approvalRow.action_class === "af_delegate" && hasTable(db, "bot_runs")) {
                  const waitingRunRow = db
                    .prepare("SELECT state FROM bot_runs WHERE run_id = ? LIMIT 1")
                    .get(approvalRow.run_id) as { readonly state?: string } | undefined;
                  if (waitingRunRow?.state === "WAITING_APPROVAL") {
                    delegationApprovedRun = {
                      botId: approvalRow.bot_id,
                      runId: approvalRow.run_id,
                      stepId: approvalRow.action_id,
                      approvalId,
                    };
                  }
                }
              } else {
                domainEffect = "approval_unchanged";
              }
            }
          } else if (consumed.action === "deny" || consumed.action === "skip") {
            if (hasTable(db, "bot_approvals")) {
              const priorRow = db
                .prepare("SELECT run_id, policy_epoch FROM bot_approvals WHERE approval_id = ?")
                .get(approvalId) as
                | { readonly run_id: string; readonly policy_epoch: number }
                | undefined;
              resolvedRunId = priorRow?.run_id ?? null;
              resolvedPolicyEpoch = priorRow?.policy_epoch ?? null;
              const upd = db
                .prepare(
                  `UPDATE bot_approvals
                      SET status = 'denied', approved_by = ?, channel = ?
                    WHERE approval_id = ? AND bot_id = ? AND status = 'pending'`,
                )
                .run(actor.id, channel, approvalId, botId);
              if (Number(upd.changes) === 1 && hasTable(db, "outbound_send_approvals")) {
                new ConnectorStore(db, { skipSchemaInit: true }).markSendApprovalStatus(
                  approvalId,
                  "rejected",
                );
              }
              domainEffect = Number(upd.changes) === 1 ? "approval_denied" : "approval_unchanged";
              if (
                domainEffect === "approval_denied" &&
                consumed.action === "deny" &&
                denyReason !== undefined &&
                priorRow
              ) {
                reworkRunId = priorRow.run_id;
                reworkInstructionRecorded = recordReworkInstruction(db, {
                  runId: priorRow.run_id,
                  botId,
                  approvalId,
                  reason: denyReason,
                  by: actor.id,
                  channel,
                  nowMs,
                });
              }
            }
          } else if (consumed.action === "pause_routine" || consumed.action === "run_less_often") {
            let pausedCount = 0;
            const resolvedRoutineId = resolveBotRoutineId(db, botId, cardId);
            const abortedIds = new Set<string>();
            if (resolvedRoutineId) {
              abortedIds.add(resolvedRoutineId);
            }
            if (hasTable(db, "trigger_routine_state")) {
              const hasBotIdCol = hasTableColumn(db, "trigger_routine_state", "bot_id");
              const targetRoutineId = resolvedRoutineId ?? cardId;
              const upd = hasBotIdCol
                ? db
                    .prepare(
                      hasTable(db, "bot_watch_cursors")
                        ? `UPDATE trigger_routine_state
                              SET state = 'paused'
                            WHERE routine_id = ?
                              AND (bot_id = ? OR (bot_id IS NULL AND NOT EXISTS (
                                SELECT 1 FROM bot_watch_cursors
                                 WHERE routine_id = trigger_routine_state.routine_id AND bot_id != ?
                              )))`
                        : "UPDATE trigger_routine_state SET state = 'paused' WHERE routine_id = ? AND (bot_id = ? OR bot_id IS NULL)",
                    )
                    .run(
                      ...(hasTable(db, "bot_watch_cursors")
                        ? [targetRoutineId, botId, botId]
                        : [targetRoutineId, botId]),
                    )
                : db
                    .prepare(
                      hasTable(db, "bot_watch_cursors")
                        ? `UPDATE trigger_routine_state
                              SET state = 'paused'
                            WHERE routine_id = ?
                              AND NOT EXISTS (
                                SELECT 1 FROM bot_watch_cursors
                                 WHERE routine_id = trigger_routine_state.routine_id AND bot_id != ?
                              )`
                        : "UPDATE trigger_routine_state SET state = 'paused' WHERE routine_id = ?",
                    )
                    .run(
                      ...(hasTable(db, "bot_watch_cursors")
                        ? [targetRoutineId, botId]
                        : [targetRoutineId]),
                    );
              pausedCount += Number(upd.changes);
              if (Number(upd.changes) > 0) abortedIds.add(targetRoutineId);
            }
            if (hasTable(db, "bot_watch_cursors")) {
              const cursorTargets = db
                .prepare(
                  `SELECT routine_id FROM bot_watch_cursors
                    WHERE bot_id = ? AND (routine_id = ? OR watch_id = ? OR needs_you_card_id = ?)`,
                )
                .all(botId, resolvedRoutineId ?? cardId, cardId, cardId) as Array<{
                readonly routine_id: string;
              }>;
              for (const row of cursorTargets) {
                abortedIds.add(row.routine_id);
              }
              const specific = db
                .prepare(
                  `UPDATE bot_watch_cursors
                      SET watch_disabled = 1, updated_at = ?
                    WHERE bot_id = ? AND (routine_id = ? OR watch_id = ? OR needs_you_card_id = ?)`,
                )
                .run(nowMs, botId, resolvedRoutineId ?? cardId, cardId, cardId);
              pausedCount += Number(specific.changes);
            }
            if (pausedCount === 0) {
              throw new TicketDispatchRollbackError(
                404,
                "routine_not_found",
                "Target routine or watch not found for pause ticket",
              );
            }
            for (const rid of abortedIds) {
              deps.botPlatform?.subscriptions.abortRoutine(rid, "ticket_pause_routine");
            }
            domainEffect = "routine_paused";
          }
        }
        return {
          consumed,
          domainEffect,
          resolvedRunId,
          resolvedPolicyEpoch,
          mediaApprovedRun,
          delegationApprovedRun,
        };
      };

      let dispatchOutcome: ReturnType<typeof executeTicketDispatch>;
      try {
        dispatchOutcome = deps.db
          ? runInSavepointTx(deps.db, executeTicketDispatch)
          : executeTicketDispatch();
      } catch (err) {
        if (err instanceof TicketDispatchRollbackError) {
          return c.json({ error: { code: err.code, message: err.message } }, err.status);
        }
        throw err;
      }
      const {
        consumed,
        domainEffect,
        resolvedRunId,
        resolvedPolicyEpoch,
        mediaApprovedRun,
        delegationApprovedRun,
      } = dispatchOutcome;
      if (domainEffect === "estop_engaged") {
        await (deps.runDriver
          ? deps.runDriver.handleEstop()
          : botPlatform.mcpTasksRuntime.handleEstop());
        void botPlatform.credentialBroker.isEstopped;
      }

      if (!consumed.ok) {
        const status =
          consumed.code === "channel_tier_denied" ||
          consumed.code === "biometric_required" ||
          consumed.code === "invalid_mac" ||
          consumed.code === "channel_mismatch" ||
          consumed.code === "device_binding_mismatch"
            ? 403
            : 409;
        return c.json({ error: { code: consumed.code, message: consumed.message } }, status);
      }
      const targetBotId = consumed.botId ?? ticket.botId;
      const targetApprovalId = consumed.approvalId ?? ticket.approvalId;
      const targetCardId = consumed.cardId ?? ticket.cardId;
      const targetRunId = resolvedRunId ?? targetCardId;
      const targetEpoch = resolvedPolicyEpoch ?? ticket.policyEpoch;
      if (domainEffect === "estop_engaged") {
        await deps.runDriver?.handleEstop();
        await deps.botBrowserManager?.killAll("E_ESTOP");
        deps.broadcaster?.emitEstopChanged({
          active: true,
          estopEpoch: deps.db ? readEstopEpoch(deps.db) : 1,
          channel,
          reason: "action_ticket_estop",
        });
      } else if (domainEffect === "routine_paused") {
        deps.broadcaster?.emitApprovalResolved({
          approvalId: targetApprovalId,
          botId: targetBotId,
          runId: targetRunId,
          status: "consumed",
          channel,
          resolvedBy: actor.id,
          policyEpoch: targetEpoch,
        });
        deps.broadcaster?.emitBotStatusChanged({
          botId: targetBotId,
          previousState: "enabled",
          state: "paused",
          reason: consumed.action,
        });
      } else {
        const resolvedStatus =
          consumed.action === "deny" || consumed.action === "skip" ? "denied" : "approved";
        deps.broadcaster?.emitApprovalResolved({
          approvalId: targetApprovalId,
          botId: targetBotId,
          runId: targetRunId,
          status: resolvedStatus,
          channel,
          resolvedBy: actor.id,
          policyEpoch: targetEpoch,
        });
        if (
          (consumed.action === "signoff" || signoffCompletedRunId !== null) &&
          domainEffect === "approval_approved" &&
          deps.db &&
          hasTable(deps.db, "bot_deliverables")
        ) {
          const sealedRow = deps.db
            .prepare(
              `SELECT deliverable_id, run_id, step_id, type, artifact_sha256, sealed_sha256, sealed_at
                 FROM bot_deliverables
                WHERE bot_id = ?
                  AND (signoff_approval_id = ? OR run_id = ?)
                  AND receipt_state = 'SEALED'
                  AND sealed_sha256 IS NOT NULL
                  AND sealed_at IS NOT NULL
                ORDER BY sealed_at DESC
                LIMIT 1`,
            )
            .get(targetBotId, targetApprovalId, targetRunId) as
            | {
                readonly deliverable_id: string;
                readonly run_id: string;
                readonly step_id: string | null;
                readonly type: string;
                readonly artifact_sha256: string;
                readonly sealed_sha256: string;
                readonly sealed_at: number;
              }
            | undefined;
          if (sealedRow) {
            const parsedType = P45DeliverableTypeSchema.safeParse(sealedRow.type);
            if (parsedType.success) {
              deps.broadcaster?.emitDeliverableSealed({
                deliverableId: sealedRow.deliverable_id,
                botId: targetBotId,
                runId: sealedRow.run_id,
                stepId: sealedRow.step_id,
                type: parsedType.data,
                artifactSha256: sealedRow.artifact_sha256,
                sealedSha256: sealedRow.sealed_sha256,
                sealedAt: new Date(Number(sealedRow.sealed_at)).toISOString(),
              });
            }
          }
          if (signoffCompletedRunId !== null) {
            deps.broadcaster?.emitBotStatusChanged({
              botId: targetBotId,
              runId: signoffCompletedRunId,
              previousState: "AWAITING_SIGNOFF",
              state: "DONE",
              reason: "deliverable_signed_off",
            });
          }
        }
      }
      if (
        domainEffect === "approval_approved" &&
        deps.db &&
        mediaApprovedRun === null &&
        delegationApprovedRun === null &&
        getBotPendingActionByApprovalId(deps.db, targetApprovalId) !== null
      ) {
        const pendingActionRes = await consumeAndExecutePendingAction({
          db: deps.db,
          approvalId: targetApprovalId,
          actorId: actor.id,
          channel,
          expectedBotId: targetBotId,
          paired: true,
          biometricVerified: biometricAttested,
          projectCatalog: deps.projectCatalog,
          actionExecutor: deps.actionExecutor,
          broadcaster: deps.broadcaster,
          vault: deps.botPlatform?.ports.vault,
        });
        if (!pendingActionRes.ok && pendingActionRes.code === "reserved_tool_not_parkable") {
          return c.json(
            { error: { code: pendingActionRes.code, message: pendingActionRes.message } },
            pendingActionRes.status,
          );
        }
      }
      if (mediaApprovedRun !== null && deps.db) {
        const host = resolveBotExecRunner(deps.db, mediaApprovedRun.botId, deps);
        const modelExecutor = host.ok
          ? (deps.ownerInputExecutor ?? buildCompositeModelExecutor(deps.db, host.runner))
          : deps.ownerInputExecutor;
        const instructionsMd = resolveSavedBotInstructionsMd(deps.db, mediaApprovedRun.botId);
        const mediaOptions = buildMediaExecutionOptions();
        try {
          await executeBotRunLive({
            db: deps.db,
            botId: mediaApprovedRun.botId,
            resumeRunId: mediaApprovedRun.runId,
            prompt: "",
            actorId: actor.id,
            vault: deps.botPlatform?.ports.vault,
            broadcaster: deps.broadcaster,
            ...(modelExecutor ? { modelExecutor } : {}),
            ...(mediaOptions ? { media: mediaOptions } : {}),
            ...(instructionsMd !== undefined ? { instructionsMd } : {}),
          });
        } catch (err) {
          console.error("media-approval resume failed", err instanceof Error ? err.name : "error");
        }
      }
      if (delegationApprovedRun !== null) {
        if (!deps.botPlatform?.delegationManager) {
          return c.json(
            {
              error: {
                code: "af_bridge_unavailable",
                message: "AF delegation bridge unavailable",
              },
            },
            503,
          );
        }
        if (!deps.db || !hasTable(deps.db, "desk_flags")) {
          return c.json(
            {
              error: {
                code: "delegation_payload_missing",
                message: "Coding delegation payload storage unavailable for approved run",
              },
            },
            409,
          );
        }
        const flagKey = `coding_delegation_req:${delegationApprovedRun.runId}`;
        const savedRow = deps.db
          .prepare("SELECT value FROM desk_flags WHERE key = ?")
          .get(flagKey) as { readonly value?: string } | undefined;
        if (!savedRow?.value) {
          return c.json(
            {
              error: {
                code: "delegation_payload_missing",
                message: "Coding delegation payload not found for approved run",
              },
            },
            409,
          );
        }
        try {
          const saved = JSON.parse(savedRow.value) as {
            readonly prompt?: string;
            readonly repoId: string;
            readonly task: string;
            readonly acceptance?: string;
            readonly composition?: string;
            readonly workerProvider?: "claude" | "codex";
            readonly workerModel?: string;
            readonly workerEffort?: string;
            readonly managed?: boolean;
          };
          const liveAllowedRepoIds = resolveBotAllowedDelegationRepoIds(
            deps.db,
            delegationApprovedRun.botId,
          );
          const resumeResult = await executeBotRunLive({
            db: deps.db,
            botId: delegationApprovedRun.botId,
            prompt: saved.prompt ?? saved.task,
            actorId: actor.id,
            vault: deps.botPlatform.ports.vault,
            broadcaster: deps.broadcaster,
            codingDelegation: {
              manager: deps.botPlatform.delegationManager,
              repoId: saved.repoId,
              allowedRepoIds: liveAllowedRepoIds,
              task: saved.task,
              acceptance: saved.acceptance ?? "",
              runId: delegationApprovedRun.runId,
              stepId: delegationApprovedRun.stepId,
              ownerApprovalId: delegationApprovedRun.approvalId,
              ...(saved.composition !== undefined ? { composition: saved.composition } : {}),
              ...(saved.workerProvider !== undefined
                ? { workerProvider: saved.workerProvider }
                : {}),
              ...(saved.workerModel !== undefined ? { workerModel: saved.workerModel } : {}),
              ...(saved.workerEffort !== undefined ? { workerEffort: saved.workerEffort } : {}),
              ...(saved.managed !== undefined ? { managed: saved.managed } : {}),
            },
          });
          if (!resumeResult.ok) {
            return c.json(
              { error: { code: resumeResult.code, message: resumeResult.message } },
              resumeResult.status,
            );
          }
          if (
            resumeResult.run.state !== "WAITING_DELEGATION" &&
            resumeResult.run.state !== "DONE"
          ) {
            return c.json(
              {
                error: {
                  code: "coding_delegation_not_submitted",
                  message: `Coding delegation did not enter WAITING_DELEGATION (state=${resumeResult.run.state})`,
                },
              },
              409,
            );
          }
          deps.db.prepare("DELETE FROM desk_flags WHERE key = ?").run(flagKey);
        } catch (err) {
          console.error(
            "coding-delegation-approval resume failed",
            err instanceof Error ? err.name : "error",
          );
          return c.json(
            {
              error: {
                code: "coding_delegation_resume_failed",
                message:
                  err instanceof Error ? err.message : "Coding delegation approval resume failed",
              },
            },
            502,
          );
        }
      }
      const answeredRunId = genUiDeliveredRunId ?? (reworkInstructionRecorded ? reworkRunId : null);
      if (answeredRunId !== null) {
        resumeRunWithOwnerInputInBackground(
          consumed.botId ?? parsed.data.ticket.botId,
          answeredRunId,
          actor.id,
        );
      }
      return c.json({
        dispatched: true as const,
        kind: "ticket" as const,
        ticketId: parsed.data.ticket.ticketId,
        cardId: consumed.cardId,
        approvalId: consumed.approvalId,
        action: consumed.action,
        domainEffect,
        ...(reworkInstructionRecorded ? { reworkInstructionRecorded: true as const } : {}),
        ...(genUiDeliveredRunId !== null ? { genUiSubmissionDelivered: true as const } : {}),
      });
    })
    .post("/delegations/:delegationId/verify", async (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.botPlatform?.delegationManager) {
        return c.json(
          { error: { code: "af_bridge_unavailable", message: "AF delegation bridge unavailable" } },
          503,
        );
      }
      const delegationId = c.req.param("delegationId");
      try {
        const result = await deps.botPlatform.delegationManager.verifyCompletion(delegationId);
        if (deps.db && result.status !== "RUNNING") {
          const botStore = new BotStore(deps.db, { skipSchemaInit: true });
          const bot = botStore.getBot(result.delegation.botId);
          if (bot) {
            finalizeCodingDelegationOutcome({
              db: deps.db,
              bot,
              runId: result.delegation.runId,
              stepId: result.delegation.stepId,
              prompt: `Coding delegation ${result.delegation.delegationId}`,
              verified: result,
              vault: deps.botPlatform.ports.vault,
              broadcaster: deps.broadcaster,
              now: () => result.delegation.observedAt ?? Date.now(),
            });
          }
        }
        return c.json(result);
      } catch (err) {
        const message = err instanceof Error ? err.message : "Delegation verification failed";
        if (/not found|unknown(?: or unsubmitted)? delegation/i.test(message)) {
          return c.json({ error: { code: "delegation_not_found", message } }, 404);
        }
        throw err;
      }
    })
    .post("/workspace/scan", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.botPlatform) {
        return c.json(
          { error: { code: "platform_unavailable", message: "Bot platform wiring unavailable" } },
          503,
        );
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = WorkspaceScanBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_scan_request",
              message: parsed.error.issues[0]?.message ?? "Invalid workspace scan request",
            },
          },
          400,
        );
      }
      const result = await deps.botPlatform.scanWorkspaceNestedRepos(parsed.data);
      return c.json(result);
    })
    .get("/:botId/browser/screenshots/:artifactId", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      if (!deps.botBrowserManager) {
        return c.json(
          { error: { code: "browser_unavailable", message: "Bot browser manager unavailable" } },
          503,
        );
      }
      const botId = c.req.param("botId");
      const artifactId = c.req.param("artifactId");
      try {
        const png = deps.botBrowserManager.readScreenshotArtifact(botId, artifactId);
        if (!png) {
          return c.json(
            { error: { code: "artifact_not_found", message: "Screenshot artifact not found" } },
            404,
          );
        }
        return new Response(new Uint8Array(png), {
          status: 200,
          headers: {
            "Content-Type": "image/png",
            "Cache-Control": "private, no-store",
            "X-Content-Type-Options": "nosniff",
          },
        });
      } catch (err) {
        return c.json(
          {
            error: {
              code: "invalid_browser_artifact",
              message: err instanceof Error ? err.message : "Invalid screenshot artifact",
            },
          },
          400,
        );
      }
    })
    .post("/:botId/browser/wall/resolve", async (c) => {
      const actor = requireMutatingActor(c);
      if (actor instanceof Response) return actor;
      const botId = c.req.param("botId");
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = z
        .object({
          action: z.enum(["finish", "abort"]),
          runId: z.string().min(1).max(128).optional(),
        })
        .strict()
        .safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_wall_resolution",
              message: parsed.error.issues[0]?.message ?? "Expected action 'finish' or 'abort'",
            },
          },
          400,
        );
      }
      if (deps.db && hasTable(deps.db, "bots")) {
        const existingBot = deps.db
          .prepare("SELECT bot_id FROM bots WHERE bot_id = ?")
          .get(botId) as { bot_id: string } | undefined;
        if (!existingBot) {
          return c.json(
            { error: { code: "bot_not_found", message: `Bot '${botId}' not found` } },
            404,
          );
        }
      }
      await deps.botBrowserManager?.closeBot(botId, `wall_${parsed.data.action}`);
      const nextRunState = parsed.data.action === "finish" ? "DONE" : "CANCELLED";
      let updatedRunId: string | null = null;
      if (deps.db && hasTable(deps.db, "bot_runs")) {
        const targetRun = parsed.data.runId
          ? (deps.db
              .prepare(
                "SELECT run_id, state FROM bot_runs WHERE run_id = ? AND bot_id = ? AND state IN ('WAITING_HUMAN_WALL', 'NEEDS_YOU')",
              )
              .get(parsed.data.runId, botId) as { run_id: string; state: string } | undefined)
          : (deps.db
              .prepare(
                "SELECT run_id, state FROM bot_runs WHERE bot_id = ? AND state IN ('WAITING_HUMAN_WALL', 'NEEDS_YOU') ORDER BY updated_at DESC LIMIT 1",
              )
              .get(botId) as { run_id: string; state: string } | undefined);
        if (targetRun) {
          const nowMs = Date.now();
          deps.db
            .prepare(
              "UPDATE bot_runs SET state = ?, updated_at = ?, finished_at = ? WHERE run_id = ? AND bot_id = ?",
            )
            .run(nextRunState, nowMs, nowMs, targetRun.run_id, botId);
          updatedRunId = targetRun.run_id;
          deps.broadcaster?.emitBotStatusChanged({
            botId,
            runId: targetRun.run_id,
            previousState: targetRun.state,
            state: nextRunState,
            reason: `human_wall_${parsed.data.action}`,
          });
        }
      }
      return c.json({
        ok: true as const,
        botId,
        action: parsed.data.action,
        runId: updatedRunId,
        runState: updatedRunId ? nextRunState : null,
      });
    });
}
