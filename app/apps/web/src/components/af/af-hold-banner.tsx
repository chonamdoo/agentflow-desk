import { useQueryClient } from "@tanstack/react-query";
import { AlertOctagon, CheckCircle2, PauseCircle, ShieldAlert } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useClient } from "@/lib/api";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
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
  const modeLabel = hold.mode === "pause" ? "일시정지" : "취소";
  const title = isGlobal ? `전체 보류 중 (${modeLabel})` : `저장소 보류 중 (${modeLabel})`;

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
        toast.success(isGlobal ? "전체 보류가 해제되었습니다." : "저장소 보류가 해제되었습니다.");
      }
    } catch (err) {
      toast.error("보류 해제 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      data-testid={globalOnly ? "af-global-hold-banner" : "af-hold-banner"}
      className="flex items-center justify-between gap-3 rounded-xl border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_40%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_10%,var(--s1,var(--card)))] px-4 py-3 text-sm text-[var(--needs,var(--status-waiting))] shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]"
    >
      <div className="flex items-center gap-2 font-medium">
        <ShieldAlert className="size-4 shrink-0" />
        <span>{title}</span>
      </div>
      {(isGlobal || Boolean(projectId && projectHold)) && (
        <Button
          size="sm"
          variant="outline"
          disabled={busy}
          onClick={onClear}
          data-testid={isGlobal ? "af-global-hold-clear" : "af-hold-clear"}
          className="border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_35%,transparent)] text-[var(--needs,var(--status-waiting))] hover:bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_16%,transparent)]"
        >
          <CheckCircle2 className="mr-1.5 size-3.5" />
          {isGlobal ? "전체 보류 해제" : "보류 해제"}
        </Button>
      )}
    </div>
  );
}

export function AfHoldButton({ projectId }: { projectId?: string }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const afState = useSnapshotData((s) => s.af, undefined);
  const [cancelDialogOpen, setCancelDialogOpen] = useState(false);
  const [busy, setBusy] = useState(false);

  const rawProjectHold = projectId
    ? afState?.projects?.find((p) => p.id === projectId)?.hold
    : null;
  const projectHold = rawProjectHold?.scope !== "global" ? rawProjectHold : null;
  const hold = projectHold ?? afState?.hold ?? rawProjectHold ?? null;

  const applyHold = async (mode: "pause" | "cancel" | "clear") => {
    if (!projectId || (mode === "clear" && !projectHold)) return;
    setBusy(true);
    try {
      const result = await client.afOp("hold", { project: projectId, mode });
      await queryClient.invalidateQueries({ queryKey: snapshotKey });
      if (result.code === 4) {
        toast.info(afPendingMessage("hold"));
      } else {
        toast.success(
          mode === "clear"
            ? "저장소 보류가 해제되었습니다."
            : `저장소 보류가 설정되었습니다 (${mode === "pause" ? "일시정지" : "취소"}).`,
        );
      }
    } catch (err) {
      toast.error("보류 설정 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setBusy(false);
    }
  };

  if (hold && !projectHold) {
    return (
      <div
        data-testid="af-global-hold-badge"
        className="flex items-center gap-1.5 rounded-full border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_35%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_12%,transparent)] px-2.5 py-1 text-xs font-medium text-[var(--needs,var(--status-waiting))]"
      >
        <ShieldAlert className="size-3.5" />
        <span>전체 보류 중</span>
      </div>
    );
  }

  const cancelHoldTrigger = (
    <Button
      size="sm"
      variant="destructive"
      disabled={busy}
      onClick={() => setCancelDialogOpen(true)}
      data-testid="af-hold-button-cancel-trigger"
    >
      <AlertOctagon className="mr-1.5 size-3.5" />
      중단 · 보류
    </Button>
  );

  return (
    <>
      <div className="flex items-center gap-1.5">
        {projectHold ? (
          <>
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => void applyHold("clear")}
              data-testid="af-hold-button-clear"
              className="text-amber-500 hover:bg-amber-500/10"
            >
              <CheckCircle2 className="mr-1.5 size-3.5" />
              보류 해제
            </Button>
            {projectHold.mode === "pause" && cancelHoldTrigger}
          </>
        ) : (
          <>
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => void applyHold("pause")}
              data-testid="af-hold-button-pause"
            >
              <PauseCircle className="mr-1.5 size-3.5" />
              저장소 보류
            </Button>
            {cancelHoldTrigger}
          </>
        )}
      </div>

      {(!projectHold || projectHold.mode === "pause") && (
        <Dialog open={cancelDialogOpen} onOpenChange={setCancelDialogOpen}>
          <DialogContent data-testid="af-cancel-hold-dialog">
            <DialogHeader>
              <DialogTitle>저장소 중단 · 보류 확인</DialogTitle>
              <DialogDescription>
                저장소의 모든 작업을 취소하고 보류 상태로 전환하시겠습니까? 진행 중인 모든
                프로세스가 중단됩니다.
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
                  await applyHold("cancel");
                }}
                data-testid="af-cancel-hold-confirm"
              >
                중단 · 보류 실행
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}

export function AfGlobalHoldButton({ compact = false }: { compact?: boolean }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const afState = useSnapshotData((s) => s.af, undefined);
  const [cancelDialogOpen, setCancelDialogOpen] = useState(false);
  const [busy, setBusy] = useState(false);

  if (!afState) return null;

  const globalHold = afState.hold ?? null;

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
            ? "전체 보류가 해제되었습니다."
            : `전체 보류가 설정되었습니다 (${mode === "pause" ? "일시정지" : "취소"}).`,
        );
      }
    } catch (err) {
      toast.error("전체 보류 설정 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setBusy(false);
    }
  };

  const cancelTrigger = (
    <Button
      size="sm"
      variant="destructive"
      disabled={busy}
      onClick={() => setCancelDialogOpen(true)}
      data-testid="af-global-hold-cancel-trigger"
      className={compact ? "h-7 px-2 text-xs" : undefined}
    >
      <AlertOctagon className="mr-1 size-3.5" />
      전체 중단 · 보류
    </Button>
  );

  return (
    <>
      <div
        data-testid="af-global-hold-controls"
        className={compact ? "flex flex-wrap items-center gap-1.5" : "flex items-center gap-1.5"}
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
                  ? "h-7 border-amber-500/40 px-2 text-xs text-amber-500 hover:bg-amber-500/10"
                  : "text-amber-500 hover:bg-amber-500/10"
              }
            >
              <CheckCircle2 className="mr-1 size-3.5" />
              전체 보류 해제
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
              className={compact ? "h-7 px-2 text-xs" : undefined}
            >
              <PauseCircle className="mr-1 size-3.5" />
              전체 일시정지
            </Button>
            {cancelTrigger}
          </>
        )}
      </div>

      {(!globalHold || globalHold.mode === "pause") && (
        <Dialog open={cancelDialogOpen} onOpenChange={setCancelDialogOpen}>
          <DialogContent data-testid="af-global-cancel-hold-dialog">
            <DialogHeader>
              <DialogTitle>전체 중단 · 보류 확인</DialogTitle>
              <DialogDescription>
                등록된 모든 저장소의 작업을 취소하고 전체 보류 상태로 전환하시겠습니까? 진행 중인
                모든 프로세스가 중단됩니다.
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
                전체 중단 · 보류 실행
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
      className="flex flex-col gap-1.5 border-b border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_35%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_10%,var(--s1,var(--card)))] px-4 py-2 text-xs text-[var(--needs,var(--status-waiting))]"
    >
      <div className="flex items-center gap-2 font-medium">
        <ShieldAlert className="size-3.5 shrink-0" />
        <span>등록되지 않은 저장소에 살아 있는 범위가 있습니다 ({scopes.length})</span>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        {scopes.map((scope) => {
          const label = scope.path ?? scope.project ?? scope.leaf;
          return (
            <span
              key={scope.leaf}
              data-testid="af-unregistered-scope-item"
              className="inline-flex items-center gap-1.5 rounded-full border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_35%,transparent)] bg-[var(--sunk,var(--background))]/60 px-2.5 py-0.5 font-mono text-[11px]"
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
