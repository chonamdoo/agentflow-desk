import type { InboxItem } from "@codeden/contracts";
import { BellRing, Hourglass, X } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { InvisibleCharsWarning } from "@/components/common/invisible-chars-warning";
import { SecurityWarningBanner } from "@/components/common/security-warning-banner";
import { Button } from "@/components/ui/button";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { countInvisibleControlChars, formatVisibleApprovalText } from "@/lib/invisible-chars";

const headingKey: Partial<Record<InboxItem["kind"], MessageKey>> = {
  approval: "approval.needed",
  question: "attention.question",
};

export interface AttentionToastProps {
  item: InboxItem;
  /** Offer to turn on desktop notifications (once, while the permission is undecided). */
  offerNotifications: boolean;
  onOpen(): void;
  onDismiss(): void;
  /** Ask for permission and turn the setting on; resolves to whether they are now on. */
  onEnableNotifications(): Promise<boolean>;
  onDeclineNotifications(): void;
}

/** The sticky toast for an item that blocks an agent, shown until it is opened or resolved. */
export function AttentionToast(props: AttentionToastProps) {
  const { t } = useI18n();
  const { item } = props;
  const [offer, setOffer] = useState<"offer" | "on" | "none">(
    props.offerNotifications ? "offer" : "none",
  );
  const invisibleCount = countInvisibleControlChars([item.title, item.securityWarning]);
  return (
    <div
      data-testid="attention-toast"
      data-item-id={item.id}
      className="w-(--width) max-w-[calc(100vw-var(--s8u))] rounded-[var(--r-lg,12px)] border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_38%,transparent)] bg-[var(--s3,var(--popover))] p-3 text-popover-foreground shadow-[var(--lift-3)]"
    >
      <div className="flex flex-wrap items-start gap-2">
        <span className="mt-0.5 flex size-7 shrink-0 items-center justify-center rounded-full bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_16%,transparent)] text-[var(--needs,var(--status-waiting))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--needs,var(--status-waiting))_30%,transparent)]">
          <Hourglass className="size-3.5" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="text-[length:var(--t-ui)] font-semibold">
            {t(headingKey[item.kind] ?? "attention.waitingOnYou")}
          </div>
          <div className="mt-0.5 line-clamp-2 text-xs text-muted-foreground">
            {formatVisibleApprovalText(item.title)}
          </div>
          <SecurityWarningBanner
            warning={item.securityWarning}
            compact
            testId="attention-toast-security-warning"
            className="mt-1.5"
          />
          <InvisibleCharsWarning
            count={invisibleCount}
            compact
            testId="attention-toast-invisible-chars-warning"
            className="mt-1.5"
          />
        </div>
        <Button
          size="sm"
          className="bg-foreground text-background hover:bg-foreground/90"
          onClick={props.onOpen}
        >
          {t("stopAll.open")}
        </Button>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label={t("update.dismiss")}
          className="-mr-1 text-muted-foreground"
          onClick={props.onDismiss}
        >
          <X />
        </Button>
      </div>
      {offer === "offer" && (
        <div className="mt-3 flex items-center gap-2 border-t border-border pt-2.5">
          <BellRing className="size-3.5 shrink-0 text-muted-foreground" />
          <span className="flex-1 text-xs text-muted-foreground">{t("attention.notifyOffer")}</span>
          <Button
            size="xs"
            variant="outline"
            onClick={async () => setOffer((await props.onEnableNotifications()) ? "on" : "none")}
          >
            {t("attention.turnOn")}
          </Button>
          <Button
            size="xs"
            variant="ghost"
            onClick={() => {
              props.onDeclineNotifications();
              setOffer("none");
            }}
          >
            {t("attention.notNow")}
          </Button>
        </div>
      )}
      {offer === "on" && (
        <div className="mt-3 border-t border-border pt-2.5 text-xs text-muted-foreground">
          {t("attention.notifyOn")}
        </div>
      )}
    </div>
  );
}

export const attentionToastId = (itemId: string) => `attention:${itemId}`;

/** Show (or replace) the sticky toast for a blocking item. */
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
    { id, duration: Number.POSITIVE_INFINITY, dismissible: false },
  );
}

export function dismissAttentionToast(itemId: string): void {
  toast.dismiss(attentionToastId(itemId));
}
