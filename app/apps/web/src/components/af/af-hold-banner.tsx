import { useQueryClient } from "@tanstack/react-query";
import { AlertOctagon, CheckCircle2, Pause, PauseCircle, ShieldAlert, Square } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { useHostControlLocks } from "@/components/shell/host-mode-banner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { afPendingMessage } from "./af-feedback";

export function AfHoldBanner({
  projectId,
  globalOnly = false,
}: {
  projectId?: string;
  globalOnly?: boolean;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const afState = useSnapshotData((s) => s.af, undefined);
  const { mutationsLocked } = useHostControlLocks();
  const [busy, setBusy] = useState(false);

  const rawProjectHold =
    !globalOnly && projectId ? afState?.projects?.find((p) => p.id === projectId)?.hold : null;
  const projectHold = rawProjectHold?.scope !== "global" ? rawProjectHold : null;
  const globalHold = afState?.hold ?? null;
  const hold = globalOnly
    ? globalHold
    : projectId
      ? projectHold
      : (projectHold ?? globalHold ?? null);

  if (!hold) return null;

  const isGlobal = globalOnly || !projectHold;
  const modeLabel = hold.mode === "pause" ? "멈춤" : "작업 끝내기";
  const title = isGlobal ? `전체 자동 작업 잠김 (${modeLabel})` : `자동 작업 잠김 (${modeLabel})`;

  const onClear = async () => {
    setBusy(true);
    try {
      const result = isGlobal
        ? await client.afOp("hold-global", { mode: "clear" })
        : projectId
          ? await client.afOp("hold", { project: projectId, mode: "clear" })
          : null;
      if (!result) return;
      await queryClient.invalidateQueries({ queryKey: snapshotKey });
      if (result.code === 4) {
        toast.info(afPendingMessage(isGlobal ? "hold-global" : "hold"));
      } else {
        toast.success(
          isGlobal ? "전체 자동 작업 잠김이 해제되었습니다." : "자동 작업 잠김이 해제되었습니다.",
        );
      }
    } catch (err) {
      toast.error("잠김 해제 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      data-testid={globalOnly ? "af-global-hold-banner" : "af-hold-banner"}
      className="flex items-center justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-[var(--s4u)] py-[var(--s3u)] text-[length:var(--t-body)] text-[var(--needs)] shadow-[var(--lift-1)]"
    >
      <div className="flex items-center gap-[var(--s2u)] font-medium">
        <ShieldAlert className="size-4 shrink-0" />
        <span>{title}</span>
      </div>
      {(isGlobal || Boolean(projectId && projectHold)) && (
        <Button
          size="sm"
          variant="outline"
          disabled={busy || mutationsLocked}
          onClick={onClear}
          data-testid={isGlobal ? "af-global-hold-clear" : "af-hold-clear"}
          className="border-[color-mix(in_oklch,var(--needs)_35%,transparent)] text-[var(--needs)] hover:bg-[color-mix(in_oklch,var(--needs)_16%,transparent)]"
        >
          <CheckCircle2 className="mr-1.5 size-3.5" />
          {isGlobal ? "전체 잠김 해제" : "잠김 해제"}
        </Button>
      )}
    </div>
  );
}

export function useAfProjectHold(projectId?: string) {
  const client = useClient();
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const afState = useSnapshotData((s) => s.af, undefined);
  const { mutationsLocked } = useHostControlLocks();
  const [busy, setBusy] = useState(false);

  const rawProjectHold = projectId
    ? afState?.projects?.find((p) => p.id === projectId)?.hold
    : null;
  const projectHold = rawProjectHold?.scope !== "global" ? rawProjectHold : null;
  const hold = projectHold ?? afState?.hold ?? rawProjectHold ?? null;
  const isGlobalOnly = Boolean(hold && !projectHold);

  const applyHold = async (mode: "pause" | "cancel" | "clear") => {
    if (busy || !projectId || (mode === "clear" && !projectHold)) return;
    setBusy(true);
    try {
      const result = await client.afOp("hold", { project: projectId, mode });
      await queryClient.invalidateQueries({ queryKey: snapshotKey });
      if (result.code === 4) {
        toast.info(afPendingMessage("hold"));
      } else {
        toast.success(
          t(
            mode === "clear"
              ? "project.holdCleared"
              : mode === "pause"
                ? "project.holdPaused"
                : "project.holdStopped",
          ),
        );
      }
    } catch (err) {
      toast.error(t("project.holdFailed"), {
        description: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setBusy(false);
    }
  };

  return { projectHold, hold, isGlobalOnly, busy, mutationsLocked, applyHold };
}

export function AfCancelHoldDialog({
  open,
  onOpenChange,
  busy,
  onConfirm,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  busy: boolean;
  onConfirm: () => void | Promise<void>;
}) {
  const { t } = useI18n();
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent data-testid="af-cancel-hold-dialog">
        <DialogHeader>
          <DialogTitle>{t("project.holdTitle")}</DialogTitle>
          <DialogDescription>{t("project.holdDescription")}</DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button
            variant="outline"
            disabled={busy}
            className="max-md:min-h-[var(--sz-control-lg)]"
            onClick={() => onOpenChange(false)}
          >
            {t("project.holdDismiss")}
          </Button>
          <Button
            variant="destructive"
            disabled={busy}
            className="max-md:min-h-[var(--sz-control-lg)]"
            onClick={async () => {
              onOpenChange(false);
              await onConfirm();
            }}
            data-testid="af-cancel-hold-confirm"
          >
            {t("project.holdConfirm")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function AfHoldButton({
  projectId,
  onRequestCancel,
}: {
  projectId?: string;
  onRequestCancel?: () => void;
}) {
  const { t } = useI18n();
  const { projectHold, isGlobalOnly, busy, mutationsLocked, applyHold } =
    useAfProjectHold(projectId);
  const [cancelDialogOpen, setCancelDialogOpen] = useState(false);

  if (isGlobalOnly) {
    return (
      <div
        data-testid="af-global-hold-badge"
        className="flex items-center gap-[var(--s1_5u)] rounded-[var(--r-pill)] border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_35%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_12%,transparent)] px-[var(--s2_5u)] py-[var(--s1u)] text-[length:var(--t-2xs)] font-medium text-[var(--needs,var(--status-waiting))]"
      >
        <ShieldAlert className="size-3.5 shrink-0" />
        <span>{t("project.holdGlobal")}</span>
      </div>
    );
  }

  const openCancel = () => {
    if (onRequestCancel) {
      onRequestCancel();
    } else {
      setCancelDialogOpen(true);
    }
  };

  const cancelHoldTrigger = (
    <Button
      size="sm"
      variant="destructive"
      disabled={busy || mutationsLocked}
      onClick={openCancel}
      data-testid="af-hold-button-cancel-trigger"
      className="max-md:min-h-[var(--sz-control-lg)] px-[var(--s3u)]"
    >
      <AlertOctagon className="size-3.5" />
      {t("project.holdStop")}
    </Button>
  );

  return (
    <>
      <div className="flex max-w-full flex-wrap items-center gap-[var(--s2u)]">
        {projectHold ? (
          <>
            <Button
              size="sm"
              variant="outline"
              disabled={busy || mutationsLocked}
              onClick={() => void applyHold("clear")}
              data-testid="af-hold-button-clear"
              className="max-md:min-h-[var(--sz-control-lg)] px-[var(--s3u)] text-[var(--needs)]"
            >
              <CheckCircle2 className="size-3.5" />
              {t("project.holdClear")}
            </Button>
            {projectHold.mode === "pause" && cancelHoldTrigger}
          </>
        ) : (
          <>
            <Button
              size="sm"
              variant="outline"
              disabled={busy || mutationsLocked}
              onClick={() => void applyHold("pause")}
              data-testid="af-hold-button-pause"
              className="max-md:min-h-[var(--sz-control-lg)] px-[var(--s3u)]"
            >
              <PauseCircle className="size-3.5" />
              {t("project.holdPause")}
            </Button>
            {cancelHoldTrigger}
          </>
        )}
      </div>

      {!onRequestCancel && (!projectHold || projectHold.mode === "pause") && (
        <AfCancelHoldDialog
          open={cancelDialogOpen}
          onOpenChange={setCancelDialogOpen}
          busy={busy}
          onConfirm={() => applyHold("cancel")}
        />
      )}
    </>
  );
}

export function AfGlobalHoldButton({
  compact = false,
  variant = "default",
  activeRuns = 0,
  limitedGrade = null,
}: {
  compact?: boolean;
  variant?: "default" | "statusbar";
  activeRuns?: number;
  limitedGrade?: string | null;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const afState = useSnapshotData((s) => s.af, undefined);
  const [menuOpen, setMenuOpen] = useState(false);
  const [cancelDialogOpen, setCancelDialogOpen] = useState(false);
  const [busy, setBusy] = useState(false);

  const globalHold = afState?.hold ?? null;

  const applyGlobalHold = async (mode: "pause" | "cancel" | "clear") => {
    setBusy(true);
    try {
      const result = await client.afOp("hold-global", { mode });
      await queryClient.invalidateQueries({ queryKey: snapshotKey });
      if (result.code === 4) {
        toast.info(afPendingMessage("hold-global"));
      } else {
        toast.success(
          mode === "clear"
            ? "전체 자동 작업 잠김이 해제되었습니다."
            : `전체 자동 작업 잠김이 설정되었습니다 (${mode === "pause" ? "멈춤" : "작업 끝내기"}).`,
        );
      }
    } catch (err) {
      toast.error("전체 잠김 설정 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setBusy(false);
    }
  };

  if (variant === "statusbar") {
    const idle = activeRuns === 0 && !globalHold;
    const tooltip = globalHold
      ? `Global hold active (${globalHold.mode}) — click to resume or escalate`
      : activeRuns === 0
        ? "Nothing running right now — start a run to pause or stop it here"
        : `Pause new work or cancel ${activeRuns} active ${activeRuns === 1 ? "run" : "runs"}`;

    return (
      <>
        <Popover open={menuOpen} onOpenChange={setMenuOpen}>
          <PopoverTrigger asChild>
            <button
              type="button"
              data-testid="statusbar-stop-trigger"
              data-idle={idle ? "true" : undefined}
              data-hold={globalHold ? globalHold.mode : undefined}
              aria-label="Global pause or stop"
              title={tooltip}
              disabled={busy}
              className={cn(
                "sb-stop transition-opacity hover:bg-[var(--hov)] hover:text-fg focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)]",
                idle && "opacity-45",
                globalHold &&
                  "text-[var(--needs)] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--needs)_44%,transparent)]",
              )}
            >
              <Pause className="size-3 fill-current" />
            </button>
          </PopoverTrigger>
          <PopoverContent
            side="top"
            align="end"
            sideOffset={8}
            data-testid="statusbar-stop-menu"
            className="w-80 gap-0 overflow-hidden p-0"
          >
            {idle ? (
              <div
                data-testid="statusbar-stop-empty"
                className="grid grid-cols-[20px_minmax(0,1fr)] gap-2.5 px-3.5 py-3 text-left"
              >
                <span className="mt-1 flex justify-center">
                  <span className="size-2.5 rounded-full bg-fg4" />
                </span>
                <div>
                  <div className="text-[12.5px] font-medium text-fg2">Nothing running to stop</div>
                  <p className="mt-1 text-2xs leading-relaxed text-fg3">
                    No runs are active right now. Start a session or run to pause new work or cancel
                    active runs from here.
                  </p>
                </div>
              </div>
            ) : globalHold ? (
              <div className="divide-y divide-[var(--line)]">
                <button
                  type="button"
                  disabled={busy || !afState}
                  data-testid="af-global-hold-button-clear"
                  onClick={() => {
                    setMenuOpen(false);
                    void applyGlobalHold("clear");
                  }}
                  className="grid w-full grid-cols-[20px_minmax(0,1fr)] gap-[var(--s2_5u)] px-[var(--s3_5u)] py-[var(--s3u)] text-left transition-colors hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] disabled:opacity-40"
                >
                  <CheckCircle2 className="mt-0.5 size-4 text-[var(--needs)]" />
                  <div>
                    <div className="text-[length:var(--t-body)] font-medium text-fg">
                      Resume all work
                    </div>
                    <p className="mt-1 text-2xs leading-relaxed text-fg3">
                      Clears the global {globalHold.mode} hold so new turns and scheduled
                      automations can start again.
                    </p>
                  </div>
                </button>
                {globalHold.mode === "pause" && afState && (
                  <button
                    type="button"
                    disabled={busy}
                    data-testid="af-global-hold-cancel-trigger"
                    onClick={() => {
                      setMenuOpen(false);
                      setCancelDialogOpen(true);
                    }}
                    className="grid w-full grid-cols-[20px_minmax(0,1fr)] gap-[var(--s2_5u)] px-[var(--s3_5u)] py-[var(--s3u)] text-left transition-colors hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] disabled:opacity-40"
                  >
                    <Square className="mt-0.5 size-3.5 fill-current text-[var(--failed)]" />
                    <div>
                      <div className="text-[length:var(--t-body)] font-medium text-[var(--failed)]">
                        Stop active runs too
                      </div>
                      <p className="mt-1 text-2xs leading-relaxed text-fg3">
                        Sends cancel to {activeRuns} active {activeRuns === 1 ? "run" : "runs"}.
                        {limitedGrade
                          ? ` In Grade ${limitedGrade}, child processes are not guaranteed to be gone.`
                          : ""}
                      </p>
                    </div>
                  </button>
                )}
              </div>
            ) : afState ? (
              <div className="divide-y divide-[var(--line)]">
                <button
                  type="button"
                  disabled={busy}
                  data-testid="af-global-hold-pause"
                  onClick={() => {
                    setMenuOpen(false);
                    void applyGlobalHold("pause");
                  }}
                  className="grid w-full grid-cols-[20px_minmax(0,1fr)] gap-[var(--s2_5u)] px-[var(--s3_5u)] py-[var(--s3u)] text-left transition-colors hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] disabled:opacity-40"
                >
                  <Pause className="mt-0.5 size-4 text-fg3" />
                  <div>
                    <div className="text-[length:var(--t-body)] font-medium text-fg">
                      Pause new work only
                    </div>
                    <p className="mt-1 text-2xs leading-relaxed text-fg3">
                      {activeRuns} active {activeRuns === 1 ? "run finishes" : "runs finish"}{" "}
                      cleanly. New turns and scheduled automations do not start.
                    </p>
                  </div>
                </button>
                <button
                  type="button"
                  disabled={busy}
                  data-testid="af-global-hold-cancel-trigger"
                  onClick={() => {
                    setMenuOpen(false);
                    setCancelDialogOpen(true);
                  }}
                  className="grid w-full grid-cols-[20px_minmax(0,1fr)] gap-[var(--s2_5u)] px-[var(--s3_5u)] py-[var(--s3u)] text-left transition-colors hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] disabled:opacity-40"
                >
                  <Square className="mt-0.5 size-3.5 fill-current text-[var(--failed)]" />
                  <div>
                    <div className="text-[length:var(--t-body)] font-medium text-[var(--failed)]">
                      Stop active runs too
                    </div>
                    <p className="mt-1 text-2xs leading-relaxed text-fg3">
                      Sends cancel to {activeRuns} active {activeRuns === 1 ? "run" : "runs"}.
                      {limitedGrade
                        ? ` In Grade ${limitedGrade}, child processes are not guaranteed to be gone.`
                        : ""}
                    </p>
                  </div>
                </button>
              </div>
            ) : (
              <div className="grid grid-cols-[20px_minmax(0,1fr)] gap-2.5 px-3.5 py-3 text-left">
                <Pause className="mt-0.5 size-4 text-fg3" />
                <div>
                  <div className="text-[12.5px] font-medium text-fg2">
                    {activeRuns} active {activeRuns === 1 ? "session" : "sessions"}
                  </div>
                  <p className="mt-1 text-2xs leading-relaxed text-fg3">
                    Stop individual sessions from their thread header, or use E-Stop in the top bar
                    for an emergency halt.
                  </p>
                </div>
              </div>
            )}
          </PopoverContent>
        </Popover>

        {afState && (!globalHold || globalHold.mode === "pause") && (
          <Dialog open={cancelDialogOpen} onOpenChange={setCancelDialogOpen}>
            <DialogContent data-testid="af-global-cancel-hold-dialog">
              <DialogHeader>
                <DialogTitle>전체 작업 끝내기 · 잠금 확인</DialogTitle>
                <DialogDescription>
                  등록된 모든 저장소의 작업을 끝내고 전체 자동 작업 잠김 상태로 전환하시겠습니까?
                  진행 중인 모든 프로세스가 종료됩니다.
                </DialogDescription>
              </DialogHeader>
              <DialogFooter>
                <Button
                  variant="outline"
                  disabled={busy}
                  onClick={() => setCancelDialogOpen(false)}
                >
                  닫기
                </Button>
                <Button
                  variant="destructive"
                  disabled={busy}
                  onClick={async () => {
                    setCancelDialogOpen(false);
                    await applyGlobalHold("cancel");
                  }}
                  data-testid="af-global-cancel-hold-confirm"
                >
                  전체 작업 끝내기 · 잠금 실행
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
        )}
      </>
    );
  }

  if (!afState) return null;

  const cancelTrigger = (
    <Button
      size="sm"
      variant="destructive"
      disabled={busy}
      onClick={() => setCancelDialogOpen(true)}
      data-testid="af-global-hold-cancel-trigger"
      className={
        compact
          ? "min-h-[var(--sz-control-sm)] px-[var(--s2u)] text-[length:var(--t-2xs)]"
          : undefined
      }
    >
      <AlertOctagon className="mr-1 size-3.5" />
      전체 작업 끝내기 · 잠김
    </Button>
  );

  return (
    <>
      <div
        data-testid="af-global-hold-controls"
        className={
          compact
            ? "flex flex-wrap items-center gap-[var(--s1_5u)]"
            : "flex items-center gap-[var(--s1_5u)]"
        }
      >
        {globalHold ? (
          <>
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => void applyGlobalHold("clear")}
              data-testid="af-global-hold-button-clear"
              className={
                compact
                  ? "min-h-[var(--sz-control-sm)] border-[color-mix(in_oklch,var(--needs)_40%,transparent)] px-[var(--s2u)] text-[length:var(--t-2xs)] text-[var(--needs)] hover:bg-[color-mix(in_oklch,var(--needs)_12%,transparent)]"
                  : "text-[var(--needs)] hover:bg-[color-mix(in_oklch,var(--needs)_12%,transparent)]"
              }
            >
              <CheckCircle2 className="mr-1 size-3.5" />
              전체 잠김 해제
            </Button>
            {globalHold.mode === "pause" && cancelTrigger}
          </>
        ) : (
          <>
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => void applyGlobalHold("pause")}
              data-testid="af-global-hold-pause"
              className={
                compact
                  ? "min-h-[var(--sz-control-sm)] px-[var(--s2u)] text-[length:var(--t-2xs)]"
                  : undefined
              }
            >
              <PauseCircle className="mr-1 size-3.5" />
              전체 멈춤
            </Button>
            {cancelTrigger}
          </>
        )}
      </div>

      {(!globalHold || globalHold.mode === "pause") && (
        <Dialog open={cancelDialogOpen} onOpenChange={setCancelDialogOpen}>
          <DialogContent data-testid="af-global-cancel-hold-dialog">
            <DialogHeader>
              <DialogTitle>전체 작업 끝내기 · 잠금 확인</DialogTitle>
              <DialogDescription>
                등록된 모든 저장소의 작업을 끝내고 전체 자동 작업 잠김 상태로 전환하시겠습니까? 진행
                중인 모든 프로세스가 종료됩니다.
              </DialogDescription>
            </DialogHeader>
            <DialogFooter>
              <Button variant="outline" disabled={busy} onClick={() => setCancelDialogOpen(false)}>
                닫기
              </Button>
              <Button
                variant="destructive"
                disabled={busy}
                onClick={async () => {
                  setCancelDialogOpen(false);
                  await applyGlobalHold("cancel");
                }}
                data-testid="af-global-cancel-hold-confirm"
              >
                전체 작업 끝내기 · 잠금 실행
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}

export function AfUnregisteredScopesBanner() {
  const client = useClient();
  const queryClient = useQueryClient();
  const scopes = useSnapshotData((s) => s.af?.unregistered_scopes ?? [], []);
  const [registering, setRegistering] = useState<string | null>(null);

  if (scopes.length === 0) return null;

  const onRegister = async (path: string) => {
    setRegistering(path);
    try {
      await client.afOp("project-add", { path });
      await queryClient.invalidateQueries({ queryKey: snapshotKey });
      toast.success("저장소가 등록되었습니다.");
    } catch (err) {
      toast.error("저장소 등록 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setRegistering(null);
    }
  };

  return (
    <div
      data-testid="af-unregistered-scopes-banner"
      className="flex flex-col gap-[var(--s1_5u)] border-b border-[color-mix(in_oklch,var(--needs)_35%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-[var(--s4u)] py-[var(--s2u)] text-[length:var(--t-2xs)] text-[var(--needs)]"
    >
      <div className="flex items-center gap-[var(--s2u)] font-medium">
        <ShieldAlert className="size-3.5 shrink-0" />
        <span>등록되지 않은 저장소에 살아 있는 범위가 있습니다 ({scopes.length})</span>
      </div>
      <div className="flex flex-wrap items-center gap-[var(--s2u)]">
        {scopes.map((scope) => {
          const label = scope.path ?? scope.project ?? scope.leaf;
          return (
            <span
              key={scope.leaf}
              data-testid="af-unregistered-scope-item"
              className="inline-flex items-center gap-[var(--s1_5u)] rounded-[var(--r-pill)] border border-[color-mix(in_oklch,var(--needs)_35%,transparent)] bg-[var(--well)] px-[var(--s2_5u)] py-[var(--s0_5u)] font-mono text-[length:var(--t-2xs)]"
            >
              <span>{label}</span>
              {scope.run && <span className="opacity-75">({scope.run})</span>}
              {typeof scope.members === "number" && (
                <span className="opacity-75">프로세스 {scope.members}</span>
              )}
              {scope.path && (
                <button
                  type="button"
                  disabled={registering === scope.path}
                  onClick={() => void onRegister(scope.path as string)}
                  data-testid="af-unregistered-scope-register"
                  className="ml-1 underline hover:opacity-80"
                >
                  등록
                </button>
              )}
            </span>
          );
        })}
      </div>
    </div>
  );
}
