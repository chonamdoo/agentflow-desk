import { createHash } from "node:crypto";
import { validateSubscriptionEnvelope } from "@codeden/providers";
import { z } from "zod";
import type { WakeTurnContext } from "../af/wake-provenance";
import { assertNoPlaintextSecrets } from "../security/secret-ingress-guard";

export const INBOUND_EMAIL_MAX_BODY_BYTES = 128 * 1024;
const INBOUND_EMAIL_MAX_SUBJECT_CHARS = 512;
const EMAIL_ADDRESS_RE = /^[^\s@<>()[\]\\,;:"']+@[^\s@<>()[\]\\,;:"']+\.[^\s@<>()[\]\\,;:"']{2,}$/;
const SAFE_EMAIL_MSG_ID_RE = /^[A-Za-z0-9._:@<>+-]{1,256}$/;

export const INBOUND_EMAIL_ALLOWED_ACTIONS = [
  "read_local",
  "draft_local",
  "inbox_proposal",
  "record_signal",
] as const;

export type InboundEmailAllowedAction = (typeof INBOUND_EMAIL_ALLOWED_ACTIONS)[number];

export const INBOUND_EMAIL_FORBIDDEN_ACTIONS = [
  "approve",
  "ticket_consume",
  "resume",
  "signoff",
  "send",
  "write_external",
  "financial",
  "destructive",
  "af_delegate",
] as const;

export type InboundEmailForbiddenAction = (typeof INBOUND_EMAIL_FORBIDDEN_ACTIONS)[number];
export type InboundEmailRequestedAction = InboundEmailAllowedAction | InboundEmailForbiddenAction;

export type InboundEmailTriggerStatus = 400 | 403 | 413;

export class InboundEmailTriggerError extends Error {
  constructor(
    readonly status: InboundEmailTriggerStatus,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "InboundEmailTriggerError";
  }
}

export const InboundEmailPayloadSchema = z
  .object({
    messageId: z.string().min(1).max(256),
    from: z.string().min(3).max(320),
    to: z.string().min(3).max(320),
    subject: z.string().max(INBOUND_EMAIL_MAX_SUBJECT_CHARS),
    bodyText: z.string(),
    receivedAt: z.string().optional(),
    replyTo: z.string().min(3).max(320).optional(),
    inReplyTo: z.string().min(1).max(256).optional(),
  })
  .strict();

export type RawInboundEmailPayload = z.infer<typeof InboundEmailPayloadSchema>;

export interface NormalizedInboundEmailTrigger {
  readonly source: "inbound_email";
  readonly messageId: string;
  readonly from: string;
  readonly to: string;
  readonly subject: string;
  readonly bodyText: string;
  readonly receivedAt: string;
  readonly payloadSha256: string;
  readonly untrusted: true;
  readonly taint: 1;
  readonly authorityCeiling: 1;
  readonly maxAutonomyMode: "read_and_draft";
  readonly canApprove: false;
  readonly canConsumeTickets: false;
  readonly canResumeRuns: false;
  readonly canSignOff: false;
  readonly canSendOutbound: false;
  readonly canMutateAfLedger: false;
  readonly wakeContext: WakeTurnContext;
}

export interface InboundEmailTriggerSummary {
  readonly mode: "read_only_trigger";
  readonly previewPath: string;
  readonly taint: 1;
  readonly authorityCeiling: 1;
  readonly maxAutonomyMode: "read_and_draft";
  readonly approvalAllowed: false;
  readonly outboundSendAllowed: false;
  readonly maxBodyBytes: number;
  readonly allowedActions: readonly InboundEmailAllowedAction[];
  readonly rejectedCommandClasses: readonly ["approve", "ticket", "resume", "signoff"];
}

const ALLOWED_EMAIL_ACTION_SET: ReadonlySet<string> = new Set(INBOUND_EMAIL_ALLOWED_ACTIONS);

const SLASH_CONTROL_CMD_RE =
  /^\/(?:approve|ticket|resume|signoff|sign-off|decide|confirm|abort|start)(?:\s|$|:)/i;
const PREFIX_CONTROL_CMD_RE = /^(?:approve|af_t|ticket|resume|signoff|sign-off)\s*:/i;
const BRACKET_CONTROL_MARKER_RE = /\[(?:approve|ticket|resume|signoff|sign-off)\]/i;
const STANDALONE_CONTROL_LINE_RE =
  /^(?:approve|approved|signoff|sign-off|sign\s+off|resume|confirm\s+ticket|consume\s+ticket)(?:\s+[A-Za-z0-9_.:-]+)?$/i;
const OPAQUE_TICKET_ID_RE = /\bact_[A-Za-z0-9_-]{8,96}\b/i;

function normalizeEmailAddress(raw: string, fieldName: string): string {
  const trimmed = raw.trim().toLowerCase();
  if (!EMAIL_ADDRESS_RE.test(trimmed)) {
    throw new InboundEmailTriggerError(
      400,
      "invalid_email_address",
      `Inbound email ${fieldName} must be a valid email address`,
    );
  }
  return trimmed;
}

function normalizeMessageId(raw: string): string {
  const trimmed = raw.trim();
  if (!SAFE_EMAIL_MSG_ID_RE.test(trimmed)) {
    throw new InboundEmailTriggerError(
      400,
      "invalid_email_message_id",
      "Inbound email messageId must match safe identifier syntax",
    );
  }
  return trimmed;
}

function stripZeroWidthAndControl(text: string): string {
  return text.normalize("NFKC").replace(/[\p{Cf}]/gu, "");
}

function stripQuotePrefixes(text: string): string {
  return text.replace(/^\s*(?:>\s*)+/, "").trim();
}

function containsForbiddenEmailControlCommand(subject: string, bodyText: string): string | null {
  const normalizedSubject = stripQuotePrefixes(stripZeroWidthAndControl(subject));
  if (
    SLASH_CONTROL_CMD_RE.test(normalizedSubject) ||
    PREFIX_CONTROL_CMD_RE.test(normalizedSubject) ||
    BRACKET_CONTROL_MARKER_RE.test(normalizedSubject) ||
    STANDALONE_CONTROL_LINE_RE.test(normalizedSubject) ||
    OPAQUE_TICKET_ID_RE.test(normalizedSubject)
  ) {
    return "subject";
  }

  const normalizedBody = stripZeroWidthAndControl(bodyText);
  if (OPAQUE_TICKET_ID_RE.test(normalizedBody)) {
    return "ticket_reference";
  }

  const lines = normalizedBody.split(/\r?\n/);
  for (const rawLine of lines) {
    const line = stripQuotePrefixes(rawLine);
    if (line.length === 0) continue;
    if (
      SLASH_CONTROL_CMD_RE.test(line) ||
      PREFIX_CONTROL_CMD_RE.test(line) ||
      BRACKET_CONTROL_MARKER_RE.test(line) ||
      STANDALONE_CONTROL_LINE_RE.test(line)
    ) {
      return "body";
    }
  }
  return null;
}

export function normalizeInboundEmailTrigger(
  rawInput: unknown,
  opts: { readonly nowMs?: number } = {},
): NormalizedInboundEmailTrigger {
  const parsed = InboundEmailPayloadSchema.safeParse(rawInput);
  if (!parsed.success) {
    throw new InboundEmailTriggerError(
      400,
      "invalid_inbound_email_payload",
      "Inbound email payload failed strict schema validation",
    );
  }
  const input = parsed.data;
  if (
    input.subject.includes("\0") ||
    input.bodyText.includes("\0") ||
    input.messageId.includes("\0")
  ) {
    throw new InboundEmailTriggerError(
      400,
      "invalid_inbound_email_payload",
      "Inbound email payload must not contain null bytes",
    );
  }
  const bodyBytes = Buffer.byteLength(input.bodyText, "utf8");
  if (bodyBytes > INBOUND_EMAIL_MAX_BODY_BYTES) {
    throw new InboundEmailTriggerError(
      413,
      "inbound_email_too_large",
      `Inbound email body must not exceed ${INBOUND_EMAIL_MAX_BODY_BYTES} bytes`,
    );
  }

  const messageId = normalizeMessageId(input.messageId);
  const from = normalizeEmailAddress(input.from, "from");
  const to = normalizeEmailAddress(input.to, "to");
  if (input.replyTo !== undefined) {
    normalizeEmailAddress(input.replyTo, "replyTo");
  }

  const nowMs = opts.nowMs ?? Date.now();
  const receivedAt = input.receivedAt ? input.receivedAt.trim() : new Date(nowMs).toISOString();
  if (!Number.isFinite(Date.parse(receivedAt))) {
    throw new InboundEmailTriggerError(
      400,
      "invalid_email_timestamp",
      "Inbound email receivedAt must be a valid ISO timestamp",
    );
  }

  const subject = input.subject.trim();
  const bodyText = input.bodyText;

  assertNoPlaintextSecrets({ text: `${subject}\n${bodyText}` });

  const forbiddenLocation = containsForbiddenEmailControlCommand(subject, bodyText);
  if (forbiddenLocation !== null) {
    throw new InboundEmailTriggerError(
      403,
      "email_approval_channel_forbidden",
      `Inbound email is a read-only trigger and cannot carry approval, ticket, resume, or sign-off commands (${forbiddenLocation})`,
    );
  }

  const subscriptionEnvelope = validateSubscriptionEnvelope({
    source: "email",
    trust: "untrusted",
    taint: 1,
    authorityCeiling: 1,
  });
  if (subscriptionEnvelope.taint !== 1 || subscriptionEnvelope.authorityCeiling > 1) {
    throw new InboundEmailTriggerError(
      403,
      "invalid_email_trigger_provenance",
      "Inbound email trigger must enforce taint=1 and authorityCeiling<=1",
    );
  }

  const payloadSha256 = createHash("sha256")
    .update(JSON.stringify([messageId, from, to, subject, bodyText]), "utf8")
    .digest("hex");

  return Object.freeze({
    source: "inbound_email",
    messageId,
    from,
    to,
    subject,
    bodyText,
    receivedAt,
    payloadSha256,
    untrusted: true,
    taint: subscriptionEnvelope.taint,
    authorityCeiling: 1,
    maxAutonomyMode: "read_and_draft",
    canApprove: false,
    canConsumeTickets: false,
    canResumeRuns: false,
    canSignOff: false,
    canSendOutbound: false,
    canMutateAfLedger: false,
    wakeContext: Object.freeze({
      provenance: "external",
      userTurnId: null,
      turnNo: 0,
    }),
  });
}

export function assertInboundEmailActionAllowed(
  trigger: NormalizedInboundEmailTrigger,
  requestedAction: InboundEmailRequestedAction,
): void {
  if (
    trigger.source !== "inbound_email" ||
    trigger.untrusted !== true ||
    trigger.taint !== 1 ||
    trigger.authorityCeiling > 1 ||
    trigger.canApprove !== false ||
    trigger.canConsumeTickets !== false ||
    trigger.canResumeRuns !== false ||
    trigger.canSignOff !== false ||
    trigger.canSendOutbound !== false ||
    trigger.canMutateAfLedger !== false
  ) {
    throw new InboundEmailTriggerError(
      403,
      "invalid_email_trigger_provenance",
      "Inbound email trigger must carry taint=1, authorityCeiling<=1, and read-only provenance",
    );
  }
  if (requestedAction === "send") {
    throw new InboundEmailTriggerError(
      403,
      "email_outbound_send_forbidden",
      "Inbound email triggers never grant outbound send capability",
    );
  }
  if (!ALLOWED_EMAIL_ACTION_SET.has(requestedAction)) {
    throw new InboundEmailTriggerError(
      403,
      "email_action_forbidden",
      `Inbound email trigger cannot invoke privileged action (${requestedAction})`,
    );
  }
}

export function getInboundEmailTriggerSummary(): InboundEmailTriggerSummary {
  return Object.freeze({
    mode: "read_only_trigger",
    previewPath: "/api/channels/inbound/email/preview",
    taint: 1,
    authorityCeiling: 1,
    maxAutonomyMode: "read_and_draft",
    approvalAllowed: false,
    outboundSendAllowed: false,
    maxBodyBytes: INBOUND_EMAIL_MAX_BODY_BYTES,
    allowedActions: INBOUND_EMAIL_ALLOWED_ACTIONS,
    rejectedCommandClasses: Object.freeze(["approve", "ticket", "resume", "signoff"] as const),
  });
}
