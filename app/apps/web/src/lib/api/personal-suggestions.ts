import type { PersonalAssistContext } from "@codeden/contracts";
import { z } from "zod";
import {
  openPersonalContext,
  type PersonalContextSession,
  StyleSessionEnded,
  StyleUnavailable,
} from "@/lib/api/personal-reply-style";
import {
  reportPersonalAssistAccessLost,
  reportPersonalAssistUnavailable,
} from "@/lib/personal-assist-authority";

export const PersonalOpaqueIdSchema = z
  .string()
  .trim()
  .min(1)
  .max(128)
  .regex(/^[A-Za-z0-9_.:-]+$/);

export const PersonalPreferencesSchema = z.strictObject({
  accountId: PersonalOpaqueIdSchema,
  feature: z.literal("reply_style"),
  optedOut: z.boolean(),
  snoozedUntilMs: z.number().int().nullable(),
  dismissedAtMs: z.number().int().nullable(),
});
export type PersonalPreferences = z.infer<typeof PersonalPreferencesSchema>;

export const PersonalPreferencesResponseSchema = z.strictObject({
  preferences: PersonalPreferencesSchema,
});

export const PersonalSuggestionStatusSchema = z.enum([
  "reserved",
  "shown",
  "dismissed",
  "opted_out",
  "invalidated",
]);

export const PersonalSuggestionSchema = z.strictObject({
  suggestionId: PersonalOpaqueIdSchema,
  accountId: PersonalOpaqueIdSchema,
  feature: z.literal("reply_style"),
  requestId: PersonalOpaqueIdSchema,
  deviceId: PersonalOpaqueIdSchema,
  status: PersonalSuggestionStatusSchema,
  completedCount: z.number().int().nonnegative(),
  windowDays: z.literal(7),
  claimedAtMs: z.number().int(),
  leaseExpiresAtMs: z.number().int(),
  shownAtMs: z.number().int().nullable(),
});
export type PersonalSuggestion = z.infer<typeof PersonalSuggestionSchema>;

export const SuggestionNoneReasonSchema = z.enum([
  "already_claimed",
  "opted_out",
  "cooldown",
  "style_exists",
  "unknown_request",
  "insufficient_signals",
  "daily_cap",
]);
export type SuggestionNoneReason = z.infer<typeof SuggestionNoneReasonSchema>;

export const SuggestionEvaluationSchema = z.discriminatedUnion("decision", [
  z.strictObject({
    decision: z.literal("show"),
    reused: z.boolean(),
    suggestion: PersonalSuggestionSchema,
  }),
  z.strictObject({
    decision: z.literal("none"),
    reason: SuggestionNoneReasonSchema,
  }),
]);
export type SuggestionEvaluation = z.infer<typeof SuggestionEvaluationSchema>;

export const PersonalSuggestionResponseSchema = z.strictObject({
  suggestion: PersonalSuggestionSchema,
});

export const PersonalSuggestionFeedbackActionSchema = z.enum(["dismiss", "opt_out"]);
export type PersonalSuggestionFeedbackAction = z.infer<
  typeof PersonalSuggestionFeedbackActionSchema
>;

export const PersonalSuggestionErrorCodeSchema = z.enum([
  "invalid_request",
  "owner_required",
  "device_mismatch",
  "suggestion_not_found",
  "suggestion_claimed_by_other_device",
  "suggestion_closed",
  "suggestion_expired",
  "invalid_account_id",
  "invalid_device_id",
  "invalid_request_id",
  "invalid_suggestion_id",
  "invalid_action",
  "capability_unavailable",
]);
export type PersonalSuggestionErrorCode =
  | z.infer<typeof PersonalSuggestionErrorCodeSchema>
  | "unknown";

const ErrorEnvelopeSchema = z.object({
  error: z.object({
    code: z.string(),
    message: z.string().optional(),
  }),
});

export class PersonalSuggestionError extends Error {
  constructor(
    readonly status: number,
    readonly code: PersonalSuggestionErrorCode,
    message?: string,
  ) {
    super(message ?? code);
    this.name = "PersonalSuggestionError";
  }
}

export function isSuggestionDeviceConflict(error: unknown): boolean {
  return (
    error instanceof PersonalSuggestionError &&
    (error.code === "device_mismatch" || error.code === "suggestion_claimed_by_other_device")
  );
}

export function isSuggestionExpiredError(error: unknown): boolean {
  return error instanceof PersonalSuggestionError && error.code === "suggestion_expired";
}

export function isSuggestionClosedOrMissingError(error: unknown): boolean {
  return (
    error instanceof PersonalSuggestionError &&
    (error.code === "suggestion_closed" || error.code === "suggestion_not_found")
  );
}

async function parseErrorCode(
  session: PersonalContextSession,
  res: Response,
): Promise<{ code: PersonalSuggestionErrorCode; message?: string }> {
  try {
    const raw = await session.readJson(res);
    const parsed = ErrorEnvelopeSchema.safeParse(raw);
    if (parsed.success) {
      const known = PersonalSuggestionErrorCodeSchema.safeParse(parsed.data.error.code);
      return {
        code: known.success ? known.data : "unknown",
        message: parsed.data.error.message,
      };
    }
  } catch (error) {
    if (error instanceof StyleSessionEnded) throw error;
  }
  return { code: "unknown" };
}

async function suggestionRequest(
  session: PersonalContextSession,
  path: string,
  method: "GET" | "POST",
  body?: object,
): Promise<unknown> {
  const res = await session.fetchPersonal(path, method, body);
  if (!res.ok) {
    if (res.status === 503) {
      reportPersonalAssistUnavailable();
      throw new StyleUnavailable();
    }
    if (res.status === 401) {
      reportPersonalAssistAccessLost(false);
      throw new StyleSessionEnded();
    }
    const detail = await parseErrorCode(session, res);
    if (res.status === 403 && detail.code !== "device_mismatch") {
      reportPersonalAssistAccessLost(true);
      throw new StyleSessionEnded();
    }
    throw new PersonalSuggestionError(res.status, detail.code, detail.message);
  }
  return session.readJson(res);
}

export async function getPersonalPreferences(
  session: PersonalContextSession,
): Promise<PersonalPreferences> {
  const accountId = PersonalOpaqueIdSchema.parse(session.context.accountId);
  const query = new URLSearchParams({ accountId });
  const raw = await suggestionRequest(session, `preferences?${query}`, "GET");
  const { preferences } = PersonalPreferencesResponseSchema.parse(raw);
  if (preferences.accountId !== accountId) {
    throw new StyleSessionEnded("Account changed");
  }
  await session.verify();
  return preferences;
}

export async function optInPersonalSuggestions(
  session: PersonalContextSession,
): Promise<PersonalPreferences> {
  const accountId = PersonalOpaqueIdSchema.parse(session.context.accountId);
  const raw = await suggestionRequest(session, "preferences/opt-in", "POST", { accountId });
  const { preferences } = PersonalPreferencesResponseSchema.parse(raw);
  if (preferences.accountId !== accountId) {
    throw new StyleSessionEnded("Account changed");
  }
  await session.verify();
  return preferences;
}

export async function evaluatePersonalSuggestion(
  session: PersonalContextSession,
  requestId: string,
): Promise<SuggestionEvaluation> {
  const accountId = PersonalOpaqueIdSchema.parse(session.context.accountId);
  const deviceId = PersonalOpaqueIdSchema.parse(session.context.deviceId);
  const normalizedRequestId = PersonalOpaqueIdSchema.parse(requestId);
  const raw = await suggestionRequest(session, "suggestions/evaluate", "POST", {
    accountId,
    deviceId,
    requestId: normalizedRequestId,
  });
  const evaluation = SuggestionEvaluationSchema.parse(raw);
  if (evaluation.decision === "show") {
    const { suggestion } = evaluation;
    if (
      suggestion.accountId !== accountId ||
      suggestion.deviceId !== deviceId ||
      suggestion.requestId !== normalizedRequestId
    ) {
      throw new StyleSessionEnded("Suggestion context mismatch");
    }
  }
  await session.verify();
  return evaluation;
}

export async function markPersonalSuggestionShown(
  session: PersonalContextSession,
  suggestionId: string,
): Promise<PersonalSuggestion> {
  const deviceId = PersonalOpaqueIdSchema.parse(session.context.deviceId);
  const normalizedSuggestionId = PersonalOpaqueIdSchema.parse(suggestionId);
  const raw = await suggestionRequest(
    session,
    `suggestions/${encodeURIComponent(normalizedSuggestionId)}/shown`,
    "POST",
    { deviceId },
  );
  const { suggestion } = PersonalSuggestionResponseSchema.parse(raw);
  if (
    suggestion.suggestionId !== normalizedSuggestionId ||
    suggestion.accountId !== session.context.accountId ||
    suggestion.deviceId !== deviceId
  ) {
    throw new StyleSessionEnded("Suggestion context mismatch");
  }
  await session.verify();
  return suggestion;
}

export async function submitPersonalSuggestionFeedback(
  session: PersonalContextSession,
  suggestionId: string,
  action: PersonalSuggestionFeedbackAction,
): Promise<PersonalPreferences> {
  const normalizedSuggestionId = PersonalOpaqueIdSchema.parse(suggestionId);
  const validatedAction = PersonalSuggestionFeedbackActionSchema.parse(action);
  const raw = await suggestionRequest(
    session,
    `suggestions/${encodeURIComponent(normalizedSuggestionId)}/feedback`,
    "POST",
    { action: validatedAction },
  );
  const { preferences } = PersonalPreferencesResponseSchema.parse(raw);
  if (preferences.accountId !== session.context.accountId) {
    throw new StyleSessionEnded("Account changed");
  }
  await session.verify();
  return preferences;
}

async function withPersonalOwnerSession<T>(
  owner: PersonalAssistContext,
  signal: AbortSignal,
  fn: (session: PersonalContextSession) => Promise<T>,
): Promise<T> {
  const session = await openPersonalContext(signal);
  try {
    if (
      session.context.accountId !== owner.accountId ||
      session.context.deviceId !== owner.deviceId
    ) {
      throw new StyleSessionEnded("Personal assist session changed");
    }
    return await fn(session);
  } finally {
    session.dispose();
  }
}

export const personalSuggestionKeys = {
  all: ["personal-assist", "suggestions"] as const,
  preferences: (scope: string, accountId: string) =>
    ["personal-assist", "suggestions", "preferences", scope, accountId] as const,
};

export function fetchPersonalPreferencesForOwner(
  owner: PersonalAssistContext,
  signal: AbortSignal,
): Promise<PersonalPreferences> {
  return withPersonalOwnerSession(owner, signal, getPersonalPreferences);
}

export function optInPersonalSuggestionsForOwner(
  owner: PersonalAssistContext,
  signal: AbortSignal,
): Promise<PersonalPreferences> {
  return withPersonalOwnerSession(owner, signal, optInPersonalSuggestions);
}

export function evaluatePersonalSuggestionForOwner(
  owner: PersonalAssistContext,
  requestId: string,
  signal: AbortSignal,
): Promise<SuggestionEvaluation> {
  return withPersonalOwnerSession(owner, signal, (session) =>
    evaluatePersonalSuggestion(session, requestId),
  );
}

export function markPersonalSuggestionShownForOwner(
  owner: PersonalAssistContext,
  suggestionId: string,
  signal: AbortSignal,
): Promise<PersonalSuggestion> {
  return withPersonalOwnerSession(owner, signal, (session) =>
    markPersonalSuggestionShown(session, suggestionId),
  );
}

export function submitPersonalSuggestionFeedbackForOwner(
  owner: PersonalAssistContext,
  suggestionId: string,
  action: PersonalSuggestionFeedbackAction,
  signal: AbortSignal,
): Promise<PersonalPreferences> {
  return withPersonalOwnerSession(owner, signal, (session) =>
    submitPersonalSuggestionFeedback(session, suggestionId, action),
  );
}
