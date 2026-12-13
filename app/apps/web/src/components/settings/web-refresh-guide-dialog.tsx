import { X } from "lucide-react";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { useI18n } from "@/lib/i18n";
import { summarizeUnsavedWork } from "@/lib/web-update-policy";
import { useComposerStore } from "@/stores/composer";

export function WebRefreshGuideDialog({
  version,
  open,
  onOpenChange,
}: {
  version: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const { t } = useI18n();
  const drafts = useComposerStore((s) => s.drafts);
  const unsaved = summarizeUnsavedWork(drafts);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        showCloseButton={false}
        data-testid="web-refresh-guide-dialog"
        className="max-h-[calc(100dvh-24px)] w-[min(590px,calc(100%-28px))] gap-0 overflow-y-auto rounded-[18px] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-0 text-[14px] leading-[1.55] text-[var(--fg,var(--foreground))] shadow-[var(--lift-3)] [word-break:keep-all] sm:max-w-[590px]"
      >
        <div className="flex items-center justify-between border-b border-[var(--line-2,var(--border))] px-[var(--s5u)] py-[14px]">
          <DialogTitle className="text-[19px] leading-[1.4] font-bold tracking-[-0.03em] text-[var(--fg,var(--foreground))]">
            {t("settings.updates.guideTitle")}
          </DialogTitle>
          <button
            type="button"
            aria-label={t("settings.updates.guideClose")}
            data-testid="web-refresh-guide-close"
            onClick={() => onOpenChange(false)}
            className="inline-flex min-h-[44px] min-w-[44px] items-center justify-center rounded-[11px] text-[var(--fg3,var(--muted-foreground))] transition-colors hover:bg-[var(--s2,var(--muted))] focus-visible:outline-solid focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--sealed,var(--ring))]"
          >
            <X className="size-[20px]" strokeWidth={1.8} />
          </button>
        </div>

        <DialogDescription className="sr-only">
          {t("settings.updates.guideChannel", { version })}
        </DialogDescription>

        <div className="px-[22px] pt-[18px] pb-[18px]">
          <div className="pt-[var(--s3u)] pb-[var(--s5u)] text-[14px] leading-[1.55] [word-break:keep-all]">
            <b className="font-semibold text-[var(--fg,var(--foreground))]">
              {t("settings.updates.guideChannel", { version })}
            </b>
            <ol className="mt-[var(--s4u)] mb-[22px] list-decimal pl-[21px] text-[var(--fg3,var(--muted-foreground))]">
              <li className="mb-[var(--s2u)] pl-[3px]">{t("settings.updates.guideStep1")}</li>
              <li className="mb-[var(--s2u)] pl-[3px]">{t("settings.updates.guideStep2")}</li>
            </ol>
            {unsaved.hasUnsavedWork && (
              <div
                data-testid="web-refresh-guide-unsaved"
                className="mb-[var(--s3u)] rounded-[var(--r-lg)] bg-[color-mix(in_oklch,var(--sealed)_15%,transparent)] px-[var(--s3u)] py-[var(--s2u)] text-[13px] font-medium text-[var(--sealed)]"
              >
                {t("settings.updates.guideUnsavedWarning", {
                  drafts: unsaved.draftCount,
                  attachments: unsaved.attachmentCount,
                })}
              </div>
            )}
            <div className="border-t border-[var(--line-2,var(--border))] pt-[14px] text-[var(--fg3,var(--muted-foreground))]">
              {t("settings.updates.guideFootnote")}
            </div>
          </div>

          <button
            type="button"
            data-testid="web-refresh-guide-confirm"
            onClick={() => onOpenChange(false)}
            className="inline-flex min-h-[44px] w-full items-center justify-center rounded-[var(--r-lg)] bg-[var(--sealed)] px-[var(--s4u)] text-[14px] font-semibold text-[var(--action-ink,var(--primary-foreground))] transition-[filter] hover:brightness-[1.08] focus-visible:outline-solid focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--sealed,var(--ring))]"
          >
            {t("settings.updates.guideConfirm")}
          </button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
