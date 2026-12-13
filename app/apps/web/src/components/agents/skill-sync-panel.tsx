import { useQuery } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Chip } from "@/components/ui/design-system";
import {
  fetchSkillsSyncProposals,
  fetchSkillsSyncStatus,
  runSkillsSyncNow,
  type SkillsSyncProposal,
  type SkillsSyncStatus,
} from "./skill-sync-api";

export function SkillSyncPanel({ onSynced }: { readonly onSynced?: () => void }) {
  const [running, setRunning] = useState(false);
  const [runFeedback, setRunFeedback] = useState<{
    readonly tone: "ok" | "error";
    readonly text: string;
  } | null>(null);

  const statusQuery = useQuery({
    queryKey: ["skills-sync-status"],
    queryFn: ({ signal }) => fetchSkillsSyncStatus(signal),
    retry: false,
    refetchOnWindowFocus: true,
  });

  const proposalsQuery = useQuery({
    queryKey: ["skills-sync-proposals"],
    queryFn: ({ signal }) => fetchSkillsSyncProposals(signal),
    retry: false,
    refetchOnWindowFocus: true,
  });

  const statusRes = statusQuery.data;
  const status: SkillsSyncStatus | null = statusRes?.ok ? statusRes.status : null;
  const statusFailureCode = statusRes && !statusRes.ok ? statusRes.code : null;
  const proposals: readonly SkillsSyncProposal[] = proposalsQuery.data?.ok
    ? proposalsQuery.data.data.proposals
    : [];
  const loading = statusQuery.isPending || statusQuery.isRefetching;

  const autoFeedback =
    !runFeedback && statusRes && !statusRes.ok
      ? statusRes.code === "feature_disabled"
        ? { tone: "error" as const, text: `${statusRes.error} (${statusRes.code})` }
        : statusRes.status !== 404
          ? { tone: "error" as const, text: statusRes.error }
          : null
      : null;
  const feedback = runFeedback ?? autoFeedback;

  const handleRefresh = async () => {
    setRunFeedback(null);
    await Promise.all([statusQuery.refetch(), proposalsQuery.refetch()]);
  };

  const handleRunSync = async () => {
    setRunning(true);
    setRunFeedback(null);
    const res = await runSkillsSyncNow();
    setRunning(false);
    if (!res.ok) {
      setRunFeedback({ tone: "error", text: `${res.error} (${res.code})` });
      await Promise.all([statusQuery.refetch(), proposalsQuery.refetch()]);
      return;
    }
    const fault = res.report.fault?.trim() || null;
    const rejectedCount = res.report.rejected.length;
    const statusError = res.status.lastError;
    const statusNotOk = res.status.state !== "ok" || statusError !== null;
    if (fault || rejectedCount > 0 || statusNotOk) {
      const reasons = [
        fault ? `오류: ${fault}` : null,
        rejectedCount > 0 ? `차단 ${rejectedCount}건 (${res.report.rejected.join(", ")})` : null,
        statusError ? `${statusError.code}: ${statusError.message}` : null,
        !fault && rejectedCount === 0 && !statusError && res.status.state !== "ok"
          ? `상태: ${res.status.state}`
          : null,
      ].filter((part): part is string => part !== null);
      setRunFeedback({
        tone: "error",
        text: `동기화 거절·실패 · ${reasons.join(" · ")}`,
      });
      await Promise.all([statusQuery.refetch(), proposalsQuery.refetch()]);
      return;
    }
    setRunFeedback({
      tone: "ok",
      text: `동기화 완료 · 적용 ${res.report.applied.length}건 · 제거 ${res.report.removed.length}건 · 차단 0건`,
    });
    await Promise.all([statusQuery.refetch(), proposalsQuery.refetch()]);
    onSynced?.();
  };

  return (
    <section
      data-testid="skills-sync-panel"
      className="card flex shrink-0 flex-col gap-(--s2u) px-(--s4u) py-(--s3u) text-2xs"
    >
      <div className="flex flex-wrap items-center justify-between gap-(--s2u)">
        <div className="flex flex-wrap items-center gap-(--s2u)">
          <span className="font-semibold text-fg">스킬 동기화</span>
          {loading ? (
            <Chip>확인 중</Chip>
          ) : status ? (
            <>
              <Chip data-testid="skills-sync-state">{status.state}</Chip>
              {status.channel ? (
                <span className="font-mono text-3xs text-fg3">
                  채널 {status.channel}
                  {status.lastAcceptedRevision !== null
                    ? ` · rev ${status.lastAcceptedRevision}`
                    : ""}
                </span>
              ) : null}
              <span className="font-mono text-3xs text-fg4">
                적용 {status.applied.length} · 제거 {status.removed.length} · 차단{" "}
                {status.rejected.length}
              </span>
            </>
          ) : (
            <Chip data-testid="skills-sync-state">
              {statusFailureCode === "feature_disabled" ? "빌드 미지원" : "연결 안 됨"}
            </Chip>
          )}
        </div>
        <div className="flex items-center gap-(--s2u)">
          <Button
            type="button"
            size="sm"
            variant="ghost"
            data-testid="skills-sync-refresh-btn"
            disabled={loading || running}
            onClick={() => void handleRefresh()}
          >
            <RefreshCw className={loading ? "size-3 animate-spin" : "size-3"} />
            새로고침
          </Button>
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="skills-sync-run-btn"
            disabled={running}
            onClick={() => void handleRunSync()}
          >
            {running ? "동기화 중…" : "지금 동기화"}
          </Button>
        </div>
      </div>

      {status?.reason ? (
        <p className="text-3xs text-fg3" data-testid="skills-sync-reason">
          {status.reason}
        </p>
      ) : null}

      {status?.lastError ? (
        <p className="text-3xs text-[var(--failed)]" data-testid="skills-sync-last-error">
          {status.lastError.code}: {status.lastError.message}
        </p>
      ) : null}

      {feedback ? (
        <p
          data-testid="skills-sync-feedback"
          className={
            feedback.tone === "error"
              ? "text-3xs text-[var(--failed)]"
              : "text-3xs text-[var(--done,var(--fg2))]"
          }
        >
          {feedback.text}
        </p>
      ) : null}

      {proposals.length > 0 ? (
        <div
          data-testid="skills-sync-proposals"
          className="flex flex-col gap-(--s1u) border-t border-line pt-(--s2u)"
        >
          <span className="font-semibold text-fg">
            버전 교체 제안 ({proposals.length}) · 자동 적용 안 함 (교체 시 이전 실행 승인 무효)
          </span>
          <ul className="flex flex-col gap-(--s1u)">
            {proposals.map((proposal) => (
              <li
                key={`${proposal.botId}:${proposal.skill}:${proposal.availableVersion}`}
                className="flex flex-wrap items-center justify-between gap-(--s2u) font-mono text-3xs text-fg3"
              >
                <span>
                  {proposal.botName ?? proposal.botId} · {proposal.skill}
                </span>
                <span>
                  {proposal.pinnedVersion} → {proposal.availableVersion} ({proposal.release})
                </span>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </section>
  );
}
