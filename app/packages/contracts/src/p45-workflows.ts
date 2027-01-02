import { z } from "zod";
import {
  P45_CANONICAL_ACTION_CLASSES,
  type P45ActionClass,
  P45ActionClassSchema,
  Sha256HexSchema,
} from "./bots/schemas";
import { JsonValue } from "./common";

export { P45_CANONICAL_ACTION_CLASSES, type P45ActionClass, P45ActionClassSchema, Sha256HexSchema };

export const P45_WORKFLOW_LIMITS = {
  maxWatchRawBytes: 4_194_304,
  maxWatchFeedItems: 4_096,
  maxWatchJsonDepth: 64,
  maxWatchWatermarkItems: 4_096,
  maxWatchDeltaBytes: 16_384,
  maxWatchConsecutiveErrors: 3,
  maxOutboxAttempts: 5,
  maxOutboxLeaseMs: 300_000,
  maxWorkflowSteps: 64,
  maxTabularInputRows: 10_000,
  maxTabularInputBytes: 4_194_304,
  maxTabularRows: 50,
  handedInputMaxBytes: 8_192,
  maxCatalogAutoLoadTools: 20,
  maxCatalogActiveBytes: 65_536,
  maxCatalogTrackedRuns: 256,
  defaultCatalogTopK: 12,
  defaultCatalogMaxPerGroup: 4,
  maxPlaybookSteps: 64,
  maxPlaybookParameters: 24,
  maxPlaybookCoalesceWindowMs: 5_000,
} as const;

export const NonEmptyIdSchema = z.string().trim().min(1).max(128);

export const OccurrenceSourceSchema = z.enum([
  "schedule",
  "webhook",
  "mcp_event",
  "email",
  "channel",
  "watch",
  "manual",
]);

export type OccurrenceSource = z.infer<typeof OccurrenceSourceSchema>;

export const OccurrenceStateSchema = z.enum([
  "pending",
  "claimed",
  "completed",
  "quiet_skip",
  "failed",
]);

export type OccurrenceState = z.infer<typeof OccurrenceStateSchema>;

export const OutboxDeliveryStateSchema = z.enum(["pending", "claimed", "completed", "failed"]);

export type OutboxDeliveryState = z.infer<typeof OutboxDeliveryStateSchema>;

export const OccurrenceRecordSchema = z.strictObject({
  occurrenceId: Sha256HexSchema,
  botId: NonEmptyIdSchema,
  routineId: NonEmptyIdSchema,
  routineRev: z.number().int().min(1),
  source: OccurrenceSourceSchema,
  externalOccurrenceKey: z.string().min(1).max(512),
  taint: z.union([z.literal(0), z.literal(1)]),
  authorityCeiling: z.number().int().min(0).max(3),
  runId: z.string().uuid(),
  state: OccurrenceStateSchema,
  payloadJson: z.string(),
  createdAt: z.number().int().min(0),
  updatedAt: z.number().int().min(0),
});

export type OccurrenceRecord = z.infer<typeof OccurrenceRecordSchema>;

export const OutboxDeliveryRecordSchema = z.strictObject({
  deliveryId: NonEmptyIdSchema,
  occurrenceId: Sha256HexSchema,
  consumerLeaseOwner: z.string().min(1).max(128).nullable(),
  leaseUntil: z.number().int().min(0).nullable(),
  nextAttemptAt: z.number().int().min(0),
  attempts: z.number().int().min(0),
  maxAttempts: z.number().int().min(1),
  state: OutboxDeliveryStateSchema,
  createdAt: z.number().int().min(0),
  updatedAt: z.number().int().min(0),
});

export type OutboxDeliveryRecord = z.infer<typeof OutboxDeliveryRecordSchema>;

export const WatchCursorRecordSchema = z.strictObject({
  watchId: NonEmptyIdSchema,
  botId: NonEmptyIdSchema,
  routineId: NonEmptyIdSchema,
  baselineRecorded: z.boolean(),
  changeSeq: z.number().int().min(0),
  lastDigestSha256: Sha256HexSchema.nullable(),
  watermark: z.record(z.string(), Sha256HexSchema),
  consecutiveErrors: z.number().int().min(0),
  needsYouCardId: NonEmptyIdSchema.nullable(),
  updatedAt: z.number().int().min(0),
});

export type WatchCursorRecord = z.infer<typeof WatchCursorRecordSchema>;

export const WatchSpecSchema = z.strictObject({
  watchId: NonEmptyIdSchema,
  botId: NonEmptyIdSchema,
  routineId: NonEmptyIdSchema,
  routineRev: z.number().int().min(1),
  sourceUrl: z.string().min(1).max(2_048),
  jsonPointer: z.string().max(512).default(""),
  itemKeyPointer: z.string().max(512).optional(),
  maxDepth: z.number().int().min(1).max(P45_WORKFLOW_LIMITS.maxWatchJsonDepth).default(64),
  maxWatermarkItems: z
    .number()
    .int()
    .min(1)
    .max(P45_WORKFLOW_LIMITS.maxWatchWatermarkItems)
    .default(4_096),
  maxDeltaBytes: z
    .number()
    .int()
    .min(256)
    .max(P45_WORKFLOW_LIMITS.maxWatchDeltaBytes)
    .default(16_384),
  authorityCeiling: z.number().int().min(0).max(1).default(1),
});

export type WatchSpec = z.infer<typeof WatchSpecSchema>;

export const WatchItemDeltaSchema = z.strictObject({
  itemKey: z.string().min(1).max(256),
  itemSha256: Sha256HexSchema,
  item: z.unknown(),
});

export type WatchItemDelta = z.infer<typeof WatchItemDeltaSchema>;

export const WatchEvaluationResultSchema = z.discriminatedUnion("outcome", [
  z.strictObject({
    outcome: z.literal("baseline_recorded"),
    watchId: NonEmptyIdSchema,
    tickResult: z.literal("quiet_skip"),
    itemCount: z.number().int().min(0),
    digestSha256: Sha256HexSchema,
    llmRunsTriggered: z.literal(0),
  }),
  z.strictObject({
    outcome: z.literal("quiet_skip"),
    watchId: NonEmptyIdSchema,
    tickResult: z.literal("quiet_skip"),
    itemCount: z.number().int().min(0),
    digestSha256: Sha256HexSchema,
    llmRunsTriggered: z.literal(0),
  }),
  z.strictObject({
    outcome: z.literal("changed"),
    watchId: NonEmptyIdSchema,
    source: z.literal("watch"),
    taint: z.literal(1),
    authorityCeiling: z.number().int().min(0).max(1),
    occurrenceId: Sha256HexSchema,
    runId: z.string().uuid(),
    deduplicated: z.boolean(),
    addedCount: z.number().int().min(0),
    updatedCount: z.number().int().min(0),
    deltaBytes: z.number().int().min(1).max(P45_WORKFLOW_LIMITS.maxWatchDeltaBytes),
    truncated: z.boolean(),
  }),
  z.strictObject({
    outcome: z.literal("error"),
    watchId: NonEmptyIdSchema,
    code: z.enum([
      "E_WATCH_FETCH_FAILED",
      "E_WATCH_PARSE_FAILED",
      "E_WATCH_DEPTH_EXCEEDED",
      "E_WATCH_PAYLOAD_TOO_LARGE",
    ]),
    consecutiveErrors: z.number().int().min(1),
    needsYouCardCreated: z.boolean(),
    needsYouCardId: NonEmptyIdSchema.nullable(),
  }),
]);

export type WatchEvaluationResult = z.infer<typeof WatchEvaluationResultSchema>;

export const WorkflowStepKindSchema = z.enum([
  "check",
  "file",
  "tabular_query",
  "extract",
  "connector_read",
  "decide_rule",
  "code",
  "ai",
  "bot_turn",
  "review",
  "ask_owner",
  "delegate_af",
]);

export type WorkflowStepKind = z.infer<typeof WorkflowStepKindSchema>;

export const WorkflowRunStatusSchema = z.enum([
  "PENDING",
  "RUNNING",
  "WAITING_HANDOFF",
  "SUCCEEDED",
  "FAILED",
  "CANCELLED",
  "NEEDS_YOU",
]);

export type WorkflowRunStatus = z.infer<typeof WorkflowRunStatusSchema>;

export const HandoffKindSchema = z.enum(["ai", "bot_turn", "review", "ask_owner", "delegate_af"]);

export type HandoffKind = z.infer<typeof HandoffKindSchema>;

export const HandoffStateSchema = z.enum([
  "queued",
  "dispatched",
  "consumed",
  "superseded",
  "expired",
]);

export type HandoffState = z.infer<typeof HandoffStateSchema>;

export const WORKFLOW_PREDICATE_ERROR_CODES = [
  "E_WORKFLOW_PREDICATE_INVALID",
  "E_WORKFLOW_PREDICATE_STATE_MISSING",
  "E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER",
] as const;

export const WorkflowPredicateErrorCodeSchema = z.enum(WORKFLOW_PREDICATE_ERROR_CODES);

export type WorkflowPredicateErrorCode = z.infer<typeof WorkflowPredicateErrorCodeSchema>;

export const PredicateOperatorSchema = z.enum([
  "equals",
  "not_equals",
  "gt",
  "gte",
  "lt",
  "lte",
  "exists",
  "non_empty",
]);

export type PredicateOperator = z.infer<typeof PredicateOperatorSchema>;

const PredicateStateKeySchema = z.string().refine((value) => {
  const length = Array.from(value.trim()).length;
  return length >= 1 && length <= 128;
});

const PredicateNumberSchema = z.number().finite();

export const WorkflowPredicateSchema = z.discriminatedUnion("op", [
  z.strictObject({
    stateKey: PredicateStateKeySchema,
    op: z.literal("equals"),
    expected: JsonValue,
  }),
  z.strictObject({
    stateKey: PredicateStateKeySchema,
    op: z.literal("not_equals"),
    expected: JsonValue,
  }),
  z.strictObject({
    stateKey: PredicateStateKeySchema,
    op: z.literal("gt"),
    expected: PredicateNumberSchema,
  }),
  z.strictObject({
    stateKey: PredicateStateKeySchema,
    op: z.literal("gte"),
    expected: PredicateNumberSchema,
  }),
  z.strictObject({
    stateKey: PredicateStateKeySchema,
    op: z.literal("lt"),
    expected: PredicateNumberSchema,
  }),
  z.strictObject({
    stateKey: PredicateStateKeySchema,
    op: z.literal("lte"),
    expected: PredicateNumberSchema,
  }),
  z.strictObject({
    stateKey: PredicateStateKeySchema,
    op: z.literal("exists"),
  }),
  z.strictObject({
    stateKey: PredicateStateKeySchema,
    op: z.literal("non_empty"),
  }),
]);

export type WorkflowPredicate = z.infer<typeof WorkflowPredicateSchema>;

const utf8Encoder = new TextEncoder();

export const WorkflowStepSpecSchema = z.discriminatedUnion("kind", [
  z.strictObject({
    kind: z.literal("check"),
    stepName: NonEmptyIdSchema,
    predicate: WorkflowPredicateSchema,
    outputKey: z.string().min(1).max(128).optional(),
  }),
  z.strictObject({
    kind: z.literal("file"),
    stepName: NonEmptyIdSchema,
    relPath: z
      .string()
      .min(1)
      .max(256)
      .regex(/^(?!\/)(?![A-Za-z]:)(?!.*(^|\/)\.\.(\/|$))(?!.*\\)[^\0]+$/),
    mode: z.enum(["read", "write"]),
    contentFromStateKey: z.string().min(1).max(128).optional(),
    outputKey: z.string().min(1).max(128),
  }),
  z.strictObject({
    kind: z.literal("tabular_query"),
    stepName: NonEmptyIdSchema,
    inputFormat: z.enum(["csv", "json"]),
    sourceStateKey: z.string().min(1).max(128),
    sql: z.string().min(1).max(2_048),
    maxRows: z.number().int().min(1).max(P45_WORKFLOW_LIMITS.maxTabularRows).default(50),
    maxOutputBytes: z
      .number()
      .int()
      .min(64)
      .max(P45_WORKFLOW_LIMITS.handedInputMaxBytes)
      .default(P45_WORKFLOW_LIMITS.handedInputMaxBytes),
    outputKey: z.string().min(1).max(128),
  }),
  z.strictObject({
    kind: z.literal("extract"),
    stepName: NonEmptyIdSchema,
    sourceStateKey: z.string().min(1).max(128),
    pointer: z
      .string()
      .min(1)
      .refine(
        (raw) =>
          raw.trim() === raw &&
          utf8Encoder.encode(raw).length <= 256 &&
          /^\/(?:[^~]|~[01])*$/.test(raw),
        {
          message:
            "extract.pointer must be a valid RFC 6901 JSON Pointer starting with '/' and at most 256 UTF-8 bytes",
        },
      ),
    valueType: z.enum(["string", "number", "boolean", "array", "object"]),
    maxBytes: z.number().int().min(1).max(65_536).nullable().optional(),
    outputKey: z.string().min(1).max(128),
  }),
  z.strictObject({
    kind: z.literal("connector_read"),
    stepName: NonEmptyIdSchema,
    connectorId: NonEmptyIdSchema,
    operation: NonEmptyIdSchema,
    params: z.record(z.string(), z.unknown()).default({}),
    outputKey: z.string().min(1).max(128),
  }),
  z.strictObject({
    kind: z.literal("decide_rule"),
    stepName: NonEmptyIdSchema,
    predicate: WorkflowPredicateSchema,
    thenNextIndex: z.number().int().min(1),
    elseNextIndex: z.number().int().min(1),
  }),
  z.strictObject({
    kind: z.literal("code"),
    stepName: NonEmptyIdSchema,
    command: z.literal("links.check"),
    sourceStateKey: z.string().min(1).max(128).optional(),
    scratchSubdir: z
      .string()
      .min(1)
      .max(128)
      .regex(/^(?!\/)(?!.*\.\.)[a-zA-Z0-9._/-]+$/)
      .optional(),
    deadlineMs: z.number().int().min(1_000).max(3_600_000).optional(),
    outputKey: z.string().min(1).max(128),
  }),
  z.strictObject({
    kind: z.literal("ai"),
    stepName: NonEmptyIdSchema,
    goalPrompt: z.string().min(1).max(2_048),
    inputStateKeys: z.array(z.string().min(1).max(128)).max(16).default([]),
    deadlineMs: z.number().int().min(1_000).max(3_600_000).default(300_000),
    outputKey: z.string().min(1).max(128),
  }),
  z.strictObject({
    kind: z.literal("bot_turn"),
    stepName: NonEmptyIdSchema,
    assigneeBotId: NonEmptyIdSchema,
    goalPrompt: z.string().min(1).max(2_048),
    inputStateKeys: z
      .array(
        z
          .string()
          .min(1)
          .refine((k) => k.trim().length > 0 && k !== "botRunId", {
            message: "inputStateKeys entries must be non-empty and not 'botRunId'",
          }),
      )
      .optional(),
    outputSchema: z
      .strictObject({
        type: z.literal("object"),
        required: z.array(z.string().min(1)).optional(),
      })
      .optional(),
    deadlineMs: z.number().int().min(1_000).max(3_600_000).optional(),
    outputKey: z.string().min(1).max(128),
  }),
  z.strictObject({
    kind: z.literal("review"),
    stepName: NonEmptyIdSchema,
    goalPrompt: z.string().min(1).max(2_048),
    inputStateKeys: z.array(z.string().min(1).max(128)).max(16).default([]),
    deadlineMs: z.number().int().min(1_000).max(3_600_000).default(300_000),
    outputKey: z.string().min(1).max(128),
    approvalLabel: z.string().trim().min(1).max(160).optional(),
  }),
  z.strictObject({
    kind: z.literal("ask_owner"),
    stepName: NonEmptyIdSchema,
    question: z.string().min(1).max(1_024),
    inputStateKeys: z.array(z.string().min(1).max(128)).max(16).default([]),
    deadlineMs: z.number().int().min(1_000).max(86_400_000).default(1_800_000),
    outputKey: z.string().min(1).max(128),
    approvalLabel: z.string().trim().min(1).max(160).optional(),
  }),
  z.strictObject({
    kind: z.literal("delegate_af"),
    stepName: NonEmptyIdSchema,
    repoId: NonEmptyIdSchema,
    taskSummary: z.string().min(1).max(2_048),
    inputStateKeys: z.array(z.string().min(1).max(128)).max(16).default([]),
    deadlineMs: z.number().int().min(1_000).max(86_400_000).default(3_600_000),
    outputKey: z.string().min(1).max(128),
    approvalLabel: z.string().trim().min(1).max(160).optional(),
  }),
]);

export type WorkflowStepSpec = z.infer<typeof WorkflowStepSpecSchema>;

const KNOWN_WORKFLOW_STEP_KINDS = new Set<string>(WorkflowStepKindSchema.options);

const UnknownWorkflowStepSpecSchema = z
  .looseObject({
    kind: z.string().min(1),
    stepName: NonEmptyIdSchema.optional(),
  })
  .refine((step) => !KNOWN_WORKFLOW_STEP_KINDS.has(step.kind), {
    message: "Known workflow step kinds must match their strict schema",
  });

const StoredWorkflowStepSpecSchema = z.union([
  WorkflowStepSpecSchema,
  UnknownWorkflowStepSpecSchema,
]);

export const WorkflowTriggerSchema = z.discriminatedUnion("type", [
  z.strictObject({ type: z.literal("manual") }),
  z.strictObject({
    type: z.literal("schedule"),
    cron: z.string().trim().min(1).max(120),
    timezone: z.string().trim().min(1).max(64).optional(),
  }),
  z.strictObject({
    type: z.literal("watch"),
    watchId: NonEmptyIdSchema,
  }),
  z.strictObject({
    type: z.literal("event"),
    event: z.string().trim().min(1).max(128),
  }),
]);

export type WorkflowTrigger = z.infer<typeof WorkflowTriggerSchema>;

function validateWorkflowDecideRuleJumps(
  steps: ReadonlyArray<{
    readonly kind: string;
    readonly thenNextIndex?: number;
    readonly elseNextIndex?: number;
  }>,
  ctx: z.RefinementCtx,
): void {
  const stepCount = steps.length;
  for (let i = 0; i < stepCount; i += 1) {
    const step = steps[i];
    if (
      step?.kind !== "decide_rule" ||
      typeof step.thenNextIndex !== "number" ||
      typeof step.elseNextIndex !== "number"
    ) {
      continue;
    }
    if (step.thenNextIndex <= i || step.thenNextIndex > stepCount) {
      ctx.addIssue({
        code: "custom",
        path: ["steps", i, "thenNextIndex"],
        message: "decide_rule thenNextIndex must point strictly forward within workflow bounds",
      });
    }
    if (step.elseNextIndex <= i || step.elseNextIndex > stepCount) {
      ctx.addIssue({
        code: "custom",
        path: ["steps", i, "elseNextIndex"],
        message: "decide_rule elseNextIndex must point strictly forward within workflow bounds",
      });
    }
    const maxJump = Math.max(step.thenNextIndex, step.elseNextIndex);
    for (let skipped = i + 1; skipped < maxJump && skipped < stepCount; skipped += 1) {
      if (steps[skipped]?.kind === "check") {
        ctx.addIssue({
          code: "custom",
          path: ["steps", i],
          message: "decide_rule may not jump over a mandatory check step",
        });
      }
    }
  }
}

export const WorkflowDefinitionSchema = z
  .strictObject({
    workflowId: NonEmptyIdSchema,
    version: z.number().int().min(1),
    botId: NonEmptyIdSchema,
    name: z.string().trim().min(1).max(160).optional(),
    description: z.string().max(1_024).optional(),
    enabled: z.boolean().optional(),
    trigger: WorkflowTriggerSchema.optional(),
    skillIds: z.array(NonEmptyIdSchema).max(24).optional(),
    steps: z.array(WorkflowStepSpecSchema).min(1).max(P45_WORKFLOW_LIMITS.maxWorkflowSteps),
  })
  .superRefine((def, ctx) => validateWorkflowDecideRuleJumps(def.steps, ctx));

export type WorkflowDefinition = z.infer<typeof WorkflowDefinitionSchema>;

const StoredWorkflowDefinitionSchema = z
  .strictObject({
    workflowId: NonEmptyIdSchema,
    version: z.number().int().min(1),
    botId: NonEmptyIdSchema,
    name: z.string().trim().min(1).max(160).optional(),
    description: z.string().max(1_024).optional(),
    enabled: z.boolean().optional(),
    trigger: WorkflowTriggerSchema.optional(),
    skillIds: z.array(NonEmptyIdSchema).max(24).optional(),
    steps: z.array(StoredWorkflowStepSpecSchema).min(1).max(P45_WORKFLOW_LIMITS.maxWorkflowSteps),
  })
  .superRefine((def, ctx) => validateWorkflowDecideRuleJumps(def.steps, ctx));

export const WorkflowHandoffRecordSchema = z.strictObject({
  handoffId: NonEmptyIdSchema,
  workflowRunId: NonEmptyIdSchema,
  stepIndex: z.number().int().min(0),
  generation: z.number().int().min(1),
  kind: HandoffKindSchema,
  tokenSha256: Sha256HexSchema,
  goalJson: z.string(),
  deadlineAt: z.number().int().min(0),
  state: HandoffStateSchema,
  escalationCardId: NonEmptyIdSchema.nullable(),
  resultJson: z.string().nullable(),
  createdAt: z.number().int().min(0),
  updatedAt: z.number().int().min(0),
});

export type WorkflowHandoffRecord = z.infer<typeof WorkflowHandoffRecordSchema>;

export const WorkflowDelegationStatusSchema = z.enum([
  "PENDING",
  "SUBMITTED",
  "RUNNING",
  "NEEDS_YOU",
  "DONE_VERIFIED",
  "FAILED",
  "CANCELLED",
]);

export type WorkflowDelegationStatus = z.infer<typeof WorkflowDelegationStatusSchema>;

export const WorkflowDelegationProgressSchema = z.strictObject({
  stepIndex: z.number().int().min(0),
  generation: z.number().int().min(1),
  delegationStatus: WorkflowDelegationStatusSchema,
  afRunId: NonEmptyIdSchema.optional(),
  verificationPending: z.boolean(),
  reason: z.string().max(256).optional(),
});

export type WorkflowDelegationProgress = z.infer<typeof WorkflowDelegationProgressSchema>;

export const WorkflowRunRecordSchema = z.strictObject({
  workflowRunId: NonEmptyIdSchema,
  workflowId: NonEmptyIdSchema,
  definitionVersion: z.number().int().min(1),
  definitionSha256: Sha256HexSchema,
  botId: NonEmptyIdSchema,
  status: WorkflowRunStatusSchema,
  stepCount: z.number().int().min(1),
  completedSteps: z.number().int().min(0),
  currentStepIndex: z.number().int().min(0),
  stateSeq: z.number().int().min(0),
  stateJson: z.string(),
  stateSha256: Sha256HexSchema,
  taint: z.union([z.literal(0), z.literal(1)]),
  authorityCeiling: z.number().int().min(0).max(3),
  policyEpoch: z.number().int().min(1),
  createdAt: z.number().int().min(0),
  updatedAt: z.number().int().min(0),
  runNumber: z.number().int().min(1).nullable().optional(),
  delegation: WorkflowDelegationProgressSchema.optional(),
  verifiedStepIndexes: z.array(z.number().int().min(0)).optional(),
});

export type WorkflowRunRecord = z.infer<typeof WorkflowRunRecordSchema>;

export const WorkflowDefinitionRecordSchema = z.strictObject({
  workflowId: NonEmptyIdSchema,
  botId: NonEmptyIdSchema,
  version: z.number().int().min(1),
  definitionSha256: Sha256HexSchema,
  behaviorSha256: Sha256HexSchema.optional(),
  name: z.string().trim().min(1).max(160),
  description: z.string().max(1_024),
  enabled: z.boolean(),
  trigger: WorkflowTriggerSchema,
  skillIds: z.array(NonEmptyIdSchema).max(24),
  definition: StoredWorkflowDefinitionSchema,
  createdAt: z.number().int().min(0),
  updatedAt: z.number().int().min(0),
});

export type WorkflowDefinitionRecord = z.infer<typeof WorkflowDefinitionRecordSchema>;

export const WorkflowStepDisplayStateSchema = z.enum([
  "succeeded",
  "failed",
  "running",
  "skipped",
  "not_run",
  "awaiting_approval",
  "cancelled",
]);

export type WorkflowStepDisplayState = z.infer<typeof WorkflowStepDisplayStateSchema>;

export const WorkflowRunSnapshotNodeSchema = z.strictObject({
  nodeId: z.string().min(1),
  stepIndex: z.number().int().min(0),
  stepName: z.string(),
  kind: z.string().min(1),
  outputKey: z.string().nullable().optional(),
  branchCount: z.number().int().min(0),
  displayState: WorkflowStepDisplayStateSchema,
  thenNextIndex: z.number().int().min(0).optional(),
  elseNextIndex: z.number().int().min(0).optional(),
});

export type WorkflowRunSnapshotNode = z.infer<typeof WorkflowRunSnapshotNodeSchema>;

export const WorkflowRunSnapshotSchema = z.strictObject({
  version: z.number().int().min(1),
  definitionSha256: Sha256HexSchema,
  behaviorSha256: Sha256HexSchema,
  nodes: z.array(WorkflowRunSnapshotNodeSchema),
});

export type WorkflowRunSnapshot = z.infer<typeof WorkflowRunSnapshotSchema>;

export const WorkflowStepExecutionRecordSchema = z.strictObject({
  workflowRunId: NonEmptyIdSchema.optional(),
  stepIndex: z.number().int().min(0),
  nodeId: z.string().min(1).optional(),
  attempt: z.number().int().min(1),
  stepName: z.string().optional(),
  kind: z.string().min(1),
  status: z.enum(["succeeded", "failed", "waiting_handoff", "skipped", "rejected"]),
  displayState: WorkflowStepDisplayStateSchema.optional(),
  outputKey: z.string().nullable().optional(),
  inputSha256: z.string().optional(),
  outputSha256: z.string().optional(),
  inputSummary: z.string().optional(),
  outputSummary: z.string().optional(),
  reasonCode: z.string().nullable().optional(),
  branchCount: z.number().int().min(0).optional(),
  output: z.unknown().optional(),
  llmCalls: z.number().int().min(0),
  outputJson: z.string(),
  startedAt: z.number().int().min(0),
  endedAt: z.number().int().min(0),
});

export type WorkflowStepExecutionRecord = z.infer<typeof WorkflowStepExecutionRecordSchema>;

export const WorkflowTrialStatusSchema = z.enum([
  "drafting",
  "awaiting_confirmation",
  "running",
  "repairing",
  "confirming",
  "passed",
  "adopted",
  "needs_human_review",
  "exhausted",
  "blocked",
  "cancelled",
  "interrupted",
  "expired",
  "failed",
]);

export type WorkflowTrialStatus = z.infer<typeof WorkflowTrialStatusSchema>;

export const WorkflowTrialToolEntrySchema = z.object({
  toolId: z.string().min(1),
  actionClass: z.string().nullable().optional(),
  decision: z.string().min(1),
  trialMode: z.string().min(1),
  reason: z.string().nullable().optional(),
});

export type WorkflowTrialToolEntry = z.infer<typeof WorkflowTrialToolEntrySchema>;

export const WorkflowTrialToolCatalogSchema = z.object({
  schema: z.number().int().min(1),
  catalogVersion: z.number().int().min(1),
  botId: NonEmptyIdSchema,
  projectId: z.string().nullable().optional(),
  triggerProfile: z.string().min(1),
  policyEpoch: z.number().int().min(0),
  tools: z.array(WorkflowTrialToolEntrySchema),
  toolsSha256: Sha256HexSchema,
  botPolicyPins: z.unknown().nullable().optional(),
  requiresHoldout: z.boolean().optional(),
});

export type WorkflowTrialToolCatalog = z.infer<typeof WorkflowTrialToolCatalogSchema>;

export const WorkflowTrialReceiptVerdictSchema = z.enum([
  "passed_wiring_only",
  "passed_with_simulation",
]);

export type WorkflowTrialReceiptVerdict = z.infer<typeof WorkflowTrialReceiptVerdictSchema>;

export const WorkflowTrialReceiptBadgeStatusSchema = z.enum(["valid", "stale", "expired"]);

export type WorkflowTrialReceiptBadgeStatus = z.infer<typeof WorkflowTrialReceiptBadgeStatusSchema>;

export const WorkflowTrialReceiptSchema = z.object({
  schema: z.number().int().min(1).optional(),
  receiptId: NonEmptyIdSchema,
  trialId: NonEmptyIdSchema,
  botId: NonEmptyIdSchema,
  workflowId: NonEmptyIdSchema.nullable().optional(),
  verdict: z.string().min(1),
  behaviorSha256: Sha256HexSchema,
  lockedSpecSha256: Sha256HexSchema,
  toolsSha256: Sha256HexSchema,
  engineVersion: z.number().int().min(1).optional(),
  policyEpoch: z.number().int().min(0),
  generation: z.number().int().min(1),
  triggerProfile: z.string().optional(),
  evidence: z
    .object({
      real: z.number().int().min(0).optional(),
      overlay: z.number().int().min(0).optional(),
      assumed: z.number().int().min(0).optional(),
      simulated: z.number().int().min(0).optional(),
      notReached: z.number().int().min(0).optional(),
      taint: z.number().int().min(0).optional(),
      authorityCeiling: z.number().int().min(0).optional(),
    })
    .optional(),
  attempts: z.number().int().min(0).optional(),
  inputCoverage: z.string().optional(),
  modelCalls: z.number().int().min(0).optional(),
  botPolicyPins: z.unknown().nullable().optional(),
  receiptSha256: Sha256HexSchema,
  issuedAt: z.number().int().min(0),
  adoptionExpiresAt: z.number().int().min(0),
  badgeExpiresAt: z.number().int().min(0),
  consumedAt: z.number().int().min(0).nullable().optional(),
  consumed: z.boolean(),
  adoptionExpired: z.boolean(),
  status: z.string().min(1),
  isRunDoneTruth: z.boolean(),
});

export type WorkflowTrialReceipt = z.infer<typeof WorkflowTrialReceiptSchema>;

export const WorkflowTrialStepSchema = z.object({
  attempt: z.number().int().min(1),
  inputRole: z.string().min(1),
  index: z.number().int().min(0),
  kind: z.string().min(1),
  name: z.string(),
  evidence: z.string().min(1),
  state: z.string().min(1),
  inputSha256: z.string(),
  output: z.unknown().optional(),
  errorCode: z.string().nullable().optional(),
  startedAt: z.number().int().min(0),
  endedAt: z.number().int().min(0),
});

export type WorkflowTrialStep = z.infer<typeof WorkflowTrialStepSchema>;

export const WorkflowTrialAttemptSchema = z.object({
  attempt: z.number().int().min(1),
  inputRole: z.string().min(1),
  steps: z.array(z.unknown()).optional(),
  behaviorSha256: z.string(),
  status: z.string().min(1),
  observation: z.unknown().nullable().optional(),
  evidence: z.array(z.unknown()).optional(),
  acceptance: z.array(z.unknown()).optional(),
  startedAt: z.number().int().min(0),
  endedAt: z.number().int().min(0).nullable().optional(),
});

export type WorkflowTrialAttempt = z.infer<typeof WorkflowTrialAttemptSchema>;

export const WorkflowTrialEffectSchema = z.object({
  attempt: z.number().int().min(1),
  inputRole: z.string().min(1),
  stepIndex: z.number().int().min(0),
  effectIndex: z.number().int().min(0),
  generation: z.number().int().min(1),
  effectKind: z.string().min(1),
  disposition: z.string().min(1),
  targetLabel: z.string(),
  payloadSha256: z.string(),
  payloadBytes: z.number().int().min(0),
  dispatchable: z.boolean(),
  capturedAt: z.number().int().min(0),
});

export type WorkflowTrialEffect = z.infer<typeof WorkflowTrialEffectSchema>;

export const WorkflowTrialRecordSchema = z.object({
  trialId: NonEmptyIdSchema,
  botId: NonEmptyIdSchema,
  projectId: z.string().nullable().optional(),
  requestId: z.string().min(1),
  sourceWorkflowId: NonEmptyIdSchema.nullable().optional(),
  sourceExpectedVersion: z.number().int().min(1).nullable().optional(),
  sourceExpectedSha256: z.string().nullable().optional(),
  status: z.string().min(1),
  reasonCode: z.string().nullable().optional(),
  revision: z.number().int().min(1),
  generation: z.number().int().min(1),
  attempt: z.number().int().min(0),
  triggerProfile: z.string().min(1),
  policyEpoch: z.number().int().min(0),
  tools: WorkflowTrialToolCatalogSchema.partial().optional(),
  toolsSha256: Sha256HexSchema,
  draftDefinition: z.record(z.string(), z.unknown()).nullable().optional(),
  lockedSpec: z.record(z.string(), z.unknown()).nullable().optional(),
  lockedSpecSha256: Sha256HexSchema.nullable().optional(),
  usage: z.object({
    modelCalls: z.number().int().min(0),
    tokens: z.number().int().min(0).nullable().optional(),
    elapsedMs: z.number().int().min(0).nullable().optional(),
  }),
  deadlineAt: z.number().int().min(0).nullable().optional(),
  steps: z.array(WorkflowTrialStepSchema),
  attempts: z.array(WorkflowTrialAttemptSchema),
  effects: z.array(WorkflowTrialEffectSchema),
  verifiedTrialReceipt: WorkflowTrialReceiptSchema.nullable().optional(),
  nextAction: z.string().min(1),
  isRunDoneTruth: z.boolean(),
  createdAt: z.number().int().min(0),
  updatedAt: z.number().int().min(0),
});

export type WorkflowTrialRecord = z.infer<typeof WorkflowTrialRecordSchema>;

export const WorkflowTrialDetailResponseSchema = z.object({
  trial: WorkflowTrialRecordSchema,
});

export type WorkflowTrialDetailResponse = z.infer<typeof WorkflowTrialDetailResponseSchema>;

export const WorkflowTrialAdoptResponseSchema = z.object({
  workflow: z.record(z.string(), z.unknown()),
  receipt: WorkflowTrialReceiptSchema,
  trialId: NonEmptyIdSchema,
  revision: z.number().int().min(1),
  status: z.string().min(1),
});

export type WorkflowTrialAdoptResponse = z.infer<typeof WorkflowTrialAdoptResponseSchema>;

export const WorkflowTrialDeleteResponseSchema = z.object({
  deleted: z.boolean(),
  trialId: NonEmptyIdSchema,
  botId: NonEmptyIdSchema,
});

export type WorkflowTrialDeleteResponse = z.infer<typeof WorkflowTrialDeleteResponseSchema>;

export const WorkflowTrialUpdatedPayloadSchema = z.object({
  projectId: z.string().nullable().optional(),
  botId: NonEmptyIdSchema,
  trialId: NonEmptyIdSchema,
  revision: z.number().int().min(1),
  status: z.string().min(1),
  attempt: z.number().int().min(1).optional(),
  stepIndex: z.number().int().min(0).optional(),
  stepState: z.string().min(1).optional(),
});

export type WorkflowTrialUpdatedPayload = z.infer<typeof WorkflowTrialUpdatedPayloadSchema>;

export const PlaybookStatusSchema = z.enum([
  "draft",
  "dry_run_passed",
  "dry_run_failed",
  "owner_approved",
  "needs_reteach",
  "archived",
]);

export type PlaybookStatus = z.infer<typeof PlaybookStatusSchema>;

export const PlaybookSurfaceSchema = z.enum(["browser", "desktop", "connector", "file"]);

export type PlaybookSurface = z.infer<typeof PlaybookSurfaceSchema>;

export const PlaybookParameterSchema = z.strictObject({
  name: z.string().regex(/^[a-z][a-z0-9_]{0,47}$/),
  kind: z.enum(["string", "number", "date", "url", "enum"]),
  required: z.boolean(),
  description: z.string().min(1).max(200),
  redactedExample: z.string().max(128),
});

export type PlaybookParameter = z.infer<typeof PlaybookParameterSchema>;

export const PlaybookStructuralTargetSchema = z.strictObject({
  surface: PlaybookSurfaceSchema,
  role: z.string().min(1).max(64),
  ariaName: z.string().max(160).optional(),
  testId: z.string().max(128).optional(),
  urlPattern: z.string().min(1).max(512),
});

export type PlaybookStructuralTarget = z.infer<typeof PlaybookStructuralTargetSchema>;

export const RawTeachEventSchema = z.strictObject({
  timestampMs: z.number().int().min(0),
  surface: PlaybookSurfaceSchema,
  action: z.enum(["click", "type", "select", "scroll", "navigate", "submit"]),
  role: z.string().min(1).max(64),
  ariaName: z.string().max(160).optional(),
  testId: z.string().max(128).optional(),
  url: z.string().min(1).max(2_048),
  value: z.string().max(4_096).optional(),
  fieldName: z.string().max(128).optional(),
  sensitiveField: z.boolean().optional(),
  expectedPostcondition: z.string().min(1).max(256).optional(),
});

export type RawTeachEvent = z.infer<typeof RawTeachEventSchema>;

export const PlaybookStepSchema = z.strictObject({
  stepIndex: z.number().int().min(0),
  action: z.enum(["click", "type", "select", "scroll", "navigate", "submit"]),
  target: PlaybookStructuralTargetSchema,
  valueTemplate: z.string().max(512).optional(),
  parameterName: z
    .string()
    .regex(/^[a-z][a-z0-9_]{0,47}$/)
    .optional(),
  expectedPostcondition: z.string().min(1).max(256),
  coalescedCount: z.number().int().min(1),
});

export type PlaybookStep = z.infer<typeof PlaybookStepSchema>;

export const PlaybookRecordSchema = z.strictObject({
  playbookId: NonEmptyIdSchema,
  botId: NonEmptyIdSchema,
  name: z.string().min(1).max(120),
  revision: z.number().int().min(1),
  status: PlaybookStatusSchema,
  parameters: z.array(PlaybookParameterSchema).max(P45_WORKFLOW_LIMITS.maxPlaybookParameters),
  steps: z.array(PlaybookStepSchema).min(1).max(P45_WORKFLOW_LIMITS.maxPlaybookSteps),
  playbookSha256: Sha256HexSchema,
  lastDryRunStatus: z.enum(["passed", "failed"]).nullable(),
  dryRunRevision: z.number().int().min(1).nullable(),
  approvalId: NonEmptyIdSchema.nullable(),
  supervisedFirstRunCompleted: z.boolean(),
  createdAt: z.number().int().min(0),
  updatedAt: z.number().int().min(0),
});

export type PlaybookRecord = z.infer<typeof PlaybookRecordSchema>;

export const CatalogMetaToolNameSchema = z.enum([
  "catalog_search",
  "catalog_load",
  "catalog_execute",
]);

export type CatalogMetaToolName = z.infer<typeof CatalogMetaToolNameSchema>;

export const StaticMetaToolSchema = z.strictObject({
  name: CatalogMetaToolNameSchema,
  description: z.string().min(1),
  inputSchema: z.record(z.string(), z.unknown()),
});

export type StaticMetaTool = z.infer<typeof StaticMetaToolSchema>;

function deepFreeze<T>(value: T): T {
  if (value !== null && typeof value === "object") {
    Object.freeze(value);
    for (const prop of Object.values(value as Record<string, unknown>)) {
      if (prop !== null && typeof prop === "object" && !Object.isFrozen(prop)) {
        deepFreeze(prop);
      }
    }
  }
  return value;
}

export const STATIC_CATALOG_META_TOOLS: ReadonlyArray<StaticMetaTool> = deepFreeze([
  {
    name: "catalog_search",
    description: "Search registered bot tools with group fairness without mutating tool schemas.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["query"],
      properties: {
        query: { type: "string", minLength: 1, maxLength: 256 },
        topK: { type: "integer", minimum: 1, maximum: 24 },
        maxPerGroup: { type: "integer", minimum: 1, maximum: 12 },
      },
    },
  },
  {
    name: "catalog_load",
    description: "Load exact tool JSON schemas into tool output (append-only, KV-cache safe).",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["toolNames"],
      properties: {
        toolNames: {
          type: "array",
          minItems: 1,
          maxItems: 12,
          items: { type: "string", minLength: 1, maxLength: 128 },
        },
      },
    },
  },
  {
    name: "catalog_execute",
    description:
      "Execute a loaded tool after live grant, Zod schema, and PolicyPort re-validation.",
    inputSchema: {
      type: "object",
      additionalProperties: false,
      required: ["toolName", "args"],
      properties: {
        toolName: { type: "string", minLength: 1, maxLength: 128 },
        args: { type: "object" },
      },
    },
  },
]);

export const CatalogSearchRequestSchema = z.strictObject({
  query: z.string().min(1).max(256),
  topK: z.number().int().min(1).max(24).default(P45_WORKFLOW_LIMITS.defaultCatalogTopK),
  maxPerGroup: z
    .number()
    .int()
    .min(1)
    .max(12)
    .default(P45_WORKFLOW_LIMITS.defaultCatalogMaxPerGroup),
});

export type CatalogSearchRequest = z.infer<typeof CatalogSearchRequestSchema>;

export const CatalogLoadRequestSchema = z.strictObject({
  runId: NonEmptyIdSchema,
  toolNames: z.array(NonEmptyIdSchema).min(1).max(12),
});

export type CatalogLoadRequest = z.infer<typeof CatalogLoadRequestSchema>;

export const CatalogExecuteRequestSchema = z.strictObject({
  runId: NonEmptyIdSchema,
  botId: NonEmptyIdSchema,
  toolName: NonEmptyIdSchema,
  args: z.record(z.string(), z.unknown()),
  taint: z.union([z.literal(0), z.literal(1)]),
  policyEpoch: z.number().int().min(1),
});

export type CatalogExecuteRequest = z.infer<typeof CatalogExecuteRequestSchema>;
