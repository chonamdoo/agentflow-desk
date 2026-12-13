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
      return;
    }
    setRunFeedback({
      tone: "ok",
      text: `동기화 완료 · 적용 ${res.report.applied.length}건 · 제거 ${res.report.removed.length}건 · 차단 ${res.report.rejected.length}건`,
    });
    await Promise.all([statusQuery.refetch(), proposalsQuery.refetch()]);
    onSynced?.();
  };

  return (
    <section
      data-testid="skills-sync-panel"
      className="card flex shrink-0 flex-col gap-2 px-4 py-2.5 text-2xs"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <span className="font-semibold text-fg">스킬 동기화</span>
          {loading ? (
            <Chip className="px-2 py-px text-3xs">확인 중</Chip>
          ) : status ? (
            <>
              <Chip className="px-2 py-px text-3xs" data-testid="skills-sync-state">
                {status.state}
              </Chip>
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
            <Chip className="px-2 py-px text-3xs" data-testid="skills-sync-state">
              {statusFailureCode === "feature_disabled" ? "빌드 미지원" : "연결 안 됨"}
            </Chip>
          )}
        </div>
        <div className="flex items-center gap-1.5">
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
          className="flex flex-col gap-1 border-t border-line pt-2"
        >
          <span className="font-semibold text-fg">
            버전 교체 제안 ({proposals.length}) · 자동 적용 안 함 (교체 시 이전 실행 승인 무효)
          </span>
          <ul className="flex flex-col gap-1">
            {proposals.map((proposal) => (
              <li
                key={`${proposal.botId}:${proposal.skill}:${proposal.availableVersion}`}
                className="flex flex-wrap items-center justify-between gap-2 font-mono text-3xs text-fg3"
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
