import { z } from "zod";

export const SESSION_TODO_CONTRACT_VERSION = 1;
export const SESSION_TODO_MAX_ENTRIES = 256;
export const SESSION_TODO_MAX_TEXT_CHARS = 280;
export const SESSION_TODO_MAX_ENTRY_ID_CHARS = 128;
export const SESSION_TODO_MAX_CURSOR_CHARS = 128;

export const TodoStepStatus = z
  .string()
  .transform((raw): "pending" | "in_progress" | "completed" => {
    if (raw === "in_progress") return "in_progress";
    if (raw === "completed" || raw === "done") return "completed";
    return "pending";
  });
export type TodoStepStatus = z.infer<typeof TodoStepStatus>;

export const TodoPlanSource = z.enum([
  "native_tool",
  "fallback_mcp",
  "observed_provisional",
  "legacy_migrated",
]);
export type TodoPlanSource = z.infer<typeof TodoPlanSource>;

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

const TodoIdSchema = z
  .string()
  .refine((raw) => isValidTodoId(raw, SESSION_TODO_MAX_ENTRY_ID_CHARS), {
    message: "invalid_entry_id",
  });

const TodoCursorSchema = z
  .string()
  .refine((raw) => isValidTodoId(raw, SESSION_TODO_MAX_CURSOR_CHARS), {
    message: "invalid_cursor",
  });

const TodoEntryTextSchema = z.string().superRefine((raw, ctx) => {
  if (raw.trim().length === 0) {
    ctx.addIssue({ code: "custom", message: "empty_entry_text" });
    return;
  }
  if (raw.includes("\0")) {
    ctx.addIssue({ code: "custom", message: "entry_text_contains_nul" });
    return;
  }
  if (hasUnsafeControlOrBidi(raw)) {
    ctx.addIssue({ code: "custom", message: "entry_text_contains_control_or_bidi" });
    return;
  }
  if (charCount(raw) > SESSION_TODO_MAX_TEXT_CHARS) {
    ctx.addIssue({ code: "custom", message: "entry_text_too_long" });
  }
});

export const TodoPlanEntry = z
  .strictObject({
    entryId: TodoIdSchema,
    nativeId: TodoIdSchema.nullable().optional(),
    position: z.number().int().nonnegative(),
    entryRevision: z.number().int().nonnegative(),
    text: TodoEntryTextSchema,
    status: TodoStepStatus,
    source: TodoPlanSource,
    supersedesId: TodoIdSchema.nullable().optional(),
  })
  .superRefine((entry, ctx) => {
    if (entry.supersedesId !== undefined && entry.supersedesId === entry.entryId) {
      ctx.addIssue({
        code: "custom",
        path: ["supersedesId"],
        message: "self_supersedes_forbidden",
      });
    }
  });
export type TodoPlanEntry = z.infer<typeof TodoPlanEntry>;

export const ActiveTodoPlanSnapshot = z
  .strictObject({
    planId: TodoIdSchema,
    rootThreadId: TodoIdSchema,
    generation: z.number().int().nonnegative(),
    planRevision: z.number().int().nonnegative(),
    active: z.boolean(),
    source: TodoPlanSource,
    turnId: TodoIdSchema,
    lastSeq: z.number().int().nonnegative(),
    sourceCursor: TodoCursorSchema.optional(),
    entries: z.array(TodoPlanEntry).max(SESSION_TODO_MAX_ENTRIES).default([]),
  })
  .superRefine((snapshot, ctx) => {
    const seen = new Set<string>();
    for (let i = 0; i < snapshot.entries.length; i++) {
      const entryId = snapshot.entries[i]?.entryId;
      if (entryId === undefined) continue;
      if (seen.has(entryId)) {
        ctx.addIssue({
          code: "custom",
          path: ["entries", i, "entryId"],
          message: "duplicate_entry_id",
        });
      }
      seen.add(entryId);
    }
  });
export type ActiveTodoPlanSnapshot = z.infer<typeof ActiveTodoPlanSnapshot>;

export const ActiveTodoPlan = ActiveTodoPlanSnapshot.nullable();
export type ActiveTodoPlan = z.infer<typeof ActiveTodoPlan>;
