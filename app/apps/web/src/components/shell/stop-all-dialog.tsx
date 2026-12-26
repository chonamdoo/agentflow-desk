import { isFactoryMode, type Project } from "@codeden/contracts";
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Lock, Square } from "lucide-react";
import { type ReactNode, useRef, useState } from "react";
import { toast } from "sonner";
import {
  type BotsStatusPayload,
  countBotsTurnedOn,
  postToggleEstop,
} from "@/components/bots/bots-api";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { isMockMode, useClient } from "@/lib/api";
import { FactoryNotConnectedError } from "@/lib/api/factory-api";
import { automationKeys } from "@/lib/automations";
import { factoryKeys } from "@/lib/factory";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { useUiStore } from "@/stores/ui";
import { BOTS_STATUS_KEY, LIVE_BOTS_STATUS, useBotsStatus } from "./bots-status";

const UPCOMING_LIMIT = 100;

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

function Row({ label, detail, state }: { label: string; detail: ReactNode; state?: string }) {
  return (
    <li className="flex items-baseline justify-between gap-3 px-3 py-2">
      <span className="shrink-0 font-medium text-foreground">{label}</span>
      <span className="min-w-0 flex-1 truncate text-muted-foreground">{detail}</span>
      {state ? <span className="shrink-0 text-foreground tabular-nums">{state}</span> : null}
    </li>
  );
}

function ScheduleRow() {
  const client = useClient();
  const { t } = useI18n();
  const clock = useClock();
  const upcoming = useQuery({
    queryKey: [...automationKeys.upcoming(), UPCOMING_LIMIT],
    queryFn: () => client.automations.upcoming(undefined, UPCOMING_LIMIT),
    retry: false,
  });
  const runs = upcoming.data?.filter((run) => !run.skipped) ?? [];
  const next = runs[0];
  const count = new Set(runs.map((run) => run.automationId)).size;
  const all = (upcoming.data?.length ?? 0) < UPCOMING_LIMIT;
  return (
    <Row
      label={t("stopAll.schedules")}
      detail={
        upcoming.isError
          ? t("stopAll.loadFailed")
          : !upcoming.data
            ? t("stopAll.loading")
            : next
              ? t("stopAll.nextRun", { time: clock(next.at), name: next.name })
              : t("stopAll.noSchedule")
      }
      state={next && all ? t("stopAll.onCount", { count }) : undefined}
    />
  );
}

function FactoryRow({ projects }: { projects: Project[] }) {
  const client = useClient();
  const { t } = useI18n();
  const statuses = useQueries({
    queries: projects.map((project) => ({
      queryKey: factoryKeys.status(project.id),
      queryFn: () => client.factory.status(project.id),
      retry: false,
    })),
  });
  const failed = statuses.some(
    ({ error }) => error && !(error instanceof FactoryNotConnectedError),
  );
  const running = statuses.reduce((sum, { data }) => sum + (data?.activeSessions ?? 0), 0);
  const waiting = statuses.some((status) => status.isPending);
  return (
    <Row
      label={t("stopAll.factories")}
      detail={projects.map((project) => project.name).join(", ")}
      state={
        failed
          ? t("stopAll.loadFailed")
          : waiting
            ? t("stopAll.loading")
            : running > 0
              ? t("stopAll.runningCount", { count: running })
              : t("stopAll.idle")
      }
    />
  );
}

function BotRow() {
  const { t } = useI18n();
  const bots = useQuery({
    queryKey: ["shell", "bots-turned-on"],
    queryFn: countBotsTurnedOn,
    retry: false,
  });
  return (
    <Row
      label={t("stopAll.bots")}
      detail={null}
      state={
        bots.isError
          ? t("stopAll.loadFailed")
          : bots.data === undefined
            ? t("stopAll.loading")
            : t("stopAll.onCount", { count: bots.data })
      }
    />
  );
}

const EMPTY_PROJECTS: Project[] = [];

function RunningNow() {
  const { t } = useI18n();
  const factories = useSnapshotData((s) => {
    const factory = s.settings.factory;
    return (factory?.enabled && !factory.killSwitch ? s.projects : EMPTY_PROJECTS).filter(
      (project) =>
        isFactoryMode(project.autonomyMode) && !project.killSwitch && !project.archivedAt,
    );
  }, EMPTY_PROJECTS);
  return (
    <section>
      <h3 className="mb-1.5 text-2xs font-medium text-muted-foreground">{t("stopAll.now")}</h3>
      <ul className="divide-y divide-border rounded-lg border border-border text-xs">
        {isMockMode ? null : <BotRow />}
        <ScheduleRow />
        <li className="px-3 py-2 text-muted-foreground">{t("stopAll.routines")}</li>
        {factories.length > 0 ? <FactoryRow projects={factories} /> : null}
      </ul>
    </section>
  );
}

export function StopAllDialog({ live = LIVE_BOTS_STATUS }: { live?: boolean }) {
  const { t } = useI18n();
  const clock = useClock();
  const queryClient = useQueryClient();
  const open = useUiStore((s) => s.stopAllOpen);
  const setOpen = useUiStore((s) => s.setStopAllOpen);
  const status = useBotsStatus(live && open);
  const active = status.data?.estop ?? false;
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
    const target =
      from instanceof HTMLElement && from.isConnected && from !== document.body
        ? from
        : document.querySelector<HTMLElement>("[data-opens-stop-all]");
    target?.focus();
  };

  const toggle = async (next: boolean) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const result = await postToggleEstop(
        next,
        next ? "shell_ambient_estop_engage" : "shell_ambient_estop_release",
      );
      if (!result.ok) {
        const message = `${t(next ? "stopAll.stopError" : "stopAll.startError")}. ${result.error}`;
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
            {t(active ? "stopAll.activeTitle" : "stopAll.title")}
          </DialogTitle>
          <DialogDescription>
            {active
              ? `${stoppedAt ? `${t("stopAll.since", { time: clock(stoppedAt) })} ` : ""}${t("stopAll.activeBody")}`
              : t("stopAll.body")}
          </DialogDescription>
        </DialogHeader>
        {live && !status.data ? (
          <div className="flex items-center justify-between gap-3 text-xs text-muted-foreground">
            <p role="status">{t(status.isError ? "stopAll.statusFailed" : "stopAll.loading")}</p>
            {status.isError ? (
              <Button
                type="button"
                variant="outline"
                size="xs"
                onClick={() => void status.refetch()}
              >
                {t("stopAll.retry")}
              </Button>
            ) : null}
          </div>
        ) : null}
        {active ? null : (
          <>
            <RunningNow />
            <section>
              <h3 className="mb-1.5 text-2xs font-medium text-muted-foreground">
                {t("stopAll.effects")}
              </h3>
              <ul className="list-disc space-y-1 pl-4 text-xs text-foreground">
                <li>{t("stopAll.effectNew")}</li>
                <li>{t("stopAll.effectBots")}</li>
                <li>{t("stopAll.effectChats")}</li>
                <li>{t("stopAll.effectApprovals")}</li>
                <li>{t("stopAll.effectDev")}</li>
              </ul>
            </section>
          </>
        )}
        {!active || confirmed ? (
          <p role="status" className="text-xs text-[var(--warn)]">
            {t(active ? "stopAll.startWarning" : "stopAll.stopWarning")}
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
            {t("ambient.cancel")}
          </Button>
          {!active ? (
            <Button
              type="button"
              variant="destructive"
              data-testid="ambient-estop-confirm"
              pending={busy}
              onClick={() => void toggle(true)}
            >
              <Square className="size-3 fill-current" />
              {t("stopAll.stop")}
            </Button>
          ) : confirmed ? (
            <Button
              type="button"
              data-testid="ambient-estop-step2"
              pending={busy}
              onClick={(event) => {
                if (event.detail < 2) void toggle(false);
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
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
