import { X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { useI18n } from "@/lib/i18n";
import { resolveCurrentUnsavedWorkScope, summarizeUnsavedWork } from "@/lib/web-update-policy";
import { useBotDraftStore } from "@/stores/bot-drafts";
import { useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";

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
  const botEntries = useBotDraftStore((s) => s.entries);
  const auth = useConnectionStore((s) => s.auth);
  const checkingDrafts = useConnectionStore((s) => s.checkingDrafts);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const accountScope = useConnectionStore((s) => s.accountScope);
  const unsaved = summarizeUnsavedWork(
    drafts,
    botEntries,
    resolveCurrentUnsavedWorkScope({ auth, checkingDrafts, hostInstanceId, accountScope }),
  );

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        showCloseButton={false}
        data-testid="web-refresh-guide-dialog"
        className="max-h-[calc(100dvh-var(--s6u))] w-[min(590px,calc(100%-var(--s7u)))] gap-0 overflow-y-auto rounded-[var(--r-xl)] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-0 text-[length:var(--t-body)] leading-[var(--lh-body)] text-[var(--fg,var(--foreground))] shadow-[var(--lift-3)] [word-break:keep-all] sm:max-w-[590px]"
      >
        <div className="flex items-center justify-between border-b border-[var(--line-2,var(--border))] px-[var(--s5u)] py-[var(--s3_5u)]">
          <DialogTitle className="text-[length:var(--t-h2)] leading-[var(--lh-h2)] font-bold tracking-[-0.03em] text-[var(--fg,var(--foreground))]">
            {t("settings.updates.guideTitle")}
          </DialogTitle>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            aria-label={t("settings.updates.guideClose")}
            data-testid="web-refresh-guide-close"
            onClick={() => onOpenChange(false)}
            className="size-[var(--sz-control-lg)] rounded-[var(--r-md)] text-[var(--fg3,var(--muted-foreground))] hover:bg-[var(--s2,var(--muted))] focus-visible:outline-solid focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--sealed,var(--ring))]"
          >
            <X className="size-[var(--sz-icon-lg)]" strokeWidth={1.8} />
          </Button>
        </div>

        <DialogDescription className="sr-only">
          {t("settings.updates.guideChannel", { version })}
        </DialogDescription>

        <div className="px-[var(--s5u)] py-[var(--s4u)]">
          <div className="pt-[var(--s3u)] pb-[var(--s5u)] text-[length:var(--t-body)] leading-[var(--lh-body)] [word-break:keep-all]">
            <b className="font-semibold text-[var(--fg,var(--foreground))]">
              {t("settings.updates.guideChannel", { version })}
            </b>
            <ol className="mt-[var(--s4u)] mb-[var(--s5u)] list-decimal pl-[var(--s5u)] text-[var(--fg3,var(--muted-foreground))]">
              <li className="mb-[var(--s2u)] pl-[var(--s1u)]">
                {t("settings.updates.guideStep1")}
              </li>
              <li className="mb-[var(--s2u)] pl-[var(--s1u)]">
                {t("settings.updates.guideStep2")}
              </li>
            </ol>
            {unsaved.hasUnsavedWork && (
              <div
                data-testid="web-refresh-guide-unsaved"
                className="mb-[var(--s3u)] rounded-[var(--r-lg)] bg-[color-mix(in_oklch,var(--sealed)_15%,transparent)] px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-ui)] font-medium text-[var(--sealed)]"
              >
                {t("settings.updates.guideUnsavedWarning", {
                  drafts: unsaved.draftCount,
                  attachments: unsaved.attachmentCount,
                })}
              </div>
            )}
            <div className="border-t border-[var(--line-2,var(--border))] pt-[var(--s3_5u)] text-[var(--fg3,var(--muted-foreground))]">
              {t("settings.updates.guideFootnote")}
            </div>
          </div>

          <Button
            type="button"
            variant="action"
            size="lg"
            data-testid="web-refresh-guide-confirm"
            onClick={() => onOpenChange(false)}
            className="min-h-[var(--sz-control-lg)] w-full rounded-[var(--r-lg)] bg-[var(--sealed)] px-[var(--s4u)] text-[length:var(--t-body)] font-semibold text-[var(--action-ink,var(--primary-foreground))] hover:bg-[var(--sealed)] hover:brightness-[1.08]"
          >
            {t("settings.updates.guideConfirm")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
