import type { QaPlatform, QaResultEvent, QaVerdict } from "@codeden/contracts";

/**
 * The only notification text the server ever sends. It names the bot and the kind of decision
 * and nothing else: no amount, recipient, hash or bot prose, so a lock-screen preview or a push
 * provider log learns nothing a stranger could use.
 */
export interface ApprovalPushInput {
  readonly botName: string;
  readonly actionClass: string;
  readonly cardId: string;
}

export type QaResultPushStatus = Extract<QaVerdict, "FAIL" | "BLOCKED" | "unknown">;

export interface QaResultPushData {
  readonly kind: "qa.result";
  readonly afRun: string;
  readonly requestId: string;
  readonly platform: QaPlatform;
  readonly status: QaResultPushStatus;
  readonly failedStep: string | null;
  readonly evidencePath: string;
}

export interface ApprovalPush {
  readonly body: string;
  readonly cardId: string;
  readonly data?: QaResultPushData;
}

const KIND_LABEL_KO: Readonly<Record<string, string>> = {
  financial: "돈 쓰기",
  destructive: "되돌릴 수 없게 지우기",
  send: "보내기",
  write_external: "바깥으로 쓰기",
  credential_fill: "자격 증명 입력",
  af_delegate: "작업 맡기기",
  deliverable_signoff: "산출물 검수",
  resume_run: "이어서 진행",
};
const DEFAULT_KIND_KO = "작업";
const BOT_NAME_MAX = 40;

function approvalKindLabel(actionClass: string): string {
  return KIND_LABEL_KO[actionClass] ?? DEFAULT_KIND_KO;
}

export function buildApprovalPush(input: ApprovalPushInput): ApprovalPush {
  const botName = input.botName
    .replace(/\p{Cc}/gu, " ")
    .trim()
    .slice(0, BOT_NAME_MAX);
  return {
    body: `${botName.length > 0 ? botName : "봇"}: ${approvalKindLabel(input.actionClass)} 승인 필요`,
    cardId: input.cardId,
  };
}

export function isNotifiableQaResultStatus(status: QaVerdict): status is QaResultPushStatus {
  return status === "FAIL" || status === "BLOCKED" || status === "unknown";
}

export function buildQaResultPush(
  event: QaResultEvent & { readonly status: QaResultPushStatus },
): ApprovalPush {
  const cleanStep =
    event.failedStep
      ?.replace(/\p{Cc}/gu, " ")
      .trim()
      .slice(0, 80) || null;
  const evidencePath =
    event.evidencePath?.trim() ||
    `/api/qa/requests/${encodeURIComponent(event.requestId)}?platform=${event.platform}&attempt=${event.attempt}`;
  const stepSuffix = cleanStep ? ` (${cleanStep})` : "";
  return {
    body: `QA ${event.platform} ${event.status}: ${event.afRun}${stepSuffix}`,
    cardId: `qa:${event.requestId}:${event.platform}:${event.attempt}`,
    data: {
      kind: "qa.result",
      afRun: event.afRun,
      requestId: event.requestId,
      platform: event.platform,
      status: event.status,
      failedStep: cleanStep,
      evidencePath,
    },
  };
}
