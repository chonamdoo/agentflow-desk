import { z } from "zod";

const SHA256_HEX = z.string().regex(/^[0-9a-f]{64}$/);

export const McpProtocolVersionSchema = z.enum(["2025-11-25", "2026-07-28"]);
export type McpProtocolVersion = z.infer<typeof McpProtocolVersionSchema>;

export const McpTaskStatusSchema = z.enum([
  "working",
  "input_required",
  "completed",
  "failed",
  "stopped",
]);
export type McpTaskStatus = z.infer<typeof McpTaskStatusSchema>;

export const McpSendIntentStateSchema = z.enum(["pending", "sent", "acked", "reconcile_required"]);
export type McpSendIntentState = z.infer<typeof McpSendIntentStateSchema>;

export const McpTaskWire2025Schema = z.strictObject({
  task: z.strictObject({
    taskId: z.string().min(1),
    status: z.enum(["working", "input_required", "completed", "failed", "cancelled"]),
    statusMessage: z.string().optional(),
    ttl: z.number().int().positive().nullable().optional(),
    pollInterval: z.number().int().nonnegative().optional(),
  }),
});
export type McpTaskWire2025 = z.infer<typeof McpTaskWire2025Schema>;

export const McpTaskWire2026Schema = z.strictObject({
  resultType: z.enum(["task", "complete"]),
  taskId: z.string().min(1),
  status: z.enum(["working", "input_required", "completed", "failed", "cancelled"]),
  statusMessage: z.string().optional(),
  createdAt: z.string().optional(),
  lastUpdatedAt: z.string().optional(),
  ttlMs: z.number().int().positive().nullable(),
  pollIntervalMs: z.number().int().nonnegative().optional(),
  inputRequests: z.array(z.record(z.string(), z.unknown())).optional(),
  isError: z.boolean().optional(),
});
export type McpTaskWire2026 = z.infer<typeof McpTaskWire2026Schema>;

export const McpSkillResourceEntrySchema = z.strictObject({
  uri: z.string().min(1),
  digest: z.string().regex(/^sha256:[0-9a-f]{64}$/),
  size: z.number().int().nonnegative(),
});
export type McpSkillResourceEntry = z.infer<typeof McpSkillResourceEntrySchema>;

export const McpSkillManifestWireSchema = z.strictObject({
  uri: z.string().min(1),
  name: z.string().min(1),
  frontmatter: z.record(z.string(), z.unknown()).default({}),
  resources: z.union([z.literal("dynamic"), z.array(McpSkillResourceEntrySchema)]),
});
export type McpSkillManifestWire = z.infer<typeof McpSkillManifestWireSchema>;

export const McpFileUploadRequiredWireSchema = z.strictObject({
  resultType: z.literal("upload_required"),
  requestState: z.string().min(1),
  uploads: z
    .array(
      z.strictObject({
        field: z.string().min(1),
        url: z.string().min(1),
        method: z.enum(["PUT", "POST"]).default("PUT"),
        credentials: z.enum(["omit", "include"]).default("omit"),
        maxBytes: z.number().int().positive().optional(),
      }),
    )
    .min(1),
});
export type McpFileUploadRequiredWire = z.infer<typeof McpFileUploadRequiredWireSchema>;

export const McpFileDownloadRefWireSchema = z.strictObject({
  uri: z.string().min(1),
  url: z.string().min(1).optional(),
  path: z.string().min(1).optional(),
  mimeType: z.string().min(1).optional(),
  size: z.number().int().nonnegative().optional(),
  sha256: SHA256_HEX.optional(),
});
export type McpFileDownloadRefWire = z.infer<typeof McpFileDownloadRefWireSchema>;

export const McpTaskRecordSchema = z.strictObject({
  serverId: z.string().min(1),
  taskId: z.string().min(1),
  botId: z.string().min(1),
  runId: z.string().min(1),
  stepId: z.string().min(1),
  toolName: z.string().min(1),
  routeMode: z.enum(["native", "shim"]),
  shimId: z.string().min(1).nullable(),
  protocolVersion: McpProtocolVersionSchema,
  status: McpTaskStatusSchema,
  statusMessage: z.string().nullable(),
  ttlMs: z.number().int().positive().nullable(),
  remotePollIntervalMs: z.number().int().nonnegative().nullable(),
  effectivePollIntervalMs: z.number().int().min(250),
  nextPollAt: z.number().int().nonnegative(),
  expiresAt: z.number().int().nonnegative().nullable(),
  inputRequestsJson: z.string().nullable(),
  needsYouCardId: z.string().nullable(),
  sendIntentId: z.string().nullable(),
  sendIntentState: McpSendIntentStateSchema.nullable(),
  sendIntentPayloadSha256: SHA256_HEX.nullable(),
  stopRequestedAt: z.number().int().nonnegative().nullable(),
  resultSha256: SHA256_HEX.nullable(),
  resultIsError: z.boolean(),
  errorJson: z.string().nullable(),
  createdAt: z.number().int().nonnegative(),
  updatedAt: z.number().int().nonnegative(),
  terminalAt: z.number().int().nonnegative().nullable(),
});
export type McpTaskRecord = z.infer<typeof McpTaskRecordSchema>;

export const ShimCategorySchema = z.enum(["mcp_shim", "prompt_shim", "provider_quirk", "polyfill"]);
export type ShimCategory = z.infer<typeof ShimCategorySchema>;

export const ShimFiringRowSchema = z.strictObject({
  shimId: z.string().min(1),
  bucketDay: z.string().regex(/^\d{4}-\d{2}-\d{2}$/),
  capability: z.string().min(1),
  category: ShimCategorySchema,
  evaluations: z.number().int().nonnegative(),
  bypassed: z.number().int().nonnegative(),
  firings: z.number().int().nonnegative(),
  bucketComplete: z.boolean(),
  lastFiredAt: z.number().int().nonnegative().nullable(),
});
export type ShimFiringRow = z.infer<typeof ShimFiringRowSchema>;

export const ShimRegistryEntrySchema = z.strictObject({
  shimId: z.string().min(1),
  capability: z.string().min(1),
  category: ShimCategorySchema,
});
export type ShimRegistryEntry = z.infer<typeof ShimRegistryEntrySchema>;

export const ShimReportInputSchema = z.strictObject({
  today: z.string().regex(/^\d{4}-\d{2}-\d{2}$/),
  zeroDays: z.number().int().positive(),
  minEvaluations: z.number().int().positive(),
  registry: z.array(ShimRegistryEntrySchema),
  rows: z.array(ShimFiringRowSchema),
});
export type ShimReportInput = z.infer<typeof ShimReportInputSchema>;

export const ShimReportOutputSchema = z.strictObject({
  ok: z.literal(true),
  windowDays: z.number().int().positive(),
  candidates: z.array(z.string().min(1)),
  insufficientExposure: z.array(z.string().min(1)),
  unknownShims: z.array(z.string().min(1)),
});
export type ShimReportOutput = z.infer<typeof ShimReportOutputSchema>;

export const ExtensionCapabilitySchema = z.enum([
  "io.modelcontextprotocol/tasks",
  "io.modelcontextprotocol/skills",
  "io.modelcontextprotocol/files",
]);
export type ExtensionCapability = z.infer<typeof ExtensionCapabilitySchema>;

export const ExtensionManifestSchema = z.strictObject({
  schema: z.literal(1),
  id: z.string().regex(/^ext-mcp-(?:tasks|skills|files)$/),
  capability: ExtensionCapabilitySchema,
  entry: z.string().min(1).max(256),
  shims: z.array(z.string().min(1)).min(1),
  metadata: z.record(z.string(), z.unknown()).default({}),
});
export type ExtensionManifest = z.infer<typeof ExtensionManifestSchema>;

export const CapabilityGateResultSchema = z.discriminatedUnion("mode", [
  z.strictObject({
    mode: z.literal("native"),
    capability: ExtensionCapabilitySchema,
  }),
  z.strictObject({
    mode: z.literal("extension"),
    capability: ExtensionCapabilitySchema,
    extensionId: z.string().min(1),
    shimId: z.string().min(1),
  }),
  z.strictObject({
    mode: z.literal("unavailable"),
    capability: ExtensionCapabilitySchema,
    code: z.literal("capability_unavailable"),
  }),
]);
export type CapabilityGateResult = z.infer<typeof CapabilityGateResultSchema>;

export const VerifySkillManifestOutputSchema = z.strictObject({
  ok: z.literal(true),
  verified: z.array(
    z.strictObject({
      uri: z.string().min(1),
      sha256: SHA256_HEX,
      size: z.number().int().nonnegative(),
    }),
  ),
});
export type VerifySkillManifestOutput = z.infer<typeof VerifySkillManifestOutputSchema>;

export const SubscriptionStateSchema = z.enum(["open", "closing", "closed"]);
export type SubscriptionState = z.infer<typeof SubscriptionStateSchema>;

export const SubscriptionEventSchema = z.enum(["push", "abort", "handler_settled"]);
export type SubscriptionEvent = z.infer<typeof SubscriptionEventSchema>;

export const SubscriptionStepOutputSchema = z.strictObject({
  nextState: SubscriptionStateSchema,
  action: z.enum(["deliver", "drop_closed", "drop_aborted", "close_now", "noop"]),
  reason: z.string().min(1),
});
export type SubscriptionStepOutput = z.infer<typeof SubscriptionStepOutputSchema>;
