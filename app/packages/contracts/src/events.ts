import { z } from "zod";
import {
  type AgentEvent,
  ItemCompletedEvent,
  ItemDeltaEvent,
  ItemStartedEvent,
  ItemUpdatedEvent,
  SessionUpdatedEvent,
  ThreadStartedEvent,
  TurnCompletedEvent,
  TurnFailedEvent,
  TurnInterruptedEvent,
  TurnStartedEvent,
  UsageUpdatedEvent,
} from "./agent-events";
import {
  BotBrowserScreenshotEventSchema,
  BotBrowserStepEventSchema,
  BotBrowserWallEventSchema,
} from "./bots/browser";
import {
  ActionClassSchema,
  ApprovalChannelSchema,
  ApprovalStatusSchema,
  BotStateSchema,
  P45DeliverableTypeSchema,
  Sha256HexSchema,
} from "./bots/schemas";
import { Id, ProviderId, Timestamp } from "./common";
import { Artifact } from "./entities/artifact";
import { Automation, AutomationRun } from "./entities/automation";
import { InboxItem } from "./entities/inbox";
import { Project } from "./entities/project";
import { Session } from "./entities/session";
import { FACTORY_EVENT_PAYLOADS } from "./factory-api";
import { GITHUB_EVENT_PAYLOADS } from "./github";
import { HostModeChangedPayload, HostResourcesChangedPayload } from "./host-mode";
import { ConflictRecord, Notice } from "./orchestration";
import { PageVisibilitySchema } from "./p45-pages";
import { WorkflowTrialUpdatedPayloadSchema } from "./p45-workflows";
import { ProviderAccountId } from "./provider-accounts";
import { QaResultEvent } from "./qa";
import { PtyId } from "./runner/commands";
import { RunnerDeletedPayload, RunnerRecordRef, RunnerRegisteredPayload } from "./runners";
import { SessionSecretRequestUpdatedPayload } from "./secret-request";
import { SessionFlowUpdatedPayload } from "./session-flow";
import { Settings } from "./settings";
import {
  SessionNeedsInputPayload,
  SessionToolApprovalRequestedPayload,
  SessionToolApprovalResolvedPayload,
} from "./tool-approvals";
import { SessionWorkItemsUpdatedPayload } from "./work-items";
import { Checkpoint, QueuedMessage, SetupStep } from "./workbench";

export const BotUpdatedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    slug: z.string().min(1).max(64).optional(),
    displayName: z.string().min(1).max(120).optional(),
    state: BotStateSchema.optional(),
    policyEpoch: z.int().min(1).optional(),
    action: z.enum(["created", "updated", "archived", "deleted"]).default("updated"),
  })
  .strict();
export type BotUpdatedPayload = z.infer<typeof BotUpdatedPayload>;

export const BotStatusChangedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128).nullable().optional(),
    previousState: z.string().min(1).max(64).nullable().optional(),
    state: z.string().min(1).max(64),
    computerState: z.enum(["idle", "bot_control", "wall_wait", "human_control"]).optional(),
    reason: z.string().max(256).optional(),
  })
  .strict();
export type BotStatusChangedPayload = z.infer<typeof BotStatusChangedPayload>;

export const BotApprovalCreatedPayload = z
  .object({
    approvalId: z.string().min(1).max(128),
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128),
    actionId: z.string().min(1).max(128).optional(),
    actionClass: ActionClassSchema.optional(),
    reversible: z.boolean().optional(),
    tainted: z.boolean().optional(),
    policyEpoch: z.int().min(1).optional(),
    expiresAt: Timestamp.optional(),
  })
  .strict();
export type BotApprovalCreatedPayload = z.infer<typeof BotApprovalCreatedPayload>;

export const BotApprovalResolvedPayload = z
  .object({
    approvalId: z.string().min(1).max(128),
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128),
    status: ApprovalStatusSchema,
    channel: ApprovalChannelSchema.nullable().optional(),
    resolvedBy: z.string().min(1).max(128).nullable().optional(),
    policyEpoch: z.int().min(1).optional(),
  })
  .strict();
export type BotApprovalResolvedPayload = z.infer<typeof BotApprovalResolvedPayload>;

export const BotEstopChangedPayload = z
  .object({
    active: z.boolean(),
    estopEpoch: z.int().nonnegative(),
    channel: z
      .enum(["desktop", "mobile", "mobile_biometric", "telegram", "slack", "discord", "system"])
      .optional(),
    reason: z.string().max(256).nullable().optional(),
  })
  .strict();
export type BotEstopChangedPayload = z.infer<typeof BotEstopChangedPayload>;

export const BotDeliverableSealedPayload = z
  .object({
    deliverableId: z.string().min(1).max(128),
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128),
    stepId: z.string().min(1).max(128).nullable().optional(),
    type: P45DeliverableTypeSchema,
    artifactSha256: Sha256HexSchema,
    sealedSha256: Sha256HexSchema,
    sealedAt: Timestamp,
  })
  .strict();
export type BotDeliverableSealedPayload = z.infer<typeof BotDeliverableSealedPayload>;

export const BotWorkflowUpdatedPayload = z
  .object({
    workflowId: z.string().min(1).max(128),
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128).nullable().optional(),
    state: z.string().min(1).max(64),
    stepId: z.string().min(1).max(128).nullable().optional(),
    updatedAt: Timestamp,
  })
  .strict();
export type BotWorkflowUpdatedPayload = z.infer<typeof BotWorkflowUpdatedPayload>;

export const BotPageUpdatedPayload = z
  .object({
    pageId: z.string().min(1).max(128),
    botId: z.string().min(1).max(128),
    title: z.string().min(1).max(200).optional(),
    visibility: PageVisibilitySchema.optional(),
    action: z.enum(["created", "updated", "published", "revoked", "deleted"]).default("updated"),
    bundleSha256: Sha256HexSchema.nullable().optional(),
    updatedAt: Timestamp,
  })
  .strict();
export type BotPageUpdatedPayload = z.infer<typeof BotPageUpdatedPayload>;

const EpochOrTimestamp = z.union([z.int().nonnegative(), Timestamp]);

export const BotDashboardPreviewedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    previewSha256: z.string().min(1).max(128),
    confirmed: z.boolean(),
  })
  .strict();
export type BotDashboardPreviewedPayload = z.infer<typeof BotDashboardPreviewedPayload>;

export const BotDashboardConfirmedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    confirmedVersion: z.int().nonnegative(),
    layoutSha256: z.string().min(1).max(128),
    requestId: z.string().min(1).max(128),
    codingComplete: z.boolean(),
  })
  .strict();
export type BotDashboardConfirmedPayload = z.infer<typeof BotDashboardConfirmedPayload>;

export const BotDashboardDeletedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    deletedAt: EpochOrTimestamp,
  })
  .strict();
export type BotDashboardDeletedPayload = z.infer<typeof BotDashboardDeletedPayload>;

export const BotDashboardRestoredPayload = z
  .object({
    botId: z.string().min(1).max(128),
    restoredAt: EpochOrTimestamp,
  })
  .strict();
export type BotDashboardRestoredPayload = z.infer<typeof BotDashboardRestoredPayload>;

export const BotDashboardRevokedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    revokedAt: EpochOrTimestamp,
  })
  .strict();
export type BotDashboardRevokedPayload = z.infer<typeof BotDashboardRevokedPayload>;

export const BotSkillPinnedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    skillId: z.string().min(1).max(128),
    stagingId: z.string().min(1).max(128).optional(),
    gitCommit: z.string().min(1).max(128).optional(),
    treeSha256: z.string().min(1).max(128).optional(),
    approvalId: z.string().min(1).max(128).optional(),
  })
  .strict();
export type BotSkillPinnedPayload = z.infer<typeof BotSkillPinnedPayload>;

export const BotSkillUnpinnedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    skillId: z.string().min(1).max(128),
  })
  .strict();
export type BotSkillUnpinnedPayload = z.infer<typeof BotSkillUnpinnedPayload>;

export const BotSkillInstalledPayload = z
  .object({
    botId: z.string().min(1).max(128),
    skillId: z.string().min(1).max(128),
    version: z.string().min(1).max(128).optional(),
    treeSha256: z.string().min(1).max(128).optional(),
  })
  .strict();
export type BotSkillInstalledPayload = z.infer<typeof BotSkillInstalledPayload>;

export const BotSkillActivatedPayload = z
  .object({
    runId: z.string().min(1).max(128).optional(),
    botId: z.string().min(1).max(128),
    skillId: z.string().min(1).max(128),
    seq: z.int().nonnegative().optional(),
    treeSha256: z.string().min(1).max(128).optional(),
    scriptsApproved: z.boolean().optional(),
    scriptApprovalId: z.string().min(1).max(128).nullable().optional(),
  })
  .strict();
export type BotSkillActivatedPayload = z.infer<typeof BotSkillActivatedPayload>;

export const BotRoutineCreatedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    routineId: z.string().min(1).max(128),
  })
  .strict();
export type BotRoutineCreatedPayload = z.infer<typeof BotRoutineCreatedPayload>;

export const BotRoutineUpdatedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    routineId: z.string().min(1).max(128),
    paused: z.boolean().optional(),
  })
  .strict();
export type BotRoutineUpdatedPayload = z.infer<typeof BotRoutineUpdatedPayload>;

export const BotRoutineDeletedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    routineId: z.string().min(1).max(128),
  })
  .strict();
export type BotRoutineDeletedPayload = z.infer<typeof BotRoutineDeletedPayload>;

export const BotRoutineWakeClaimedPayload = z
  .object({
    botId: z.string().min(1).max(128),
    routineId: z.string().min(1).max(128),
    scheduleVersion: z.int().nonnegative(),
    slotMs: z.int().nonnegative(),
    runId: z.string().min(1).max(128),
  })
  .strict();
export type BotRoutineWakeClaimedPayload = z.infer<typeof BotRoutineWakeClaimedPayload>;

const memoryNoteRef = {
  botId: z.string().min(1),
  noteId: z.string().min(1),
  rev: z.int().positive(),
};
const memoryGeneration = z.int().nonnegative();

const BotMemoryChangedPayload = z.discriminatedUnion("action", [
  z.strictObject({
    ...memoryNoteRef,
    action: z.enum(["append", "update", "unforget"]),
    memoryGeneration,
  }),
  z.strictObject({
    ...memoryNoteRef,
    action: z.literal("propose"),
    status: z.enum(["pending", "quarantined"]),
  }),
  z.strictObject({
    ...memoryNoteRef,
    action: z.literal("approve"),
    provenance: z.enum(["owner", "verified"]),
    memoryGeneration,
  }),
]);

const BotMemoryForgottenPayload = z.strictObject({
  ...memoryNoteRef,
  forgottenAt: z.int().nonnegative(),
  memoryGeneration,
});

const BotMemoryExpiredPayload = z.strictObject({
  botId: memoryNoteRef.botId,
  expiredNoteIds: z.array(memoryNoteRef.noteId).min(1),
  memoryGeneration,
});

/**
 * A bot-drawn UI block (form, progress group, ...). `content` is the AG-UI activity content the
 * server built from the validated block; it never carries approval or authority chrome.
 */
export const BotGenUiBlockPayload = z
  .object({
    blockId: z.string().min(1).max(128),
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128).nullable().optional(),
    status: z.enum(["open", "submitted"]),
    content: z.record(z.string(), z.unknown()),
    updatedAt: Timestamp,
  })
  .strict();
export type BotGenUiBlockPayload = z.infer<typeof BotGenUiBlockPayload>;

export const BotChatToolEventPayload = z
  .object({
    tool: z.string().min(1).max(128),
    actionClass: ActionClassSchema.optional(),
    status: z.enum(["allowed", "awaiting_approval", "denied", "failed"]),
    summary: z.string().max(512).optional(),
    approvalId: z.string().min(1).max(128).nullable().optional(),
  })
  .strict();
export type BotChatToolEventPayload = z.infer<typeof BotChatToolEventPayload>;

export const BotChatDeltaPayload = z
  .object({
    botId: z.string().min(1).max(128),
    conversationId: z.string().min(1).max(128),
    messageId: z.string().min(1).max(128),
    seq: z.int().positive(),
    delta: z.string(),
    runId: z.string().min(1).max(128).nullable().optional(),
  })
  .strict();
export type BotChatDeltaPayload = z.infer<typeof BotChatDeltaPayload>;

export const BotChatDonePayload = z
  .object({
    botId: z.string().min(1).max(128),
    conversationId: z.string().min(1).max(128),
    messageId: z.string().min(1).max(128),
    seq: z.int().positive(),
    role: z.enum(["assistant", "system"]).default("assistant"),
    content: z.string(),
    statusCode: z.string().min(1).max(64).default("completed"),
    reasonCode: z.string().min(1).max(128).nullable().optional(),
    linkedRunId: z.string().min(1).max(128).nullable().optional(),
    linkedApprovalId: z.string().min(1).max(128).nullable().optional(),
    linkedProjectId: z.string().min(1).max(128).nullable().optional(),
    toolEvents: z.array(BotChatToolEventPayload).optional(),
  })
  .strict();
export type BotChatDonePayload = z.infer<typeof BotChatDonePayload>;

export const botMessagePhaseSchema = z.enum(["pending", "pass1", "pass2", "done", "failed"]);
export type BotMessagePhase = z.infer<typeof botMessagePhaseSchema>;
export type ParsedBotMessagePhase = BotMessagePhase | "unknown";

export function parseBotMessagePhase(raw: unknown): ParsedBotMessagePhase {
  if (
    raw === "pending" ||
    raw === "pass1" ||
    raw === "pass2" ||
    raw === "done" ||
    raw === "failed"
  ) {
    return raw;
  }
  return "unknown";
}

export function isFinalBotMessagePhase(phase: ParsedBotMessagePhase): boolean {
  return phase === "done" || phase === "failed";
}

const TolerantBotMessagePhase = z
  .unknown()
  .transform((value): ParsedBotMessagePhase => parseBotMessagePhase(value));

export const BotChatMessagePayload = z.object({
  botId: z.string().min(1).max(128),
  conversationId: z.string().min(1).max(128),
  messageId: z.string().min(1).max(128),
  phase: TolerantBotMessagePhase.optional(),
  isFinal: z.boolean().optional(),
  contentRevision: z.int().nonnegative().optional(),
  statusCode: z.string().nullable().optional(),
  reasonCode: z.string().nullable().optional(),
  toolEvents: z.array(z.record(z.string(), z.unknown())).optional(),
});
export type BotChatMessagePayload = z.infer<typeof BotChatMessagePayload>;

export const BotChatMessageEvent = z.object({
  type: z.literal("bot.chat.message"),
  payload: BotChatMessagePayload,
  ts: Timestamp,
});
export type BotChatMessageEvent = z.infer<typeof BotChatMessageEvent>;

export const BotChatMessageEnvelope = z.object({
  seq: z.int().positive(),
  sessionId: Id.nullable(),
  type: z.literal("bot.chat.message"),
  payload: BotChatMessagePayload,
  ts: Timestamp,
});
export type BotChatMessageEnvelope = z.infer<typeof BotChatMessageEnvelope>;

export const BotChatProgressPayload = z.object({
  botId: z.string().min(1).max(128),
  conversationId: z.string().max(128).optional().default(""),
  messageId: z.string().min(1).max(128),
  phase: z.string().min(1).max(64).optional().default("working"),
  label: z.string().max(512).optional().default(""),
  heartbeat: z.boolean().optional().default(false),
  hasOutput: z.boolean().optional().default(false),
  invocationId: z.string().nullable().optional().default(null),
  parentInvocationId: z.string().nullable().optional().default(null),
});
export type BotChatProgressPayload = z.infer<typeof BotChatProgressPayload>;

export const BotChatProgressEvent = z.object({
  type: z.literal("bot.chat.progress"),
  payload: BotChatProgressPayload,
  ts: Timestamp,
});
export type BotChatProgressEvent = z.infer<typeof BotChatProgressEvent>;

export const BotChatProgressEnvelope = z.object({
  seq: z.int().nonnegative(),
  sessionId: Id.nullable(),
  type: z.literal("bot.chat.progress"),
  payload: BotChatProgressPayload,
  ts: Timestamp,
});
export type BotChatProgressEnvelope = z.infer<typeof BotChatProgressEnvelope>;

export const BotChatMessageDto = z.object({
  messageId: z.string().min(1).max(128),
  conversationId: z.string(),
  botId: z.string().min(1).max(128),
  seq: z.int().nonnegative(),
  pageSeq: z.string().min(1).optional(),
  role: z.enum(["user", "assistant", "system", "tool"]),
  content: z.string(),
  contentRevision: z.int().nonnegative().optional(),
  phase: TolerantBotMessagePhase.optional(),
  isFinal: z.boolean().optional(),
  clientMessageId: z.string().nullable().optional(),
  linkedRunId: z.string().nullable().optional(),
  linkedApprovalId: z.string().nullable().optional(),
  linkedProjectId: z.string().nullable().optional(),
  statusCode: z.string().nullable().optional(),
  reasonCode: z.string().nullable().optional(),
  toolEvents: z.array(z.record(z.string(), z.unknown())).optional(),
  createdAt: z.number(),
  toolOutputBlobId: z.string().nullable().optional(),
  truncated: z.boolean().optional(),
});
export type BotChatMessageDto = z.infer<typeof BotChatMessageDto>;

export const BotChatMessagesPageDto = z.object({
  ok: z.boolean().optional(),
  botId: z.string().optional(),
  conversationId: z.string().nullable().optional(),
  conversation: z.object({ conversationId: z.string().optional() }).optional(),
  messages: z.array(BotChatMessageDto),
  hasMore: z.boolean().optional(),
  nextBeforeSeq: z.string().nullable().optional(),
});
export type BotChatMessagesPageDto = z.infer<typeof BotChatMessagesPageDto>;

export const BOT_EVENT_PAYLOADS = {
  "bot.updated": BotUpdatedPayload,
  "bot.status_changed": BotStatusChangedPayload,
  "bot.approval_created": BotApprovalCreatedPayload,
  "bot.approval_resolved": BotApprovalResolvedPayload,
  "bot.estop_changed": BotEstopChangedPayload,
  "bot.deliverable_sealed": BotDeliverableSealedPayload,
  "bot.workflow_updated": BotWorkflowUpdatedPayload,
  "bot.page_updated": BotPageUpdatedPayload,
  "bot.memory.changed": BotMemoryChangedPayload,
  "bot.memory.forgotten": BotMemoryForgottenPayload,
  "bot.memory.expired": BotMemoryExpiredPayload,
  "bot.genui_block": BotGenUiBlockPayload,
  "bot.chat.delta": BotChatDeltaPayload,
  "bot.chat.done": BotChatDonePayload,
  "bot.browser.step": BotBrowserStepEventSchema,
  "bot.browser.screenshot": BotBrowserScreenshotEventSchema,
  "bot.browser.wall": BotBrowserWallEventSchema,
  "bot.dashboard.previewed": BotDashboardPreviewedPayload,
  "bot.dashboard.confirmed": BotDashboardConfirmedPayload,
  "bot.dashboard.deleted": BotDashboardDeletedPayload,
  "bot.dashboard.restored": BotDashboardRestoredPayload,
  "bot.dashboard.revoked": BotDashboardRevokedPayload,
  "bot.skill.pinned": BotSkillPinnedPayload,
  "bot.skill.unpinned": BotSkillUnpinnedPayload,
  "bot.skill.installed": BotSkillInstalledPayload,
  "bot.skill.activated": BotSkillActivatedPayload,
  "bot.routine.created": BotRoutineCreatedPayload,
  "bot.routine.updated": BotRoutineUpdatedPayload,
  "bot.routine.deleted": BotRoutineDeletedPayload,
  "bot.routine.wake_claimed": BotRoutineWakeClaimedPayload,
} as const;

export const BOT_EVENT_TYPES = [
  "bot.updated",
  "bot.status_changed",
  "bot.approval_created",
  "bot.approval_resolved",
  "bot.estop_changed",
  "bot.deliverable_sealed",
  "bot.workflow_updated",
  "bot.page_updated",
  "bot.memory.changed",
  "bot.memory.forgotten",
  "bot.memory.expired",
  "bot.genui_block",
  "bot.chat.delta",
  "bot.chat.done",
  "bot.browser.step",
  "bot.browser.screenshot",
  "bot.browser.wall",
  "bot.dashboard.previewed",
  "bot.dashboard.confirmed",
  "bot.dashboard.deleted",
  "bot.dashboard.restored",
  "bot.dashboard.revoked",
  "bot.skill.pinned",
  "bot.skill.unpinned",
  "bot.skill.installed",
  "bot.skill.activated",
  "bot.routine.created",
  "bot.routine.updated",
  "bot.routine.deleted",
  "bot.routine.wake_claimed",
] as const;

export type BotEventType = (typeof BOT_EVENT_TYPES)[number];

export type BotEventPayloadMap = {
  [K in BotEventType]: z.infer<(typeof BOT_EVENT_PAYLOADS)[K]>;
};

export type BotEventPayloadInputMap = {
  [K in BotEventType]: z.input<(typeof BOT_EVENT_PAYLOADS)[K]>;
};

export const BotRealtimeEvent = z.discriminatedUnion("type", [
  z.object({ type: z.literal("bot.updated"), payload: BotUpdatedPayload, ts: Timestamp }).strict(),
  z
    .object({
      type: z.literal("bot.status_changed"),
      payload: BotStatusChangedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.approval_created"),
      payload: BotApprovalCreatedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.approval_resolved"),
      payload: BotApprovalResolvedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.estop_changed"),
      payload: BotEstopChangedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.deliverable_sealed"),
      payload: BotDeliverableSealedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.workflow_updated"),
      payload: BotWorkflowUpdatedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.page_updated"),
      payload: BotPageUpdatedPayload,
      ts: Timestamp,
    })
    .strict(),
  z.strictObject({
    type: z.literal("bot.memory.changed"),
    payload: BotMemoryChangedPayload,
    ts: Timestamp,
  }),
  z.strictObject({
    type: z.literal("bot.memory.forgotten"),
    payload: BotMemoryForgottenPayload,
    ts: Timestamp,
  }),
  z.strictObject({
    type: z.literal("bot.memory.expired"),
    payload: BotMemoryExpiredPayload,
    ts: Timestamp,
  }),
  z
    .object({
      type: z.literal("bot.genui_block"),
      payload: BotGenUiBlockPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.chat.delta"),
      payload: BotChatDeltaPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.chat.done"),
      payload: BotChatDonePayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.browser.step"),
      payload: BotBrowserStepEventSchema,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.browser.screenshot"),
      payload: BotBrowserScreenshotEventSchema,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.browser.wall"),
      payload: BotBrowserWallEventSchema,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.dashboard.previewed"),
      payload: BotDashboardPreviewedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.dashboard.confirmed"),
      payload: BotDashboardConfirmedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.dashboard.deleted"),
      payload: BotDashboardDeletedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.dashboard.restored"),
      payload: BotDashboardRestoredPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.dashboard.revoked"),
      payload: BotDashboardRevokedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.skill.pinned"),
      payload: BotSkillPinnedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.skill.unpinned"),
      payload: BotSkillUnpinnedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.skill.installed"),
      payload: BotSkillInstalledPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.skill.activated"),
      payload: BotSkillActivatedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.routine.created"),
      payload: BotRoutineCreatedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.routine.updated"),
      payload: BotRoutineUpdatedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.routine.deleted"),
      payload: BotRoutineDeletedPayload,
      ts: Timestamp,
    })
    .strict(),
  z
    .object({
      type: z.literal("bot.routine.wake_claimed"),
      payload: BotRoutineWakeClaimedPayload,
      ts: Timestamp,
    })
    .strict(),
]);
export type BotRealtimeEvent = z.infer<typeof BotRealtimeEvent>;

/**
 * Untyped row of the append-only `events` table (§6): `seq, session_id, type, payload, ts`.
 * Use `EventEnvelope` to parse it into the typed union.
 */
export const PERSONAL_ASSIST_NOTICE_EVENT_TYPES = [
  "personal_assist.capability_changed",
  "personal_assist.access_revoked",
] as const;
export type PersonalAssistNoticeEventType = (typeof PERSONAL_ASSIST_NOTICE_EVENT_TYPES)[number];

export const PersonalAssistNoticeEnvelope = z.object({
  seq: z.int().nonnegative(),
  sessionId: Id.nullable(),
  type: z.enum(PERSONAL_ASSIST_NOTICE_EVENT_TYPES),
  payload: z.unknown(),
  ts: z.union([Timestamp, z.int().nonnegative()]),
});
export type PersonalAssistNoticeEnvelope = z.infer<typeof PersonalAssistNoticeEnvelope>;

export const TurnProgressEnvelope = z.object({
  type: z.literal("agent.turn.progress"),
  payload: z.object({
    sessionId: Id,
    turnId: z.string().min(1).max(128),
    phase: z.string().max(64).nullish(),
    label: z.string().max(512).nullish(),
  }),
});

export const RoomProgressPayload = z.object({
  roomId: Id,
  chainId: Id.nullish(),
  botId: z.string().min(1).max(128),
  displayName: z.string().max(200).optional(),
  provider: z.string().max(128).optional(),
  model: z.string().max(200).nullable().optional(),
  hop: z.int().nonnegative().optional(),
  maxHops: z.int().nonnegative().optional(),
  phase: z.string().min(1).max(64).optional().default("working"),
  label: z.string().max(512).optional().default(""),
  heartbeat: z.boolean().optional().default(false),
  hasOutput: z.boolean().optional().default(false),
});
export type RoomProgressPayload = z.infer<typeof RoomProgressPayload>;

export const RoomProgressEvent = z.object({
  type: z.literal("room.progress"),
  payload: RoomProgressPayload,
  ts: Timestamp,
});
export type RoomProgressEvent = z.infer<typeof RoomProgressEvent>;

export const RoomProgressEnvelope = z.object({
  seq: z.int().nonnegative(),
  sessionId: Id.nullable(),
  type: z.literal("room.progress"),
  payload: RoomProgressPayload,
  ts: Timestamp,
});
export type RoomProgressEnvelope = z.infer<typeof RoomProgressEnvelope>;

export const WorkflowTrialUpdatedEnvelope = z.object({
  seq: z.int().nonnegative(),
  sessionId: Id.nullable(),
  type: z.literal("workflow.trial.updated"),
  payload: WorkflowTrialUpdatedPayloadSchema,
  ts: z.union([Timestamp, z.int().nonnegative()]),
});
export type WorkflowTrialUpdatedEnvelope = z.infer<typeof WorkflowTrialUpdatedEnvelope>;

const EPHEMERAL_EVENT_TYPES = new Set<string>([
  "agent.turn.progress",
  "bot.chat.progress",
  "room.progress",
  ...PERSONAL_ASSIST_NOTICE_EVENT_TYPES,
]);

export const RawEventEnvelope = z
  .object({
    seq: z.int().nonnegative(),
    sessionId: Id.nullable(),
    type: z.string(),
    payload: z.unknown(),
    ts: z.union([Timestamp, z.int().nonnegative()]),
  })
  .refine((env) => env.seq > 0 || EPHEMERAL_EVENT_TYPES.has(env.type), {
    message: "Only ephemeral events may carry seq 0",
    path: ["seq"],
  });
export type RawEventEnvelope = z.infer<typeof RawEventEnvelope>;

const base = { seq: z.int().positive(), sessionId: Id.nullable(), ts: Timestamp };
const sessionBase = { seq: z.int().positive(), sessionId: Id, ts: Timestamp };

function globalEvent<T extends string, P extends z.ZodType>(type: T, payload: P) {
  return z.object({ ...base, type: z.literal(type), payload });
}

function agentEvent<T extends string, P extends z.ZodType>(type: T, payload: P) {
  return z.object({ ...sessionBase, type: z.literal(`agent.${type}` as `agent.${T}`), payload });
}

/** Prefix used for persisted agent events: `agent.turn.started`, `agent.item.delta`, ... */
export const AGENT_EVENT_PREFIX = "agent.";

/**
 * Typed persisted event. Agent events (§7.3) are stored as `agent.<type>` with the
 * normalized `AgentEvent` as payload; the rest are domain events written by the server
 * in the same transaction as the projections they update.
 */
export const ProviderFailoverEndpoint = z.object({
  provider: z.string().min(1),
  accountId: z.string().nullable().optional(),
  accountLabel: z.string().nullable().optional(),
  model: z.string().nullable().optional(),
});
export type ProviderFailoverEndpoint = z.infer<typeof ProviderFailoverEndpoint>;

export const ProviderFailoverPayload = z.object({
  scope: z.enum(["role", "bot", "session", "af_prestart"]),
  reason: z.string().min(1),
  from: ProviderFailoverEndpoint,
  to: ProviderFailoverEndpoint.nullable(),
  resetsAt: z.string().nullable(),
  targetId: z.string().min(1),
  projectId: Id.nullable(),
});
export type ProviderFailoverPayload = z.infer<typeof ProviderFailoverPayload>;

export const ProviderLimitReachedPayload = z.object({
  sessionId: Id,
  projectId: Id.nullable(),
  provider: ProviderId,
  message: z.string(),
  resetsAt: z.string().nullable(),
  accountId: ProviderAccountId.nullish(),
});
export type ProviderLimitReachedPayload = z.infer<typeof ProviderLimitReachedPayload>;

const AGENT_TURN_SCOPED_TYPES = new Set([
  "turn.started",
  "turn.completed",
  "turn.failed",
  "turn.interrupted",
  "item.started",
  "item.delta",
  "item.updated",
  "item.completed",
]);

function nonEmptyString(value: unknown): string | undefined {
  return typeof value === "string" && value.trim().length > 0 ? value : undefined;
}

function normalizeLegacyEventEnvelope(raw: unknown): unknown {
  if (typeof raw !== "object" || raw === null) return raw;
  const env = raw as Record<string, unknown>;
  const payload = env.payload;
  if (typeof payload !== "object" || payload === null || Array.isArray(payload)) return raw;
  const body = payload as Record<string, unknown>;

  if (typeof env.type === "string" && env.type.startsWith(AGENT_EVENT_PREFIX)) {
    const rawSubType = env.type.slice(AGENT_EVENT_PREFIX.length);
    const isTurnCancelled = rawSubType === "turn.cancelled";
    const subType = isTurnCancelled ? "turn.interrupted" : rawSubType;
    const nextBody: Record<string, unknown> = { ...body };
    if (isTurnCancelled) {
      nextBody.type = "turn.interrupted";
      if (!nonEmptyString(nextBody.reason)) {
        nextBody.reason = "user";
      }
    } else if (!nonEmptyString(nextBody.type)) {
      nextBody.type = subType;
    }
    const turnObj =
      typeof body.turn === "object" && body.turn !== null && !Array.isArray(body.turn)
        ? (body.turn as Record<string, unknown>)
        : null;
    const sessionId =
      nonEmptyString(env.sessionId) ?? nonEmptyString(body.sessionId) ?? env.sessionId;
    if (AGENT_TURN_SCOPED_TYPES.has(subType)) {
      if (!nonEmptyString(nextBody.turnId)) {
        const legacyTurnId = nonEmptyString(turnObj?.id) ?? nonEmptyString(body.turn_id);
        if (legacyTurnId) {
          nextBody.turnId = legacyTurnId;
        }
      }
      if (!nonEmptyString(nextBody.threadId)) {
        const legacyThreadId = nonEmptyString(turnObj?.threadId) ?? nonEmptyString(body.thread_id);
        if (legacyThreadId) {
          nextBody.threadId = legacyThreadId;
        }
      }
    } else if (subType === "usage.updated" && !nonEmptyString(nextBody.threadId)) {
      const legacyThreadId = nonEmptyString(body.thread_id);
      if (legacyThreadId) {
        nextBody.threadId = legacyThreadId;
      }
    }
    if (subType === "turn.started") {
      const kind = nextBody.kind ?? turnObj?.kind;
      if (kind === undefined || kind === null) delete nextBody.kind;
      else nextBody.kind = kind;
    }
    return {
      ...env,
      ...(isTurnCancelled ? { type: "agent.turn.interrupted" } : {}),
      sessionId,
      payload: nextBody,
    };
  }

  if (env.type === "bot.created") {
    return {
      ...env,
      type: "bot.updated",
      payload: { ...body, action: body.action ?? "created" },
    };
  }

  if (env.type === "bots.estop.updated") {
    const { estop, active, ...rest } = body;
    return {
      ...env,
      type: "bot.estop_changed",
      payload: {
        ...rest,
        active: active !== undefined ? active : estop,
      },
    };
  }

  if (env.type === "bot.approval.created") {
    const { actor: _actor, actionId: _actionId, ...rest } = body;
    return { ...env, type: "bot.approval_created", payload: rest };
  }

  if (
    env.type === "bot.approval.approved" ||
    env.type === "bot.approval.denied" ||
    env.type === "bot.approval.consumed"
  ) {
    const status =
      env.type === "bot.approval.approved"
        ? "approved"
        : env.type === "bot.approval.denied"
          ? "denied"
          : "consumed";
    const {
      actionId: _actionId,
      callId: _callId,
      reason: _reason,
      actor,
      approvedBy,
      deniedBy,
      resolvedBy: answeredBy,
      ...rest
    } = body;
    const resolvedBy = answeredBy ?? approvedBy ?? deniedBy ?? actor;
    return {
      ...env,
      type: "bot.approval_resolved",
      payload: {
        ...rest,
        status: rest.status ?? status,
        ...(resolvedBy !== undefined ? { resolvedBy } : {}),
      },
    };
  }

  return raw;
}

const EventEnvelopeUnion = z.discriminatedUnion("type", [
  // Agent events, from runners.
  agentEvent("session.updated", SessionUpdatedEvent),
  agentEvent("thread.started", ThreadStartedEvent),
  agentEvent("turn.started", TurnStartedEvent),
  agentEvent("turn.completed", TurnCompletedEvent),
  agentEvent("turn.failed", TurnFailedEvent),
  agentEvent("turn.interrupted", TurnInterruptedEvent),
  agentEvent("item.started", ItemStartedEvent),
  agentEvent("item.delta", ItemDeltaEvent),
  agentEvent("item.updated", ItemUpdatedEvent),
  agentEvent("item.completed", ItemCompletedEvent),
  agentEvent("usage.updated", UsageUpdatedEvent),
  // Domain events.
  globalEvent("room.completed", z.object({ roomId: Id, chainId: Id.nullish() })),
  globalEvent("room.chain_completed", z.object({ roomId: Id, chainId: Id.nullish() })),
  globalEvent("room.updated", z.object({ roomId: Id, turnSeq: z.number().int().nonnegative() })),
  globalEvent(
    "room.message",
    z.object({
      roomId: Id,
      chainId: Id.nullish(),
      state: z.string(),
      turnSeq: z.number().int().nonnegative(),
      message: z.unknown(),
    }),
  ),
  globalEvent(
    "room.halted",
    z.object({
      roomId: Id,
      state: z.string().optional(),
      reason: z.string().optional(),
      haltReason: z.string().optional(),
      botId: z.string().nullish(),
    }),
  ),
  globalEvent(
    "room.halted_budget",
    z.object({
      roomId: Id,
      chainId: Id.nullish(),
      reason: z.string().optional(),
      haltReason: z.string().optional(),
      botId: z.string().nullish(),
    }),
  ),
  globalEvent(
    "room.halted_loop",
    z.object({
      roomId: Id,
      chainId: Id.nullish(),
      reason: z.string().optional(),
      haltReason: z.string().optional(),
    }),
  ),
  globalEvent("project.created", z.object({ project: Project })),
  globalEvent("project.updated", z.object({ project: Project })),
  globalEvent("project.archived", z.object({ projectId: Id })),
  /** Reassigns a project ID and its references to the AF ID; backfill may preserve the current path and `sortOrder`. */
  globalEvent(
    "project.rekeyed",
    z.object({
      fromId: Id,
      toId: Id,
      path: z.string().min(1).optional(),
      sortOrder: z.int().nonnegative().optional(),
    }),
  ),
  /**
   * The user rearranged the project list (§13). `projectIds` is every non-archived project in
   * its new order; each one's `sortOrder` becomes its index. Archived projects keep theirs.
   */
  globalEvent("projects.reordered", z.object({ projectIds: z.array(Id) })),
  globalEvent("session.created", z.object({ session: Session })),
  /** Any change to a session row, including status transitions. */
  globalEvent("session.updated", z.object({ session: Session, originalProjectId: Id.optional() })),
  globalEvent(
    "session.archived",
    z.object({ sessionId: Id, projectId: Id.nullable().optional(), session: Session }),
  ),
  globalEvent("session.deleted", z.object({ sessionId: Id, projectId: Id.nullable().optional() })),
  globalEvent("inbox.created", z.object({ item: InboxItem })),
  globalEvent("inbox.updated", z.object({ item: InboxItem })),
  globalEvent("automation.saved", z.object({ automation: Automation })),
  globalEvent("automation.deleted", z.object({ automationId: Id })),
  globalEvent("automation_run.updated", z.object({ run: AutomationRun })),
  /**
   * Scheduler state of an automation in a project changed (paused, resumed, next run skipped
   * or advanced, per-project override), or a project's automation switch (`automationId` null).
   * A hint for live views to refetch; the state itself is operational and not projected.
   */
  globalEvent(
    "automation.updated",
    z.object({ automationId: Id.nullable(), projectId: Id.nullable() }),
  ),
  globalEvent(
    "schedule.updated",
    z.object({
      action: z.string().optional(),
      automationId: Id.nullable().optional(),
      projectId: Id.nullable().optional(),
      botId: Id.nullable().optional(),
      routineId: Id.nullable().optional(),
      runId: Id.nullable().optional(),
      paused: z.boolean().nullable().optional(),
      estop: z.boolean().nullable().optional(),
    }),
  ),
  globalEvent("artifact.created", z.object({ artifact: Artifact })),
  globalEvent("settings.updated", z.object({ settings: Settings })),
  /**
   * The server added a runner, or re-registered one with new details (projected into
   * `runners`). The home runner is registered on every start.
   */
  globalEvent("runner.registered", RunnerRegisteredPayload),
  /** A runner's sandbox is gone; its record stays with state `deleted`. */
  globalEvent("runner.deleted", RunnerDeletedPayload),
  /** The server connected to a runner. `id` is its record id (none: the home runner). */
  globalEvent(
    "runner.connected",
    z.object({
      ...RunnerRecordRef,
      runnerId: z.string(),
      version: z.string(),
      protocolVersion: z.int(),
    }),
  ),
  /** The server lost its connection to a runner. `id` is its record id (none: home). */
  globalEvent(
    "runner.disconnected",
    z.object({ ...RunnerRecordRef, runnerId: z.string(), reason: z.string() }),
  ),
  /** The runner started draining (upgrade or shutdown); its sessions resume afterwards. */
  globalEvent(
    "runner.draining",
    z.object({ ...RunnerRecordRef, runnerId: z.string(), reason: z.string() }),
  ),
  /** Progress of a worktree setup command (projected into the session's start metadata). */
  globalEvent("session.setup", z.object({ sessionId: Id, step: SetupStep })),
  /** A turn checkpoint was written (projected into `checkpoints`, used for diffs). */
  globalEvent("checkpoint.created", z.object({ checkpoint: Checkpoint })),
  /** A message was queued behind the running turn. */
  globalEvent("message.queued", z.object({ message: QueuedMessage })),
  /** A queued message left the queue: delivered, dropped (interrupt, stop) or deleted. */
  globalEvent(
    "message.dequeued",
    z.object({ sessionId: Id, messageId: Id, reason: z.enum(["sent", "dropped", "deleted"]) }),
  ),
  /** A queued message's text was edited before delivery; its attachments stay. */
  globalEvent(
    "message.edited",
    z.object({ sessionId: Id, messageId: Id, text: z.string(), at: Timestamp }),
  ),
  /** A typed orchestration notice for a PM or the orchestrator (§8.2). */
  globalEvent("notice.created", z.object({ notice: Notice })),
  /** Notices delivered to their target (a wake, or shown in a digest). */
  globalEvent("notice.delivered", z.object({ noticeIds: z.array(Id), at: Timestamp })),
  /**
   * Delivered notices back to undelivered: the role session's turn that carried them failed, so
   * the next wake carries them again (§8.2).
   */
  globalEvent("notice.returned", z.object({ noticeIds: z.array(Id), at: Timestamp })),
  /** A start request matched running work; persisted with its `conflict` inbox item (§8.4). */
  globalEvent("conflict.created", z.object({ conflict: ConflictRecord })),
  /** A runner terminal exited. */
  globalEvent("pty.exited", z.object({ ptyId: PtyId, exitCode: z.int().nullable() })),
  // GitHub sync (§9); `sessionId` is the PR's linked session when there is one.
  globalEvent("github.synced", GITHUB_EVENT_PAYLOADS["github.synced"]),
  globalEvent("issue.opened", GITHUB_EVENT_PAYLOADS["issue.opened"]),
  globalEvent("issue.labeled", GITHUB_EVENT_PAYLOADS["issue.labeled"]),
  globalEvent("issue.updated", GITHUB_EVENT_PAYLOADS["issue.updated"]),
  globalEvent("issue.commented", GITHUB_EVENT_PAYLOADS["issue.commented"]),
  globalEvent("pr.opened", GITHUB_EVENT_PAYLOADS["pr.opened"]),
  globalEvent("pr.updated", GITHUB_EVENT_PAYLOADS["pr.updated"]),
  globalEvent("pr.review_requested", GITHUB_EVENT_PAYLOADS["pr.review_requested"]),
  globalEvent("pr.checks_passed", GITHUB_EVENT_PAYLOADS["pr.checks_passed"]),
  globalEvent("pr.checks_failed", GITHUB_EVENT_PAYLOADS["pr.checks_failed"]),
  globalEvent("pr.merged", GITHUB_EVENT_PAYLOADS["pr.merged"]),
  globalEvent("pr.closed", GITHUB_EVENT_PAYLOADS["pr.closed"]),
  globalEvent("review.submitted", GITHUB_EVENT_PAYLOADS["review.submitted"]),
  // Factory loop (§10.1): the loop record, work items (with merge checks), daily digests and the
  // lessons its reviewers recorded.
  globalEvent("factory.loop.updated", FACTORY_EVENT_PAYLOADS["factory.loop.updated"]),
  globalEvent("factory.item.updated", FACTORY_EVENT_PAYLOADS["factory.item.updated"]),
  globalEvent("factory.digest.created", FACTORY_EVENT_PAYLOADS["factory.digest.created"]),
  globalEvent("factory.lesson.updated", FACTORY_EVENT_PAYLOADS["factory.lesson.updated"]),
  globalEvent("bot.updated", BOT_EVENT_PAYLOADS["bot.updated"]),
  globalEvent("bot.status_changed", BOT_EVENT_PAYLOADS["bot.status_changed"]),
  globalEvent("bot.approval_created", BOT_EVENT_PAYLOADS["bot.approval_created"]),
  globalEvent("bot.approval_resolved", BOT_EVENT_PAYLOADS["bot.approval_resolved"]),
  globalEvent("bot.estop_changed", BOT_EVENT_PAYLOADS["bot.estop_changed"]),
  globalEvent("bot.deliverable_sealed", BOT_EVENT_PAYLOADS["bot.deliverable_sealed"]),
  globalEvent("bot.workflow_updated", BOT_EVENT_PAYLOADS["bot.workflow_updated"]),
  globalEvent("workflow.trial.updated", WorkflowTrialUpdatedPayloadSchema),
  globalEvent("bot.page_updated", BOT_EVENT_PAYLOADS["bot.page_updated"]),
  globalEvent("bot.memory.changed", BOT_EVENT_PAYLOADS["bot.memory.changed"]),
  globalEvent("bot.memory.forgotten", BOT_EVENT_PAYLOADS["bot.memory.forgotten"]),
  globalEvent("bot.memory.expired", BOT_EVENT_PAYLOADS["bot.memory.expired"]),
  globalEvent("bot.genui_block", BOT_EVENT_PAYLOADS["bot.genui_block"]),
  globalEvent("bot.chat.delta", BOT_EVENT_PAYLOADS["bot.chat.delta"]),
  globalEvent("bot.chat.done", BOT_EVENT_PAYLOADS["bot.chat.done"]),
  globalEvent("bot.browser.step", BOT_EVENT_PAYLOADS["bot.browser.step"]),
  globalEvent("bot.browser.screenshot", BOT_EVENT_PAYLOADS["bot.browser.screenshot"]),
  globalEvent("bot.browser.wall", BOT_EVENT_PAYLOADS["bot.browser.wall"]),
  globalEvent("bot.dashboard.previewed", BOT_EVENT_PAYLOADS["bot.dashboard.previewed"]),
  globalEvent("bot.dashboard.confirmed", BOT_EVENT_PAYLOADS["bot.dashboard.confirmed"]),
  globalEvent("bot.dashboard.deleted", BOT_EVENT_PAYLOADS["bot.dashboard.deleted"]),
  globalEvent("bot.dashboard.restored", BOT_EVENT_PAYLOADS["bot.dashboard.restored"]),
  globalEvent("bot.dashboard.revoked", BOT_EVENT_PAYLOADS["bot.dashboard.revoked"]),
  globalEvent("bot.skill.pinned", BOT_EVENT_PAYLOADS["bot.skill.pinned"]),
  globalEvent("bot.skill.unpinned", BOT_EVENT_PAYLOADS["bot.skill.unpinned"]),
  globalEvent("bot.skill.installed", BOT_EVENT_PAYLOADS["bot.skill.installed"]),
  globalEvent("bot.skill.activated", BOT_EVENT_PAYLOADS["bot.skill.activated"]),
  globalEvent("bot.routine.created", BOT_EVENT_PAYLOADS["bot.routine.created"]),
  globalEvent("bot.routine.updated", BOT_EVENT_PAYLOADS["bot.routine.updated"]),
  globalEvent("bot.routine.deleted", BOT_EVENT_PAYLOADS["bot.routine.deleted"]),
  globalEvent("bot.routine.wake_claimed", BOT_EVENT_PAYLOADS["bot.routine.wake_claimed"]),
  globalEvent("host.mode_changed", HostModeChangedPayload),
  globalEvent("host.resources.changed", HostResourcesChangedPayload),
  globalEvent("qa.result", QaResultEvent),
  globalEvent("provider.failover", ProviderFailoverPayload),
  globalEvent("provider.limit_reached", ProviderLimitReachedPayload),
  globalEvent("session.flow.updated", SessionFlowUpdatedPayload),
  globalEvent("session.work_items.updated", SessionWorkItemsUpdatedPayload),
  globalEvent("session.tool_approval.requested", SessionToolApprovalRequestedPayload),
  globalEvent("session.tool_approval.resolved", SessionToolApprovalResolvedPayload),
  globalEvent("session.needs_input", SessionNeedsInputPayload),
  globalEvent("session.secret_request.updated", SessionSecretRequestUpdatedPayload),
]);
export const EventEnvelope = z.preprocess(normalizeLegacyEventEnvelope, EventEnvelopeUnion);
export type EventEnvelope = z.infer<typeof EventEnvelope>;
export type EventType = EventEnvelope["type"];
/** Narrow an envelope by type: `EventOf<"session.created">`. */
export type EventOf<T extends EventType> = Extract<EventEnvelope, { type: T }>;

type DistributiveOmit<T, K extends PropertyKey> = T extends unknown ? Omit<T, K> : never;
/** An event before the store assigns `seq` and `ts`. */
export type NewEvent = DistributiveOmit<EventEnvelope, "seq" | "ts">;

/** Build the persisted form of an agent event for a session. */
export function agentEventToNewEvent(sessionId: string, event: AgentEvent): NewEvent {
  return {
    sessionId,
    type: `${AGENT_EVENT_PREFIX}${event.type}`,
    payload: event,
  } as NewEvent;
}

/** True when a persisted event carries an agent event payload. */
export function isAgentEnvelope(
  e: EventEnvelope,
): e is Extract<EventEnvelope, { type: `agent.${string}` }> {
  return e.type.startsWith(AGENT_EVENT_PREFIX);
}

const BOT_EVENT_TYPE_SET: ReadonlySet<string> = new Set(BOT_EVENT_TYPES);

export function isBotEnvelope(
  e: EventEnvelope,
): e is Extract<EventEnvelope, { type: BotEventType }> {
  return BOT_EVENT_TYPE_SET.has(e.type);
}
