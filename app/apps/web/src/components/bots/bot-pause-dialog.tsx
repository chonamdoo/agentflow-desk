import { type RefObject, useLayoutEffect, useRef, useState } from "react";
import { ActionSheetDialog } from "@/components/ui/action-sheet-dialog";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { isClientDisconnected, useClientDisconnected } from "@/lib/offline-guard";
import { useBotDraftStore } from "@/stores/bot-drafts";
import { useConnectionStore } from "@/stores/connection";

type ConfirmationKind = "pause" | "archive";

interface ConfirmationTarget {
  readonly kind: ConfirmationKind;
  readonly id: string;
  readonly name: string;
  readonly epoch: number;
}

const CONFIRM_DIALOG_IDS = {
  pause: {
    dialog: "bot-pause-dialog",
    cancel: "bot-pause-cancel",
    confirm: "bot-pause-confirm",
  },
  archive: {
    dialog: "bot-archive-dialog",
    cancel: "bot-archive-cancel",
    confirm: "bot-archive-confirm",
  },
} as const;

export function useBotStateConfirmations(
  resolveName: (botId: string) => string | undefined,
  actions: {
    readonly pause?: (botId: string) => void;
    readonly archive?: (botId: string) => void;
  },
  options?: {
    readonly returnFocusTo?: RefObject<HTMLElement | null>;
  },
) {
  const { t } = useI18n();
  const authEpoch = useBotDraftStore((state) => state.authEpoch);
  const authorized = useConnectionStore((s) => s.auth !== "unauthorized");
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  const [target, setTarget] = useState<ConfirmationTarget | null>(null);

  const open =
    target !== null &&
    target.epoch === authEpoch &&
    authorized &&
    !viewOnly &&
    !disconnected &&
    resolveName(target.id) === target.name;

  useLayoutEffect(() => {
    if (!open && target) setTarget(null);
  }, [open, target]);

  const targetKey = open && target ? `${target.kind}:${target.id}` : null;
  useLayoutEffect(() => {
    if (!targetKey) return;
    const raf = requestAnimationFrame(() => cancelRef.current?.focus({ preventScroll: true }));
    return () => cancelAnimationFrame(raf);
  }, [targetKey]);

  function openConfirmation(kind: ConfirmationKind, id: string) {
    const name = resolveName(id);
    if (!name || !authorized || useConnectionStore.getState().viewOnly || isClientDisconnected()) {
      return;
    }
    setTarget({ kind, id, name, epoch: authEpoch });
  }

  function requestPause(id: string) {
    if (!actions.pause) return;
    openConfirmation("pause", id);
  }

  function requestArchive(id: string) {
    if (!actions.archive) return;
    openConfirmation("archive", id);
  }

  function confirm() {
    const current = target;
    setTarget(null);
    if (
      !open ||
      !current ||
      isClientDisconnected() ||
      useConnectionStore.getState().viewOnly ||
      useConnectionStore.getState().auth === "unauthorized" ||
      current.epoch !== useBotDraftStore.getState().authEpoch
    ) {
      return;
    }
    if (current.kind === "pause") {
      actions.pause?.(current.id);
    } else {
      actions.archive?.(current.id);
    }
  }

  const isArchive = target?.kind === "archive";
  const ids = isArchive ? CONFIRM_DIALOG_IDS.archive : CONFIRM_DIALOG_IDS.pause;
  const actionClass = "h-[calc(var(--sz-control-lg)-var(--s2u))] px-[var(--s3u)]";
  const confirmDialog = (
    <ActionSheetDialog
      open={open}
      onOpenChange={(next) => {
        if (!next) setTarget(null);
      }}
      testId={ids.dialog}
      title={t(isArchive ? "bots.archiveTitle" : "bots.pauseTitle")}
      returnFocusTo={options?.returnFocusTo}
      contentClassName="[&_[data-slot=dialog-header]]:items-center [&_[data-slot=dialog-header]]:py-[var(--s3_5u)] [&_[data-slot=dialog-close]]:h-[calc(var(--sz-control-lg)-var(--s2u))] [&_[data-slot=dialog-close]]:w-[var(--sz-control-lg)]"
      bodyClassName="gap-[var(--s3_5u)] px-[calc(var(--s6u)-var(--s1u)/2)] pt-[calc(var(--s5u)-var(--s1u)/2)] pb-0"
    >
      <p className="break-words text-[length:var(--t-ui)] text-fg3 leading-[var(--lh-body)]">
        {t(isArchive ? "bots.archiveScope" : "bots.pauseScope", { name: target?.name ?? "" })}
      </p>
      <div className="flex flex-wrap justify-end gap-[var(--s2u)] border-line border-t pt-[var(--s3u)] pb-[var(--s4u)]">
        {isArchive ? (
          <>
            <Button
              ref={cancelRef}
              variant="ghost"
              data-testid="bot-archive-cancel"
              className={actionClass}
              onClick={() => setTarget(null)}
            >
              {t("ambient.cancel")}
            </Button>
            <Button
              variant="destructive"
              className={actionClass}
              data-testid="bot-archive-confirm"
              disabled={!open}
              onClick={confirm}
            >
              {t("bots.archiveAction")}
            </Button>
          </>
        ) : (
          <>
            <Button
              ref={cancelRef}
              variant="ghost"
              data-testid="bot-pause-cancel"
              className={actionClass}
              onClick={() => setTarget(null)}
            >
              {t("ambient.cancel")}
            </Button>
            <Button
              variant="default"
              className={actionClass}
              data-testid="bot-pause-confirm"
              disabled={!open}
              onClick={confirm}
            >
              {t("bots.pauseAction")}
            </Button>
          </>
        )}
      </div>
    </ActionSheetDialog>
  );

  return { requestPause, requestArchive, confirmDialog };
}

export function useBotPauseConfirmation(
  resolveName: (botId: string) => string | undefined,
  pause: (botId: string) => void,
) {
  const { requestPause, confirmDialog } = useBotStateConfirmations(resolveName, { pause });
  return { requestPause, pauseDialog: confirmDialog };
}
