import type { OutboundSendPreview } from "@codeden/contracts";
import { Send } from "lucide-react";
import type { OutboundSendProblem } from "@/components/bots/outbound-send";
import type { useI18n } from "@/lib/i18n";
import { formatVisibleApprovalText } from "@/lib/invisible-chars";

export interface ApprovalSendPreviewCardProps {
  readonly preview: OutboundSendPreview;
  readonly cardId: string;
}

const KIND_LABELS: Readonly<Record<OutboundSendPreview["kind"], string>> = {
  slack: "Slack",
  telegram: "Telegram",
  discord: "Discord",
  whatsapp: "WhatsApp",
  gmail: "Gmail",
  imap_smtp: "IMAP / SMTP",
  x: "X",
  threads: "Threads",
  linkedin: "LinkedIn",
};

export function sendChannelName(preview: OutboundSendPreview): string {
  return Object.hasOwn(KIND_LABELS, preview.kind) ? KIND_LABELS[preview.kind] : preview.kind;
}

export function sendFailureText(
  t: ReturnType<typeof useI18n>["t"],
  preview: OutboundSendPreview | undefined,
  failure: { readonly error: string; readonly problem?: OutboundSendProblem },
): string {
  return preview && failure.problem
    ? t(`bots.send.${failure.problem}`, {
        channel: sendChannelName(preview),
        reason: failure.error,
      })
    : failure.error;
}

export function ApprovalSendPreviewCard({ preview, cardId }: ApprovalSendPreviewCardProps) {
  return (
    <div
      data-testid={`send-preview-${cardId}`}
      className="authority rounded-[var(--r-md)] bg-[var(--s2)] p-3 text-xs"
      style={{
        boxShadow:
          "inset 0 1px 0 var(--hl), inset 0 0 0 1px color-mix(in oklch, var(--fg) 20%, transparent)",
      }}
    >
      <p className="mb-2 flex items-center gap-1.5 text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] font-bold tracking-[0.1em] text-foreground/85 uppercase">
        <Send className="size-3.5 shrink-0" />
        <span>외부 전송 미리보기 (내용 보고 승인하기)</span>
      </p>
      <dl className="kv grid grid-cols-[84px_1fr] gap-x-2 gap-y-1 text-[length:var(--t-2xs)] leading-[var(--lh-2xs)]">
        <dt className="font-semibold text-muted-foreground">전송 대상</dt>
        <dd
          className="font-mono break-all text-foreground"
          data-testid={`send-preview-target-${cardId}`}
        >
          [{sendChannelName(preview)}]{" "}
          {formatVisibleApprovalText(preview.recipientsOrTarget.join(", "))}
        </dd>
        <dt className="font-semibold text-muted-foreground">계정</dt>
        <dd className="font-mono break-all text-foreground">
          {formatVisibleApprovalText(preview.accountLabel)}
        </dd>
        {preview.subject ? (
          <>
            <dt className="font-semibold text-muted-foreground">제목</dt>
            <dd
              className="font-medium break-all text-foreground"
              data-testid={`send-preview-subject-${cardId}`}
            >
              {formatVisibleApprovalText(preview.subject)}
            </dd>
          </>
        ) : null}
        <dt className="font-semibold text-muted-foreground">첨부</dt>
        <dd className="font-mono text-foreground">
          {preview.attachmentCount}건
          {preview.attachmentSha256s.length > 0
            ? ` (${preview.attachmentSha256s.map((h) => h.slice(0, 8)).join(", ")})`
            : ""}
        </dd>
      </dl>
      <div className="mt-2 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] p-2.5 text-[length:var(--t-2xs)] leading-relaxed whitespace-pre-wrap text-foreground">
        {formatVisibleApprovalText(preview.bodyPreview)}
      </div>
    </div>
  );
}
