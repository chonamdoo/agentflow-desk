import { z } from "zod";

export const AgUiEventTypeSchema = z.enum([
  "RUN_STARTED",
  "RUN_FINISHED",
  "RUN_ERROR",
  "STEP_STARTED",
  "STEP_FINISHED",
  "TEXT_MESSAGE_START",
  "TEXT_MESSAGE_CONTENT",
  "TEXT_MESSAGE_END",
  "TOOL_CALL_START",
  "TOOL_CALL_ARGS",
  "TOOL_CALL_END",
  "TOOL_CALL_RESULT",
  "STATE_SNAPSHOT",
  "STATE_DELTA",
  "ACTIVITY_SNAPSHOT",
  "ACTIVITY_DELTA",
  "CUSTOM",
]);
export type AgUiEventType = z.infer<typeof AgUiEventTypeSchema>;

const AgUiTimestampSchema = z.number().int().nonnegative();
const JsonPointerSchema = z.string().regex(/^(?:|\/.*)$/);

export const JsonPatchOpSchema = z.discriminatedUnion("op", [
  z.strictObject({
    op: z.literal("add"),
    path: JsonPointerSchema,
    value: z.unknown(),
  }),
  z.strictObject({
    op: z.literal("replace"),
    path: JsonPointerSchema,
    value: z.unknown(),
  }),
  z.strictObject({
    op: z.literal("remove"),
    path: JsonPointerSchema,
  }),
]);
export type JsonPatchOp = z.infer<typeof JsonPatchOpSchema>;

export const AgUiInterruptSchema = z.strictObject({
  id: z.string().min(1),
  reason: z.string().min(1),
  payload: z.record(z.string(), z.unknown()).optional(),
});
export type AgUiInterrupt = z.infer<typeof AgUiInterruptSchema>;

export const AgUiStreamQuerySchema = z.strictObject({
  runId: z.string().trim().min(1).max(128).optional(),
  once: z.enum(["0", "1", "true", "false"]).optional(),
});
export type AgUiStreamQuery = z.infer<typeof AgUiStreamQuerySchema>;

export const AgUiEventSchema = z.discriminatedUnion("type", [
  z.strictObject({
    type: z.literal("RUN_STARTED"),
    threadId: z.string().min(1),
    runId: z.string().min(1),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("RUN_FINISHED"),
    threadId: z.string().min(1),
    runId: z.string().min(1),
    timestamp: AgUiTimestampSchema,
    outcome: z.enum(["success", "interrupt"]),
    interrupt: AgUiInterruptSchema.optional(),
    result: z.unknown().optional(),
  }),
  z.strictObject({
    type: z.literal("RUN_ERROR"),
    threadId: z.string().min(1),
    runId: z.string().min(1),
    timestamp: AgUiTimestampSchema,
    message: z.string().min(1),
    code: z.string().min(1).optional(),
  }),
  z.strictObject({
    type: z.literal("STEP_STARTED"),
    threadId: z.string().min(1),
    runId: z.string().min(1),
    stepName: z.string().min(1),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("STEP_FINISHED"),
    threadId: z.string().min(1),
    runId: z.string().min(1),
    stepName: z.string().min(1),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("TEXT_MESSAGE_START"),
    messageId: z.string().min(1),
    role: z.enum(["developer", "system", "assistant", "user", "tool"]).default("assistant"),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("TEXT_MESSAGE_CONTENT"),
    messageId: z.string().min(1),
    delta: z.string(),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("TEXT_MESSAGE_END"),
    messageId: z.string().min(1),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("TOOL_CALL_START"),
    toolCallId: z.string().min(1),
    toolCallName: z.string().min(1),
    parentMessageId: z.string().min(1).optional(),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("TOOL_CALL_ARGS"),
    toolCallId: z.string().min(1),
    delta: z.string(),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("TOOL_CALL_END"),
    toolCallId: z.string().min(1),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("TOOL_CALL_RESULT"),
    messageId: z.string().min(1),
    toolCallId: z.string().min(1),
    content: z.string(),
    role: z.literal("tool").optional(),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("STATE_SNAPSHOT"),
    snapshot: z.record(z.string(), z.unknown()),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("STATE_DELTA"),
    delta: z.array(JsonPatchOpSchema),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("ACTIVITY_SNAPSHOT"),
    messageId: z.string().min(1),
    activityType: z.string().min(1),
    content: z.record(z.string(), z.unknown()),
    replace: z.boolean().default(true),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("ACTIVITY_DELTA"),
    messageId: z.string().min(1),
    activityType: z.string().min(1),
    patch: z.array(JsonPatchOpSchema),
    timestamp: AgUiTimestampSchema,
  }),
  z.strictObject({
    type: z.literal("CUSTOM"),
    name: z.string().min(1),
    value: z.unknown(),
    timestamp: AgUiTimestampSchema,
  }),
]);
export type AgUiEvent = z.infer<typeof AgUiEventSchema>;
