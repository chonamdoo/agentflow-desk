import type { OutboundSendPreview } from "@codeden/contracts";
import { Send } from "lucide-react";
import type { OutboundSendProblem } from "@/components/bots/outbound-send";
import { useI18n } from "@/lib/i18n";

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
  const { t } = useI18n();
  return (
    <div
      data-testid={`send-preview-${cardId}`}
      className="authority rounded-[12px] bg-[var(--s2,var(--secondary))] p-3 text-xs"
      style={{
        boxShadow:
          "inset 0 1px 0 var(--hl), inset 0 0 0 1px color-mix(in oklch, var(--fg) 20%, transparent)",
      }}
    >
      <p className="mb-2 flex items-center gap-1.5 text-[10px] leading-[13px] font-bold tracking-[0.1em] text-foreground/85 uppercase">
        <Send className="size-3.5 shrink-0" />
        <span>{t("bots.send.previewTitle")}</span>
      </p>
      <dl className="kv grid grid-cols-[84px_1fr] gap-x-2 gap-y-1 text-[11px] leading-[15px]">
        <dt className="font-semibold text-muted-foreground">{t("bots.send.previewTarget")}</dt>
        <dd
          className="font-mono break-all text-foreground"
          data-testid={`send-preview-target-${cardId}`}
        >
          [{sendChannelName(preview)}] {preview.recipientsOrTarget.join(", ")}
        </dd>
        <dt className="font-semibold text-muted-foreground">{t("bots.send.previewAccount")}</dt>
        <dd className="font-mono break-all text-foreground">{preview.accountLabel}</dd>
        {preview.subject ? (
          <>
            <dt className="font-semibold text-muted-foreground">{t("bots.send.previewSubject")}</dt>
            <dd
              className="font-medium break-all text-foreground"
              data-testid={`send-preview-subject-${cardId}`}
            >
              {preview.subject}
            </dd>
          </>
        ) : null}
        <dt className="font-semibold text-muted-foreground">{t("bots.send.previewAttachments")}</dt>
        <dd className="font-mono text-foreground">
          {t("bots.send.previewAttachmentCount", { count: preview.attachmentCount })}
          {preview.attachmentSha256s.length > 0
            ? ` (${preview.attachmentSha256s.map((h) => h.slice(0, 8)).join(", ")})`
            : ""}
        </dd>
      </dl>
      <div className="mt-2 rounded-[9px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-2.5 text-[11.5px] leading-relaxed whitespace-pre-wrap text-foreground">
        {preview.bodyPreview}
      </div>
    </div>
  );
}
