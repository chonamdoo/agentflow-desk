import { OutboundSendDeliverySchema, type OutboundSendPreview } from "@codeden/contracts";
import { serverOrigin } from "@/lib/api";
import { explainDeviceRefusal, botFetch as fetch, isViewOnlyReason } from "@/lib/view-only";

export type OutboundSendProblem = "retry" | "rejected" | "unconfirmed" | "closed";

export type OutboundSendResult =
  | { readonly ok: true }
  | { readonly ok: false; readonly error: string; readonly problem?: OutboundSendProblem };

export interface OutboundSendApproval {
  readonly approvalId: string;
  readonly botId: string;
  readonly runId: string;
  readonly payloadSha256: string;
  readonly policyEpoch: number;
  readonly preview: OutboundSendPreview;
}

interface Refusal {
  readonly status: number;
  readonly code: string | null;
  readonly message: string;
  readonly delivery: unknown;
}

const APPROVAL_ENDED = new Set([
  "approval_expired",
  "approval_not_approved",
  "approval_not_found",
  "approval_scope_mismatch",
  "binding_not_found",
  "binding_send_forbidden",
  "connector_not_found",
  "estop_active",
  "payload_hash_mismatch",
  "policy_epoch_mismatch",
]);

const NEVER_LEFT = new Set([
  "egress_check_failed",
  "egress_exec_failed",
  "invalid_header_value",
  "invalid_url",
  "ssrf_blocked",
  "upstream_resolve_failed",
]);

type Reply = { readonly data: unknown } | { readonly refusal: Refusal } | null;

const accepted = (reply: Reply): boolean =>
  reply !== null && "data" in reply && (reply.data as { ok?: boolean } | null)?.ok === true;

async function post(path: string, body: unknown): Promise<Reply> {
  try {
    const res = await fetch(`${serverOrigin}${path}`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    const data = (await res.json().catch(() => null)) as {
      error?: { code?: string; message?: string };
      delivery?: unknown;
    } | null;
    if (res.ok) return { data };
    const code = data?.error?.code ?? null;
    const message =
      explainDeviceRefusal(res, code, data?.error?.message) ??
      data?.error?.message ??
      code ??
      `HTTP ${res.status}`;
    return { refusal: { status: res.status, code, message, delivery: data?.delivery } };
  } catch {
    return null;
  }
}

function refused(refusal: Refusal, problem: OutboundSendProblem): OutboundSendResult {
  if (isViewOnlyReason(refusal.message)) return { ok: false, error: refusal.message };
  return { ok: false, error: refusal.message, problem };
}

const messengerRefused = (message: string): boolean =>
  /HTTP [34]\d\d\b|API rejected credentials/.test(message);

function reportedProblem(delivery: unknown, code: string | null): OutboundSendProblem {
  const state = OutboundSendDeliverySchema.safeParse(delivery).data?.state;
  if (state === "not_sent") return "rejected";
  return state === "sent" && code === "approval_already_consumed" ? "closed" : "unconfirmed";
}

function sendProblem({ status, code, message, delivery }: Refusal): OutboundSendProblem {
  if (delivery !== undefined) return reportedProblem(delivery, code);
  if (code === "approval_already_consumed") return "closed";
  if (code === "delivery_failed") return messengerRefused(message) ? "rejected" : "unconfirmed";
  if (code && (APPROVAL_ENDED.has(code) || NEVER_LEFT.has(code))) return "rejected";
  return status >= 500 ? "unconfirmed" : "retry";
}

async function approve(
  approval: OutboundSendApproval,
): Promise<Refusal | "approved" | "unreachable"> {
  const issued = await post("/api/bots/tickets/issue", {
    approvalId: approval.approvalId,
    action: "approve",
    payloadSha256: approval.payloadSha256,
    policyEpoch: approval.policyEpoch,
  });
  if (!issued) return "unreachable";
  if ("refusal" in issued) return issued.refusal;
  const dispatched = await post("/api/bots/tickets/dispatch", {
    kind: "ticket",
    ticket: (issued.data as { ticket?: unknown } | null)?.ticket,
  });
  if (!dispatched) return "unreachable";
  return "refusal" in dispatched ? dispatched.refusal : "approved";
}

export async function approveOutboundSend(
  approval: OutboundSendApproval,
): Promise<OutboundSendResult> {
  const decision = await approve(approval);
  if (decision === "unreachable") return { ok: false, error: "", problem: "retry" };
  if (decision !== "approved" && decision.code !== "approval_not_pending") {
    return refused(decision, APPROVAL_ENDED.has(decision.code ?? "") ? "rejected" : "retry");
  }
  const sent = await post(
    `/api/connectors/${encodeURIComponent(approval.preview.connectorId)}/send-execute`,
    {
      approvalId: approval.approvalId,
      botId: approval.botId,
      runId: approval.runId,
      policyEpoch: approval.policyEpoch,
      preview: approval.preview,
    },
  );
  if (sent && "refusal" in sent) return refused(sent.refusal, sendProblem(sent.refusal));
  return accepted(sent) ? { ok: true } : { ok: false, error: "", problem: "unconfirmed" };
}

export async function denyOutboundSend(
  approval: OutboundSendApproval,
): Promise<OutboundSendResult> {
  const denied = await post(
    `/api/bots/${encodeURIComponent(approval.botId)}/approvals/${encodeURIComponent(approval.approvalId)}/deny`,
    {
      expectedPayloadSha256: approval.payloadSha256,
      expectedPolicyEpoch: approval.policyEpoch,
    },
  );
  const refusal = denied && "refusal" in denied ? denied.refusal : null;
  if (refusal?.code === "approval_already_consumed") {
    return { ok: false, error: refusal.message, problem: "closed" };
  }
  return accepted(denied) ? { ok: true } : { ok: false, error: refusal?.message ?? "" };
}
