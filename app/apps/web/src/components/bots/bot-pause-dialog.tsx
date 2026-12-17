import { useLayoutEffect, useState } from "react";
import { ActionSheetDialog } from "@/components/ui/action-sheet-dialog";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { isClientDisconnected, useClientDisconnected } from "@/lib/offline-guard";
import { useBotDraftStore } from "@/stores/bot-drafts";
import { useConnectionStore } from "@/stores/connection";

export function useBotPauseConfirmation(
  resolveName: (botId: string) => string | undefined,
  pause: (botId: string) => void,
) {
  const { t } = useI18n();
  const authEpoch = useBotDraftStore((state) => state.authEpoch);
  const authorized = useConnectionStore((s) => s.auth !== "unauthorized");
  const disconnected = useClientDisconnected();
  const [target, setTarget] = useState<{ id: string; name: string; epoch: number } | null>(null);
  const open =
    target !== null &&
    target.epoch === authEpoch &&
    authorized &&
    !disconnected &&
    resolveName(target.id) === target.name;
  useLayoutEffect(() => {
    if (!open && target) setTarget(null);
  }, [open, target]);

  function requestPause(id: string) {
    const name = resolveName(id);
    if (name && authorized && !isClientDisconnected()) setTarget({ id, name, epoch: authEpoch });
  }

  function confirm() {
    setTarget(null);
    if (
      !open ||
      !target ||
      isClientDisconnected() ||
      useConnectionStore.getState().auth === "unauthorized" ||
      target.epoch !== useBotDraftStore.getState().authEpoch
    )
      return;
    pause(target.id);
  }

  const actionClass = "h-[calc(var(--sz-control-lg)-var(--s2u))] px-[var(--s3u)]";
  const pauseDialog = (
    <ActionSheetDialog
      open={open}
      onOpenChange={(next) => {
        if (!next) setTarget(null);
      }}
      testId="bot-pause-dialog"
      title={t("bots.pauseTitle")}
      contentClassName="[&_[data-slot=dialog-header]]:items-center [&_[data-slot=dialog-header]]:py-[var(--s3_5u)] [&_[data-slot=dialog-close]]:h-[calc(var(--sz-control-lg)-var(--s2u))] [&_[data-slot=dialog-close]]:w-[var(--sz-control-lg)]"
      bodyClassName="gap-[var(--s3_5u)] px-[calc(var(--s6u)-var(--s1u)/2)] pt-[calc(var(--s5u)-var(--s1u)/2)] pb-0"
    >
      <p className="break-words text-[length:var(--t-ui)] text-fg3 leading-[var(--lh-body)]">
        {t("bots.pauseScope", { name: target?.name ?? "" })}
      </p>
      <div className="flex flex-wrap justify-end gap-[var(--s2u)] border-line border-t pt-[var(--s3u)] pb-[var(--s4u)]">
        <Button variant="ghost" className={actionClass} onClick={() => setTarget(null)}>
          {t("ambient.cancel")}
        </Button>
        <Button
          className={actionClass}
          data-testid="bot-pause-confirm"
          disabled={!open}
          onClick={confirm}
        >
          {t("bots.pauseAction")}
        </Button>
      </div>
    </ActionSheetDialog>
  );
  return { requestPause, pauseDialog };
}
