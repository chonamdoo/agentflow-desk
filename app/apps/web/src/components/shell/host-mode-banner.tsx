import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, PauseCircle, Play, RefreshCw, ShieldAlert, WifiOff } from "lucide-react";
import { useEffect, useState } from "react";
import { toast } from "sonner";
import type { HostMode } from "@/generated/contracts";
import { useClient } from "@/lib/api";
import { formatDisconnectClock, probeHostHealth } from "@/lib/host-connection";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";

const hostStatusQueryKey = ["host", "status"] as const;

export interface HostControlLocks {
  readonly hostMode: HostMode;
  readonly disconnected: boolean;
  readonly startLocked: boolean;
  readonly mutationsLocked: boolean;
}

export function useHostControlLocks(): HostControlLocks {
  const snapshotHostMode = useSnapshotData((s) => s.hostMode, undefined);
  const storeHostMode = useConnectionStore((s) => s.hostMode);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const hostMode: HostMode = snapshotHostMode ?? storeHostMode ?? "normal";
  const startLocked = disconnected || hostMode !== "normal";
  const mutationsLocked = disconnected || hostMode === "quarantine" || hostMode === "adopting";
  return {
    hostMode,
    disconnected,
    startLocked,
    mutationsLocked,
  };
}

export function HostDisconnectBanner() {
  const client = useClient();
  const queryClient = useQueryClient();
  const disconnected = useConnectionStore((s) => s.disconnected);
  const disconnectedAt = useConnectionStore((s) => s.disconnectedAt);
  const [checking, setChecking] = useState(false);

  if (!disconnected) return null;

  const stamp = formatDisconnectClock(disconnectedAt ?? Date.now());
  const onRetry = async () => {
    setChecking(true);
    try {
      await probeHostHealth(client, queryClient);
    } finally {
      setChecking(false);
    }
  };

  return (
    <div
      role="alert"
      data-testid="host-disconnect-banner"
      data-m="off"
      className="rm-mode animate-rise shrink-0"
    >
      <span className="g">
        <WifiOff className="size-4" aria-hidden="true" />
      </span>
      <div className="min-w-0 flex-1">
        <div className="font-semibold text-[var(--fg)]">연결 끊김 — {stamp} 기준</div>
        <p className="mt-0.5 text-3xs text-[var(--fg3)]">
          VM과 돌던 작업은 영향받지 않습니다. 정리는 VM 안의 타이머가 이어 가며, 다시 연결될 때까지
          상태 변경 버튼이 잠깁니다.
        </p>
      </div>
      <button
        type="button"
        data-testid="host-disconnect-retry"
        disabled={checking}
        onClick={() => void onRetry()}
        className="btn sm shrink-0"
      >
        <RefreshCw className={checking ? "size-3 animate-spin" : "size-3"} aria-hidden="true" />
        <span>다시 확인</span>
      </button>
    </div>
  );
}

export function HostModeBanner() {
  const client = useClient();
  const queryClient = useQueryClient();
  const snapshotHostMode = useSnapshotData((s) => s.hostMode, undefined);
  const storeHostMode = useConnectionStore((s) => s.hostMode);
  const storeCanResume = useConnectionStore((s) => s.hostCanResume);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const setHostStatus = useConnectionStore((s) => s.setHostStatus);
  const [resuming, setResuming] = useState(false);

  const shouldQueryHostStatus =
    client.kind === "http" && (snapshotHostMode !== undefined || storeHostMode !== "normal");

  const hostStatusQuery = useQuery({
    queryKey: hostStatusQueryKey,
    queryFn: () => client.getHostStatus(),
    enabled: shouldQueryHostStatus,
    staleTime: 10_000,
    retry: false,
  });

  useEffect(() => {
    if (hostStatusQuery.data) {
      setHostStatus(hostStatusQuery.data);
    }
  }, [hostStatusQuery.data, setHostStatus]);

  const effectiveMode: HostMode =
    hostStatusQuery.data?.mode ?? snapshotHostMode ?? storeHostMode ?? "normal";

  if (effectiveMode === "normal") return null;

  const canResume =
    effectiveMode === "boot-hold" &&
    (hostStatusQuery.data ? hostStatusQuery.data.canResume : storeCanResume);

  const onResume = async () => {
    if (!canResume || disconnected) return;
    setResuming(true);
    try {
      await client.resumeHost();
      toast.success("호스트 재개를 요청했습니다. 서버가 일반 모드로 다시 시작됩니다.");
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: hostStatusQueryKey }),
        queryClient.invalidateQueries({ queryKey: snapshotKey }),
      ]);
    } catch (err) {
      toast.error("호스트 재개 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setResuming(false);
    }
  };

  if (effectiveMode === "boot-hold") {
    return (
      <div
        role="status"
        data-testid="host-mode-banner"
        data-mode="boot-hold"
        data-m="hold"
        className="rm-mode animate-rise shrink-0"
      >
        <span className="g">
          <PauseCircle className="size-4" aria-hidden="true" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="font-semibold text-[var(--fg)]">
            재부팅 뒤 멈춰 있습니다 — 사람이 한 번 재개해야 합니다
          </div>
          <p className="mt-0.5 text-3xs text-[var(--fg3)]">
            조회·취소·승인은 됩니다. 새 작업 시작과 자동 실행은 재개 전까지 막혀 있습니다.
          </p>
        </div>
        {canResume && (
          <button
            type="button"
            data-testid="host-mode-resume-button"
            disabled={resuming || disconnected}
            onClick={() => void onResume()}
            className="btn action sm shrink-0"
          >
            <Play className="size-3 fill-current" aria-hidden="true" />
            <span>{resuming ? "재개 요청 중…" : "재개"}</span>
          </button>
        )}
      </div>
    );
  }

  if (effectiveMode === "quarantine") {
    return (
      <div
        role="alert"
        data-testid="host-mode-banner"
        data-mode="quarantine"
        data-m="quar"
        className="rm-mode animate-rise shrink-0"
      >
        <span className="g">
          <ShieldAlert className="size-4" aria-hidden="true" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="font-semibold text-[var(--fg)]">
            격리 — 데이터 볼륨이 이 기계의 것이 아닙니다 (읽기 전용)
          </div>
          <p className="mt-0.5 text-3xs text-[var(--fg3)]">
            디스크가 읽기 전용으로 올라왔습니다. 재개로는 풀리지 않으며 터미널에서{" "}
            <code className="rounded-[var(--r-sm)] bg-[var(--sunk)] px-1.5 py-0.5 font-mono text-[var(--fg)] shadow-[inset_0_0_0_1px_var(--line-2)]">
              agentflow host adopt
            </code>
            로만 풉니다.
          </p>
        </div>
      </div>
    );
  }

  return (
    <div
      role="alert"
      data-testid="host-mode-banner"
      data-mode="adopting"
      data-m="adopting"
      className="rm-mode animate-rise shrink-0"
    >
      <span className="g">
        <AlertTriangle className="size-4" aria-hidden="true" />
      </span>
      <div className="min-w-0 flex-1">
        <div className="font-semibold text-[var(--fg)]">
          복원 볼륨 받는 중 — 작업이 끝나지 않았습니다 (읽기 전용)
        </div>
        <p className="mt-0.5 text-3xs text-[var(--fg3)]">
          이전 받기가 완료되지 않아 서버와 자동 실행이 잠겨 있습니다. 터미널에서{" "}
          <code className="rounded-[var(--r-sm)] bg-[var(--sunk)] px-1.5 py-0.5 font-mono text-[var(--fg)] shadow-[inset_0_0_0_1px_var(--line-2)]">
            agentflow host adopt
          </code>
          를 다시 실행해 마무리하세요.
        </p>
      </div>
    </div>
  );
}
