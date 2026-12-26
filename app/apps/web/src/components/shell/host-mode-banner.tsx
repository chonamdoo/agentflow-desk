import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, PauseCircle, Play, RefreshCw, ShieldAlert, WifiOff } from "lucide-react";
import { Fragment, useEffect, useState, useSyncExternalStore } from "react";
import { toast } from "sonner";
import type { HostMode } from "@/generated/contracts";
import { useClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { formatDisconnectClock, probeHostHealth } from "@/lib/host-connection";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";

const hostStatusQueryKey = ["host", "status"] as const;
const SOCKET_CLOSED_GRACE_MS = 400;
let socketClosedGraceSettled = false;
let socketClosedGraceTimer: ReturnType<typeof setTimeout> | null = null;
const socketGraceListeners = new Set<() => void>();

function notifySocketGrace() {
  for (const listener of socketGraceListeners) listener();
}

function syncSocketGrace(socket: "open" | "connecting" | "closed") {
  if (socket === "open") {
    if (socketClosedGraceTimer !== null) {
      clearTimeout(socketClosedGraceTimer);
      socketClosedGraceTimer = null;
    }
    if (socketClosedGraceSettled) {
      socketClosedGraceSettled = false;
      notifySocketGrace();
    }
    return;
  }
  if (socket !== "closed") return;
  if (socketClosedGraceSettled || socketClosedGraceTimer !== null) return;
  socketClosedGraceTimer = setTimeout(() => {
    socketClosedGraceTimer = null;
    if (useConnectionStore.getState().socket === "open") return;
    socketClosedGraceSettled = true;
    notifySocketGrace();
  }, SOCKET_CLOSED_GRACE_MS);
}

function subscribeSocketClosedGrace(listener: () => void) {
  socketGraceListeners.add(listener);
  syncSocketGrace(useConnectionStore.getState().socket);
  const unsubscribeStore = useConnectionStore.subscribe((state) => {
    syncSocketGrace(state.socket);
  });
  return () => {
    unsubscribeStore();
    socketGraceListeners.delete(listener);
    if (socketGraceListeners.size === 0) syncSocketGrace("open");
  };
}

function getSocketClosedGraceSnapshot() {
  return socketClosedGraceSettled;
}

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
  const offline = useClientDisconnected();
  const disconnectedAt = useConnectionStore((s) => s.disconnectedAt);
  const lastHealthyAt = useConnectionStore((s) => s.lastHealthyAt);
  const [checking, setChecking] = useState(false);
  const [retryFailed, setRetryFailed] = useState(false);
  const socketClosedSettled = useSyncExternalStore(
    subscribeSocketClosedGrace,
    getSocketClosedGraceSnapshot,
    () => false,
  );

  if (!offline && !socketClosedSettled) return null;

  const stamp = formatDisconnectClock(disconnectedAt ?? lastHealthyAt ?? Date.now());
  const onRetry = async () => {
    if (checking) return;
    setChecking(true);
    setRetryFailed(false);
    try {
      const ok = await probeHostHealth(client, queryClient);
      if (!ok) setRetryFailed(true);
    } finally {
      setChecking(false);
    }
  };

  return (
    <div
      role="alert"
      data-testid="host-disconnect-banner"
      data-m="off"
      className="rm-mode animate-rise shrink-0 flex-wrap gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s2u)] md:flex-nowrap md:px-[var(--s4u)]"
    >
      <span className="g">
        <WifiOff className="size-4" aria-hidden="true" />
      </span>
      <div className="min-w-0 flex-1">
        <div className="truncate font-semibold text-[var(--fg)]">연결 끊김 — {stamp} 기준</div>
        {retryFailed ? (
          <p className="mt-0.5 text-3xs text-[var(--failed)]" data-testid="host-disconnect-error">
            다시 확인했지만 아직 연결되지 않았어요.
          </p>
        ) : (
          <p className="mt-0.5 hidden text-3xs text-[var(--fg3)] md:block">
            {offline
              ? "VM과 돌던 작업은 영향받지 않습니다. 정리는 VM 안의 타이머가 이어 가며, 다시 연결될 때까지 상태 변경 버튼이 잠깁니다."
              : "VM과 돌던 작업은 영향받지 않습니다. 실시간 연결을 다시 확인하는 중입니다."}
          </p>
        )}
      </div>
      <button
        type="button"
        data-testid="host-disconnect-retry"
        disabled={checking}
        onClick={() => void onRetry()}
        className="btn sm shrink-0 px-[var(--s2_5u)] max-md:min-h-[var(--sz-control-lg)] pointer-coarse:min-h-[var(--sz-control-lg)]"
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

const RESUME_FAILURES = new Map<unknown, "failed" | "outside" | "busy">([
  ["host_resume_failed", "failed"],
  ["host_resume_unavailable", "outside"],
  ["host_resume_forbidden", "busy"],
]);

function resumeFailure(
  err: unknown,
  t: ReturnType<typeof useI18n>["t"],
): { outside: boolean; text: string } {
  if (!(err instanceof ApiRequestError) || err.status === 0) {
    return { outside: false, text: t("hostHold.lost") };
  }
  const kind = RESUME_FAILURES.get(err.code);
  return kind
    ? { outside: kind === "outside", text: t(`hostHold.${kind}`) }
    : { outside: false, text: t("hostHold.refused", { status: err.status }) };
}

function BootHoldNote({ canResume }: { canResume: boolean | undefined }) {
  const client = useClient();
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const disconnected = useConnectionStore((s) => s.disconnected);
  const [resuming, setResuming] = useState(false);
  const [folded, setFolded] = useState(false);
  const [error, setError] = useState<{ cause: unknown } | null>(null);
  const failure = error && resumeFailure(error.cause, t);
  const outside = canResume === false || failure?.outside === true;
  const body = outside ? t("hostHold.outside") : (failure?.text ?? t("hostHold.body"));

  const onResume = async () => {
    setResuming(true);
    setError(null);
    try {
      await client.resumeHost();
      toast.success(t("hostHold.resumed"));
    } catch (err) {
      setError({ cause: err });
      setFolded(false);
    } finally {
      setResuming(false);
      void queryClient.invalidateQueries({ queryKey: hostStatusQueryKey });
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
    }
  };

  return (
    <div
      role="status"
      data-testid="host-mode-banner"
      data-mode="boot-hold"
      data-m="hold"
      className="rm-mode animate-rise shrink-0 flex-wrap"
    >
      <span className="g">
        <PauseCircle className="size-4" aria-hidden="true" />
      </span>
      <div className={cn("min-w-0 grow", folded ? "basis-auto" : "basis-48")}>
        <div className="font-semibold text-[var(--fg)]">{t("hostHold.title")}</div>
        {!folded && <p className="mt-0.5 text-3xs text-[var(--fg3)]">{body}</p>}
        {!folded && outside && (
          <HostCommands commands={[["sudo", "-n", "/usr/local/sbin/afdesk-hostctl", "resume"]]} />
        )}
      </div>
      <div className="ml-auto flex flex-wrap justify-end gap-2">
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
    </div>
  );
}

export function HostModeBanner() {
  const client = useClient();
  const { t } = useI18n();
  const auth = useConnectionStore((s) => s.auth);
  const snapshotHostMode = useSnapshotData((s) => s.hostMode, undefined);
  const storeHostMode = useConnectionStore((s) => s.hostMode);
  const storeCanResume = useConnectionStore((s) => s.hostCanResume);
  const setHostStatus = useConnectionStore((s) => s.setHostStatus);

  const shouldQueryHostStatus =
    client.kind === "http" &&
    (auth === "ok" || snapshotHostMode !== undefined || storeHostMode !== "normal");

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

  if (effectiveMode === "boot-hold") {
    return (
      <BootHoldNote canResume={hostStatusQuery.data?.canResume ?? (storeCanResume || undefined)} />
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
