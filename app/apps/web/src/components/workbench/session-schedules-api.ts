import { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { explainDeviceRefusal, botFetch as fetch } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

export const SessionScheduleQuestionSchema = z.object({
  field: z.string(),
  reason: z.string(),
});

export const SessionScheduleRunSchema = z.object({
  id: z.string(),
  scheduleId: z.string(),
  sessionId: z.string(),
  runKey: z.string().optional(),
  trigger: z.string().optional(),
  slotMs: z.number().nullable().optional(),
  decision: z.string(),
  reason: z.string().nullable().optional(),
  missedCount: z.number().optional(),
  turnId: z.string().nullable().optional(),
  resumedTurnId: z.string().nullable().optional(),
  status: z.string(),
  createdAtMs: z.number().optional(),
  startedAt: z.string().nullable().optional(),
  endedAt: z.string().nullable().optional(),
  error: z.unknown().nullable().optional(),
});
export type SessionScheduleRun = z.infer<typeof SessionScheduleRunSchema>;

export const SessionScheduleDraftSchema = z.object({
  id: z.string(),
  sessionId: z.string(),
  sourceMessageId: z.string().nullable().optional(),
  proposedBy: z.string(),
  revision: z.string(),
  state: z.enum(["ready", "needs_input", "confirmed", "cancelled"]),
  title: z.string(),
  promptMd: z.string(),
  nextRunsMs: z.array(z.number()).default([]),
  schedule: z.unknown().nullable().optional(),
  questions: z.array(SessionScheduleQuestionSchema).default([]),
  autonomy: z.string().nullable().optional(),
  scheduleId: z.string().nullable().optional(),
});
export type SessionScheduleDraft = z.infer<typeof SessionScheduleDraftSchema>;

export const SessionScheduleItemSchema = z.object({
  id: z.string(),
  sessionId: z.string(),
  revision: z.string(),
  state: z.enum(["active", "paused"]),
  pauseReason: z.string().nullable().optional(),
  title: z.string(),
  promptMd: z.string(),
  schedule: z.unknown().optional(),
  autonomy: z.string(),
  nextRunsMs: z.array(z.number()).default([]),
  lastRun: SessionScheduleRunSchema.nullable().optional(),
  activeRun: SessionScheduleRunSchema.nullable().optional(),
  allowedActions: z.array(z.string()).default([]),
});
export type SessionScheduleItem = z.infer<typeof SessionScheduleItemSchema>;

export const SessionScheduleListResponseSchema = z.object({
  schema: z.string(),
  sessionId: z.string(),
  revision: z.string(),
  schedulesRevision: z.string(),
  automationsEnabled: z.boolean(),
  access: z.object({
    canManage: z.boolean(),
    reason: z.string().nullable().optional(),
  }),
  drafts: z.array(SessionScheduleDraftSchema).default([]),
  schedules: z.array(SessionScheduleItemSchema).default([]),
});
export type SessionScheduleListResponse = z.infer<typeof SessionScheduleListResponseSchema>;

const ErrorEnvelopeSchema = z.object({
  error: z
    .object({
      code: z.string().optional(),
      message: z.string().optional(),
    })
    .optional(),
});

export class SessionSchedulesApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "SessionSchedulesApiError";
  }
}

export function sessionSchedulesKey(sessionId: string) {
  return ["session-schedules", sessionId] as const;
}

function makeScheduleRequestId(): string {
  const rand =
    typeof globalThis.crypto?.randomUUID === "function"
      ? globalThis.crypto.randomUUID()
      : `${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
  return `web-sched-${rand}`;
}

async function readScheduleError(res: Response): Promise<SessionSchedulesApiError> {
  const raw: unknown = await res.json().catch(() => null);
  const parsed = ErrorEnvelopeSchema.safeParse(raw);
  const code =
    parsed.success && parsed.data.error?.code ? parsed.data.error.code : `http_${res.status}`;
  const message =
    parsed.success && parsed.data.error?.message
      ? parsed.data.error.message
      : `Request failed with HTTP ${res.status}`;
  explainDeviceRefusal(res, code, message);
  return new SessionSchedulesApiError(res.status, code, message);
}

async function sendScheduleMutation(
  method: "POST" | "PATCH" | "DELETE",
  path: string,
  body: Record<string, unknown>,
  origin: string = serverOrigin,
): Promise<unknown> {
  const res = await fetch(`${origin}/api${path}`, {
    method,
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ requestId: makeScheduleRequestId(), ...body }),
  });
  if (res.status === 401) {
    useConnectionStore.getState().setAuth("unauthorized");
  }
  if (!res.ok) {
    throw await readScheduleError(res);
  }
  return res.json().catch(() => null);
}

export async function listSessionSchedules(
  sessionId: string,
  origin: string = serverOrigin,
  signal?: AbortSignal,
): Promise<SessionScheduleListResponse | null> {
  const res = await fetch(`${origin}/api/sessions/${encodeURIComponent(sessionId)}/schedules`, {
    credentials: "include",
    signal,
    cache: "no-store",
  });
  if (res.status === 401 && !signal?.aborted) {
    useConnectionStore.getState().setAuth("unauthorized");
    throw await readScheduleError(res);
  }
  if (res.status === 404 || res.status === 405 || res.status === 501) {
    return null;
  }
  if (!res.ok) {
    throw await readScheduleError(res);
  }
  const raw: unknown = await res.json().catch(() => null);
  const parsed = SessionScheduleListResponseSchema.safeParse(raw);
  return parsed.success ? parsed.data : null;
}

export async function createSessionScheduleDraft(
  sessionId: string,
  input: {
    readonly title?: string;
    readonly promptMd: string;
    readonly scheduleText: string;
    readonly timezone?: string;
  },
  origin: string = serverOrigin,
): Promise<SessionScheduleDraft> {
  const raw = await sendScheduleMutation(
    "POST",
    `/sessions/${encodeURIComponent(sessionId)}/schedule-drafts`,
    {
      ...(input.title?.trim() ? { title: input.title.trim() } : {}),
      promptMd: input.promptMd.trim(),
      scheduleText: input.scheduleText.trim(),
      ...(input.timezone ? { timezone: input.timezone } : {}),
    },
    origin,
  );
  return z.object({ draft: SessionScheduleDraftSchema }).parse(raw).draft;
}

export async function confirmSessionScheduleDraft(
  sessionId: string,
  draft: SessionScheduleDraft,
  origin: string = serverOrigin,
): Promise<SessionScheduleItem> {
  const autonomy = draft.autonomy?.trim();
  if (!autonomy || draft.nextRunsMs.length !== 3) {
    throw new SessionSchedulesApiError(
      400,
      "schedule_confirmation_required",
      "실행 권한과 다음 3회 예정 시각을 모두 확인해야 켤 수 있어요.",
    );
  }
  const raw = await sendScheduleMutation(
    "POST",
    `/sessions/${encodeURIComponent(sessionId)}/schedule-drafts/${encodeURIComponent(draft.id)}/confirm`,
    {
      expectedRevision: draft.revision,
      confirmedNextRunsMs: draft.nextRunsMs.slice(0, 3),
      confirmedAutonomy: autonomy,
    },
    origin,
  );
  return z.object({ schedule: SessionScheduleItemSchema }).parse(raw).schedule;
}

export async function cancelSessionScheduleDraft(
  sessionId: string,
  draftId: string,
  expectedRevision: string,
  origin: string = serverOrigin,
): Promise<void> {
  await sendScheduleMutation(
    "DELETE",
    `/sessions/${encodeURIComponent(sessionId)}/schedule-drafts/${encodeURIComponent(draftId)}`,
    { expectedRevision },
    origin,
  );
}

export async function pauseSessionSchedule(
  sessionId: string,
  scheduleId: string,
  expectedRevision: string,
  origin: string = serverOrigin,
): Promise<void> {
  await sendScheduleMutation(
    "POST",
    `/sessions/${encodeURIComponent(sessionId)}/schedules/${encodeURIComponent(scheduleId)}/pause`,
    { expectedRevision },
    origin,
  );
}

export async function resumeSessionSchedule(
  sessionId: string,
  scheduleId: string,
  expectedRevision: string,
  origin: string = serverOrigin,
): Promise<void> {
  await sendScheduleMutation(
    "POST",
    `/sessions/${encodeURIComponent(sessionId)}/schedules/${encodeURIComponent(scheduleId)}/resume`,
    { expectedRevision },
    origin,
  );
}

export async function runSessionScheduleNow(
  sessionId: string,
  scheduleId: string,
  expectedRevision: string,
  origin: string = serverOrigin,
): Promise<SessionScheduleRun> {
  const raw = await sendScheduleMutation(
    "POST",
    `/sessions/${encodeURIComponent(sessionId)}/schedules/${encodeURIComponent(scheduleId)}/run`,
    { expectedRevision },
    origin,
  );
  return z
    .object({
      idempotentReplay: z.boolean().optional(),
      run: SessionScheduleRunSchema,
    })
    .parse(raw).run;
}

const SessionScheduleEditPreviewSchema = z.object({
  title: z.string(),
  promptMd: z.string(),
  schedule: z.unknown().optional(),
  nextRunsMs: z.array(z.number()),
  autonomy: z.string(),
});
export type SessionScheduleEditPreview = z.infer<typeof SessionScheduleEditPreviewSchema>;

type UpdateSessionScheduleResult =
  | { readonly kind: "updated"; readonly schedule: SessionScheduleItem }
  | { readonly kind: "needs_confirmation"; readonly preview: SessionScheduleEditPreview };

export async function updateSessionSchedule(
  sessionId: string,
  scheduleId: string,
  input: {
    readonly expectedRevision: string;
    readonly title?: string;
    readonly promptMd?: string;
    readonly scheduleText?: string;
    readonly timezone?: string;
    readonly confirmedNextRunsMs?: readonly number[];
    readonly confirmedAutonomy?: string;
  },
  origin: string = serverOrigin,
): Promise<UpdateSessionScheduleResult> {
  const res = await fetch(
    `${origin}/api/sessions/${encodeURIComponent(sessionId)}/schedules/${encodeURIComponent(scheduleId)}`,
    {
      method: "PATCH",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        requestId: makeScheduleRequestId(),
        expectedRevision: input.expectedRevision,
        ...(input.title !== undefined ? { title: input.title } : {}),
        ...(input.promptMd !== undefined ? { promptMd: input.promptMd } : {}),
        ...(input.scheduleText !== undefined ? { scheduleText: input.scheduleText } : {}),
        ...(input.timezone !== undefined ? { timezone: input.timezone } : {}),
        ...(input.confirmedNextRunsMs !== undefined
          ? { confirmedNextRunsMs: [...input.confirmedNextRunsMs] }
          : {}),
        ...(input.confirmedAutonomy !== undefined
          ? { confirmedAutonomy: input.confirmedAutonomy }
          : {}),
      }),
    },
  );
  if (res.status === 401) {
    useConnectionStore.getState().setAuth("unauthorized");
  }
  const raw: unknown = await res.json().catch(() => null);
  if (res.status === 409) {
    const previewParsed = z
      .object({
        error: z.object({ code: z.string().optional() }).optional(),
        preview: SessionScheduleEditPreviewSchema,
      })
      .safeParse(raw);
    if (previewParsed.success) {
      return { kind: "needs_confirmation", preview: previewParsed.data.preview };
    }
  }
  if (!res.ok) {
    const parsed = ErrorEnvelopeSchema.safeParse(raw);
    const code =
      parsed.success && parsed.data.error?.code ? parsed.data.error.code : `http_${res.status}`;
    const message =
      parsed.success && parsed.data.error?.message
        ? parsed.data.error.message
        : `Request failed with HTTP ${res.status}`;
    explainDeviceRefusal(res, code, message);
    throw new SessionSchedulesApiError(res.status, code, message);
  }
  return {
    kind: "updated",
    schedule: z.object({ schedule: SessionScheduleItemSchema }).parse(raw).schedule,
  };
}

export async function deleteSessionSchedule(
  sessionId: string,
  scheduleId: string,
  expectedRevision: string,
  origin: string = serverOrigin,
): Promise<void> {
  await sendScheduleMutation(
    "DELETE",
    `/sessions/${encodeURIComponent(sessionId)}/schedules/${encodeURIComponent(scheduleId)}`,
    { expectedRevision },
    origin,
  );
}
