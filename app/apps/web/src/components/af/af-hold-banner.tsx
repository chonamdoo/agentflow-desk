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

export function AfHoldBanner({ projectId }: { projectId?: string }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const afState = useSnapshotData((s) => s.af, undefined);
  const [busy, setBusy] = useState(false);

  const rawProjectHold = projectId
    ? afState?.projects?.find((p) => p.id === projectId)?.hold
    : null;
  const projectHold = rawProjectHold?.scope !== "global" ? rawProjectHold : null;
  const hold = projectHold ?? afState?.hold ?? rawProjectHold ?? null;

  if (!hold) return null;

  const modeLabel = hold.mode === "pause" ? "일시정지" : "취소";
  const title = projectHold ? `저장소 보류 중 (${modeLabel})` : `전체 보류 중 (${modeLabel})`;

  const onClear = async () => {
    if (!projectId || !projectHold) return;
    setBusy(true);
    try {
      const result = await client.afOp("hold", { project: projectId, mode: "clear" });
      await queryClient.invalidateQueries({ queryKey: snapshotKey });
      if (result.code === 4) toast.info(afPendingMessage("hold"));
      else toast.success("저장소 보류가 해제되었습니다.");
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
      data-testid="af-hold-banner"
      className="flex items-center justify-between gap-3 rounded-lg border border-amber-500/40 bg-amber-500/10 px-4 py-3 text-sm text-amber-500"
    >
      <div className="flex items-center gap-2 font-medium">
        <ShieldAlert className="size-4 shrink-0" />
        <span>{title}</span>
      </div>
      {Boolean(projectId && projectHold) && (
        <Button
          size="sm"
          variant="outline"
          disabled={busy}
          onClick={onClear}
          data-testid="af-hold-clear"
          className="border-amber-500/30 text-amber-500 hover:bg-amber-500/20"
        >
          <CheckCircle2 className="mr-1.5 size-3.5" />
          보류 해제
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
        className="flex items-center gap-1.5 rounded border border-amber-500/30 bg-amber-500/10 px-2.5 py-1 text-xs font-medium text-amber-500"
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
      취소 보류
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
              <DialogTitle>저장소 취소 보류 확인</DialogTitle>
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
                취소 보류 실행
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}
