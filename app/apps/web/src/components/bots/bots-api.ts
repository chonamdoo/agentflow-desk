import {
  type Attachment,
  BotResultChecklistResponse,
  type BrowserDecisionModel,
  type MaterialRef,
  type ParsedBotMessagePhase,
  PatchBotResultChecklistItemRequest,
  parseBotMessagePhase,
  RoomDeliveryQuery,
  RoomDeliveryResult,
  RoomDeliveryResume,
  RoomExecutionHold,
  RoomReplyProgress,
  RoomReplyProgressResult,
  type StopReason,
  type VerifiedScopeReceipt,
} from "@codeden/contracts";
import type {
  ActionTicket,
  BotLibraryEntry,
  ImportBundleFile,
  InstallIntentPreview,
  PackInstallPreview,
  RoomActionKind,
  RoomReplyTarget,
  ScenarioPackV1,
} from "@codeden/contracts/bots";
import type {
  BotEffectiveWriteScope,
  CreateImprovementReportRequest,
  CreateImprovementReportResponse,
  GetImprovementReportResponse,
  ImprovementCandidateRisk,
  ImprovementCandidateSummary,
  ImprovementMessageReportRef,
  ImprovementReport,
  ImprovementReportSource,
  ImprovementReportStatus,
  RefutationVerdict,
  RefuteImprovementCandidateRequest,
  RefuteImprovementCandidateResponse,
  SelectImprovementCandidateRequest,
  SelectImprovementCandidateResponse,
} from "@/generated/contracts";
import { serverOrigin } from "@/lib/api";
import { parseRoomOwnerCardsBoundary, RoomOwnerCardWireSchema } from "@/lib/decision-queries";
import { normalizeDaysOfWeek } from "@/lib/schedule-calendar";
import { explainDeviceRefusal, botFetch as fetch } from "@/lib/view-only";
import { answerModelLabel, readBotAnswer } from "./bot-answer";
import { type BotCardItem, type CardTicketDispatch, isStoppedRunCard } from "./bot-cards";
import type { CreateBotFormValues } from "./bot-create-modal";
import type {
  BotRoomSummary,
  BotRosterItem,
  FirstChatProposalItem,
  GuaranteeGradeBadgeInfo,
  LiveComputerFrame,
  RoomOwnerCard,
  WorkspaceLinkItem,
} from "./bot-workspace";
import { readEffectiveWriteScope } from "./bot-write-scope";
import { approveOutboundSend, denyOutboundSend, type OutboundSendResult } from "./outbound-send";
import { type PagePreview, readPagePreview } from "./p45-pages/page-preview";

export type { RoomActionKind, RoomReplyTarget };

export interface BotRoomMessageRow {
  readonly executionHold?: RoomExecutionHold;
  readonly messageId: string;
  readonly roomId: string;
  readonly senderRole: "user" | "owner" | "assistant" | "system" | string;
  readonly senderBotId?: string | null;
  readonly authorRef?: string | null;
  readonly content: string;
  readonly hop?: number | null;
  readonly turnSeq?: number | null;
  readonly seqOrder?: number | null;
  readonly status?: string | null;
  readonly durationMs?: number | null;
  readonly createdAt?: number | null;
}

export interface RoomActionProposalOption {
  readonly optionId: string;
  readonly actionKind: RoomActionKind;
  readonly label: string;
  readonly description?: string;
  readonly params?: Record<string, unknown>;
}

export interface CommitRoomCardPrefill {
  readonly projectId?: string | null;
  readonly projectName?: string | null;
  readonly projectPath?: string | null;
  readonly defaultBranch?: string | null;
  readonly branchName?: string | null;
  readonly task?: string | null;
  readonly botId?: string | null;
  readonly displayName?: string | null;
  readonly prompt?: string | null;
  readonly name?: string | null;
  readonly slug?: string | null;
  readonly summary?: string | null;
  readonly starterPrompt?: string | null;
  readonly sourceRoomId?: string | null;
  readonly sourceCardId?: string | null;
}

export type PostStopBotRoomResult =
  | {
      readonly ok: true;
      readonly room: BotRoomSummary | null;
    }
  | {
      readonly ok: false;
      readonly error: string;
      readonly statusCode?: number;
      readonly code?: string;
    };

export interface CommitRoomCardPayload {
  readonly actionKind?: RoomActionKind | string;
  readonly optionId?: string;
  readonly params?: Record<string, unknown>;
}

export type CommitRoomCardResult =
  | {
      readonly ok: true;
      readonly status: string;
      readonly committedAction: string;
      readonly committedRef: string | null;
      readonly delegated: boolean;
      readonly afRunId: string | null;
      readonly artifactPath: string | null;
      readonly previewPath: string | null;
      readonly message: string | null;
      readonly prefill: CommitRoomCardPrefill | null;
      readonly card: RoomOwnerCard | null;
      readonly room: BotRoomSummary | null;
      readonly alreadySettled?: boolean;
    }
  | {
      readonly ok: false;
      readonly error: string;
      readonly statusCode?: number;
      readonly code?: string;
    };

export interface PostBotRoomMessagePayload {
  readonly clientMessageId: string;
  readonly roomSendScope?: string;
  readonly content: string;
  readonly replyTarget?: RoomReplyTarget;
  readonly sendMode?: "steer" | "stop_and_send" | "queue";
  readonly resume?: boolean;
  readonly turnSeq?: number;
  readonly attachments?: readonly Attachment[];
  readonly materialRef?: MaterialRef;
}

export type PostBotRoomMessageResult =
  | {
      readonly ok: true;
      readonly room: BotRoomSummary | null;
      readonly message: BotRoomMessageRow | null;
      readonly queued?: boolean;
    }
  | {
      readonly ok: false;
      readonly error: string;
      readonly statusCode?: number;
      readonly code?: string;
      readonly launchState?: "unknown" | "reserved";
    };

export interface BotsStatusPayload {
  readonly estop: boolean;
  readonly updatedAt?: number;
  readonly estopEpoch?: number;
  readonly policyEpoch?: number;
  readonly guaranteeGrade?: GuaranteeGradeBadgeInfo;
  readonly runDriverRunning: boolean;
  readonly classBEnabled: boolean;
  readonly arbiterOwner?: string | null;
  readonly takeoverState?: string | null;
  readonly activeBrokerGrants?: number;
  readonly afBridgeReady?: boolean;
}

export type BotWriteMode = "read_only" | "workspace_write";
export type BotSubagentConfigStatus = "missing" | "valid" | "corrupt";

export interface BotApiSummaryRow {
  readonly roomEligible?: boolean;
  readonly botId: string;
  readonly slug: string;
  readonly displayName: string;
  readonly kind: string;
  readonly role: string;
  readonly soulSha256?: string;
  readonly autonomyLevel: number;
  readonly writeMode?: BotWriteMode;
  readonly effectiveWriteScope?: BotEffectiveWriteScope;
  readonly execTier: number;
  readonly bindingId?: string | null;
  readonly bindingGeneration?: number;
  readonly answeredBy?: unknown;
  readonly policyEpoch: number;
  readonly state: string;
  readonly execHostId?: string;
  readonly originTemplateId?: string | null;
  readonly projectId?: string | null;
  readonly avatarSeed?: string | null;
  readonly subagentConfigStatus?: BotSubagentConfigStatus;
}

export interface BotMemoryNoteApiRow {
  readonly noteId: string;
  readonly title: string;
  readonly provenance: string;
  readonly status: string;
  readonly expiresAt?: string | number | null;
}

export type BotMemoryNoteProvenance = "owner" | "verified" | "bot_proposed" | "external";
export type BotMemoryNoteStatus = "active" | "pending" | "quarantined" | "expired" | "unknown";

function normalizeBotMemoryProvenance(provenance: unknown): BotMemoryNoteProvenance {
  const normalized = (typeof provenance === "string" ? provenance : "").trim().toLowerCase();
  if (normalized === "owner") return "owner";
  if (normalized === "verified") return "verified";
  if (normalized === "bot_proposed" || normalized === "proposed") return "bot_proposed";
  return "external";
}

function isBotMemoryNoteExpired(
  expiresAt: string | number | null | undefined,
  nowMs: number,
): boolean {
  if (expiresAt === null || expiresAt === undefined) return false;
  if (typeof expiresAt === "number") {
    return Number.isFinite(expiresAt) && expiresAt <= nowMs;
  }
  const trimmed = expiresAt.trim();
  if (!trimmed) return false;
  const numeric = Number(trimmed);
  if (Number.isFinite(numeric)) {
    return numeric <= nowMs;
  }
  const parsed = Date.parse(trimmed);
  return Number.isFinite(parsed) && parsed <= nowMs;
}

function normalizeBotMemoryStatus(
  status: unknown,
  expiresAt?: string | number | null,
  nowMs: number = Date.now(),
): BotMemoryNoteStatus {
  const normalized = (typeof status === "string" ? status : "").trim().toLowerCase();
  if (normalized === "quarantined" || normalized === "rejected") return "quarantined";
  if (normalized === "pending" || normalized === "proposed") return "pending";
  if (normalized === "expired") return "expired";
  if (normalized === "active") {
    return isBotMemoryNoteExpired(expiresAt, nowMs) ? "expired" : "active";
  }
  return "unknown";
}

function normalizeBotMemoryNote(note: BotMemoryNoteApiRow): {
  readonly noteId: string;
  readonly title: string;
  readonly provenance: BotMemoryNoteProvenance;
  readonly status: BotMemoryNoteStatus;
  readonly expiresAt?: string | number | null;
} {
  return {
    noteId: note.noteId,
    title: note.title,
    provenance: normalizeBotMemoryProvenance(note.provenance),
    status: normalizeBotMemoryStatus(note.status, note.expiresAt),
    ...(note.expiresAt !== undefined ? { expiresAt: note.expiresAt } : {}),
  };
}

function mapApiRoutineToEditorItem(r: BotApiRoutineRow) {
  return {
    routineId: r.routineId,
    name: r.title?.trim() || r.routineId,
    triggerKind: r.triggerKind ?? "cron",
    paused: r.paused === true || r.watchDisabled === true || r.state === "paused",
    ...(r.promptMd ? { promptMd: r.promptMd } : {}),
    ...(r.scheduleMode
      ? {
          scheduleMode:
            String(r.scheduleMode) === "weekdays" ? ("weekly" as const) : r.scheduleMode,
        }
      : {}),
    ...(r.timezone ? { timezone: r.timezone } : {}),
    ...(r.timezoneRule ? { timezoneRule: r.timezoneRule } : {}),
    ...(r.timeOfDay ? { timeOfDay: r.timeOfDay } : {}),
    ...(Array.isArray(r.daysOfWeek) ? { daysOfWeek: normalizeDaysOfWeek(r.daysOfWeek) } : {}),
    ...(typeof r.dayOfMonth === "number" ? { dayOfMonth: r.dayOfMonth } : {}),
    ...(typeof r.intervalMinutes === "number" ? { intervalMinutes: r.intervalMinutes } : {}),
    ...(typeof r.intervalHours === "number" ? { intervalHours: r.intervalHours } : {}),
    ...(r.missedPolicy ? { missedPolicy: r.missedPolicy } : {}),
    ...(typeof r.maxCatchUp === "number" ? { maxCatchUp: r.maxCatchUp } : {}),
    ...(r.overlapPolicy ? { overlapPolicy: r.overlapPolicy } : {}),
    ...(r.quietHours !== undefined ? { quietHours: r.quietHours } : {}),
    ...(typeof r.critical === "boolean" ? { critical: r.critical } : {}),
    ...(Array.isArray(r.skillIds) ? { skillIds: r.skillIds } : {}),
    ...(r.workflowId !== undefined ? { workflowId: r.workflowId } : {}),
    ...(r.nextRunAtMs !== undefined ? { nextRunAtMs: r.nextRunAtMs } : {}),
    ...(r.cron !== undefined ? { cron: r.cron } : {}),
  };
}

export async function fetchBotRoutines(
  botId: string,
  signal?: AbortSignal,
): Promise<ReturnType<typeof mapApiRoutineToEditorItem>[]> {
  const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/routines`, {
    credentials: "include",
    signal,
  });
  if (!res.ok) {
    throw new Error(await readApiErrorMessage(res, "예약 목록을 불러오지 못했어요"));
  }
  const payload = (await res.json().catch(() => null)) as {
    routines?: BotApiRoutineRow[];
  } | null;
  if (!Array.isArray(payload?.routines)) {
    throw new Error("예약 목록 응답 형식이 올바르지 않습니다.");
  }
  return payload.routines.map(mapApiRoutineToEditorItem);
}

export interface BotApiRoutineRow {
  readonly routineId: string;
  readonly triggerKind?: string;
  readonly state: string;
  readonly paused?: boolean;
  readonly watchDisabled?: boolean;
  readonly title?: string | null;
  readonly promptMd?: string | null;
  readonly cron?: string | null;
  readonly scheduleMode?:
    | "daily"
    | "weekly"
    | "interval"
    | "monthly"
    | "custom"
    | "off"
    | "first_chat"
    | null;
  readonly timezone?: string | null;
  readonly timezoneRule?: "legacy" | "local" | null;
  readonly timeOfDay?: string | null;
  readonly daysOfWeek?: readonly (string | number)[] | null;
  readonly dayOfMonth?: number | null;
  readonly intervalMinutes?: number | null;
  readonly intervalHours?: number | null;
  readonly missedPolicy?: "skip" | "run_once_on_wake" | "catch_up" | null;
  readonly maxCatchUp?: number | null;
  readonly overlapPolicy?: "skip" | "queue" | "run_anyway" | null;
  readonly quietHours?: {
    readonly start: string;
    readonly end: string;
    readonly timezone?: string;
  } | null;
  readonly critical?: boolean;
  readonly skillIds?: readonly string[] | null;
  readonly workflowId?: string | null;
  readonly nextRunAtMs?: number | null;
}

export interface BotDetailPayload {
  readonly bot: BotApiSummaryRow;
  readonly providerBinding?: {
    readonly harness?: string;
    readonly model?: string;
  } | null;
  readonly providerPreference?: {
    readonly harness?: string | null;
    readonly model?: string | null;
  } | null;
  readonly instructionsMd?: string | null;
  readonly subagentConfigStatus?: BotSubagentConfigStatus;
  readonly guaranteeGrade?: GuaranteeGradeBadgeInfo | null;
  readonly estopActive?: boolean;
  readonly estopEpoch?: number;
  readonly activeStopReason?: StopReason | null;
  readonly reviewReceipt?: VerifiedScopeReceipt | null;
  readonly firstChatProposal?: FirstChatProposalItem | null;
  readonly currentRunId?: string | null;
  readonly computerState?: "idle" | "bot_control" | "wall_wait" | "human_control";
  readonly ephemeralSessions?: ReadonlyArray<{
    readonly botId: string;
    readonly displayName: string;
  }>;
  readonly memoryNotes?: ReadonlyArray<{
    readonly noteId: string;
    readonly title: string;
    readonly provenance: BotMemoryNoteProvenance;
    readonly status: BotMemoryNoteStatus;
    readonly expiresAt?: string | number | null;
  }>;
  readonly guards?: ReadonlyArray<{
    readonly guard: string;
    readonly mode: string;
  }>;
  readonly capabilities?: ReadonlyArray<{
    readonly capability: string;
    readonly scopeJson?: string;
  }>;
  readonly routines?: ReadonlyArray<BotApiRoutineRow>;
  readonly deliverables?: ReadonlyArray<{
    readonly deliverableId: string;
    readonly type: string;
    readonly receiptState: string;
    readonly vaultRef?: string | null;
  }>;
  readonly vaultCredentialRefs?: ReadonlyArray<{
    readonly refId: string;
    readonly connectorId: string;
  }>;
  readonly usageSummary?: {
    readonly tokens24h?: number | null;
    readonly costUsd24h?: number | null;
    readonly detectorAlert?: string | null;
  };
}

export interface WorktreeSummaryRow {
  readonly worktreeId: string;
  readonly botId: string;
  readonly repoId: string;
  readonly slug: string;
  readonly status: string;
  readonly commitSha: string;
  readonly updatedAt: number;
}

export interface BotRunSummaryRow {
  readonly runId: string;
  readonly botId: string;
  readonly state: string;
  readonly prompt: string;
  readonly summary: string | null;
  readonly createdAt: number;
  readonly updatedAt: number;
}

export interface BotChatToolEventRow {
  readonly tool: string;
  readonly actionClass?: string;
  readonly status: "allowed" | "awaiting_approval" | "denied" | "failed";
  readonly summary?: string;
  readonly approvalId?: string | null;
}

export interface BotChatMessageRow {
  readonly messageId: string;
  readonly conversationId: string;
  readonly botId: string;
  readonly seq: number;
  readonly pageSeq?: string;
  readonly role: "user" | "assistant" | "system" | "tool";
  readonly content: string;
  readonly contentRevision?: number;
  readonly phase?: ParsedBotMessagePhase;
  readonly isFinal?: boolean;
  readonly clientMessageId?: string | null;
  readonly linkedRunId?: string | null;
  readonly linkedApprovalId?: string | null;
  readonly linkedProjectId?: string | null;
  readonly statusCode?: string | null;
  readonly reasonCode?: string | null;
  readonly toolEvents?: readonly BotChatToolEventRow[];
  readonly createdAt: number;
}

export interface BotMessagesPayload {
  readonly conversationId: string | null;
  readonly messages: BotChatMessageRow[];
  readonly hasMore: boolean;
  readonly nextBeforeSeq: string | null;
}

export interface FetchBotMessagesOptions {
  readonly conversationId?: string | null;
  readonly beforeSeq?: string | null;
  readonly limit?: number;
}

export interface BotSendMessageResult {
  readonly ok: true;
  readonly conversationId: string;
  readonly duplicate: boolean;
  readonly userMessage: BotChatMessageRow;
  readonly assistantMessage: BotChatMessageRow;
  readonly statusCode?: string;
  readonly reasonCode?: string | null;
}

export interface BotGenUiBlockRow {
  readonly blockId: string;
  readonly messageId: string;
  readonly activityType: string;
  readonly runId: string | null;
  readonly status: "open" | "submitted";
  readonly createdAt: number;
  readonly updatedAt: number;
  readonly content: Record<string, unknown>;
}

export interface ComputerStreamStatusEvent {
  readonly type: "status";
  readonly botId: string;
  readonly at: number;
  readonly computerState: "idle" | "bot_control" | "wall_wait" | "human_control";
  readonly arbiterOwner: string | null;
  readonly takeoverState: string | null;
  readonly estop: boolean;
  readonly blockedReason?: string;
}

export interface ComputerStreamFrameEvent {
  readonly type: "frame";
  readonly botId: string;
  readonly seq: number;
  readonly capturedAt: number;
  readonly mimeType: string;
  readonly dataBase64: string;
  readonly width: number;
  readonly height: number;
  readonly dpr?: number;
  readonly url?: string | null;
  readonly title?: string | null;
  readonly redacted: boolean;
  readonly maskedBoxCount?: number;
  readonly computerState: "idle" | "bot_control" | "wall_wait" | "human_control";
}

export const SERVER_UNREACHABLE_MESSAGE = "Failed to reach Nara server";

function clampAutonomyLevel(level: number): 0 | 1 | 2 | 3 {
  if (level === 1 || level === 2 || level === 3) return level;
  return 0;
}

export function normalizeBotWriteMode(value: unknown): BotWriteMode {
  return value === "workspace_write" ? "workspace_write" : "read_only";
}

export function normalizeBotComputerState(
  computerState: string | null | undefined,
  takeoverState?: string | null,
): "idle" | "bot_control" | "wall_wait" | "human_control" {
  const primary = typeof computerState === "string" ? computerState.trim() : "";
  const takeover = typeof takeoverState === "string" ? takeoverState.trim() : "";
  if (
    primary === "human_control" ||
    primary === "user_takeover" ||
    takeover === "user_takeover" ||
    takeover === "human_control"
  ) {
    return "human_control";
  }
  if (
    primary === "wall_wait" ||
    primary === "waiting_approval" ||
    takeover === "waiting_approval" ||
    takeover === "wall_wait"
  ) {
    return "wall_wait";
  }
  if (primary === "bot_control" || takeover === "bot_control") {
    return "bot_control";
  }
  return "idle";
}

export function isArchivedBotState(state: string | null | undefined): boolean {
  return typeof state === "string" && state.trim().toLowerCase() === "archived";
}

export function filterActiveApiBots(rows: readonly BotApiSummaryRow[]): BotApiSummaryRow[] {
  return rows.filter((row) => !isArchivedBotState(row.state));
}

export function mapBotStateToStatus(state: string | null | undefined): BotRosterItem["status"] {
  const normalized = typeof state === "string" ? state.trim().toLowerCase() : "";
  if (normalized === "paused" || normalized === "estopped") {
    return "paused";
  }
  return "idle";
}

export async function countBotsTurnedOn(): Promise<number> {
  const res = await fetch(`${serverOrigin}/api/bots`, { credentials: "include" });
  if (!res.ok) throw new Error(await readApiErrorMessage(res, "Failed to load bots"));
  const { bots = [] } = (await res.json()) as { bots?: BotApiSummaryRow[] };
  return filterActiveApiBots(bots).filter((bot) => mapBotStateToStatus(bot.state) !== "paused")
    .length;
}

function mapReceiptStatus(state: string): "sealed" | "pending_signoff" | "failed" {
  const normalized = state.toLowerCase();
  if (normalized === "sealed") return "sealed";
  if (normalized === "invalid" || normalized === "failed") return "failed";
  return "pending_signoff";
}

export function mapApiBotToRosterItem(row: BotApiSummaryRow): BotRosterItem {
  const answer = readBotAnswer(row);
  return {
    botId: row.botId,
    name: row.displayName,
    avatarSeed: row.avatarSeed,
    role: row.role,
    originTemplateId: row.originTemplateId ?? null,
    projectId: row.projectId ?? null,
    isPrimary: row.kind === "primary",
    roomEligible: row.roomEligible,
    status: mapBotStateToStatus(row.state),
    autonomyLevel: clampAutonomyLevel(row.autonomyLevel),
    writeMode: normalizeBotWriteMode(row.writeMode),
    effectiveWriteScope: readEffectiveWriteScope(
      row.effectiveWriteScope,
      normalizeBotWriteMode(row.writeMode),
    ),
    soulSha256: row.soulSha256 ?? "",
    ...(row.subagentConfigStatus !== undefined
      ? { subagentConfigStatus: row.subagentConfigStatus }
      : {}),
    answer,
    modelLabel: answer ? answerModelLabel(answer) : "default",
    harnessLabel: `tier-${row.execTier ?? 0}`,
    currentRunId: null,
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: null, costUsd24h: null },
  };
}

export function mergeBotDetailIntoRosterItem(
  base: BotRosterItem,
  detail: BotDetailPayload,
): BotRosterItem {
  const bot = detail.bot;
  const writeMode =
    bot.writeMode !== undefined
      ? normalizeBotWriteMode(bot.writeMode)
      : (base.writeMode ?? "read_only");
  const answer = readBotAnswer(bot) ?? base.answer;
  return {
    ...base,
    avatarSeed: bot.avatarSeed === undefined ? base.avatarSeed : bot.avatarSeed,
    name: bot.displayName,
    role: bot.role,
    originTemplateId: bot.originTemplateId ?? base.originTemplateId ?? null,
    isPrimary: bot.kind === "primary",
    roomEligible: bot.roomEligible ?? base.roomEligible,
    status: mapBotStateToStatus(bot.state),
    autonomyLevel: clampAutonomyLevel(bot.autonomyLevel),
    writeMode,
    effectiveWriteScope:
      readEffectiveWriteScope(bot.effectiveWriteScope, writeMode) ?? base.effectiveWriteScope,
    soulSha256: bot.soulSha256 ?? base.soulSha256,
    ...(detail.subagentConfigStatus !== undefined ||
    bot.subagentConfigStatus !== undefined ||
    base.subagentConfigStatus !== undefined
      ? {
          subagentConfigStatus:
            detail.subagentConfigStatus ?? bot.subagentConfigStatus ?? base.subagentConfigStatus,
        }
      : {}),
    answer,
    modelLabel: answer
      ? answerModelLabel(answer)
      : (detail.providerBinding?.model ?? detail.providerPreference?.model ?? base.modelLabel),
    harnessLabel:
      detail.providerBinding?.harness ??
      detail.providerPreference?.harness ??
      `tier-${bot.execTier}`,
    ...(detail.guaranteeGrade ? { guaranteeGrade: detail.guaranteeGrade } : {}),
    ...(detail.activeStopReason !== undefined ? { activeStopReason: detail.activeStopReason } : {}),
    ...(detail.reviewReceipt !== undefined ? { reviewReceipt: detail.reviewReceipt } : {}),
    ...(detail.firstChatProposal !== undefined
      ? { firstChatProposal: detail.firstChatProposal }
      : {}),
    ...(detail.instructionsMd !== undefined ? { instructionsMd: detail.instructionsMd } : {}),
    currentRunId: detail.currentRunId ?? null,
    computerState:
      detail.computerState !== undefined
        ? normalizeBotComputerState(detail.computerState)
        : base.computerState,
    ephemeralSessions: (detail.ephemeralSessions ?? []).map((sess) => ({
      sessionId: sess.botId,
      title: sess.displayName,
    })),
    memoryNotes: (detail.memoryNotes ?? []).map((note) => {
      const normalized = normalizeBotMemoryNote(note);
      return {
        noteId: normalized.noteId,
        title: normalized.title,
        provenance: normalized.provenance,
        status: normalized.status,
        ...(normalized.expiresAt !== null && normalized.expiresAt !== undefined
          ? {
              expiresAt:
                typeof normalized.expiresAt === "number"
                  ? new Date(normalized.expiresAt).toISOString()
                  : normalized.expiresAt,
            }
          : {}),
      };
    }),
    guards: (detail.guards ?? []).map((g) => ({
      actionClass: g.guard,
      mode: g.mode,
    })),
    capabilities: (detail.capabilities ?? []).map((c) => ({
      capability: c.capability,
      ...(typeof c.scopeJson === "string" ? { scopeJson: c.scopeJson } : {}),
      granted: true,
    })),
    routines: (detail.routines ?? []).map(mapApiRoutineToEditorItem),
    deliverables: (detail.deliverables ?? []).map((d) => ({
      artifactId: d.deliverableId,
      filename: `${d.type}:${d.deliverableId}`,
      receiptStatus: mapReceiptStatus(d.receiptState),
    })),
    vaultCredentialRefs: (detail.vaultCredentialRefs ?? []).map((v) => ({
      refId: v.refId,
      label: v.connectorId,
      scopeHost: v.connectorId,
    })),
    usageSummary: {
      tokens24h: detail.usageSummary?.tokens24h ?? null,
      costUsd24h: detail.usageSummary?.costUsd24h ?? null,
      ...(detail.usageSummary?.detectorAlert
        ? { detectorAlert: detail.usageSummary.detectorAlert }
        : {}),
    },
  };
}

function buildPackRecipeFiles(pack: ScenarioPackV1): ImportBundleFile[] {
  const recipe = {
    schema: "agentflow.bot-recipe/2",
    name: pack.title,
    role: pack.summary,
    category: pack.category,
    soulTemplate: pack.instructionsMd,
    capabilityRequests: pack.requestedCapabilities,
    connectorRequirements: pack.connectorSlots.map((slot) => ({
      connectorId: slot.slot,
      access: slot.access === "write" ? "write" : "read",
    })),
    routines: pack.routines.map((routine) => ({
      routineId: routine.routineId,
      title: routine.title,
      triggerKind: routine.triggerKind,
      ...(routine.cron ? { cron: routine.cron } : {}),
      ...(routine.timezone ? { timezone: routine.timezone } : {}),
      promptMd: routine.promptMd,
      paused: true,
    })),
    deliverableSpecs: pack.deliverables.map((d) => ({
      deliverableId: d.deliverableId,
      type: d.type,
      required: d.required,
      signoffRequired: d.signoffRequired,
    })),
  };
  return [
    {
      relPath: `${pack.packId}.recipe.json`,
      contentUtf8: JSON.stringify(recipe),
    },
  ];
}

export function toPackInstallPreview(
  raw: InstallIntentPreview,
  fallbackName: string,
): PackInstallPreview {
  const findings = Array.isArray(raw.findings) ? raw.findings : [];
  const blockers = findings
    .filter((f) => f.severity === "blocker")
    .map((f) => `${f.code}: ${f.locator}`);
  const warnings = findings
    .filter((f) => f.severity !== "blocker")
    .map((f) => `${f.code}: ${f.locator}`);
  return {
    intentId: raw.intentId,
    packName: raw.pack?.title ?? fallbackName,
    sourceFormat: raw.format,
    bundleSha256: raw.bundleSha256,
    previewSha256: raw.previewSha256,
    targetAutonomyLevel: 0,
    routinesPaused: true,
    scriptsInert: true,
    enabledCapabilities: [],
    skillsCount: Array.isArray(raw.pack?.skills) ? raw.pack.skills.length : 0,
    blockers,
    lossReport: {
      droppedFields: raw.lossReport?.droppedKeys ?? [],
      droppedMultiAgentTopology: raw.lossReport?.droppedMultiAgentTopology ?? false,
      warnings,
    },
  };
}

export async function readApiErrorMessage(res: Response, fallback: string): Promise<string> {
  const err = (await res.json().catch(() => null)) as {
    error?: { message?: string; code?: string } | string;
  } | null;
  if (typeof err?.error === "string" && err.error.trim()) {
    return err.error;
  }
  if (err?.error && typeof err.error === "object") {
    const refusal = explainDeviceRefusal(res, err.error.code, err.error.message);
    if (refusal) return refusal;
    if (err.error.message) return err.error.message;
    if (err.error.code) return err.error.code;
  }
  return `${fallback} (${res.status})`;
}

async function fetchJsonOptional<T>(
  path: string,
  signal?: AbortSignal,
  cache?: RequestCache,
): Promise<T | null> {
  try {
    const res = await fetch(`${serverOrigin}${path}`, {
      credentials: "include",
      signal,
      ...(cache ? { cache } : {}),
    });
    if (!res.ok) return null;
    return (await res.json()) as T;
  } catch {
    return null;
  }
}

export async function fetchBotsListResult(
  signal?: AbortSignal,
): Promise<{ readonly bots: BotApiSummaryRow[] | null; readonly error: string | null }> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots`, {
      credentials: "include",
      signal,
    });
    if (!res.ok) {
      return {
        bots: null,
        error: await readApiErrorMessage(res, "봇 목록을 불러오지 못했어요"),
      };
    }
    const payload = (await res.json().catch(() => null)) as { bots?: BotApiSummaryRow[] } | null;
    return {
      bots: Array.isArray(payload?.bots) ? filterActiveApiBots(payload.bots) : null,
      error: null,
    };
  } catch (err) {
    if (signal?.aborted || (err instanceof DOMException && err.name === "AbortError")) {
      return { bots: null, error: null };
    }
    return { bots: null, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export interface BotsInitialHydration {
  readonly status: BotsStatusPayload | null;
  readonly bots: BotApiSummaryRow[] | null;
  readonly botsError: string | null;
  readonly needsYouCards: BotCardItem[] | null;
  readonly packs: ScenarioPackV1[] | null;
  readonly rooms: BotRoomSummary[] | null;
  readonly studios: WorkspaceLinkItem[] | null;
  readonly afProjects: WorkspaceLinkItem[] | null;
  readonly library: BotLibraryEntry[] | null;
}

function pathBasename(rawPath?: string): string {
  if (!rawPath) return "";
  const parts = rawPath.split(/[/\\]+/).filter((seg) => seg.length > 0);
  return parts[parts.length - 1] ?? "";
}

export async function fetchBotsInitialHydration(
  signal?: AbortSignal,
): Promise<BotsInitialHydration> {
  const [
    statusRaw,
    botsResult,
    approvalsRaw,
    packsRaw,
    roomsRaw,
    studiosRaw,
    afStateRaw,
    libraryRaw,
  ] = await Promise.all([
    fetchJsonOptional<BotsStatusPayload>("/api/bots/status", signal),
    fetchBotsListResult(signal),
    fetchJsonOptional<{ cards?: BotCardItem[] }>("/api/bots/approvals", signal),
    fetchJsonOptional<{ packs?: ScenarioPackV1[] }>("/api/bots/packs", signal),
    fetchJsonOptional<{
      rooms?: BotRoomSummary[];
    }>("/api/bots/rooms", signal),
    fetchJsonOptional<{
      studios?: Array<{
        id: string;
        name: string;
        category?: string;
        updatedAt?: string;
      }>;
    }>("/api/studios", signal),
    fetchJsonOptional<{
      projects?: Array<{
        id: string;
        path?: string;
        name?: string;
        updatedAt?: string;
      }>;
    }>("/api/af/state", signal),
    fetchJsonOptional<{ entries?: BotLibraryEntry[] }>("/api/bots/library", signal),
  ]);

  const studios: WorkspaceLinkItem[] | null = Array.isArray(studiosRaw?.studios)
    ? studiosRaw.studios.map((s) => ({
        id: s.id,
        name: s.name,
        kind: "studio" as const,
        categoryLabel: s.category ?? "studio",
        updatedAt: s.updatedAt ?? "",
      }))
    : null;

  const afProjects: WorkspaceLinkItem[] | null = Array.isArray(afStateRaw?.projects)
    ? afStateRaw.projects.map((p) => ({
        id: p.id,
        name: p.name?.trim() || pathBasename(p.path) || p.id,
        kind: "af_project" as const,
        categoryLabel: p.path ?? "af",
        updatedAt: p.updatedAt ?? "",
      }))
    : null;

  return {
    status: statusRaw,
    bots: botsResult.bots,
    botsError: botsResult.error,
    needsYouCards: Array.isArray(approvalsRaw?.cards) ? approvalsRaw.cards : null,
    packs: Array.isArray(packsRaw?.packs) ? packsRaw.packs : null,
    rooms: Array.isArray(roomsRaw?.rooms)
      ? roomsRaw.rooms.map((room) => normalizeRoomSummary(room))
      : null,
    studios,
    afProjects,
    library: Array.isArray(libraryRaw?.entries) ? libraryRaw.entries : null,
  };
}

export async function fetchBotScopedData(
  botId: string,
  signal?: AbortSignal,
): Promise<{
  readonly detail: BotDetailPayload | null;
  readonly library: BotLibraryEntry[] | null;
}> {
  const encodedId = encodeURIComponent(botId);
  const [detail, libraryRes, memoryRes] = await Promise.all([
    fetchJsonOptional<BotDetailPayload>(`/api/bots/${encodedId}`, signal),
    fetchJsonOptional<{ entries?: BotLibraryEntry[] }>(`/api/bots/${encodedId}/library`, signal),
    fetchJsonOptional<{ notes?: BotMemoryNoteApiRow[]; items?: BotMemoryNoteApiRow[] }>(
      `/api/bots/${encodedId}/memory`,
      signal,
    ),
  ]);

  const rawMemoryNotes = Array.isArray(memoryRes?.notes)
    ? memoryRes.notes
    : Array.isArray(memoryRes?.items)
      ? memoryRes.items
      : null;

  const activeDetail =
    detail && typeof detail.bot?.botId === "string" && !isArchivedBotState(detail.bot.state)
      ? rawMemoryNotes !== null
        ? {
            ...detail,
            memoryNotes: rawMemoryNotes.map(normalizeBotMemoryNote),
          }
        : Array.isArray(detail.memoryNotes)
          ? {
              ...detail,
              memoryNotes: detail.memoryNotes.map(normalizeBotMemoryNote),
            }
          : detail
      : null;

  return {
    detail: activeDetail,
    library: Array.isArray(libraryRes?.entries) ? libraryRes.entries : null,
  };
}

export async function fetchBotPageBundle(
  botId: string,
  pageId: string,
  signal?: AbortSignal,
): Promise<
  { ok: true; bundle: PagePreview } | { ok: false; error: string; gone?: boolean; status?: number }
> {
  try {
    const requestedAt = { monotonic: performance.now(), wall: Date.now() };
    const res = await fetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/pages/${encodeURIComponent(pageId)}/bundle`,
      { credentials: "include", signal, cache: "no-store" },
    );
    if (!res.ok) {
      return {
        ok: false,
        gone: res.status === 410,
        status: res.status,
        error: await readApiErrorMessage(res, "Failed to load page bundle"),
      };
    }
    const bundle = readPagePreview(
      await res.json(),
      botId,
      pageId,
      Date.parse(res.headers.get("date") ?? ""),
      requestedAt,
    );
    if (!bundle) {
      return { ok: false, error: "페이지 내용이나 접근 권한을 확인할 수 없습니다." };
    }
    return { ok: true, bundle };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function postCreateBot(
  values: CreateBotFormValues,
): Promise<{ ok: true; bot: BotApiSummaryRow } | { ok: false; error: string }> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(values),
    });
    if (!res.ok) {
      return { ok: false, error: await readApiErrorMessage(res, "Create bot failed") };
    }
    const payload = (await res.json()) as { bot?: BotApiSummaryRow };
    if (!payload.bot) {
      return { ok: false, error: "Bot record missing from response" };
    }
    return { ok: true, bot: payload.bot };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function patchBot(
  botId: string,
  patch: {
    avatarSeed?: string;
    autonomyLevel?: 0 | 1 | 2 | 3;
    writeMode?: BotWriteMode;
    state?: "active" | "paused";
    capabilities?: ReadonlyArray<{ readonly capability: string; readonly scopeJson?: string }>;
    expectedCapabilities?: ReadonlyArray<{
      readonly capability: string;
      readonly scopeJson: string;
    }> | null;
  },
): Promise<{ ok: true; bot?: BotApiSummaryRow } | { ok: false; error: string; code?: string }> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}`, {
      method: "PATCH",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(patch),
    });
    if (!res.ok) {
      const parsedErr = await readApiErrorDetails(res, "Update bot failed");
      return {
        ok: false,
        error: parsedErr.message,
        ...(parsedErr.code === "bot_capabilities_changed" ? { code: parsedErr.code } : {}),
      };
    }
    const payload = (await res.json().catch(() => ({}))) as { bot?: BotApiSummaryRow };
    return { ok: true, bot: payload.bot };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function postResolveBotBrowserWall(
  botId: string,
  payload: { readonly action: "finish" | "abort"; readonly runId?: string | null },
): Promise<{ ok: true; runState: string | null } | { ok: false; error: string }> {
  try {
    const res = await fetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/browser/wall/resolve`,
      {
        method: "POST",
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          action: payload.action,
          ...(payload.runId ? { runId: payload.runId } : {}),
        }),
      },
    );
    if (!res.ok) {
      return { ok: false, error: await readApiErrorMessage(res, "Resolve browser wall failed") };
    }
    const body = (await res.json().catch(() => ({}))) as { runState?: string | null };
    return { ok: true, runState: body.runState ?? null };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function deleteBot(
  botId: string,
): Promise<{ ok: true } | { ok: false; error: string }> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}`, {
      method: "DELETE",
      credentials: "include",
    });
    if (!res.ok) {
      return { ok: false, error: await readApiErrorMessage(res, "Archive bot failed") };
    }
    const archiveOutcome: { ok: true } = { ok: true };
    return archiveOutcome;
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function fetchBotRuns(
  botId: string,
  signal?: AbortSignal,
): Promise<BotRunSummaryRow[] | null> {
  const payload = await fetchJsonOptional<{ runs?: BotRunSummaryRow[] }>(
    `/api/bots/${encodeURIComponent(botId)}/runs`,
    signal,
  );
  return Array.isArray(payload?.runs) ? payload.runs : null;
}

const DEFAULT_BOT_MESSAGES_PAGE_LIMIT = 50;

function normalizeBotChatMessageRow(
  raw: BotChatMessageRow,
  fallbackBotId?: string,
  fallbackConversationId?: string,
): BotChatMessageRow {
  const normalizedPhase = raw.phase !== undefined ? parseBotMessagePhase(raw.phase) : undefined;
  return {
    ...raw,
    botId: raw.botId || fallbackBotId || "",
    conversationId:
      typeof raw.conversationId === "string" ? raw.conversationId : (fallbackConversationId ?? ""),
    createdAt: typeof raw.createdAt === "number" ? raw.createdAt : Date.now(),
    ...(typeof raw.contentRevision === "number" ? { contentRevision: raw.contentRevision } : {}),
    ...(normalizedPhase !== undefined ? { phase: normalizedPhase } : {}),
    ...(typeof raw.isFinal === "boolean" ? { isFinal: raw.isFinal } : {}),
    ...(typeof raw.pageSeq === "string" && raw.pageSeq.length > 0 ? { pageSeq: raw.pageSeq } : {}),
  };
}

export async function fetchBotMessages(
  botId: string,
  signal?: AbortSignal,
  options: FetchBotMessagesOptions = {},
): Promise<BotMessagesPayload | null> {
  const params = new URLSearchParams();
  const limit = options.limit ?? DEFAULT_BOT_MESSAGES_PAGE_LIMIT;
  params.set("limit", String(limit));
  if (options.conversationId) {
    params.set("conversationId", options.conversationId);
  }
  if (options.beforeSeq) {
    params.set("beforeSeq", options.beforeSeq);
  }
  const query = params.size > 0 ? `?${params.toString()}` : "";
  const payload = await fetchJsonOptional<{
    conversationId?: string | null;
    conversation?: { conversationId?: string | null };
    messages?: BotChatMessageRow[];
    hasMore?: boolean;
    nextBeforeSeq?: string | null;
  }>(`/api/bots/${encodeURIComponent(botId)}/messages${query}`, signal);
  if (!payload || !Array.isArray(payload.messages)) {
    return null;
  }
  const resolvedConversationId =
    payload.conversationId?.trim() || payload.conversation?.conversationId?.trim() || null;
  const hasMore = payload.hasMore === true;
  const nextBeforeSeq =
    hasMore && typeof payload.nextBeforeSeq === "string" && payload.nextBeforeSeq.length > 0
      ? payload.nextBeforeSeq
      : null;
  return {
    conversationId: resolvedConversationId,
    messages: payload.messages.map((row) => normalizeBotChatMessageRow(row, botId)),
    hasMore,
    nextBeforeSeq,
  };
}

export interface BotUpload {
  readonly attachments: readonly Attachment[];
  readonly clientMessageId: string;
}

export type BotModelSelection = Pick<BrowserDecisionModel, "provider" | "accountId" | "model">;

export const BOT_MESSAGE_SEND_TIMEOUT_MS = 60_000;
export const BOT_MESSAGE_UPLOAD_BYTES_PER_MS = 125;
export const BOT_MESSAGE_TIMEOUT_ERROR = "Send bot message timed out";

function startBotSendDeadline(attachments: readonly Attachment[] = []) {
  const controller = new AbortController();
  const uploadBytes = attachments.reduce(
    (total, { source }) => total + (source?.type === "base64" ? source.data.length : 0),
    0,
  );
  const timer = setTimeout(
    () => controller.abort(),
    BOT_MESSAGE_SEND_TIMEOUT_MS + uploadBytes / BOT_MESSAGE_UPLOAD_BYTES_PER_MS,
  );
  return {
    signal: controller.signal,
    clear: () => clearTimeout(timer),
    failure: () =>
      controller.signal.aborted
        ? { ok: false as const, error: BOT_MESSAGE_TIMEOUT_ERROR, code: "send_timeout" }
        : { ok: false as const, error: SERVER_UNREACHABLE_MESSAGE },
  };
}

export async function postBotMessage(
  botId: string,
  payload: {
    readonly content: string;
    readonly attachments?: readonly Attachment[];
    readonly conversationId?: string;
    readonly clientMessageId: string;
    readonly projectId?: string;
    readonly materialRef?: MaterialRef;
    readonly modelSelection?: BotModelSelection | null;
  },
): Promise<
  | BotSendMessageResult
  | {
      ok: false;
      error: string;
      statusCode?: number;
      code?: string;
      fallbackToRuns?: boolean;
    }
> {
  const deadline = startBotSendDeadline(payload.attachments);
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/messages`, {
      method: "POST",
      signal: deadline.signal,
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        content: payload.content,
        prompt: payload.content,
        clientMessageId: payload.clientMessageId,
        ...(payload.attachments?.length ? { attachments: payload.attachments } : {}),
        ...(payload.conversationId ? { conversationId: payload.conversationId } : {}),
        ...(payload.projectId ? { projectId: payload.projectId } : {}),
        ...(payload.materialRef ? { materialRef: payload.materialRef } : {}),
        ...(payload.modelSelection
          ? {
              modelSelection: {
                provider: payload.modelSelection.provider,
                accountId: payload.modelSelection.accountId,
                model: payload.modelSelection.model,
              },
            }
          : {}),
      }),
    });
    if (res.status === 404 || res.status === 405) {
      const parsedErr = await readApiErrorDetails(res, "Bot chat route unavailable");
      if (deadline.signal.aborted) return deadline.failure();
      return {
        ok: false,
        error: parsedErr.message,
        statusCode: res.status,
        ...(parsedErr.code ? { code: parsedErr.code } : {}),
        fallbackToRuns: true,
      };
    }
    if (!res.ok) {
      const parsedErr = await readApiErrorDetails(res, "Send bot message failed");
      return {
        ok: false,
        error: parsedErr.message,
        statusCode: res.status,
        ...(parsedErr.code ? { code: parsedErr.code } : {}),
      };
    }
    const body = (await res.json().catch(() => null)) as {
      conversationId?: string;
      duplicate?: boolean;
      deduplicated?: boolean;
      userMessage?: BotChatMessageRow;
      assistantMessage?: BotChatMessageRow;
      statusCode?: string;
      reasonCode?: string | null;
    } | null;
    if (deadline.signal.aborted) return deadline.failure();
    if (!body?.userMessage || !body?.assistantMessage) {
      return {
        ok: false,
        error: "Bot chat response missing messages",
        fallbackToRuns: true,
      };
    }
    const resolvedConversationId = body.conversationId ?? body.assistantMessage.conversationId;
    return {
      ok: true,
      conversationId: resolvedConversationId,
      duplicate: Boolean(body.deduplicated ?? body.duplicate),
      userMessage: normalizeBotChatMessageRow(body.userMessage, botId, resolvedConversationId),
      assistantMessage: normalizeBotChatMessageRow(
        body.assistantMessage,
        botId,
        resolvedConversationId,
      ),
      statusCode: body.statusCode,
      reasonCode: body.reasonCode,
    };
  } catch {
    return deadline.failure();
  } finally {
    deadline.clear();
  }
}

async function postExecuteBotApproval(params: {
  readonly botId: string;
  readonly approvalId: string;
  readonly decision: "approve" | "deny";
  readonly expectedPayloadSha256?: string;
  readonly expectedPolicyEpoch?: number;
}): Promise<
  { ok: true; status?: string } | { ok: false; error: string; fallbackToTicket?: boolean }
> {
  try {
    const res = await fetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(params.botId)}/approvals/${encodeURIComponent(params.approvalId)}/execute`,
      {
        method: "POST",
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          decision: params.decision,
          ...(params.expectedPayloadSha256
            ? { expectedPayloadSha256: params.expectedPayloadSha256 }
            : {}),
          ...(typeof params.expectedPolicyEpoch === "number"
            ? { expectedPolicyEpoch: params.expectedPolicyEpoch }
            : {}),
        }),
      },
    );
    if (res.status === 404 || res.status === 405) {
      return {
        ok: false,
        error: await readApiErrorMessage(res, "Pending approval execute route unavailable"),
        fallbackToTicket: true,
      };
    }
    if (!res.ok) {
      return {
        ok: false,
        error: await readApiErrorMessage(res, "Approval execution failed"),
      };
    }
    const body = (await res.json().catch(() => null)) as {
      ok?: boolean;
      actionId?: string;
      status?: string;
    } | null;
    if (!body || (body.ok !== true && !body.actionId && !body.status)) {
      return {
        ok: false,
        error: "Pending approval execute response missing status",
        fallbackToTicket: true,
      };
    }
    return { ok: true, status: body.status ?? "executed" };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function fetchBotGenUiBlocks(
  botId: string,
  signal?: AbortSignal,
): Promise<BotGenUiBlockRow[]> {
  const payload = await fetchJsonOptional<{ blocks?: BotGenUiBlockRow[] }>(
    `/api/bots/${encodeURIComponent(botId)}/genui`,
    signal,
  );
  return Array.isArray(payload?.blocks) ? payload.blocks : [];
}

export async function submitBotGenUiForm(
  botId: string,
  blockId: string,
  values: Record<string, string>,
): Promise<{ ok: true; approvalId: string } | { ok: false; error: string }> {
  try {
    const res = await fetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/genui/${encodeURIComponent(blockId)}/submit`,
      {
        method: "POST",
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ values }),
      },
    );
    if (!res.ok) {
      return { ok: false, error: await readApiErrorMessage(res, "Form submit failed") };
    }
    const body = (await res.json()) as { approvalId?: string };
    return { ok: true, approvalId: body.approvalId ?? "" };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export type BotResultChecklistResult =
  | { readonly ok: true; readonly checklist: BotResultChecklistResponse }
  | {
      readonly ok: false;
      readonly error: string;
      readonly statusCode?: number;
      readonly code?: string;
    };

export async function fetchBotResultChecklist(
  botId: string,
  blockId: string,
  signal?: AbortSignal,
): Promise<BotResultChecklistResult> {
  try {
    const res = await fetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/result-checklists/${encodeURIComponent(blockId)}`,
      {
        method: "GET",
        credentials: "include",
        headers: { accept: "application/json" },
        signal,
      },
    );
    if (!res.ok) {
      const parsedErr = await readApiErrorDetails(res, "Failed to load checklist");
      return {
        ok: false,
        error: parsedErr.message,
        statusCode: res.status,
        ...(parsedErr.code ? { code: parsedErr.code } : {}),
      };
    }
    const raw: unknown = await res.json().catch(() => null);
    const parsed = BotResultChecklistResponse.safeParse(raw);
    if (!parsed.success) {
      return { ok: false, error: "Invalid checklist response" };
    }
    return { ok: true, checklist: parsed.data };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function patchBotResultChecklistItem(
  botId: string,
  blockId: string,
  itemId: string,
  body: PatchBotResultChecklistItemRequest,
): Promise<BotResultChecklistResult> {
  const validated = PatchBotResultChecklistItemRequest.parse(body);
  try {
    const res = await fetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/result-checklists/${encodeURIComponent(blockId)}/items/${encodeURIComponent(itemId)}`,
      {
        method: "PATCH",
        credentials: "include",
        headers: { "content-type": "application/json", accept: "application/json" },
        body: JSON.stringify(validated),
      },
    );
    if (!res.ok) {
      const parsedErr = await readApiErrorDetails(res, "Failed to save checklist item");
      return {
        ok: false,
        error: parsedErr.message,
        statusCode: res.status,
        ...(parsedErr.code ? { code: parsedErr.code } : {}),
      };
    }
    const raw: unknown = await res.json().catch(() => null);
    const parsed = BotResultChecklistResponse.safeParse(raw);
    if (!parsed.success) {
      return { ok: false, error: "Invalid checklist response" };
    }
    return { ok: true, checklist: parsed.data };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function postBotRun(
  botId: string,
  payload: { readonly prompt: string; readonly projectId?: string },
): Promise<
  { ok: true; run: BotRunSummaryRow } | { ok: false; error: string; readonly statusCode?: number }
> {
  const deadline = startBotSendDeadline();
  try {
    const res = await fetch(`${serverOrigin}/api/bots/${encodeURIComponent(botId)}/runs`, {
      method: "POST",
      signal: deadline.signal,
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        prompt: payload.prompt,
        ...(payload.projectId ? { projectId: payload.projectId } : {}),
      }),
    });
    if (!res.ok) {
      return {
        ok: false,
        error: await readApiErrorMessage(res, "Run bot failed"),
        statusCode: res.status,
      };
    }
    const body = (await res.json()) as { run?: BotRunSummaryRow };
    if (!body.run) {
      return { ok: false, error: "Bot run record missing from response" };
    }
    return { ok: true, run: body.run };
  } catch {
    return deadline.failure();
  } finally {
    deadline.clear();
  }
}

export async function patchBotRoutine(
  botId: string,
  routineId: string,
  paused: boolean,
): Promise<
  | { ok: true; routineId: string; state: "paused" | "active"; paused: boolean }
  | { ok: false; error: string }
> {
  try {
    const res = await fetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/routines/${encodeURIComponent(routineId)}`,
      {
        method: "PATCH",
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ paused }),
      },
    );
    if (!res.ok) {
      return { ok: false, error: await readApiErrorMessage(res, "Update routine failed") };
    }
    const body = (await res.json().catch(() => ({}))) as {
      routineId?: string;
      state?: "paused" | "active";
      paused?: boolean;
    };
    const nextPaused = body.paused ?? paused;
    const nextState = body.state ?? (nextPaused ? "paused" : "active");
    return {
      ok: true,
      routineId: body.routineId ?? routineId,
      state: nextState,
      paused: nextPaused,
    };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function postToggleEstop(
  active: boolean,
  reason?: string,
): Promise<{ ok: true; estop: boolean; estopEpoch?: number } | { ok: false; error: string }> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/estop`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ active, ...(reason ? { reason } : {}) }),
    });
    if (!res.ok) {
      return { ok: false, error: await readApiErrorMessage(res, "E-Stop toggle failed") };
    }
    const payload = (await res.json()) as { estop?: boolean; estopEpoch?: number };
    return { ok: true, estop: payload.estop ?? active, estopEpoch: payload.estopEpoch };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function postControlHandoff(
  action: "take_control" | "hand_back" | "recover_autonomous",
  site?: string,
): Promise<{ ok: true } | { ok: false; error: string }> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/tickets/dispatch`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        kind: "control",
        action,
        ...(site ? { site } : {}),
      }),
    });
    if (!res.ok) {
      return { ok: false, error: await readApiErrorMessage(res, "Dispatch failed") };
    }
    const controlOutcome: { ok: true } = { ok: true };
    return controlOutcome;
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function dispatchCardTicket(
  ticket: CardTicketDispatch,
  sourceCard?: BotCardItem,
): Promise<OutboundSendResult> {
  if (ticket.action === "take_control" || ticket.action === "hand_back") {
    return postControlHandoff(ticket.action, sourceCard?.descriptor.target);
  }

  const cancelsStoppedRun =
    ticket.action === "deny" && sourceCard !== undefined && isStoppedRunCard(sourceCard);
  if (ticket.action === "answer" || cancelsStoppedRun) {
    try {
      const res = await fetch(`${serverOrigin}/api/bots/tickets/dispatch`, {
        method: "POST",
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          kind: "answer",
          cardId: ticket.cardId,
          approvalId: ticket.approvalId,
          botId: sourceCard?.botId ?? "",
          runId: sourceCard?.runId ?? "",
          selectedOption: cancelsStoppedRun ? "cancel" : (ticket.selectedOption ?? ""),
          payloadSha256: ticket.payloadSha256,
          policyEpoch: ticket.policyEpoch,
        }),
      });
      if (!res.ok) {
        return { ok: false, error: await readApiErrorMessage(res, "Answer dispatch failed") };
      }
      const answerOutcome: { ok: true } = { ok: true };
      return answerOutcome;
    } catch {
      return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
    }
  }

  if (sourceCard?.sendPreview && (ticket.action === "approve" || ticket.action === "deny")) {
    const settle = ticket.action === "approve" ? approveOutboundSend : denyOutboundSend;
    const result = await settle({
      approvalId: ticket.approvalId,
      botId: sourceCard.botId,
      runId: sourceCard.runId,
      payloadSha256: ticket.payloadSha256,
      policyEpoch: ticket.policyEpoch,
      preview: sourceCard.sendPreview,
    });
    return result.ok ? result : { ...result, error: result.error || SERVER_UNREACHABLE_MESSAGE };
  }

  const isImprovementApproval = ticket.approvalId.startsWith("impr_appr_");
  if (
    isImprovementApproval &&
    (ticket.action === "approve" || ticket.action === "deny") &&
    sourceCard?.botId
  ) {
    const executed = await postExecuteBotApproval({
      botId: sourceCard.botId,
      approvalId: ticket.approvalId,
      decision: ticket.action,
      expectedPayloadSha256: ticket.payloadSha256,
      expectedPolicyEpoch: ticket.policyEpoch,
    });
    if (executed.ok) {
      const executeOutcome: { ok: true } = { ok: true };
      return executeOutcome;
    }
    return { ok: false, error: executed.error };
  }

  if (ticket.action === "approve" && sourceCard?.botId) {
    const executed = await postExecuteBotApproval({
      botId: sourceCard.botId,
      approvalId: ticket.approvalId,
      decision: "approve",
      expectedPayloadSha256: ticket.payloadSha256,
      expectedPolicyEpoch: ticket.policyEpoch,
    });
    if (executed.ok) {
      const executeOutcome: { ok: true } = { ok: true };
      return executeOutcome;
    }
    if (!executed.fallbackToTicket) {
      return { ok: false, error: executed.error };
    }
  }

  try {
    const issueRes = await fetch(`${serverOrigin}/api/bots/tickets/issue`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        approvalId: ticket.approvalId,
        cardId: ticket.cardId,
        action: ticket.action,
        payloadSha256: ticket.payloadSha256,
        policyEpoch: ticket.policyEpoch,
      }),
    });
    if (!issueRes.ok) {
      return { ok: false, error: await readApiErrorMessage(issueRes, "Ticket signing failed") };
    }
    const issued = (await issueRes.json()) as { ticket?: ActionTicket };
    if (!issued.ticket) {
      return { ok: false, error: "Signed action ticket missing from server response" };
    }

    const dispatchRes = await fetch(`${serverOrigin}/api/bots/tickets/dispatch`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        kind: "ticket",
        ticket: issued.ticket,
      }),
    });
    if (!dispatchRes.ok) {
      return { ok: false, error: await readApiErrorMessage(dispatchRes, "Dispatch failed") };
    }
    const ticketOutcome: { ok: true } = { ok: true };
    return ticketOutcome;
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

async function fetchLivePolicyEpoch(): Promise<number> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/status`, {
      credentials: "include",
    });
    if (!res.ok) return 1;
    const status = (await res.json()) as { policyEpoch?: number; estopEpoch?: number };
    const candidate = status.policyEpoch ?? status.estopEpoch;
    return typeof candidate === "number" && Number.isInteger(candidate) && candidate >= 1
      ? candidate
      : 1;
  } catch {
    return 1;
  }
}

export async function previewPackInstall(
  pack: ScenarioPackV1,
): Promise<
  | { ok: true; preview: PackInstallPreview; files: ImportBundleFile[]; policyEpoch: number }
  | { ok: false; error: string }
> {
  const files = buildPackRecipeFiles(pack);
  try {
    const res = await fetch(`${serverOrigin}/api/bots/packs/preview`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        format: "native_recipe_v2",
        files,
      }),
    });
    if (!res.ok) {
      return { ok: false, error: await readApiErrorMessage(res, "Pack preview failed") };
    }
    const raw = (await res.json()) as InstallIntentPreview & { policyEpoch?: number };
    const policyEpoch =
      typeof raw.policyEpoch === "number" &&
      Number.isInteger(raw.policyEpoch) &&
      raw.policyEpoch >= 1
        ? raw.policyEpoch
        : await fetchLivePolicyEpoch();
    return { ok: true, preview: toPackInstallPreview(raw, pack.title), files, policyEpoch };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function approveAndCommitPackInstall(params: {
  readonly intentId: string;
  readonly previewSha256: string;
  readonly files: ImportBundleFile[];
  readonly policyEpoch?: number;
}): Promise<{ ok: true; botId?: string } | { ok: false; error: string }> {
  const policyEpoch =
    typeof params.policyEpoch === "number" &&
    Number.isInteger(params.policyEpoch) &&
    params.policyEpoch >= 1
      ? params.policyEpoch
      : await fetchLivePolicyEpoch();
  try {
    const createApprovalRes = await fetch(`${serverOrigin}/api/bots/packs/install-approvals`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        intentId: params.intentId,
        payloadSha256: params.previewSha256,
        policyEpoch,
      }),
    });
    if (!createApprovalRes.ok) {
      return {
        ok: false,
        error: await readApiErrorMessage(createApprovalRes, "Install approval creation failed"),
      };
    }
    const createdApproval = (await createApprovalRes.json()) as {
      approval?: { approvalId?: string };
    };
    const approvalId = createdApproval.approval?.approvalId;
    if (!approvalId) {
      return { ok: false, error: "Install approval ID missing from response" };
    }

    const approveRes = await fetch(
      `${serverOrigin}/api/bots/packs/install-approvals/${encodeURIComponent(approvalId)}/approve`,
      {
        method: "POST",
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({}),
      },
    );
    if (!approveRes.ok) {
      return {
        ok: false,
        error: await readApiErrorMessage(approveRes, "Install approval confirmation failed"),
      };
    }

    const commitRes = await fetch(`${serverOrigin}/api/bots/packs/commit`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        intentId: params.intentId,
        previewSha256: params.previewSha256,
        approvalId,
        policyEpoch,
        files: params.files,
      }),
    });
    if (!commitRes.ok) {
      return {
        ok: false,
        error: await readApiErrorMessage(commitRes, "Pack commit failed"),
      };
    }
    const committed = (await commitRes.json()) as { botId?: string };
    return { ok: true, botId: committed.botId };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

function decodeBase64ToBlob(base64: string, mimeType: string): Blob | null {
  try {
    const binary = atob(base64);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) {
      bytes[i] = binary.charCodeAt(i);
    }
    return new Blob([bytes], { type: mimeType });
  } catch {
    return null;
  }
}

export function subscribeBotComputerStream(params: {
  readonly botId: string;
  readonly onConnected: (connected: boolean) => void;
  readonly onStatus: (event: ComputerStreamStatusEvent) => void;
  readonly onFrame: (frame: LiveComputerFrame, rawBlob: Blob | null) => void;
}): () => void {
  if (typeof EventSource === "undefined") {
    params.onConnected(false);
    return () => {};
  }

  const url = `${serverOrigin}/api/bots/${encodeURIComponent(params.botId)}/computer/stream`;
  const source = new EventSource(url, { withCredentials: true });

  const handleOpen = () => {
    params.onConnected(true);
  };

  const handleError = () => {
    params.onConnected(false);
  };

  const handleStatus = (evt: Event) => {
    const messageEvent = evt as MessageEvent<string>;
    try {
      const parsed = JSON.parse(messageEvent.data) as Partial<
        Omit<ComputerStreamStatusEvent, "computerState" | "at">
      > & {
        type?: unknown;
        botId?: unknown;
        at?: unknown;
        computerState?: string | null;
        takeoverState?: string | null;
      };
      if (parsed && parsed.type === "status" && typeof parsed.botId === "string") {
        const takeoverState =
          typeof parsed.takeoverState === "string" ? parsed.takeoverState : null;
        params.onStatus({
          type: "status",
          botId: parsed.botId,
          at: typeof parsed.at === "number" ? parsed.at : Date.now(),
          computerState: normalizeBotComputerState(parsed.computerState, takeoverState),
          arbiterOwner: typeof parsed.arbiterOwner === "string" ? parsed.arbiterOwner : null,
          takeoverState,
          estop: Boolean(parsed.estop),
          ...(typeof parsed.blockedReason === "string"
            ? { blockedReason: parsed.blockedReason }
            : {}),
        });
      }
    } catch {
      return;
    }
  };

  const handleFrame = (evt: Event) => {
    const messageEvent = evt as MessageEvent<string>;
    try {
      const parsed = JSON.parse(messageEvent.data) as Omit<
        ComputerStreamFrameEvent,
        "computerState"
      > & { computerState?: string | null };
      if (parsed && parsed.type === "frame") {
        const normalizedState = normalizeBotComputerState(parsed.computerState);
        const redacted = Boolean(parsed.redacted) || normalizedState === "human_control";
        const blob =
          !redacted && parsed.dataBase64
            ? decodeBase64ToBlob(parsed.dataBase64, parsed.mimeType)
            : null;
        params.onFrame(
          {
            seq: parsed.seq,
            botId: parsed.botId,
            timestamp: parsed.capturedAt,
            url: parsed.url ?? null,
            mimeType: parsed.mimeType,
            width: parsed.width,
            height: parsed.height,
            redacted,
          },
          blob,
        );
      }
    } catch {
      return;
    }
  };

  source.addEventListener("open", handleOpen);
  source.addEventListener("error", handleError);
  source.addEventListener("status", handleStatus);
  source.addEventListener("frame", handleFrame);

  return () => {
    source.removeEventListener("open", handleOpen);
    source.removeEventListener("error", handleError);
    source.removeEventListener("status", handleStatus);
    source.removeEventListener("frame", handleFrame);
    source.close();
    params.onConnected(false);
  };
}

function readOptionalTrimmedString(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function readOptionalFiniteNumber(value: unknown): number | null {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  return null;
}

function readRecord(value: unknown): Record<string, unknown> | null {
  if (value && typeof value === "object" && !Array.isArray(value)) {
    return value as Record<string, unknown>;
  }
  return null;
}

async function readApiErrorDetails(
  res: Response,
  fallback: string,
): Promise<{
  readonly message: string;
  readonly code: string | null;
  readonly launchState: "unknown" | "reserved" | null;
}> {
  const errBody = readRecord(await res.json().catch(() => null));
  const rawError = errBody?.error;
  if (typeof rawError === "string" && rawError.trim()) {
    return { message: rawError.trim(), code: null, launchState: null };
  }
  const errObj = readRecord(rawError);
  const code = readOptionalTrimmedString(errObj?.code) ?? readOptionalTrimmedString(errBody?.code);
  const rawLaunchState =
    readOptionalTrimmedString(errObj?.state) ??
    readOptionalTrimmedString(errBody?.launchState) ??
    readOptionalTrimmedString(errBody?.state);
  const launchState =
    rawLaunchState === "unknown" || rawLaunchState === "reserved" ? rawLaunchState : null;
  const rawMessage = readOptionalTrimmedString(errObj?.message);
  const msg =
    explainDeviceRefusal(res, code, rawMessage) ??
    rawMessage ??
    readOptionalTrimmedString(errBody?.message) ??
    code ??
    `${fallback} (${res.status})`;
  return { message: msg, code, launchState };
}

export function normalizeRoomMessageRow(raw: unknown, fallbackRoomId = ""): BotRoomMessageRow {
  const obj = readRecord(raw) ?? {};
  const messageId =
    readOptionalTrimmedString(obj.messageId) ??
    readOptionalTrimmedString(obj.msgId) ??
    readOptionalTrimmedString(obj.id) ??
    "";
  const roomId = readOptionalTrimmedString(obj.roomId) ?? fallbackRoomId;
  const senderRole =
    readOptionalTrimmedString(obj.senderRole) ??
    readOptionalTrimmedString(obj.role) ??
    readOptionalTrimmedString(obj.originClass) ??
    "assistant";
  const senderBotId =
    readOptionalTrimmedString(obj.senderBotId) ??
    readOptionalTrimmedString(obj.botId) ??
    readOptionalTrimmedString(obj.senderId) ??
    null;
  const authorRef = readOptionalTrimmedString(obj.authorRef) ?? null;
  const content =
    typeof obj.content === "string"
      ? obj.content
      : typeof obj.bodyText === "string"
        ? obj.bodyText
        : "";
  const durationMs =
    readOptionalFiniteNumber(obj.durationMs) ?? readOptionalFiniteNumber(obj.elapsedMs);
  const hold = RoomExecutionHold.safeParse(obj.executionHold);
  return {
    ...(hold.success ? { executionHold: hold.data } : {}),
    messageId,
    roomId,
    senderRole,
    senderBotId,
    authorRef,
    content,
    hop: readOptionalFiniteNumber(obj.hop),
    turnSeq: readOptionalFiniteNumber(obj.turnSeq),
    seqOrder: readOptionalFiniteNumber(obj.seqOrder),
    status: readOptionalTrimmedString(obj.status),
    durationMs,
    createdAt: readOptionalFiniteNumber(obj.createdAt),
  };
}

function normalizeRoomMemberIds(raw: unknown): string[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const ids: string[] = [];
  for (const item of raw) {
    if (typeof item === "string" && item.trim()) {
      ids.push(item.trim());
    } else {
      const obj = readRecord(item);
      const id = readOptionalTrimmedString(obj?.botId);
      if (id) ids.push(id);
    }
  }
  return ids;
}

export function normalizeRoomSummary(raw: unknown): BotRoomSummary {
  const obj = readRecord(raw) ?? {};
  const roomId = readOptionalTrimmedString(obj.roomId) ?? "";
  const members = normalizeRoomMemberIds(obj.members ?? obj.memberDetails);
  const memberCount = readOptionalFiniteNumber(obj.memberCount) ?? (members ? members.length : 0);
  const messages = Array.isArray(obj.messages)
    ? obj.messages.map((entry) => normalizeRoomMessageRow(entry, roomId))
    : undefined;
  const parsedOwnerCards = parseRoomOwnerCardsBoundary(obj.ownerCards);
  const ownerCards = parsedOwnerCards.cards;
  const ownerCardsParseError = parsedOwnerCards.error;
  const workspacePath = readOptionalTrimmedString(obj.workspacePath);
  const workspaceLabel = readOptionalTrimmedString(obj.workspaceLabel);
  return {
    roomId,
    name: readOptionalTrimmedString(obj.name) ?? roomId,
    memberCount,
    ...(typeof obj.roomSendScope === "string" && /^[a-f0-9]{64}$/.test(obj.roomSendScope)
      ? { roomSendScope: obj.roomSendScope }
      : {}),
    ...(typeof obj.turnSeq === "number" && Number.isSafeInteger(obj.turnSeq)
      ? { turnSeq: obj.turnSeq }
      : {}),
    haltReason: readOptionalTrimmedString(obj.haltReason) ?? undefined,
    ...(members !== undefined ? { members } : {}),
    activeChainStatus:
      (readOptionalTrimmedString(obj.activeChainStatus) as BotRoomSummary["activeChainStatus"]) ??
      "idle",
    ...(readOptionalTrimmedString(obj.state)
      ? { state: readOptionalTrimmedString(obj.state) ?? undefined }
      : {}),
    turnOwner: readOptionalTrimmedString(obj.turnOwner) ?? undefined,
    coordinatorBotId: readOptionalTrimmedString(obj.coordinatorBotId) ?? undefined,
    ...(obj.mode === "pipeline" &&
    typeof obj.maxHops === "number" &&
    Number.isSafeInteger(obj.maxHops) &&
    obj.maxHops > 0
      ? { pipelineMaxHops: obj.maxHops }
      : {}),
    ...(obj.taint === 0 || obj.taint === 1 ? { taint: obj.taint } : {}),
    ...(typeof obj.activeChainTokensUsed === "number"
      ? { activeChainTokensUsed: obj.activeChainTokensUsed }
      : {}),
    ...(typeof obj.activeChainTokenBudget === "number"
      ? { activeChainTokenBudget: obj.activeChainTokenBudget }
      : {}),
    ...(typeof obj.chainTokenBudget === "number" ? { chainTokenBudget: obj.chainTokenBudget } : {}),
    ...(ownerCards !== undefined ? { ownerCards } : {}),
    ...(ownerCardsParseError ? { ownerCardsParseError } : {}),
    ...(messages !== undefined ? { messages } : {}),
    ...(obj.workspacePath !== undefined ? { workspacePath } : {}),
    ...(obj.workspaceLabel !== undefined ? { workspaceLabel } : {}),
  };
}

export async function fetchBotRoomDetail(
  roomId: string,
  signal?: AbortSignal,
): Promise<BotRoomSummary | null> {
  const payload = await fetchJsonOptional<Record<string, unknown>>(
    `/api/bots/rooms/${encodeURIComponent(roomId)}`,
    signal,
    "no-store",
  );
  if (!payload) return null;
  const inner = readRecord(payload.room) ?? payload;
  const base = normalizeRoomSummary(inner);
  if (base.roomId && base.roomId !== roomId) return null;
  const progress = RoomReplyProgress.safeParse(payload.replyProgress);
  const chainId = inner.activeChainId;
  const replyProgress =
    progress.success &&
    base.roomId === roomId &&
    (chainId == null || chainId === progress.data.chainId)
      ? progress.data
      : undefined;
  const messages =
    base.messages ??
    (Array.isArray(payload.messages)
      ? payload.messages.map((entry) => normalizeRoomMessageRow(entry, base.roomId || roomId))
      : undefined);
  const fallbackOwnerCards =
    base.ownerCards === undefined && !base.ownerCardsParseError && inner !== payload
      ? parseRoomOwnerCardsBoundary(payload.ownerCards)
      : null;
  const ownerCards = base.ownerCards ?? fallbackOwnerCards?.cards;
  const ownerCardsParseError = base.ownerCardsParseError ?? fallbackOwnerCards?.error ?? null;
  return {
    ...base,
    roomId: base.roomId || roomId,
    ...(replyProgress ? { replyProgress } : {}),
    ...(messages !== undefined ? { messages } : {}),
    ...(ownerCards !== undefined ? { ownerCards } : {}),
    ...(ownerCardsParseError ? { ownerCardsParseError } : {}),
  };
}

export async function fetchRoomReplyProgress(roomId: string, chainId: string, signal: AbortSignal) {
  const data = await fetchJsonOptional<unknown>(
    `/api/bots/rooms/${encodeURIComponent(roomId)}/chains/${encodeURIComponent(chainId)}/reply-progress`,
    signal,
    "no-store",
  );
  const result = RoomReplyProgressResult.safeParse(data);
  if (
    !result.success ||
    result.data.chainId !== chainId ||
    result.data.replyProgress?.chainId !== chainId
  )
    return undefined;
  return result.data.replyProgress;
}

const ROOM_DELIVERY_TIMEOUT_MS = 15_000;

export async function checkRoomDelivery(
  roomId: string,
  roomSendScope: string,
  clientMessageId: string,
  signal: AbortSignal,
  resumeToken?: string,
): Promise<RoomDeliveryResult> {
  const lookup = resumeToken === undefined;
  const body = lookup
    ? RoomDeliveryQuery.parse({ roomSendScope, clientMessageId })
    : RoomDeliveryResume.parse({ roomSendScope, clientMessageId, resumeToken });
  const path = lookup ? "delivery-status" : "resume-delivery";
  signal.throwIfAborted();
  const controller = new AbortController();
  const cancel = () => controller.abort();
  signal.addEventListener("abort", cancel, { once: true });
  const timer = setTimeout(cancel, ROOM_DELIVERY_TIMEOUT_MS);
  const request = async () => {
    const response = await fetch(
      `${serverOrigin}/api/bots/rooms/${encodeURIComponent(roomId)}/${path}`,
      {
        method: "POST",
        credentials: "include",
        redirect: "error",
        cache: "no-store",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(body),
        signal: controller.signal,
      },
    );
    if (!response.ok) throw new Error("전송 상태를 확인하지 못했어요.");
    return RoomDeliveryResult.parse(await response.json());
  };
  const cancelled = new Promise<never>((_, reject) => {
    controller.signal.addEventListener("abort", () => reject(controller.signal.reason), {
      once: true,
    });
  });
  try {
    return await Promise.race([request(), cancelled]);
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", cancel);
  }
}

export async function postBotRoomMessage(
  roomId: string,
  payload: PostBotRoomMessagePayload,
): Promise<PostBotRoomMessageResult> {
  const deadline = startBotSendDeadline(payload.attachments);
  try {
    const res = await fetch(
      `${serverOrigin}/api/bots/rooms/${encodeURIComponent(roomId)}/messages`,
      {
        method: "POST",
        signal: deadline.signal,
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          clientMessageId: payload.clientMessageId,
          ...(payload.roomSendScope ? { roomSendScope: payload.roomSendScope } : {}),
          content: payload.content,
          ...(payload.replyTarget ? { replyTarget: payload.replyTarget } : {}),
          sendMode: payload.sendMode ?? "steer",
          ...(payload.resume ? { resume: true } : {}),
          ...(payload.turnSeq !== undefined ? { turnSeq: payload.turnSeq } : {}),
          ...(payload.attachments && payload.attachments.length > 0
            ? { attachments: payload.attachments }
            : {}),
          ...(payload.materialRef ? { materialRef: payload.materialRef } : {}),
        }),
      },
    );
    if (!res.ok) {
      const parsedErr = await readApiErrorDetails(res, "그룹 메시지 전송에 실패했습니다.");
      return {
        ok: false,
        error: parsedErr.message,
        statusCode: res.status,
        ...(parsedErr.code ? { code: parsedErr.code } : {}),
        ...(parsedErr.launchState ? { launchState: parsedErr.launchState } : {}),
      };
    }
    const body = readRecord(await res.json().catch(() => null));
    if (deadline.signal.aborted) return deadline.failure();
    const roomSource = readRecord(body?.room) ?? (body?.roomId ? body : null);
    const room = roomSource ? normalizeRoomSummary(roomSource) : null;
    const messageSource = readRecord(body?.message);
    const message = messageSource ? normalizeRoomMessageRow(messageSource, roomId) : null;
    if (!message && body?.queued !== true) {
      return { ok: false, error: "전송 결과를 확인하지 못했어요." };
    }
    return { ok: true, room, message, queued: body?.queued === true };
  } catch {
    return deadline.failure();
  } finally {
    deadline.clear();
  }
}

export interface CreateBotRoomPayload {
  readonly name: string;
  readonly memberBotIds: readonly string[];
  readonly mode?: "pipeline" | "round_robin" | "broadcast";
  readonly autoRun?: boolean;
}

export type CreateBotRoomResult =
  | { readonly ok: true; readonly room: BotRoomSummary }
  | {
      readonly ok: false;
      readonly error: string;
      readonly statusCode?: number;
      readonly code?: string;
    };

export async function postCreateBotRoom(
  payload: CreateBotRoomPayload,
): Promise<CreateBotRoomResult> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/rooms`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        name: payload.name.trim(),
        memberBotIds: payload.memberBotIds,
        mode: payload.mode ?? "pipeline",
        autoRun: payload.autoRun ?? false,
      }),
    });
    if (!res.ok) {
      const parsedErr = await readApiErrorDetails(res, "그룹을 만들지 못했습니다.");
      return {
        ok: false,
        error: parsedErr.message,
        statusCode: res.status,
        ...(parsedErr.code ? { code: parsedErr.code } : {}),
      };
    }
    const body = readRecord(await res.json().catch(() => null));
    const roomSource = readRecord(body?.room) ?? (body?.roomId ? body : null);
    const room = roomSource ? normalizeRoomSummary(roomSource) : null;
    if (!room?.roomId) {
      return { ok: false, error: "그룹 응답 형식이 올바르지 않습니다." };
    }
    return { ok: true, room };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function postStopBotConversation(
  botId: string,
  conversationId: string,
): Promise<
  | {
      readonly ok: true;
      readonly botId: string;
      readonly conversationId: string;
    }
  | {
      readonly ok: false;
      readonly error: string;
      readonly statusCode?: number;
      readonly code?: string;
    }
> {
  const trimmedBotId = botId.trim();
  const trimmedConversationId = conversationId.trim();
  if (!trimmedBotId || !trimmedConversationId) {
    return { ok: false, error: "답변을 멈추지 못했습니다." };
  }
  try {
    const res = await fetch(
      `${serverOrigin}/api/bots/${encodeURIComponent(trimmedBotId)}/conversations/${encodeURIComponent(trimmedConversationId)}/stop`,
      {
        method: "POST",
        credentials: "include",
      },
    );
    if (!res.ok) {
      const parsedErr = await readApiErrorDetails(res, "답변을 멈추지 못했습니다.");
      return {
        ok: false,
        error: parsedErr.message,
        statusCode: res.status,
        ...(parsedErr.code ? { code: parsedErr.code } : {}),
      };
    }
    const body = readRecord(await res.json().catch(() => null));
    const ackBotId = readOptionalTrimmedString(body?.botId);
    const ackConversationId = readOptionalTrimmedString(body?.conversationId);
    if (
      body?.ok !== true ||
      ackBotId !== trimmedBotId ||
      ackConversationId !== trimmedConversationId
    ) {
      return { ok: false, error: "답변을 멈추지 못했습니다." };
    }
    return {
      ok: true,
      botId: ackBotId,
      conversationId: ackConversationId,
    };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export interface BotRoomChange {
  readonly memberBotIds?: readonly string[];
  readonly coordinatorBotId?: string;
  readonly maxHops?: number;
  readonly turnSeq?: number;
}

async function writeBotRoom(
  method: "POST" | "PATCH",
  path: string,
  payload: BotRoomChange,
  fallback: string,
): Promise<PostStopBotRoomResult> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/rooms/${path}`, {
      method,
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(payload),
    });
    if (!res.ok) {
      const parsedErr = await readApiErrorDetails(res, fallback);
      return {
        ok: false,
        error: parsedErr.message,
        statusCode: res.status,
        ...(parsedErr.code ? { code: parsedErr.code } : {}),
      };
    }
    const body = readRecord(await res.json().catch(() => null));
    const roomSource = readRecord(body?.room) ?? (body?.roomId ? body : null);
    const room = roomSource ? normalizeRoomSummary(roomSource) : null;
    return { ok: true, room };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export function postStopBotRoom(roomId: string, turnSeq?: number): Promise<PostStopBotRoomResult> {
  return writeBotRoom(
    "POST",
    `${encodeURIComponent(roomId)}/stop`,
    { turnSeq },
    "그룹 대화를 멈추지 못했습니다.",
  );
}

export function patchBotRoom(
  roomId: string,
  change: BotRoomChange,
): Promise<PostStopBotRoomResult> {
  return writeBotRoom(
    "PATCH",
    encodeURIComponent(roomId),
    change,
    "그룹 설정을 저장하지 못했습니다.",
  );
}

export function postEndBotRoom(roomId: string): Promise<PostStopBotRoomResult> {
  return writeBotRoom(
    "POST",
    `${encodeURIComponent(roomId)}/archive`,
    {},
    "그룹을 끝내지 못했습니다.",
  );
}

function normalizeCommitPrefill(raw: unknown): CommitRoomCardPrefill | null {
  const obj = readRecord(raw);
  if (!obj) return null;
  return {
    projectId: readOptionalTrimmedString(obj.projectId),
    projectName: readOptionalTrimmedString(obj.projectName),
    projectPath: readOptionalTrimmedString(obj.projectPath),
    defaultBranch: readOptionalTrimmedString(obj.defaultBranch),
    branchName: readOptionalTrimmedString(obj.branchName),
    task: readOptionalTrimmedString(obj.task),
    botId: readOptionalTrimmedString(obj.botId),
    displayName: readOptionalTrimmedString(obj.displayName),
    prompt: readOptionalTrimmedString(obj.prompt),
    name: readOptionalTrimmedString(obj.name),
    slug: readOptionalTrimmedString(obj.slug),
    summary: readOptionalTrimmedString(obj.summary),
    starterPrompt: readOptionalTrimmedString(obj.starterPrompt),
    sourceRoomId: readOptionalTrimmedString(obj.sourceRoomId),
    sourceCardId: readOptionalTrimmedString(obj.sourceCardId),
  };
}

export async function commitRoomCard(
  roomId: string,
  cardId: string,
  payload?: CommitRoomCardPayload,
): Promise<CommitRoomCardResult> {
  try {
    const requestBody: Record<string, unknown> = {};
    if (payload?.actionKind) {
      requestBody.actionKind = payload.actionKind;
    }
    if (payload?.optionId) {
      requestBody.optionId = payload.optionId;
    }
    if (payload?.params) {
      requestBody.params = payload.params;
    }
    const res = await fetch(
      `${serverOrigin}/api/bots/rooms/${encodeURIComponent(roomId)}/cards/${encodeURIComponent(cardId)}/commit`,
      {
        method: "POST",
        credentials: "include",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(requestBody),
      },
    );
    if (!res.ok) {
      const parsedErr = await readApiErrorDetails(
        res,
        res.status === 409 ? "이미 처리된 제안 카드입니다." : "제안 카드 실행에 실패했습니다.",
      );
      if (res.status === 409 && parsedErr.code === "card_already_settled") {
        return {
          ok: true,
          status: "already_settled",
          committedAction: payload?.actionKind ?? "",
          committedRef: null,
          delegated: false,
          afRunId: null,
          artifactPath: null,
          previewPath: null,
          message: parsedErr.message,
          prefill: null,
          card: null,
          room: null,
          alreadySettled: true,
        };
      }
      return {
        ok: false,
        error: parsedErr.message,
        statusCode: res.status,
        ...(parsedErr.code ? { code: parsedErr.code } : {}),
      };
    }
    const body = readRecord(await res.json().catch(() => null)) ?? {};
    const execution = readRecord(body.execution);
    const parsedCard =
      body.card !== undefined && body.card !== null
        ? RoomOwnerCardWireSchema.safeParse(body.card)
        : null;
    if (parsedCard && !parsedCard.success) {
      console.error("[bots-api] invalid committed room card payload", parsedCard.error.issues);
    }
    const cardRecord = parsedCard?.success ? (parsedCard.data as unknown as RoomOwnerCard) : null;
    const roomSource = readRecord(body.room);
    const room = roomSource ? normalizeRoomSummary(roomSource) : null;
    const delegated =
      typeof body.delegated === "boolean"
        ? body.delegated
        : typeof execution?.delegated === "boolean"
          ? execution.delegated
          : false;
    const afRunId =
      readOptionalTrimmedString(body.afRunId) ??
      readOptionalTrimmedString(execution?.afRunId) ??
      readOptionalTrimmedString(execution?.runId);
    const artifactPath =
      readOptionalTrimmedString(body.artifactPath) ??
      readOptionalTrimmedString(execution?.artifactPath);
    const previewPath =
      readOptionalTrimmedString(body.previewPath) ??
      readOptionalTrimmedString(execution?.previewPath);
    const committedAction =
      readOptionalTrimmedString(cardRecord?.committedAction) ??
      readOptionalTrimmedString(execution?.actionKind) ??
      readOptionalTrimmedString(body.committedAction) ??
      readOptionalTrimmedString(body.actionKind) ??
      payload?.actionKind ??
      "";
    const committedRef =
      readOptionalTrimmedString(cardRecord?.committedRef) ??
      readOptionalTrimmedString(body.committedRef) ??
      artifactPath ??
      previewPath ??
      readOptionalTrimmedString(execution?.targetRef);
    const status =
      readOptionalTrimmedString(body.status) ??
      readOptionalTrimmedString(execution?.status) ??
      readOptionalTrimmedString(cardRecord?.status) ??
      (committedAction === "dismiss" ? "dismissed" : "committed");
    const message =
      readOptionalTrimmedString(body.message) ??
      readOptionalTrimmedString(execution?.message) ??
      readOptionalTrimmedString(execution?.reason);
    const prefill = normalizeCommitPrefill(body.prefill ?? execution?.prefill);
    return {
      ok: true,
      status,
      committedAction,
      committedRef,
      delegated,
      afRunId,
      artifactPath,
      previewPath,
      message,
      prefill,
      card: cardRecord,
      room,
    };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export type {
  CreateImprovementReportRequest,
  CreateImprovementReportResponse,
  GetImprovementReportResponse,
  ImprovementCandidateRisk,
  ImprovementCandidateSummary,
  ImprovementMessageReportRef,
  ImprovementReport,
  ImprovementReportSource,
  ImprovementReportStatus,
  RefutationVerdict,
  RefuteImprovementCandidateRequest,
  RefuteImprovementCandidateResponse,
  SelectImprovementCandidateRequest,
  SelectImprovementCandidateResponse,
};

export type ImprovementReportApiResult<T> =
  | { readonly ok: true; readonly data: T }
  | {
      readonly ok: false;
      readonly error: string;
      readonly code?: string;
      readonly statusCode?: number;
    };

export async function createImprovementReport(
  projectId: string,
  payload: CreateImprovementReportRequest,
): Promise<ImprovementReportApiResult<CreateImprovementReportResponse>> {
  try {
    const res = await fetch(
      `${serverOrigin}/api/projects/${encodeURIComponent(projectId)}/self-improvement/reports`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(payload),
      },
    );
    const body = (await res.json().catch(() => null)) as
      | (CreateImprovementReportResponse & { error?: { code?: string; message?: string } })
      | null;
    if (!res.ok || !body || typeof body.reportId !== "string") {
      return {
        ok: false,
        statusCode: res.status,
        code: body?.error?.code,
        error: body?.error?.message ?? `HTTP ${res.status}`,
      };
    }
    return { ok: true, data: body };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function getImprovementReport(
  projectId: string,
  reportId: string,
  signal?: AbortSignal,
): Promise<ImprovementReportApiResult<GetImprovementReportResponse>> {
  try {
    const res = await fetch(
      `${serverOrigin}/api/projects/${encodeURIComponent(projectId)}/self-improvement/reports/${encodeURIComponent(reportId)}`,
      { method: "GET", signal },
    );
    const body = (await res.json().catch(() => null)) as
      | (GetImprovementReportResponse & { error?: { code?: string; message?: string } })
      | null;
    if (!res.ok || !body || typeof body.reportId !== "string") {
      return {
        ok: false,
        statusCode: res.status,
        code: body?.error?.code,
        error: body?.error?.message ?? `HTTP ${res.status}`,
      };
    }
    return { ok: true, data: body };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function refuteImprovementCandidate(
  projectId: string,
  reportId: string,
  payload: RefuteImprovementCandidateRequest,
): Promise<ImprovementReportApiResult<RefuteImprovementCandidateResponse>> {
  try {
    const res = await fetch(
      `${serverOrigin}/api/projects/${encodeURIComponent(projectId)}/self-improvement/reports/${encodeURIComponent(reportId)}/refute`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(payload),
      },
    );
    const body = (await res.json().catch(() => null)) as
      | (RefuteImprovementCandidateResponse & { error?: { code?: string; message?: string } })
      | null;
    if (!res.ok || !body || typeof body.reviewTurnId !== "string") {
      return {
        ok: false,
        statusCode: res.status,
        code: body?.error?.code,
        error: body?.error?.message ?? `HTTP ${res.status}`,
      };
    }
    return { ok: true, data: body };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}

export async function selectImprovementCandidate(
  projectId: string,
  reportId: string,
  payload: SelectImprovementCandidateRequest,
): Promise<ImprovementReportApiResult<SelectImprovementCandidateResponse>> {
  try {
    const res = await fetch(
      `${serverOrigin}/api/projects/${encodeURIComponent(projectId)}/self-improvement/reports/${encodeURIComponent(reportId)}/select`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(payload),
      },
    );
    const body = (await res.json().catch(() => null)) as
      | (SelectImprovementCandidateResponse & { error?: { code?: string; message?: string } })
      | null;
    if (!res.ok || !body || typeof body.approvalId !== "string") {
      return {
        ok: false,
        statusCode: res.status,
        code: body?.error?.code,
        error: body?.error?.message ?? `HTTP ${res.status}`,
      };
    }
    return { ok: true, data: body };
  } catch {
    return { ok: false, error: SERVER_UNREACHABLE_MESSAGE };
  }
}
