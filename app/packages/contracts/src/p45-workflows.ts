import { z } from "zod";

export const P45_CANONICAL_ACTION_CLASSES = [
  "read_local",
  "read_remote_verified",
  "read_remote",
  "draft_local",
  "write_scoped",
  "write_external",
  "send",
  "financial",
  "destructive",
  "bot_contact",
  "credential_fill",
  "af_delegate",
] as const;

export const P45ActionClassSchema = z.enum(P45_CANONICAL_ACTION_CLASSES);

export type P45ActionClass = z.infer<typeof P45ActionClassSchema>;

export const P45_WORKFLOW_LIMITS = {
  maxWatchJsonDepth: 64,
  maxWatchWatermarkItems: 4_096,
  maxWatchDeltaBytes: 16_384,
  maxWatchConsecutiveErrors: 3,
  maxWorkflowSteps: 64,
  maxTabularRows: 50,
  handedInputMaxBytes: 8_192,
  maxCatalogAutoLoadTools: 20,
  maxCatalogActiveBytes: 65_536,
  defaultCatalogTopK: 12,
  defaultCatalogMaxPerGroup: 4,
  maxPlaybookSteps: 64,
  maxPlaybookParameters: 24,
  maxOutboxLeaseMs: 300_000,
} as const;

export const Sha256HexSchema = z.string().regex(/^[0-9a-f]{64}$/);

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
  attempts: z.number().int().min(0),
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
    code: z.enum(["E_WATCH_FETCH_FAILED", "E_WATCH_PARSE_FAILED", "E_WATCH_DEPTH_EXCEEDED"]),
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
  "connector_read",
  "decide_rule",
  "code",
  "ai",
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

export const HandoffKindSchema = z.enum(["ai", "review", "ask_owner", "delegate_af"]);

export type HandoffKind = z.infer<typeof HandoffKindSchema>;

export const HandoffStateSchema = z.enum([
  "queued",
  "dispatched",
  "consumed",
  "superseded",
  "expired",
]);

export type HandoffState = z.infer<typeof HandoffStateSchema>;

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

export const WorkflowPredicateSchema = z.strictObject({
  stateKey: z.string().min(1).max(128),
  op: PredicateOperatorSchema,
  expected: z.unknown().optional(),
});

export type WorkflowPredicate = z.infer<typeof WorkflowPredicateSchema>;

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
    kind: z.literal("connector_read"),
    stepName: NonEmptyIdSchema,
    connectorId: NonEmptyIdSchema,
    operation: NonEmptyIdSchema,
    params: z.record(z.string(), z.unknown()).default({}),
    verifiedReadOnly: z.boolean().default(false),
    outputKey: z.string().min(1).max(128),
  }),
  z.strictObject({
    kind: z.literal("decide_rule"),
    stepName: NonEmptyIdSchema,
    predicate: WorkflowPredicateSchema,
    thenNextIndex: z.number().int().min(0),
    elseNextIndex: z.number().int().min(0),
  }),
  z.strictObject({
    kind: z.literal("code"),
    stepName: NonEmptyIdSchema,
    command: NonEmptyIdSchema,
    args: z.array(z.string().max(512)).max(32).default([]),
    scratchSubdir: z
      .string()
      .min(1)
      .max(128)
      .regex(/^(?!\/)(?!.*\.\.)[a-zA-Z0-9._/-]+$/),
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
    kind: z.literal("review"),
    stepName: NonEmptyIdSchema,
    goalPrompt: z.string().min(1).max(2_048),
    inputStateKeys: z.array(z.string().min(1).max(128)).max(16).default([]),
    deadlineMs: z.number().int().min(1_000).max(3_600_000).default(300_000),
    outputKey: z.string().min(1).max(128),
  }),
  z.strictObject({
    kind: z.literal("ask_owner"),
    stepName: NonEmptyIdSchema,
    question: z.string().min(1).max(1_024),
    inputStateKeys: z.array(z.string().min(1).max(128)).max(16).default([]),
    deadlineMs: z.number().int().min(1_000).max(86_400_000).default(1_800_000),
    outputKey: z.string().min(1).max(128),
  }),
  z.strictObject({
    kind: z.literal("delegate_af"),
    stepName: NonEmptyIdSchema,
    repoId: NonEmptyIdSchema,
    taskSummary: z.string().min(1).max(2_048),
    inputStateKeys: z.array(z.string().min(1).max(128)).max(16).default([]),
    deadlineMs: z.number().int().min(1_000).max(86_400_000).default(3_600_000),
    outputKey: z.string().min(1).max(128),
  }),
]);

export type WorkflowStepSpec = z.infer<typeof WorkflowStepSpecSchema>;

export const WorkflowDefinitionSchema = z.strictObject({
  workflowId: NonEmptyIdSchema,
  version: z.number().int().min(1),
  botId: NonEmptyIdSchema,
  steps: z.array(WorkflowStepSpecSchema).min(1).max(P45_WORKFLOW_LIMITS.maxWorkflowSteps),
});

export type WorkflowDefinition = z.infer<typeof WorkflowDefinitionSchema>;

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

export const WorkflowRunRecordSchema = z.strictObject({
  workflowRunId: NonEmptyIdSchema,
  workflowId: NonEmptyIdSchema,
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
});

export type WorkflowRunRecord = z.infer<typeof WorkflowRunRecordSchema>;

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

export const STATIC_CATALOG_META_TOOLS: ReadonlyArray<StaticMetaTool> = Object.freeze([
  Object.freeze({
    name: "catalog_search",
    description: "Search registered bot tools with group fairness without mutating tool schemas.",
    inputSchema: Object.freeze({
      type: "object",
      additionalProperties: false,
      required: ["query"],
      properties: {
        query: { type: "string", minLength: 1, maxLength: 256 },
        topK: { type: "integer", minimum: 1, maximum: 24 },
        maxPerGroup: { type: "integer", minimum: 1, maximum: 12 },
      },
    }),
  }),
  Object.freeze({
    name: "catalog_load",
    description: "Load exact tool JSON schemas into tool output (append-only, KV-cache safe).",
    inputSchema: Object.freeze({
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
    }),
  }),
  Object.freeze({
    name: "catalog_execute",
    description:
      "Execute a loaded tool after live grant, Zod schema, and PolicyPort re-validation.",
    inputSchema: Object.freeze({
      type: "object",
      additionalProperties: false,
      required: ["toolName", "args"],
      properties: {
        toolName: { type: "string", minLength: 1, maxLength: 128 },
        args: { type: "object" },
      },
    }),
  }),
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
