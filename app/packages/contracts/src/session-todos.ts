import { z } from "zod";

export const SESSION_TODO_CONTRACT_VERSION = 1;
export const SESSION_TODO_FALLBACK_TOOL_NAME = "afdesk_todo";
export const SESSION_TODO_MAX_ENTRIES = 256;
export const SESSION_TODO_MAX_TEXT_CHARS = 280;
export const SESSION_TODO_MAX_ENTRY_ID_CHARS = 128;
export const SESSION_TODO_MAX_CURSOR_CHARS = 128;
export const SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES = 512;
export const SESSION_TODO_STALL_REMINDER_MAX_BYTES = 256;
export const SESSION_TODO_MAX_STALL_REMINDERS_PER_TURN = 1;
export const SESSION_WORK_ITEMS_MAX_ROWS = 200;

export const TodoNativeAvailability = z
  .enum(["available", "unavailable", "unknown"])
  .catch("unknown");
export type TodoNativeAvailability = z.infer<typeof TodoNativeAvailability>;

export const TodoCaptureKind = z.enum(["snapshot", "delta", "none"]).catch("none");
export type TodoCaptureKind = z.infer<typeof TodoCaptureKind>;

export const TodoTrackingCapability = z.object({
  nativeAvailability: TodoNativeAvailability.default("unknown"),
  captureKind: TodoCaptureKind.default("none"),
  canDisableNative: z.boolean().default(false),
  scopedMcp: z.boolean().default(false),
});
export type TodoTrackingCapability = z.infer<typeof TodoTrackingCapability>;

export const UNKNOWN_TODO_TRACKING_CAPABILITY: TodoTrackingCapability = {
  nativeAvailability: "unknown",
  captureKind: "none",
  canDisableNative: false,
  scopedMcp: false,
};

export const TodoTrackingMode = z
  .enum(["native_structured_plan_tool", "fallback_mcp_todo_tool", "observe_only", "disabled"])
  .catch("observe_only");
export type TodoTrackingMode = z.infer<typeof TodoTrackingMode>;

export const TodoTrackingReason = z
  .enum([
    "native_structured_available",
    "fallback_mcp_selected",
    "host_harness_disabled",
    "permission_denied",
    "unknown_capability_fail_closed",
    "unobservable_native_tool",
    "mcp_unavailable",
    "work_task_scope_closed",
    "unknown",
  ])
  .catch("unknown");
export type TodoTrackingReason = z.infer<typeof TodoTrackingReason>;

export const TodoSessionScopeKind = z
  .enum([
    "standard",
    "work_task_closed",
    "read_only_explorer",
    "no_tools",
    "unattended_reject",
    "archived_or_deleted",
    "mobile_readonly",
    "unknown",
  ])
  .catch("unknown");
export type TodoSessionScopeKind = z.infer<typeof TodoSessionScopeKind>;

export const TodoTrackingContext = z.object({
  permissionAllowsMutation: z.boolean().default(false),
  hostHarnessDisabled: z.boolean().default(false),
  nativeConfirmedDisabled: z.boolean().default(false),
  workTaskTodoExplicitlyOpened: z.boolean().default(false),
  sessionScope: TodoSessionScopeKind.default("unknown"),
});
export type TodoTrackingContext = z.infer<typeof TodoTrackingContext>;

export const TodoTrackingDecision = z.object({
  mode: TodoTrackingMode,
  reason: TodoTrackingReason,
  exposeFallbackMcp: z.boolean(),
  rejectDirectFallbackCall: z.boolean(),
  preservesExistingScopeTools: z.boolean(),
  allowsReadUpdates: z.boolean(),
});
export type TodoTrackingDecision = z.infer<typeof TodoTrackingDecision>;

function resolveFallbackPath(
  cap: TodoTrackingCapability,
  ctx: TodoTrackingContext,
): TodoTrackingDecision {
  if (ctx.hostHarnessDisabled) {
    return {
      mode: "observe_only",
      reason: "host_harness_disabled",
      exposeFallbackMcp: false,
      rejectDirectFallbackCall: true,
      preservesExistingScopeTools: true,
      allowsReadUpdates: true,
    };
  }
  if (cap.scopedMcp) {
    return {
      mode: "fallback_mcp_todo_tool",
      reason: "fallback_mcp_selected",
      exposeFallbackMcp: true,
      rejectDirectFallbackCall: false,
      preservesExistingScopeTools: true,
      allowsReadUpdates: true,
    };
  }
  return {
    mode: "observe_only",
    reason: "mcp_unavailable",
    exposeFallbackMcp: false,
    rejectDirectFallbackCall: true,
    preservesExistingScopeTools: true,
    allowsReadUpdates: true,
  };
}

export function resolveTodoTrackingMode(
  capability: TodoTrackingCapability,
  context: TodoTrackingContext,
): TodoTrackingDecision {
  const cap = TodoTrackingCapability.parse(capability);
  const ctx = TodoTrackingContext.parse(context);
  switch (ctx.sessionScope) {
    case "mobile_readonly":
      return {
        mode: "disabled",
        reason: "permission_denied",
        exposeFallbackMcp: false,
        rejectDirectFallbackCall: true,
        preservesExistingScopeTools: false,
        allowsReadUpdates: true,
      };
    case "no_tools":
    case "unattended_reject":
    case "archived_or_deleted":
      return {
        mode: "disabled",
        reason: "permission_denied",
        exposeFallbackMcp: false,
        rejectDirectFallbackCall: true,
        preservesExistingScopeTools: false,
        allowsReadUpdates: false,
      };
    case "work_task_closed":
      if (!ctx.workTaskTodoExplicitlyOpened) {
        return {
          mode: "observe_only",
          reason: "work_task_scope_closed",
          exposeFallbackMcp: false,
          rejectDirectFallbackCall: true,
          preservesExistingScopeTools: true,
          allowsReadUpdates: true,
        };
      }
      break;
    case "read_only_explorer":
    case "unknown":
      return {
        mode: "observe_only",
        reason: "permission_denied",
        exposeFallbackMcp: false,
        rejectDirectFallbackCall: true,
        preservesExistingScopeTools: true,
        allowsReadUpdates: true,
      };
    case "standard":
      break;
  }

  if (!ctx.permissionAllowsMutation) {
    return {
      mode: "observe_only",
      reason: "permission_denied",
      exposeFallbackMcp: false,
      rejectDirectFallbackCall: true,
      preservesExistingScopeTools: true,
      allowsReadUpdates: true,
    };
  }

  if (cap.nativeAvailability === "available") {
    if (cap.captureKind !== "none") {
      return {
        mode: "native_structured_plan_tool",
        reason: "native_structured_available",
        exposeFallbackMcp: false,
        rejectDirectFallbackCall: true,
        preservesExistingScopeTools: true,
        allowsReadUpdates: true,
      };
    }
    if (cap.canDisableNative && ctx.nativeConfirmedDisabled) {
      return resolveFallbackPath(cap, ctx);
    }
    return {
      mode: "observe_only",
      reason: "unobservable_native_tool",
      exposeFallbackMcp: false,
      rejectDirectFallbackCall: true,
      preservesExistingScopeTools: true,
      allowsReadUpdates: true,
    };
  }
  if (cap.nativeAvailability === "unavailable") {
    return resolveFallbackPath(cap, ctx);
  }
  return {
    mode: "observe_only",
    reason: "unknown_capability_fail_closed",
    exposeFallbackMcp: false,
    rejectDirectFallbackCall: true,
    preservesExistingScopeTools: true,
    allowsReadUpdates: true,
  };
}

export const TodoStepStatus = z
  .preprocess(
    (raw) => (raw === "done" ? "completed" : raw),
    z.enum(["pending", "in_progress", "completed"]),
  )
  .catch("pending");
export type TodoStepStatus = z.infer<typeof TodoStepStatus>;

export const TodoStepWriteStatus = z.enum(["pending", "in_progress", "completed"]);
export type TodoStepWriteStatus = z.infer<typeof TodoStepWriteStatus>;

export const TodoPlanSource = z.enum([
  "native_tool",
  "fallback_mcp",
  "observed_provisional",
  "legacy_migrated",
]);
export type TodoPlanSource = z.infer<typeof TodoPlanSource>;

export const TodoPlanChangeSemantics = z.enum(["replace_complete", "patch", "clear", "split"]);
export type TodoPlanChangeSemantics = z.infer<typeof TodoPlanChangeSemantics>;

export const FallbackTodoOp = z.enum(["read", "replace", "patch", "split", "remove", "clear"]);
export type FallbackTodoOp = z.infer<typeof FallbackTodoOp>;

export const WorkItemActor = z.enum(["human", "agent", "system"]);
export type WorkItemActor = z.infer<typeof WorkItemActor>;

export const WorkItemConflictCode = z.enum([
  "work_item_revision_conflict",
  "work_item_human_protected",
  "work_item_terminal_locked",
  "work_item_idempotency_mismatch",
  "work_item_dependency_incomplete",
  "work_item_limit_exceeded",
]);
export type WorkItemConflictCode = z.infer<typeof WorkItemConflictCode>;

export const TodoPlanEntry = z.strictObject({
  entryId: z.string().default(""),
  nativeId: z.string().optional(),
  position: z.number().int().nonnegative(),
  entryRevision: z.number().int().nonnegative(),
  text: z.string(),
  status: TodoStepStatus,
  source: TodoPlanSource,
  supersedesId: z.string().optional(),
});
export type TodoPlanEntry = z.infer<typeof TodoPlanEntry>;

export const ActiveTodoPlanSnapshot = z.strictObject({
  planId: z.string(),
  rootThreadId: z.string(),
  generation: z.number().int().nonnegative(),
  planRevision: z.number().int().nonnegative(),
  active: z.boolean(),
  source: TodoPlanSource,
  turnId: z.string(),
  lastSeq: z.number().int().nonnegative(),
  entries: z.array(TodoPlanEntry).default([]),
});
export type ActiveTodoPlanSnapshot = z.infer<typeof ActiveTodoPlanSnapshot>;

export const ActiveTodoPlan = ActiveTodoPlanSnapshot.nullable();
export type ActiveTodoPlan = z.infer<typeof ActiveTodoPlan>;

export const TodoPlanChangeEnvelope = z.strictObject({
  sessionId: z.string(),
  rootThreadId: z.string(),
  turnId: z.string(),
  attemptId: z.string(),
  generation: z.number().int().nonnegative(),
  planId: z.string(),
  source: TodoPlanSource,
  sourceCursor: z.string().optional(),
  operationId: z.string(),
  baseRevision: z.number().int().nonnegative(),
  semantics: TodoPlanChangeSemantics,
  entries: z.array(TodoPlanEntry).default([]),
  remove: z.array(z.string()).default([]),
  completeInput: z.boolean(),
  confirmed: z.boolean(),
  correlationId: z.string(),
});
export type TodoPlanChangeEnvelope = z.infer<typeof TodoPlanChangeEnvelope>;

export const FallbackTodoEntryInput = z.strictObject({
  entryId: z.string().optional(),
  text: z.string(),
  status: TodoStepWriteStatus,
  supersedesId: z.string().optional(),
});
export type FallbackTodoEntryInput = z.infer<typeof FallbackTodoEntryInput>;

export const FallbackTodoToolRequest = z.strictObject({
  op: FallbackTodoOp,
  operationId: z.string(),
  baseRevision: z.number().int().nonnegative(),
  entries: z.array(FallbackTodoEntryInput).default([]),
  remove: z.array(z.string()).default([]),
  completeInput: z.boolean().default(false),
});
export type FallbackTodoToolRequest = z.infer<typeof FallbackTodoToolRequest>;

export const FallbackTodoToolResponse = z.strictObject({
  planId: z.string(),
  planRevision: z.number().int().nonnegative(),
  assignedIds: z.array(z.string()).default([]),
  changed: z.boolean(),
  activeCount: z.number().int().nonnegative(),
});
export type FallbackTodoToolResponse = z.infer<typeof FallbackTodoToolResponse>;

export const WorkItemProtectionPolicy = z.strictObject({
  pinned: z.boolean().default(false),
  humanProtected: z.boolean().default(false),
  lastEditor: WorkItemActor,
  revision: z.number().int().nonnegative(),
  terminalLocked: z.boolean().default(false),
});
export type WorkItemProtectionPolicy = z.infer<typeof WorkItemProtectionPolicy>;

export type TodoValidationErrorCode =
  | "invalid_identifier"
  | "invalid_cursor"
  | "missing_entry_id"
  | "invalid_entry_id"
  | "duplicate_entry_id"
  | "empty_entry_text"
  | "entry_text_too_long"
  | "entry_text_contains_nul"
  | "entry_text_contains_control_or_bidi"
  | "too_many_entries"
  | "too_many_removals"
  | "duplicate_removal_id"
  | "conflicting_entry_and_remove"
  | "unconfirmed_write"
  | "incomplete_replace_forbidden"
  | "empty_patch"
  | "empty_remove"
  | "entries_not_allowed_for_op"
  | "clear_must_be_empty"
  | "read_must_be_empty"
  | "split_requires_multiple_children"
  | "split_missing_supersedes_id"
  | "self_supersedes_forbidden"
  | "remove_not_allowed_for_op"
  | "compaction_summary_too_large"
  | "compaction_summary_contains_nul"
  | "compaction_summary_contains_control_or_bidi"
  | "stall_reminder_too_large"
  | "stall_reminder_contains_nul"
  | "stall_reminder_contains_control_or_bidi"
  | "stall_reminder_limit_exceeded"
  | "unknown_field";

const utf8Encoder = new TextEncoder();

function isBidiOrFormatControl(codePoint: number): boolean {
  return (
    codePoint === 0x061c ||
    (codePoint >= 0x200b && codePoint <= 0x200f) ||
    (codePoint >= 0x2028 && codePoint <= 0x202e) ||
    (codePoint >= 0x2060 && codePoint <= 0x2069) ||
    codePoint === 0xfeff ||
    (codePoint >= 0xe0000 && codePoint <= 0xe007f)
  );
}

function isControlCodePoint(codePoint: number): boolean {
  return codePoint <= 0x1f || (codePoint >= 0x7f && codePoint <= 0x9f);
}

function hasAnyControlOrBidi(raw: string): boolean {
  for (const ch of raw) {
    const cp = ch.codePointAt(0) ?? 0;
    if (isControlCodePoint(cp) || isBidiOrFormatControl(cp)) return true;
  }
  return false;
}

function hasUnsafeControlOrBidi(raw: string): boolean {
  for (const ch of raw) {
    const cp = ch.codePointAt(0) ?? 0;
    if ((isControlCodePoint(cp) && cp !== 0x0a && cp !== 0x09) || isBidiOrFormatControl(cp)) {
      return true;
    }
  }
  return false;
}

function charCount(raw: string): number {
  return [...raw].length;
}

function isValidTodoId(raw: string, maxChars: number): boolean {
  const trimmed = raw.trim();
  return (
    trimmed.length > 0 && trimmed === raw && !hasAnyControlOrBidi(raw) && charCount(raw) <= maxChars
  );
}

function validateEntryText(raw: string): TodoValidationErrorCode | null {
  if (raw.trim().length === 0) return "empty_entry_text";
  if (raw.includes("\0")) return "entry_text_contains_nul";
  if (hasUnsafeControlOrBidi(raw)) return "entry_text_contains_control_or_bidi";
  if (charCount(raw) > SESSION_TODO_MAX_TEXT_CHARS) return "entry_text_too_long";
  return null;
}

function hasUnrecognizedKeyIssue(error: z.ZodError): boolean {
  return error.issues.some((issue) => issue.code === "unrecognized_keys");
}

export function validateTodoPlanChangeEnvelope(
  raw: unknown,
): { ok: true; data: TodoPlanChangeEnvelope } | { ok: false; error: TodoValidationErrorCode } {
  const parsed = TodoPlanChangeEnvelope.safeParse(raw);
  if (!parsed.success) {
    return {
      ok: false,
      error: hasUnrecognizedKeyIssue(parsed.error) ? "unknown_field" : "invalid_identifier",
    };
  }
  const env = parsed.data;
  for (const required of [
    env.sessionId,
    env.rootThreadId,
    env.turnId,
    env.attemptId,
    env.planId,
    env.operationId,
    env.correlationId,
  ]) {
    if (!isValidTodoId(required, SESSION_TODO_MAX_ENTRY_ID_CHARS)) {
      return { ok: false, error: "invalid_identifier" };
    }
  }
  if (
    env.sourceCursor !== undefined &&
    !isValidTodoId(env.sourceCursor, SESSION_TODO_MAX_CURSOR_CHARS)
  ) {
    return { ok: false, error: "invalid_cursor" };
  }
  if (!env.confirmed) return { ok: false, error: "unconfirmed_write" };
  if (env.entries.length > SESSION_TODO_MAX_ENTRIES) {
    return { ok: false, error: "too_many_entries" };
  }
  if (env.remove.length > SESSION_TODO_MAX_ENTRIES) {
    return { ok: false, error: "too_many_removals" };
  }

  const seenRemovals = new Set<string>();
  for (const id of env.remove) {
    if (!isValidTodoId(id, SESSION_TODO_MAX_ENTRY_ID_CHARS)) {
      return { ok: false, error: "invalid_entry_id" };
    }
    if (seenRemovals.has(id)) return { ok: false, error: "duplicate_removal_id" };
    seenRemovals.add(id);
  }

  if (env.semantics === "replace_complete") {
    if (!env.completeInput) return { ok: false, error: "incomplete_replace_forbidden" };
    if (env.remove.length > 0) return { ok: false, error: "remove_not_allowed_for_op" };
  } else if (env.semantics === "clear") {
    if (env.entries.length > 0 || env.remove.length > 0) {
      return { ok: false, error: "clear_must_be_empty" };
    }
  } else if (env.semantics === "patch") {
    if (env.entries.length === 0 && env.remove.length === 0) {
      return { ok: false, error: "empty_patch" };
    }
  } else if (env.semantics === "split") {
    if (env.entries.length < 2) {
      return { ok: false, error: "split_requires_multiple_children" };
    }
    if (env.remove.length > 0) return { ok: false, error: "remove_not_allowed_for_op" };
  }

  const seenEntries = new Set<string>();
  const splitChildrenByParent = new Map<string, number>();
  for (const entry of env.entries) {
    if (entry.entryId.trim().length === 0) {
      return { ok: false, error: "missing_entry_id" };
    }
    if (!isValidTodoId(entry.entryId, SESSION_TODO_MAX_ENTRY_ID_CHARS)) {
      return { ok: false, error: "invalid_entry_id" };
    }
    if (seenEntries.has(entry.entryId)) {
      return { ok: false, error: "duplicate_entry_id" };
    }
    seenEntries.add(entry.entryId);
    if (seenRemovals.has(entry.entryId)) {
      return { ok: false, error: "conflicting_entry_and_remove" };
    }
    if (
      entry.nativeId !== undefined &&
      !isValidTodoId(entry.nativeId, SESSION_TODO_MAX_ENTRY_ID_CHARS)
    ) {
      return { ok: false, error: "invalid_identifier" };
    }
    if (env.semantics === "split") {
      if (entry.supersedesId === undefined) {
        return { ok: false, error: "split_missing_supersedes_id" };
      }
      if (!isValidTodoId(entry.supersedesId, SESSION_TODO_MAX_ENTRY_ID_CHARS)) {
        return { ok: false, error: "invalid_entry_id" };
      }
      if (entry.supersedesId === entry.entryId) {
        return { ok: false, error: "self_supersedes_forbidden" };
      }
      splitChildrenByParent.set(
        entry.supersedesId,
        (splitChildrenByParent.get(entry.supersedesId) ?? 0) + 1,
      );
    } else if (entry.supersedesId !== undefined) {
      if (!isValidTodoId(entry.supersedesId, SESSION_TODO_MAX_ENTRY_ID_CHARS)) {
        return { ok: false, error: "invalid_entry_id" };
      }
      if (entry.supersedesId === entry.entryId) {
        return { ok: false, error: "self_supersedes_forbidden" };
      }
    }
    const textError = validateEntryText(entry.text);
    if (textError) return { ok: false, error: textError };
  }

  if (env.semantics === "split") {
    for (const count of splitChildrenByParent.values()) {
      if (count < 2) return { ok: false, error: "split_requires_multiple_children" };
    }
  }
  return { ok: true, data: env };
}

export function validateFallbackTodoToolRequest(
  raw: unknown,
): { ok: true; data: FallbackTodoToolRequest } | { ok: false; error: TodoValidationErrorCode } {
  const parsed = FallbackTodoToolRequest.safeParse(raw);
  if (!parsed.success) {
    return {
      ok: false,
      error: hasUnrecognizedKeyIssue(parsed.error) ? "unknown_field" : "invalid_identifier",
    };
  }
  const req = parsed.data;
  if (!isValidTodoId(req.operationId, SESSION_TODO_MAX_ENTRY_ID_CHARS)) {
    return { ok: false, error: "invalid_identifier" };
  }
  if (req.entries.length > SESSION_TODO_MAX_ENTRIES) {
    return { ok: false, error: "too_many_entries" };
  }
  if (req.remove.length > SESSION_TODO_MAX_ENTRIES) {
    return { ok: false, error: "too_many_removals" };
  }

  if (req.op === "read") {
    if (req.entries.length > 0 || req.remove.length > 0) {
      return { ok: false, error: "read_must_be_empty" };
    }
  } else if (req.op === "replace") {
    if (!req.completeInput) return { ok: false, error: "incomplete_replace_forbidden" };
    if (req.remove.length > 0) return { ok: false, error: "remove_not_allowed_for_op" };
  } else if (req.op === "patch") {
    if (req.entries.length === 0) return { ok: false, error: "empty_patch" };
    if (req.remove.length > 0) return { ok: false, error: "remove_not_allowed_for_op" };
  } else if (req.op === "split") {
    if (req.entries.length < 2) return { ok: false, error: "split_requires_multiple_children" };
    if (req.remove.length > 0) return { ok: false, error: "remove_not_allowed_for_op" };
  } else if (req.op === "remove") {
    if (req.remove.length === 0) return { ok: false, error: "empty_remove" };
    if (req.entries.length > 0) return { ok: false, error: "entries_not_allowed_for_op" };
  } else if (req.op === "clear") {
    if (req.entries.length > 0 || req.remove.length > 0) {
      return { ok: false, error: "clear_must_be_empty" };
    }
  }

  const seenRemovals = new Set<string>();
  for (const id of req.remove) {
    if (!isValidTodoId(id, SESSION_TODO_MAX_ENTRY_ID_CHARS)) {
      return { ok: false, error: "invalid_entry_id" };
    }
    if (seenRemovals.has(id)) return { ok: false, error: "duplicate_removal_id" };
    seenRemovals.add(id);
  }

  const seenEntries = new Set<string>();
  const splitChildrenByParent = new Map<string, number>();
  for (const entry of req.entries) {
    if (req.op === "patch" || req.op === "split") {
      if (entry.entryId === undefined || entry.entryId.trim().length === 0) {
        return { ok: false, error: "missing_entry_id" };
      }
      if (!isValidTodoId(entry.entryId, SESSION_TODO_MAX_ENTRY_ID_CHARS)) {
        return { ok: false, error: "invalid_entry_id" };
      }
      if (seenEntries.has(entry.entryId)) return { ok: false, error: "duplicate_entry_id" };
      seenEntries.add(entry.entryId);
    } else if (entry.entryId !== undefined) {
      if (!isValidTodoId(entry.entryId, SESSION_TODO_MAX_ENTRY_ID_CHARS)) {
        return { ok: false, error: "invalid_entry_id" };
      }
      if (seenEntries.has(entry.entryId)) return { ok: false, error: "duplicate_entry_id" };
      seenEntries.add(entry.entryId);
    }

    if (req.op === "split") {
      if (entry.supersedesId === undefined) {
        return { ok: false, error: "split_missing_supersedes_id" };
      }
      if (!isValidTodoId(entry.supersedesId, SESSION_TODO_MAX_ENTRY_ID_CHARS)) {
        return { ok: false, error: "invalid_entry_id" };
      }
      if (entry.entryId === entry.supersedesId) {
        return { ok: false, error: "self_supersedes_forbidden" };
      }
      splitChildrenByParent.set(
        entry.supersedesId,
        (splitChildrenByParent.get(entry.supersedesId) ?? 0) + 1,
      );
    } else if (entry.supersedesId !== undefined) {
      if (!isValidTodoId(entry.supersedesId, SESSION_TODO_MAX_ENTRY_ID_CHARS)) {
        return { ok: false, error: "invalid_entry_id" };
      }
      if (entry.entryId === entry.supersedesId) {
        return { ok: false, error: "self_supersedes_forbidden" };
      }
    }

    const textError = validateEntryText(entry.text);
    if (textError) return { ok: false, error: textError };
  }

  if (req.op === "split") {
    for (const count of splitChildrenByParent.values()) {
      if (count < 2) return { ok: false, error: "split_requires_multiple_children" };
    }
  }
  return { ok: true, data: req };
}

export function isWorkItemProtectedFromAgent(policy: WorkItemProtectionPolicy): boolean {
  return policy.pinned || policy.humanProtected || policy.lastEditor === "human";
}

export function checkWorkItemMutation(
  policy: WorkItemProtectionPolicy,
  input: {
    readonly actor: WorkItemActor;
    readonly expectedRevision: number | null;
    readonly isCallerChosenCreate: boolean;
    readonly targetStatus: string | null;
    readonly forgeUserConfirmed: boolean;
  },
): WorkItemConflictCode | null {
  if (input.isCallerChosenCreate && policy.revision !== 0) {
    return "work_item_revision_conflict";
  }
  const requiredRevision = input.isCallerChosenCreate ? 0 : policy.revision;
  if (input.expectedRevision !== requiredRevision) {
    return "work_item_revision_conflict";
  }
  if (input.actor === "agent") {
    if (policy.terminalLocked) return "work_item_terminal_locked";
    if (isWorkItemProtectedFromAgent(policy) || input.forgeUserConfirmed) {
      return "work_item_human_protected";
    }
    if (input.targetStatus === "verified_done" || input.targetStatus === "dropped_by_user") {
      return "work_item_terminal_locked";
    }
  }
  return null;
}

export function validateCompactionSummary(summary: string): TodoValidationErrorCode | null {
  if (summary.includes("\0")) return "compaction_summary_contains_nul";
  if (hasUnsafeControlOrBidi(summary)) return "compaction_summary_contains_control_or_bidi";
  if (utf8Encoder.encode(summary).length > SESSION_TODO_COMPACTION_SUMMARY_MAX_BYTES) {
    return "compaction_summary_too_large";
  }
  return null;
}

export function validateStallReminder(
  reminder: string,
  sentThisTurn: number,
): TodoValidationErrorCode | null {
  if (sentThisTurn >= SESSION_TODO_MAX_STALL_REMINDERS_PER_TURN) {
    return "stall_reminder_limit_exceeded";
  }
  if (reminder.includes("\0")) return "stall_reminder_contains_nul";
  if (hasUnsafeControlOrBidi(reminder)) return "stall_reminder_contains_control_or_bidi";
  if (utf8Encoder.encode(reminder).length > SESSION_TODO_STALL_REMINDER_MAX_BYTES) {
    return "stall_reminder_too_large";
  }
  return null;
}
