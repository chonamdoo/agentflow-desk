import { useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Lock } from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { type BotsStatusPayload, postToggleEstop } from "@/components/bots/bots-api";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { isSafelyFocusable } from "@/lib/focus-safety";
import { useI18n } from "@/lib/i18n";
import { useUiStore } from "@/stores/ui";
import { BOTS_STATUS_KEY, LIVE_BOTS_STATUS, useBotsStatus } from "./bots-status";

function useClock() {
  const { lang } = useI18n();
  return (at: string | number) =>
    new Intl.DateTimeFormat(lang, {
      month: "short",
      day: "numeric",
      hour: "numeric",
      minute: "2-digit",
    }).format(new Date(at));
}

export function StopAllDialog({ live = LIVE_BOTS_STATUS }: { live?: boolean }) {
  const { t } = useI18n();
  const clock = useClock();
  const queryClient = useQueryClient();
  const open = useUiStore((s) => s.stopAllOpen);
  const setOpen = useUiStore((s) => s.setStopAllOpen);
  const status = useBotsStatus(live && open);
  const statusFailed = live && status.isError;
  const active = status.data?.estop === true;
  const confirmedInactive = !statusFailed && (!live || status.data?.estop === false);
  const stoppedAt = active ? status.data?.updatedAt : undefined;
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const openedFrom = useRef<Element | null>(null);

  const show = (next: boolean) => {
    setConfirmed(false);
    setError(null);
    setOpen(next);
  };

  const returnFocus = () => {
    const from = openedFrom.current;
    if (
      from instanceof HTMLElement &&
      from !== document.body &&
      from !== document.documentElement &&
      isSafelyFocusable(from)
    ) {
      from.focus();
      return;
    }
    const fallbackSelectors = [
      "[data-opens-stop-all]",
      '[data-testid="ambient-actions"]',
      '[data-testid="ambient-palette-trigger"]',
      '[data-testid="toggle-inspector-btn"]',
      '[data-testid="open-create-bot-btn"]',
      '[data-testid="settings-section-heading"]',
      '[data-testid="settings-exit-btn"]',
      '[data-testid="settings-mobile-back-btn"]',
      '[data-testid="settings-shell"]',
    ];
    for (const selector of fallbackSelectors) {
      for (const candidate of document.querySelectorAll<HTMLElement>(selector)) {
        if (isSafelyFocusable(candidate)) {
          candidate.focus();
          return;
        }
      }
    }
  };

  const release = async () => {
    if (busy || !active) return;
    setBusy(true);
    setError(null);
    try {
      const result = await postToggleEstop(false, "shell_ambient_estop_release");
      if (!result.ok) {
        const message = `${t("stopAll.startError")}. ${result.error}`;
        if (useUiStore.getState().stopAllOpen) setError(message);
        else toast.error(message);
        return;
      }
      queryClient.setQueryData<BotsStatusPayload | null>(BOTS_STATUS_KEY, (old) => ({
        ...(old ?? { runDriverRunning: true, classBEnabled: true }),
        estop: result.estop,
        updatedAt: undefined,
      }));
      void queryClient.invalidateQueries({ queryKey: BOTS_STATUS_KEY });
      show(false);
      toast[result.estop ? "warning" : "success"](
        t(result.estop ? "stopAll.stopped" : "stopAll.started"),
      );
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={show}>
      <DialogContent
        data-testid="ambient-estop-dialog"
        className="sm:max-w-md"
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          openedFrom.current = document.activeElement;
          cancel.current?.focus();
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          returnFocus();
        }}
      >
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <AlertTriangle className="size-4 shrink-0 text-[var(--failed,var(--status-failed))]" />
            {t(
              active
                ? "stopAll.activeTitle"
                : confirmedInactive
                  ? "stopAll.inactiveTitle"
                  : "stopAll.title",
            )}
          </DialogTitle>
          <DialogDescription>
            {active
              ? `${stoppedAt ? `${t("stopAll.since", { time: clock(stoppedAt) })} ` : ""}${t("stopAll.activeBody")}`
              : statusFailed
                ? t("stopAll.statusFailedBody")
                : confirmedInactive
                  ? t("stopAll.inactiveBody")
                  : t("stopAll.loading")}
          </DialogDescription>
        </DialogHeader>
        {statusFailed ? (
          <div className="flex items-center justify-between gap-3 text-xs text-muted-foreground">
            <p role="status">{t("stopAll.statusFailed")}</p>
            <Button type="button" variant="outline" size="xs" onClick={() => void status.refetch()}>
              {t("stopAll.retry")}
            </Button>
          </div>
        ) : null}
        {active && confirmed ? (
          <p role="status" className="text-xs text-[var(--warn)]">
            {t("stopAll.startWarning")}
          </p>
        ) : null}
        {error ? (
          <p
            role="alert"
            className="max-h-24 overflow-y-auto text-xs wrap-anywhere text-destructive scroll-thin"
          >
            {error}
          </p>
        ) : null}
        <DialogFooter>
          <Button
            ref={cancel}
            type="button"
            variant="outline"
            disabled={busy}
            onClick={() => (confirmed ? setConfirmed(false) : show(false))}
          >
            {t(active ? "ambient.cancel" : "common.close")}
          </Button>
          {active ? (
            confirmed ? (
              <Button
                type="button"
                data-testid="ambient-estop-step2"
                pending={busy}
                onClick={(event) => {
                  if (event.detail < 2) void release();
                }}
              >
                <Lock className="size-3.5" />
                {t("stopAll.startConfirm")}
              </Button>
            ) : (
              <Button
                type="button"
                data-testid="ambient-estop-step1"
                onClick={() => {
                  setConfirmed(true);
                  cancel.current?.focus();
                }}
              >
                {t("stopAll.start")}
              </Button>
            )
          ) : null}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
