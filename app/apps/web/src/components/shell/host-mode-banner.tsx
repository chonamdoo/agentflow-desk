import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, PauseCircle, Play, RefreshCw, ShieldAlert, WifiOff } from "lucide-react";
import { Fragment, useEffect, useState } from "react";
import { toast } from "sonner";
import type { HostMode } from "@/generated/contracts";
import { useClient } from "@/lib/api";
import { formatDisconnectClock, probeHostHealth } from "@/lib/host-connection";
import { useI18n } from "@/lib/i18n";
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

function HostCommands({ commands }: { commands: readonly (readonly string[])[] }) {
  return (
    <ol className="mt-2 grid gap-1.5">
      {commands.map((words) => (
        <li key={words.join(" ")}>
          <code className="block rounded-[var(--r-sm)] bg-[var(--sunk)] px-2 py-1 font-mono text-3xs text-[var(--fg)] shadow-[inset_0_0_0_1px_var(--line-2)]">
            {words.map((word, index) => (
              <Fragment key={word}>
                {index > 0 && " "}
                <span className="inline-block max-w-full break-words">{word}</span>
              </Fragment>
            ))}
          </code>
        </li>
      ))}
    </ol>
  );
}

export function HostModeBanner() {
  const client = useClient();
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const snapshotHostMode = useSnapshotData((s) => s.hostMode, undefined);
  const storeHostMode = useConnectionStore((s) => s.hostMode);
  const storeCanResume = useConnectionStore((s) => s.hostCanResume);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const setHostStatus = useConnectionStore((s) => s.setHostStatus);
  const [resuming, setResuming] = useState(false);
  const [folded, setFolded] = useState(false);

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
      toast.success(t("hostHold.resumed"));
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: hostStatusQueryKey }),
        queryClient.invalidateQueries({ queryKey: snapshotKey }),
      ]);
    } catch (err) {
      toast.error(t("hostHold.resumeError"), {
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
          <div className="font-semibold text-[var(--fg)]">{t("hostHold.title")}</div>
          {!folded && <p className="mt-0.5 text-3xs text-[var(--fg3)]">{t("hostHold.body")}</p>}
        </div>
        <button
          type="button"
          aria-expanded={!folded}
          onClick={() => setFolded(!folded)}
          className="btn sm shrink-0"
        >
          {t(folded ? "hostHold.unfold" : "hostHold.fold")}
        </button>
        {canResume && (
          <button
            type="button"
            data-testid="host-mode-resume-button"
            disabled={resuming || disconnected}
            onClick={() => void onResume()}
            className="btn action sm shrink-0"
          >
            <Play className="size-3 fill-current" aria-hidden="true" />
            <span>{t(resuming ? "hostHold.resuming" : "hostHold.resume")}</span>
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
          <div className="font-semibold text-[var(--fg)]">{t("hostHold.lockedTitle")}</div>
          <p className="mt-0.5 text-3xs text-[var(--fg3)]">{t("hostHold.lockedBody")}</p>
          <HostCommands
            commands={[
              [
                "af-desk-host",
                "host",
                "adopt",
                "--original-retired",
                `<${t("hostHold.originalId")}>`,
              ],
            ]}
          />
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
        <div className="font-semibold text-[var(--fg)]">{t("hostHold.checkingTitle")}</div>
        <p className="mt-0.5 text-3xs text-[var(--fg3)]">{t("hostHold.checkingBody")}</p>
        <HostCommands
          commands={[
            ["af", "hold", "--global", "--pause"],
            ["af-desk-host", "host", "adopt", "--commit"],
          ]}
        />
      </div>
    </div>
  );
}
