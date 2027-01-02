import type { InboxItem } from "@codeden/contracts";
import { useState } from "react";
import { toast } from "sonner";
import { NaraAttentionToastSlot } from "@/components/nara";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { countInvisibleControlChars } from "@/lib/invisible-chars";
import { normalizeSecurityWarning } from "@/lib/tool-approvals";

const headingKey: Partial<Record<InboxItem["kind"], MessageKey>> = {
  approval: "approval.needed",
  question: "attention.question",
};

export interface AttentionToastProps {
  item: InboxItem;
  offerNotifications: boolean;
  onOpen(): void;
  onDismiss(): void;
  onEnableNotifications(): Promise<boolean>;
  onDeclineNotifications(): void;
}

function summarizeToastWarning(item: InboxItem, isKo: boolean): string | null {
  const securityWarning = normalizeSecurityWarning(item.securityWarning);
  const invisibleCount = countInvisibleControlChars([item.title, securityWarning]);
  const parts: string[] = [];
  if (securityWarning) {
    parts.push(isKo ? "보안 경고 포함 · 열어 확인" : "Security warning · open to review");
  }
  if (invisibleCount > 0) {
    parts.push(isKo ? `숨은 문자 ${invisibleCount}개` : `${invisibleCount} hidden characters`);
  }
  return parts.length > 0 ? parts.join(" · ") : null;
}

export function AttentionToast(props: AttentionToastProps) {
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const { item } = props;
  const [offer, setOffer] = useState<"offer" | "on" | "none">(
    props.offerNotifications ? "offer" : "none",
  );
  const warningSummary = summarizeToastWarning(item, isKo);

  return (
    <NaraAttentionToastSlot
      targetId={item.id}
      heading={t(headingKey[item.kind] ?? "attention.waitingOnYou")}
      title={item.title}
      warningSummary={warningSummary}
      openLabel={t("stopAll.open")}
      dismissLabel={t("update.dismiss")}
      onOpen={props.onOpen}
      onDismiss={props.onDismiss}
      notifyOffer={
        offer === "offer"
          ? {
              prompt: t("attention.notifyOffer"),
              acceptLabel: t("attention.turnOn"),
              declineLabel: t("attention.notNow"),
              onAccept: () => {
                void props.onEnableNotifications().then((ok) => setOffer(ok ? "on" : "none"));
              },
              onDecline: () => {
                props.onDeclineNotifications();
                setOffer("none");
              },
            }
          : null
      }
      notifyStatusText={offer === "on" ? t("attention.notifyOn") : null}
    />
  );
}

export const attentionToastId = (itemId: string) => `attention:${itemId}`;

export function showAttentionToast(
  item: InboxItem,
  opts: Omit<AttentionToastProps, "item" | "onDismiss">,
): void {
  const id = attentionToastId(item.id);
  toast.custom(
    () => (
      <AttentionToast
        item={item}
        {...opts}
        onOpen={() => {
          toast.dismiss(id);
          opts.onOpen();
        }}
        onDismiss={() => toast.dismiss(id)}
      />
    ),
    {
      id,
      position: "top-right",
      duration: Number.POSITIVE_INFINITY,
      dismissible: false,
    },
  );
}

export function dismissAttentionToast(itemId: string): void {
  toast.dismiss(attentionToastId(itemId));
}
