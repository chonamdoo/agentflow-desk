import { useQuery } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { useCallback, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Chip } from "@/components/ui/design-system";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useSnapshotData } from "@/lib/queries";
import {
  fetchSkillsSyncProposals,
  fetchSkillsSyncStatus,
  runSkillsSyncNow,
  type SkillsSyncProposalsPayload,
  type SkillsSyncStatus,
  type SyncResourceState,
  toSyncResourceState,
} from "./skill-sync-api";

function renderStatusSummary(statusState: SyncResourceState<SkillsSyncStatus>) {
  switch (statusState.kind) {
    case "loading":
      return <Chip data-testid="skills-sync-state">확인 중</Chip>;
    case "feature_disabled":
      return (
        <>
          <Chip data-testid="skills-sync-state">빌드 미지원</Chip>
          <span
            data-testid="skills-sync-status-unsupported"
            className="font-mono text-3xs text-fg3"
          >
            {statusState.code}
          </span>
        </>
      );
    case "offline":
      return <Chip data-testid="skills-sync-state">오프라인</Chip>;
    case "error":
      return (
        <Chip data-testid="skills-sync-state">
          오류{statusState.status > 0 ? ` (${statusState.status})` : ""}
        </Chip>
      );
    case "ready": {
      const status = statusState.data;
      return (
        <>
          <Chip data-testid="skills-sync-state">{status.state}</Chip>
          {status.channel ? (
            <span className="font-mono text-3xs text-fg3">
              채널 {status.channel}
              {status.lastAcceptedRevision !== null ? ` · rev ${status.lastAcceptedRevision}` : ""}
            </span>
          ) : null}
          <span className="font-mono text-3xs text-fg4">
            적용 {status.applied.length} · 제거 {status.removed.length} · 차단{" "}
            {status.rejected.length}
          </span>
        </>
      );
    }
  }
}

function renderProposalsSection(proposalsState: SyncResourceState<SkillsSyncProposalsPayload>) {
  switch (proposalsState.kind) {
    case "loading":
      return (
        <p data-testid="skills-sync-proposals-loading" className="text-3xs text-fg4">
          버전 교체 제안 확인 중...
        </p>
      );
    case "feature_disabled":
      return (
        <p data-testid="skills-sync-proposals-unsupported" className="text-3xs text-fg4">
          동기화 제안 미지원 ({proposalsState.code})
        </p>
      );
    case "offline":
      return (
        <p
          role="alert"
          data-testid="skills-sync-proposals-offline"
          className="rounded-sm border border-[var(--failed)]/40 bg-[var(--failed)]/10 px-(--s3u) py-(--s2u) text-3xs text-[var(--failed)]"
        >
          {proposalsState.message} ({proposalsState.code})
        </p>
      );
    case "error":
      return (
        <div
          role="alert"
          data-testid="skills-sync-proposals-error"
          className="rounded-sm border border-[var(--failed)]/40 bg-[var(--failed)]/10 px-(--s3u) py-(--s2u) text-3xs text-[var(--failed)]"
        >
          제안 조회 오류 ({proposalsState.status > 0 ? `HTTP ${proposalsState.status} · ` : ""}
          {proposalsState.code}): {proposalsState.message}
        </div>
      );
    case "ready": {
      const { proposals } = proposalsState.data;
      if (proposals.length === 0) {
        return (
          <p data-testid="skills-sync-proposals-empty" className="text-3xs text-fg3">
            버전 교체 제안 0건 · 고정된 스킬은 수동 교체 전까지 유지됩니다.
          </p>
        );
      }
      return (
        <div
          data-testid="skills-sync-proposals"
          className="flex flex-col gap-(--s2u) rounded-md border border-line bg-sunk p-(--s3u)"
        >
          <div className="flex items-center justify-between gap-(--s2u)">
            <span className="font-semibold text-fg">
              버전 교체 제안 ({proposals.length}건 · 자동 적용 안 함)
            </span>
            <span className="text-3xs text-fg4">봇 설정에서 버전 교체 및 재승인 필요</span>
          </div>
          <ul className="flex flex-col gap-(--s1u)">
            {proposals.map((item) => (
              <li
                key={`${item.botId}:${item.skill}:${item.release}`}
                className="flex flex-wrap items-center justify-between gap-(--s2u) rounded-sm border border-line bg-s1 px-(--s3u) py-(--s2u) font-mono text-3xs"
              >
                <span className="text-fg">
                  {item.botName ?? item.botId} · {item.skill}
                </span>
                <span className="text-fg3">
                  {item.pinnedVersion} → {item.availableVersion} ({item.release})
                </span>
              </li>
            ))}
          </ul>
        </div>
      );
    }
  }
}

interface SkillSyncPanelProps {
  readonly onSynced?: () => void;
}

export function SkillSyncPanel({ onSynced }: SkillSyncPanelProps) {
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  if (!isCapabilityAvailable(capabilities, "skills.sync")) return null;
  return <SkillSyncPanelContent onSynced={onSynced} />;
}

function SkillSyncPanelContent({ onSynced }: SkillSyncPanelProps) {
  const [running, setRunning] = useState(false);
  const [runFeedback, setRunFeedback] = useState<{
    readonly tone: "ok" | "error";
    readonly text: string;
  } | null>(null);
  const mountedRef = useRef(false);
  const handleRootRef = useCallback((node: HTMLElement | null) => {
    mountedRef.current = node !== null;
  }, []);

  const statusQuery = useQuery({
    queryKey: ["skills-sync-status"],
    queryFn: ({ signal }) => fetchSkillsSyncStatus(signal),
    retry: false,
    gcTime: 0,
    refetchOnWindowFocus: true,
  });

  const proposalsQuery = useQuery({
    queryKey: ["skills-sync-proposals"],
    queryFn: ({ signal }) => fetchSkillsSyncProposals(signal),
    retry: false,
    gcTime: 0,
    refetchOnWindowFocus: true,
  });

  const statusState = toSyncResourceState(statusQuery);
  const proposalsState = toSyncResourceState(proposalsQuery);
  const refreshing =
    statusQuery.isPending ||
    statusQuery.isRefetching ||
    proposalsQuery.isPending ||
    proposalsQuery.isRefetching;

  const statusAlert =
    statusState.kind === "error"
      ? `상태 조회 오류 (${statusState.status > 0 ? `HTTP ${statusState.status} · ` : ""}${statusState.code}): ${statusState.message}`
      : statusState.kind === "offline"
        ? `${statusState.message} (${statusState.code})`
        : statusState.kind === "feature_disabled"
          ? `${statusState.message} (${statusState.code})`
          : statusState.kind === "ready" && statusState.data.lastError
            ? `최근 동기화 오류 (${statusState.data.lastError.code}): ${statusState.data.lastError.message}`
            : statusState.kind === "ready" &&
                statusState.data.state !== "ok" &&
                statusState.data.reason
              ? `동기화 상태 (${statusState.data.state}): ${statusState.data.reason}`
              : null;

  const handleRefresh = async () => {
    setRunFeedback(null);
    await Promise.all([statusQuery.refetch(), proposalsQuery.refetch()]);
  };

  const handleRunSync = async () => {
    setRunning(true);
    setRunFeedback(null);
    try {
      const outcome = await runSkillsSyncNow();
      if (!mountedRef.current) return;
      switch (outcome.kind) {
        case "error":
          setRunFeedback({
            tone: "error",
            text: `${outcome.message} (${outcome.status > 0 ? `HTTP ${outcome.status} · ` : ""}${outcome.code})`,
          });
          await Promise.all([statusQuery.refetch(), proposalsQuery.refetch()]);
          return;
        case "rejected":
          setRunFeedback({
            tone: "error",
            text: `동기화 거절·실패 · ${outcome.reasons.join(" · ")}`,
          });
          await Promise.all([statusQuery.refetch(), proposalsQuery.refetch()]);
          if (
            mountedRef.current &&
            (outcome.report.applied.length > 0 || outcome.report.removed.length > 0)
          ) {
            onSynced?.();
          }
          return;
        case "succeeded":
          setRunFeedback({
            tone: "ok",
            text: `동기화 완료 · 적용 ${outcome.report.applied.length}건 · 제거 ${outcome.report.removed.length}건 · 차단 0건`,
          });
          await Promise.all([statusQuery.refetch(), proposalsQuery.refetch()]);
          if (mountedRef.current) {
            onSynced?.();
          }
      }
    } finally {
      if (mountedRef.current) {
        setRunning(false);
      }
    }
  };

  return (
    <section
      ref={handleRootRef}
      data-testid="skills-sync-panel"
      className="card flex shrink-0 flex-col gap-(--s2u) px-(--s4u) py-(--s3u) text-2xs"
    >
      <div className="flex flex-wrap items-center justify-between gap-(--s2u)">
        <div className="flex flex-wrap items-center gap-(--s2u)">
          <span className="font-semibold text-fg">스킬 동기화</span>
          {renderStatusSummary(statusState)}
        </div>
        <div className="flex items-center gap-(--s2u)">
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="skills-sync-refresh-btn"
            disabled={refreshing || running}
            onClick={() => void handleRefresh()}
          >
            <RefreshCw className={refreshing ? "animate-spin" : undefined} />
            새로고침
          </Button>
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="skills-sync-run-btn"
            disabled={running || statusState.kind === "feature_disabled"}
            onClick={() => void handleRunSync()}
          >
            {running ? "동기화 중..." : "지금 동기화"}
          </Button>
        </div>
      </div>

      {statusAlert ? (
        <div
          role={statusState.kind === "feature_disabled" ? "status" : "alert"}
          data-testid="skills-sync-status-error"
          className="rounded-sm border border-[var(--failed)]/40 bg-[var(--failed)]/10 px-(--s3u) py-(--s2u) text-3xs text-[var(--failed)]"
        >
          {statusAlert}
        </div>
      ) : null}

      {runFeedback ? (
        <div
          role={runFeedback.tone === "error" ? "alert" : "status"}
          data-testid="skills-sync-feedback"
          className={
            runFeedback.tone === "error"
              ? "rounded-sm border border-[var(--failed)]/40 bg-[var(--failed)]/10 px-(--s3u) py-(--s2u) text-3xs text-[var(--failed)]"
              : "rounded-sm border border-line bg-sunk px-(--s3u) py-(--s2u) text-3xs text-fg2"
          }
        >
          {runFeedback.text}
        </div>
      ) : null}

      {renderProposalsSection(proposalsState)}
    </section>
  );
}
