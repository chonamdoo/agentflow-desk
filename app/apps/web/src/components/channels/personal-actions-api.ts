import { z } from "zod";
import { serverOrigin } from "@/lib/api";

const S = z.string();
const I = z.number().int();
const B = z.boolean();

export const PersonalActionIdSchema = S.regex(/^[A-Za-z0-9_-]{1,96}$/);

export const PersonalActionBoundDecisionSchema = z.strictObject({
  approvalId: S.min(1),
  canonicalPayloadSha256: S.min(1),
  permissionVersion: I,
  effectId: S.min(1),
});

export const PersonalActionReconcileRequestSchema = z.strictObject({
  providerResultId: S.regex(/^[A-Za-z0-9_.:-]{1,128}$/).optional(),
});

export const PersonalActionAuditEntrySchema = z.object({
  auditId: S,
  actionId: PersonalActionIdSchema,
  effectId: S,
  eventKind: S,
  actor: S,
  deviceId: S,
  recordedAt: I,
  actionKind: S,
  connectionId: S,
  targetRef: S,
  outcome: S,
  outcomeCode: S,
  externalRef: S.nullable(),
  permissionVersion: I,
});

export const PersonalActionSchema = z.object({
  actionId: PersonalActionIdSchema,
  approvalId: S.nullable(),
  owner: S,
  deviceScope: S,
  botId: S,
  conversationId: S,
  connectionId: S,
  connectorId: S,
  serviceKind: S,
  accountId: S,
  actionKind: S,
  state: S,
  canonicalPayloadSha256: S,
  effectFingerprint: S,
  effectId: S,
  permissionVersion: I,
  policyEpoch: I,
  expiresAt: I,
  confirmRepeat: B,
  targetRef: S,
  preview: z.unknown().nullable(),
  approvedAt: I.nullable(),
  approvedBy: S.nullable(),
  approvedDevice: S.nullable(),
  claimedAt: I.nullable(),
  dispatchAttemptedAt: I.nullable(),
  completedAt: I.nullable(),
  outcomeCode: S.nullable(),
  externalRef: S.nullable(),
  externalLink: S.nullable(),
  confirmedStart: S.nullable(),
  confirmedEnd: S.nullable(),
  createdAt: I,
  updatedAt: I,
});

const PersonalActionResultBaseSchema = PersonalActionSchema.pick({
  state: true,
  actionId: true,
  effectId: true,
  externalRef: true,
  externalLink: true,
  confirmedStart: true,
  confirmedEnd: true,
  outcomeCode: true,
}).extend({
  action: PersonalActionSchema,
});

export const PersonalActionExecuteResultSchema = PersonalActionResultBaseSchema.extend({
  ok: B,
  reconcileRequired: B,
});

export const PersonalActionReconcileResultSchema = PersonalActionResultBaseSchema.extend({
  reconciled: B,
});

export const PersonalActionListSchema = z.object({
  actions: z.array(PersonalActionSchema),
});

export const PersonalActionDetailSchema = z.object({
  action: PersonalActionSchema,
});

export const PersonalActionAuditResultSchema = z.object({
  audit: z.array(PersonalActionAuditEntrySchema),
});

export type PersonalAction = z.infer<typeof PersonalActionSchema>;
export type PersonalActionBoundDecision = z.infer<typeof PersonalActionBoundDecisionSchema>;
export type PersonalActionReconcileRequest = z.infer<typeof PersonalActionReconcileRequestSchema>;
export type PersonalActionExecuteResult = z.infer<typeof PersonalActionExecuteResultSchema>;
export type PersonalActionReconcileResult = z.infer<typeof PersonalActionReconcileResultSchema>;
export type PersonalActionAuditEntry = z.infer<typeof PersonalActionAuditEntrySchema>;

export class PersonalActionError extends Error {
  readonly status: number;
  readonly code: string;
  readonly isCapabilityUnavailable: boolean;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = "PersonalActionError";
    this.status = status;
    this.code = code;
    this.isCapabilityUnavailable =
      (status === 501 || status === 503) && code === "capability_unavailable";
  }
}

const ACTIONS_BASE = "/api/personal-connections/actions";

function assertValidActionId(actionId: string): string {
  return PersonalActionIdSchema.parse(actionId);
}

function extractError(status: number, payload: unknown): PersonalActionError {
  const errObj =
    payload && typeof payload === "object" && "error" in payload
      ? (payload.error as { code?: string; reason?: string; message?: string } | null)
      : null;
  const code =
    typeof errObj?.code === "string" && errObj.code.length > 0
      ? errObj.code
      : typeof errObj?.reason === "string" && errObj.reason.length > 0
        ? errObj.reason
        : `http_${status}`;
  const message =
    typeof errObj?.message === "string" && errObj.message.length > 0 ? errObj.message : code;
  return new PersonalActionError(status, code, message);
}

async function fetchActionJson<T>(
  path: string,
  schema: z.ZodType<T>,
  opts: {
    method?: string;
    body?: unknown;
    signal?: AbortSignal;
    allowStructuredStatuses?: readonly number[];
  } = {},
): Promise<{ status: number; data: T }> {
  const response = await fetch(`${serverOrigin}${path}`, {
    method: opts.method ?? "GET",
    credentials: "include",
    cache: "no-store",
    redirect: "error",
    signal: opts.signal,
    ...(opts.body !== undefined
      ? { headers: { "content-type": "application/json" }, body: JSON.stringify(opts.body) }
      : {}),
  });
  const payload = await response.json().catch(() => null);
  opts.signal?.throwIfAborted();

  if (response.ok) {
    return { status: response.status, data: schema.parse(payload) };
  }

  if (opts.allowStructuredStatuses?.includes(response.status)) {
    const parsed = schema.safeParse(payload);
    if (parsed.success) {
      return { status: response.status, data: parsed.data };
    }
  }

  throw extractError(response.status, payload);
}

export async function listPersonalActions(signal?: AbortSignal): Promise<PersonalAction[]> {
  const { data } = await fetchActionJson(ACTIONS_BASE, PersonalActionListSchema, { signal });
  return data.actions;
}

export async function getPersonalAction(
  actionId: string,
  signal?: AbortSignal,
): Promise<PersonalAction> {
  const id = assertValidActionId(actionId);
  const { data } = await fetchActionJson(`${ACTIONS_BASE}/${id}`, PersonalActionDetailSchema, {
    signal,
  });
  return data.action;
}

export async function executePersonalAction(
  actionId: string,
  decision: PersonalActionBoundDecision,
  signal?: AbortSignal,
): Promise<{ status: number; result: PersonalActionExecuteResult }> {
  const id = assertValidActionId(actionId);
  const validated = PersonalActionBoundDecisionSchema.parse(decision);
  const { status, data } = await fetchActionJson(
    `${ACTIONS_BASE}/${id}/execute`,
    PersonalActionExecuteResultSchema,
    {
      method: "POST",
      body: validated,
      signal,
      allowStructuredStatuses: [502],
    },
  );
  return { status, result: data };
}

export async function reconcilePersonalAction(
  actionId: string,
  req: PersonalActionReconcileRequest = {},
  signal?: AbortSignal,
): Promise<{ status: number; result: PersonalActionReconcileResult }> {
  const id = assertValidActionId(actionId);
  const body =
    req.providerResultId && req.providerResultId.trim().length > 0
      ? PersonalActionReconcileRequestSchema.parse({
          providerResultId: req.providerResultId.trim(),
        })
      : {};
  const { status, data } = await fetchActionJson(
    `${ACTIONS_BASE}/${id}/reconcile`,
    PersonalActionReconcileResultSchema,
    {
      method: "POST",
      body,
      signal,
      allowStructuredStatuses: [503],
    },
  );
  return { status, result: data };
}

export async function getPersonalActionAudit(
  actionId: string,
  signal?: AbortSignal,
): Promise<PersonalActionAuditEntry[]> {
  const id = assertValidActionId(actionId);
  const { data } = await fetchActionJson(
    `${ACTIONS_BASE}/${id}/audit`,
    PersonalActionAuditResultSchema,
    { signal },
  );
  return data.audit;
}

export function canExecutePersonalAction(action: PersonalAction): boolean {
  return (
    action.state === "pending_approval" &&
    action.approvedAt !== null &&
    action.approvalId !== null &&
    action.approvalId.length > 0
  );
}

export function canReconcilePersonalAction(action: PersonalAction): boolean {
  return action.state === "outcome_uncertain";
}

export function matchesBoundDecision(
  latest: PersonalAction,
  expected: PersonalActionBoundDecision,
): boolean {
  return (
    latest.approvalId === expected.approvalId &&
    latest.permissionVersion === expected.permissionVersion &&
    latest.canonicalPayloadSha256 === expected.canonicalPayloadSha256 &&
    latest.effectId === expected.effectId
  );
}
