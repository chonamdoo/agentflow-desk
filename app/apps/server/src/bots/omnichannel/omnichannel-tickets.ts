import { createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import { z } from "zod";

export const GENERAL_TICKET_TTL_SECONDS = 600;
export const HIGH_RISK_TICKET_TTL_SECONDS = 300;
export const MAX_CALLBACK_DATA_BYTES = 64;

export const ActionTicketActionSchema = z.enum([
  "approve",
  "deny",
  "skip",
  "signoff",
  "pause_routine",
  "run_less_often",
]);

export type ActionTicketAction = z.infer<typeof ActionTicketActionSchema>;

export const ActionTicketChannelSchema = z.enum([
  "desktop",
  "mobile",
  "telegram",
  "slack",
  "discord",
]);

export type ActionTicketChannel = z.infer<typeof ActionTicketChannelSchema>;

export const ActionRiskClassSchema = z.enum([
  "read",
  "reversible_l2",
  "send",
  "write_external",
  "signoff",
  "governance",
  "financial",
  "destructive",
  "credential_fill",
  "af_delegate_tainted",
  "permission_change",
  "estop_engage",
  "estop_release",
  "vault_raw",
  "raw_backup",
  "take_control",
]);

export type ActionRiskClass = z.infer<typeof ActionRiskClassSchema>;

const SHA256_HEX_RE = /^[0-9a-f]{64}$/;

export const ActionTicketSchema = z
  .object({
    ticketId: z.string().min(8).max(96),
    cardId: z.string().min(1).max(96),
    approvalId: z.string().min(1).max(96),
    action: ActionTicketActionSchema,
    payloadSha256: z.string().regex(SHA256_HEX_RE),
    botId: z.string().min(1).max(64),
    policyEpoch: z.number().int().nonnegative(),
    channel: ActionTicketChannelSchema,
    deviceBinding: z.string().min(1).max(128),
    exp: z.number().int().positive(),
    nonce: z.string().min(16).max(64),
    mac: z.string().regex(SHA256_HEX_RE),
  })
  .strict();

export type ActionTicket = z.infer<typeof ActionTicketSchema>;

export interface ChannelAuthContext {
  channel: ActionTicketChannel;
  paired: boolean;
  biometricVerified?: boolean;
  action: ActionTicketAction | "estop_engage" | "estop_release";
  riskClass: ActionRiskClass;
}

export interface ChannelAuthDecision {
  allowed: boolean;
  trustLevel: "owner" | "guest";
  code: "allowed" | "unpaired_guest_sender" | "channel_tier_denied" | "biometric_required";
  message: string;
}

const MOBILE_ALWAYS_FORBIDDEN = new Set<ActionRiskClass>([
  "permission_change",
  "vault_raw",
  "raw_backup",
  "take_control",
]);

const MOBILE_BIO_REQUIRED = new Set<ActionRiskClass>(["financial", "destructive", "estop_release"]);

const MESSENGER_FORBIDDEN_RISKS = new Set<ActionRiskClass>([
  "financial",
  "destructive",
  "credential_fill",
  "af_delegate_tainted",
  "permission_change",
  "estop_release",
  "vault_raw",
  "raw_backup",
  "take_control",
]);

const MESSENGER_APPROVABLE_RISKS = new Set<ActionRiskClass>(["read", "reversible_l2"]);

const MESSENGER_SAFE_ACTIONS = new Set<string>([
  "deny",
  "skip",
  "pause_routine",
  "run_less_often",
  "estop_engage",
]);

export function authorizeChannelAction(ctx: ChannelAuthContext): ChannelAuthDecision {
  if (ctx.channel === "desktop") {
    return {
      allowed: true,
      trustLevel: "owner",
      code: "allowed",
      message: "Local desktop operator authorized",
    };
  }
  if (!ctx.paired) {
    return {
      allowed: false,
      trustLevel: "guest",
      code: "unpaired_guest_sender",
      message: "Unpaired sender is treated as untrusted guest data",
    };
  }
  if (ctx.channel === "mobile") {
    if (MOBILE_ALWAYS_FORBIDDEN.has(ctx.riskClass)) {
      return {
        allowed: false,
        trustLevel: "owner",
        code: "channel_tier_denied",
        message: `Mobile channel cannot perform ${ctx.riskClass}`,
      };
    }
    if (
      (MOBILE_BIO_REQUIRED.has(ctx.riskClass) || ctx.action === "estop_release") &&
      ctx.biometricVerified !== true
    ) {
      return {
        allowed: false,
        trustLevel: "owner",
        code: "biometric_required",
        message: `Mobile biometric verification is required for ${ctx.riskClass}`,
      };
    }
    return {
      allowed: true,
      trustLevel: "owner",
      code: "allowed",
      message: "Paired mobile operator authorized",
    };
  }
  if (ctx.action === "estop_engage" || ctx.riskClass === "estop_engage") {
    return {
      allowed: true,
      trustLevel: "owner",
      code: "allowed",
      message: "Messenger estop engagement authorized",
    };
  }
  if (MESSENGER_SAFE_ACTIONS.has(ctx.action)) {
    if (
      ctx.riskClass === "permission_change" ||
      ctx.riskClass === "vault_raw" ||
      ctx.riskClass === "raw_backup"
    ) {
      return {
        allowed: false,
        trustLevel: "owner",
        code: "channel_tier_denied",
        message: `Messenger channel cannot perform ${ctx.riskClass}`,
      };
    }
    return {
      allowed: true,
      trustLevel: "owner",
      code: "allowed",
      message: "Messenger safe control action authorized",
    };
  }
  if (MESSENGER_FORBIDDEN_RISKS.has(ctx.riskClass)) {
    return {
      allowed: false,
      trustLevel: "owner",
      code: "channel_tier_denied",
      message: `Messenger channel cannot approve ${ctx.riskClass}`,
    };
  }
  if (ctx.action === "approve" && MESSENGER_APPROVABLE_RISKS.has(ctx.riskClass)) {
    return {
      allowed: true,
      trustLevel: "owner",
      code: "allowed",
      message: "Messenger approval authorized for reversible L2 or lower risk",
    };
  }
  return {
    allowed: false,
    trustLevel: "owner",
    code: "channel_tier_denied",
    message: `Messenger channel cannot execute ${ctx.action} for ${ctx.riskClass}`,
  };
}

export interface PendingApprovalRecord {
  approvalId: string;
  cardId: string;
  botId: string;
  payloadSha256: string;
  policyEpoch: number;
  riskClass: ActionRiskClass;
  status: "pending" | "consumed" | "void";
}

export interface IssueTicketInput {
  cardId: string;
  approvalId: string;
  action: ActionTicketAction;
  payloadSha256: string;
  botId: string;
  policyEpoch: number;
  riskClass: ActionRiskClass;
  channel: ActionTicketChannel;
  deviceBinding: string;
  nowSec?: number;
}

export interface ConsumeTicketContext {
  nowSec?: number;
  deviceBinding: string;
  paired: boolean;
  biometricVerified?: boolean;
  unsafeDisableCas?: boolean;
  unsafeDisableTierCheck?: boolean;
}

export interface ConsumeTicketResult {
  ok: boolean;
  code:
    | "consumed"
    | "invalid_ticket"
    | "invalid_mac"
    | "ticket_expired"
    | "device_binding_mismatch"
    | "approval_not_found"
    | "approval_not_pending"
    | "ticket_already_used"
    | "payload_sha256_mismatch"
    | "policy_epoch_mismatch"
    | "card_mismatch"
    | "bot_mismatch"
    | "unpaired_guest_sender"
    | "channel_tier_denied"
    | "biometric_required";
  trustLevel?: "owner" | "guest";
  message: string;
}

function safeHexEqual(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  return timingSafeEqual(Buffer.from(a, "utf8"), Buffer.from(b, "utf8"));
}

function computeTicketMac(secretKey: Buffer, fields: Omit<ActionTicket, "mac">): string {
  const canonical = JSON.stringify({
    ticketId: fields.ticketId,
    cardId: fields.cardId,
    approvalId: fields.approvalId,
    action: fields.action,
    payloadSha256: fields.payloadSha256,
    botId: fields.botId,
    policyEpoch: fields.policyEpoch,
    channel: fields.channel,
    deviceBinding: fields.deviceBinding,
    exp: fields.exp,
    nonce: fields.nonce,
  });
  return createHmac("sha256", secretKey).update(canonical, "utf8").digest("hex");
}

export function ticketTtlSecondsForRisk(riskClass: ActionRiskClass): number {
  if (riskClass === "financial" || riskClass === "destructive") {
    return HIGH_RISK_TICKET_TTL_SECONDS;
  }
  return GENERAL_TICKET_TTL_SECONDS;
}

export function buildMessengerCallbackData(ticketId: string): string {
  if (!/^[a-zA-Z0-9_-]{8,48}$/.test(ticketId)) {
    throw new RangeError("Invalid ticketId for messenger callback");
  }
  const encoded = `af_t:${ticketId}`;
  if (Buffer.byteLength(encoded, "utf8") > MAX_CALLBACK_DATA_BYTES) {
    throw new RangeError("Messenger callback exceeds 64 bytes");
  }
  return encoded;
}

export function parseMessengerCallbackData(raw: string): string | null {
  if (!raw.startsWith("af_t:")) return null;
  const ticketId = raw.slice(5);
  return /^[a-zA-Z0-9_-]{8,48}$/.test(ticketId) ? ticketId : null;
}

export class ActionTicketStore {
  private readonly signingKey: Buffer;
  private readonly nowSec: () => number;
  private readonly approvals = new Map<string, PendingApprovalRecord>();
  private readonly consumedTickets = new Set<string>();
  private readonly consumedNonces = new Set<string>();

  constructor(options: { signingKey: Buffer | string; nowSec?: () => number }) {
    const keyBuf =
      typeof options.signingKey === "string"
        ? Buffer.from(options.signingKey, "utf8")
        : Buffer.from(options.signingKey);
    if (keyBuf.length < 32) {
      throw new RangeError("signingKey must be at least 32 bytes");
    }
    this.signingKey = keyBuf;
    this.nowSec = options.nowSec ?? (() => Math.floor(Date.now() / 1000));
  }

  registerApproval(record: Omit<PendingApprovalRecord, "status">): PendingApprovalRecord {
    if (!SHA256_HEX_RE.test(record.payloadSha256)) {
      throw new RangeError("payloadSha256 must be 64 lowercase hex characters");
    }
    const stored: PendingApprovalRecord = { ...record, status: "pending" };
    this.approvals.set(record.approvalId, stored);
    return { ...stored };
  }

  getApproval(approvalId: string): PendingApprovalRecord | undefined {
    const found = this.approvals.get(approvalId);
    return found ? { ...found } : undefined;
  }

  bumpPolicyEpoch(botId: string, newEpoch: number): number {
    let voided = 0;
    for (const rec of this.approvals.values()) {
      if (rec.botId === botId && rec.status === "pending" && rec.policyEpoch < newEpoch) {
        rec.status = "void";
        voided += 1;
      }
    }
    return voided;
  }

  voidAllPending(): number {
    let voided = 0;
    for (const rec of this.approvals.values()) {
      if (rec.status === "pending") {
        rec.status = "void";
        voided += 1;
      }
    }
    return voided;
  }

  issueTicket(input: IssueTicketInput): ActionTicket {
    const now = input.nowSec ?? this.nowSec();
    const ttl = ticketTtlSecondsForRisk(input.riskClass);
    const unsigned: Omit<ActionTicket, "mac"> = {
      ticketId: `tkt_${randomBytes(12).toString("hex")}`,
      cardId: input.cardId,
      approvalId: input.approvalId,
      action: input.action,
      payloadSha256: input.payloadSha256,
      botId: input.botId,
      policyEpoch: input.policyEpoch,
      channel: input.channel,
      deviceBinding: input.deviceBinding,
      exp: now + ttl,
      nonce: randomBytes(16).toString("hex"),
    };
    const mac = computeTicketMac(this.signingKey, unsigned);
    return ActionTicketSchema.parse({ ...unsigned, mac });
  }

  consumeTicket(rawTicket: unknown, ctx: ConsumeTicketContext): ConsumeTicketResult {
    const parsed = ActionTicketSchema.safeParse(rawTicket);
    if (!parsed.success) {
      return { ok: false, code: "invalid_ticket", message: "Ticket failed schema validation" };
    }
    const ticket = parsed.data;
    const { mac, ...unsigned } = ticket;
    const expectedMac = computeTicketMac(this.signingKey, unsigned);
    if (!safeHexEqual(mac, expectedMac)) {
      return { ok: false, code: "invalid_mac", message: "Ticket MAC verification failed" };
    }
    const now = ctx.nowSec ?? this.nowSec();
    if (ticket.exp < now) {
      return { ok: false, code: "ticket_expired", message: "Ticket has expired" };
    }
    if (!safeHexEqual(ticket.deviceBinding, ctx.deviceBinding)) {
      return {
        ok: false,
        code: "device_binding_mismatch",
        message: "Ticket deviceBinding does not match authenticated caller",
      };
    }
    const approval = this.approvals.get(ticket.approvalId);
    if (!approval) {
      return { ok: false, code: "approval_not_found", message: "Approval record not found" };
    }
    if (!ctx.unsafeDisableTierCheck) {
      const auth = authorizeChannelAction({
        channel: ticket.channel,
        paired: ctx.paired,
        biometricVerified: ctx.biometricVerified,
        action: ticket.action,
        riskClass: approval.riskClass,
      });
      if (!auth.allowed) {
        return {
          ok: false,
          code: auth.code === "allowed" ? "channel_tier_denied" : auth.code,
          trustLevel: auth.trustLevel,
          message: auth.message,
        };
      }
    }
    if (approval.cardId !== ticket.cardId) {
      return { ok: false, code: "card_mismatch", message: "Ticket cardId mismatch" };
    }
    if (approval.botId !== ticket.botId) {
      return { ok: false, code: "bot_mismatch", message: "Ticket botId mismatch" };
    }
    if (approval.policyEpoch !== ticket.policyEpoch) {
      return {
        ok: false,
        code: "policy_epoch_mismatch",
        message: "Ticket policyEpoch is stale",
      };
    }
    if (!safeHexEqual(approval.payloadSha256, ticket.payloadSha256)) {
      return {
        ok: false,
        code: "payload_sha256_mismatch",
        message: "Ticket payloadSha256 does not match approval",
      };
    }
    if (!ctx.unsafeDisableCas) {
      if (this.consumedTickets.has(ticket.ticketId) || this.consumedNonces.has(ticket.nonce)) {
        return { ok: false, code: "ticket_already_used", message: "Ticket already consumed" };
      }
      if (approval.status !== "pending") {
        return {
          ok: false,
          code: "approval_not_pending",
          message: `Approval is ${approval.status} and cannot be consumed`,
        };
      }
      approval.status = "consumed";
      this.consumedTickets.add(ticket.ticketId);
      this.consumedNonces.add(ticket.nonce);
    }
    return {
      ok: true,
      code: "consumed",
      trustLevel: "owner",
      message: "Action ticket consumed",
    };
  }
}

export const PushNotificationKindSchema = z.enum([
  "approval",
  "question",
  "takeover",
  "signoff",
  "delegation",
  "governance",
  "estop",
]);

export type PushNotificationKind = z.infer<typeof PushNotificationKindSchema>;

export const PushPayloadSchema = z
  .object({
    botName: z.string().trim().min(1).max(64),
    kind: PushNotificationKindSchema,
    count: z.number().int().positive().max(999).optional(),
    cardId: z.string().regex(/^[a-zA-Z0-9._-]{1,64}$/),
  })
  .strict();

export type PushPayload = Readonly<z.infer<typeof PushPayloadSchema>>;

const PUSH_KIND_LABELS: Record<PushNotificationKind, string> = {
  approval: "작업",
  question: "질문",
  takeover: "직접 제어",
  signoff: "산출물 검수",
  delegation: "코딩 위임",
  governance: "비용 점검",
  estop: "긴급 정지",
};

const LEAK_DETECTOR_PATTERNS: ReadonlyArray<{ kind: string; pattern: RegExp }> = [
  { kind: "github_token", pattern: /\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b/ },
  { kind: "github_pat", pattern: /\bgithub_pat_[A-Za-z0-9_]{20,}\b/ },
  { kind: "gitlab_pat", pattern: /\bglpat-[A-Za-z0-9_-]{16,}\b/ },
  { kind: "api_sk_token", pattern: /\bsk-(?:proj-|ant-|live-|test-)?[A-Za-z0-9_-]{16,}\b/ },
  { kind: "stripe_key", pattern: /\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}\b/ },
  { kind: "xai_token", pattern: /\bxai-[A-Za-z0-9_-]{16,}\b/ },
  { kind: "aws_access_key", pattern: /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/ },
  { kind: "google_api_key", pattern: /\bAIza[0-9A-Za-z_-]{35}\b/ },
  { kind: "hf_token", pattern: /\bhf_[A-Za-z0-9]{20,}\b/ },
  { kind: "npm_token", pattern: /\bnpm_[A-Za-z0-9]{20,}\b/ },
  { kind: "af_broker_token", pattern: /\baf_(?:tok|cap)_[A-Za-z0-9_-]{8,}\b/ },
  { kind: "vault_ref", pattern: /\bvault:[A-Za-z0-9._:/-]+\b/i },
  { kind: "pem_private_key", pattern: /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/ },
  {
    kind: "jwt_token",
    pattern: /\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b/,
  },
  { kind: "bearer_token", pattern: /\bBearer\s+[A-Za-z0-9._~+/=-]{8,}\b/i },
  { kind: "slack_token", pattern: /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/ },
  { kind: "uri_credentials", pattern: /\b[a-z][a-z0-9+.-]*:\x2f\x2f[^/\s:@]*:[^/\s@]+@/i },
  { kind: "url_leak", pattern: /\bhttps?:\x2f\x2f\S+/i },
  { kind: "email_leak", pattern: /\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/ },
];

export function detectOutboundSecretLeak(
  text: string,
  extraForbiddenValues: readonly string[] = [],
): string | null {
  for (const { kind, pattern } of LEAK_DETECTOR_PATTERNS) {
    if (pattern.test(text)) return kind;
  }
  const lower = text.toLowerCase();
  for (const secret of extraForbiddenValues) {
    if (secret.length < 6) continue;
    if (text.includes(secret) || lower.includes(secret.toLowerCase())) {
      return "fixture_secret_plaintext";
    }
    const b64 = Buffer.from(secret, "utf8").toString("base64");
    if (b64.length >= 8 && text.includes(b64)) {
      return "fixture_secret_base64";
    }
    const urlEncoded = encodeURIComponent(secret);
    if (urlEncoded !== secret && text.includes(urlEncoded)) {
      return "fixture_secret_urlencoded";
    }
  }
  return null;
}

export interface SafePushMessage {
  title: string;
  body: string;
  cardId: string;
  kind: PushNotificationKind;
}

export function buildSecretFreePushNotification(
  payload: PushPayload,
  extraForbiddenValues: readonly string[] = [],
): SafePushMessage {
  const parsed = PushPayloadSchema.safeParse(payload);
  if (!parsed.success) {
    throw new Error(`Invalid push payload: ${z.prettifyError(parsed.error)}`);
  }
  const { botName, kind, count, cardId } = parsed.data;
  const label = PUSH_KIND_LABELS[kind];
  const suffix = count !== undefined && count > 1 ? ` (${count}건)` : "";
  const body = `${botName}: ${label} 승인 필요${suffix}`;
  const title = "AgentFlow Desk";
  const leak =
    detectOutboundSecretLeak(botName, extraForbiddenValues) ??
    detectOutboundSecretLeak(body, extraForbiddenValues);
  if (leak) {
    throw new Error(`Outbound push blocked by leak detector (${leak})`);
  }
  return { title, body, cardId, kind };
}
