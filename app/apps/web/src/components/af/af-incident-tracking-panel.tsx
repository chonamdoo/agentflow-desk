import {
  AF_INCIDENT_LIFECYCLE_LABELS,
  AF_INCIDENT_REOPEN_DECISION_LABELS,
  type AfIncidentDispatchRecord,
  type AfIncidentDraft,
  type AfIncidentLifecycleStage,
  type AfIncidentReopenDecision,
  type AfIncidentRepoTrack,
  type AfIncidentTrackingRecord,
  computeIncidentLifecycleStage,
  hasValidRolloutEvidence,
} from "@codeden/contracts";
import { Fragment, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Badge, Chip, DsIcon } from "@/components/ui/design-system";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";

const LIFECYCLE_STAGES: readonly AfIncidentLifecycleStage[] = [
  "reported",
  "issue_linked",
  "fix_pr",
  "merged",
  "awaiting_rollout_verification",
  "rollout_verified",
];

interface AfIncidentTrackingPanelProps {
  draft: AfIncidentDraft;
  tracking: AfIncidentTrackingRecord | null;
  dispatchRecords: readonly AfIncidentDispatchRecord[];
  onChanged: () => Promise<void>;
  onRequestReopenApproval: (issueNumber: number | null) => void;
}

function emptyRepoTrack(): AfIncidentRepoTrack {
  return {
    issueRef: null,
    pullRequest: {
      url: null,
      author: null,
      approvalPolicyRef: "chonamdoo/agentflow-core#153",
      creationApprovedByHuman: false,
      merged: false,
      mergeSha: null,
    },
    rollout: {
      buildVersion: null,
      buildSha256: null,
      kitVersion: null,
      kitSha256: null,
      deskVersion: null,
      deskSha256: null,
      provenanceVerified: false,
      sampleId: null,
      observedBuildRef: null,
      contractPremiseObserved: false,
      normalResultConfirmed: false,
      verifiedAt: null,
    },
  };
}

function parseIssueNumber(issueRef: string | null | undefined): number | null {
  if (!issueRef) return null;
  const idx = issueRef.indexOf("#");
  if (idx < 0) return null;
  const n = Number(issueRef.slice(idx + 1));
  return Number.isInteger(n) && n > 0 ? n : null;
}

export function AfIncidentTrackingPanel({
  draft,
  tracking,
  dispatchRecords,
  onChanged,
  onRequestReopenApproval,
}: AfIncidentTrackingPanelProps) {
  const client = useClient();

  const [reproStatus, setReproStatus] = useState<"unreproduced" | "reproduced">(
    tracking?.reproduction.status ?? "unreproduced",
  );
  const [reproCondition, setReproCondition] = useState(tracking?.reproduction.condition ?? "");
  const [baseSha, setBaseSha] = useState(tracking?.reproduction.baseSha ?? "");
  const [baseFailedTest, setBaseFailedTest] = useState(tracking?.reproduction.baseFailedTest ?? "");

  const [fixSha, setFixSha] = useState(tracking?.fixVerification.fixSha ?? "");
  const [sameTestPassed, setSameTestPassed] = useState(
    tracking?.fixVerification.sameTestPassed ?? false,
  );
  const [normalControlPassed, setNormalControlPassed] = useState(
    tracking?.fixVerification.normalControlPassed ?? false,
  );
  const [normalControlNote, setNormalControlNote] = useState(
    tracking?.fixVerification.normalControlNote ?? "",
  );

  const [prUrl, setPrUrl] = useState(tracking?.pullRequest.url ?? "");
  const [prAuthor, setPrAuthor] = useState(tracking?.pullRequest.author ?? "");
  const [creationApproved, setCreationApproved] = useState(
    tracking?.pullRequest.creationApprovedByHuman ?? false,
  );
  const [prMerged, setPrMerged] = useState(tracking?.pullRequest.merged ?? false);
  const [mergeSha, setMergeSha] = useState(tracking?.pullRequest.mergeSha ?? "");

  const [reviewer, setReviewer] = useState(tracking?.independentReview.reviewer ?? "");
  const [reviewVerdict, setReviewVerdict] = useState<"pending" | "approved" | "changes_requested">(
    tracking?.independentReview.verdict ?? "pending",
  );
  const [reviewedSha, setReviewedSha] = useState(tracking?.independentReview.reviewedSha ?? "");

  const [buildVersion, setBuildVersion] = useState(tracking?.rollout.buildVersion ?? "");
  const [buildSha256, setBuildSha256] = useState(tracking?.rollout.buildSha256 ?? "");
  const [provenanceVerified, setProvenanceVerified] = useState(
    tracking?.rollout.provenanceVerified ?? false,
  );
  const [sampleId, setSampleId] = useState(tracking?.rollout.sampleId ?? "");
  const [observedBuildRef, setObservedBuildRef] = useState(
    tracking?.rollout.observedBuildRef ?? "",
  );
  const [premiseObserved, setPremiseObserved] = useState(
    tracking?.rollout.contractPremiseObserved ?? false,
  );
  const [normalConfirmed, setNormalConfirmed] = useState(
    tracking?.rollout.normalResultConfirmed ?? false,
  );

  const [coreTrack, setCoreTrack] = useState<AfIncidentRepoTrack>(
    tracking?.coreTrack ?? emptyRepoTrack(),
  );
  const [deskTrack, setDeskTrack] = useState<AfIncidentRepoTrack>(
    tracking?.deskTrack ?? emptyRepoTrack(),
  );

  const [recurrenceBinaryVersion, setRecurrenceBinaryVersion] = useState("0.2.0");
  const [recurrenceKitVersion, setRecurrenceKitVersion] = useState("0.2.0");
  const [recurrenceDeskVersion, setRecurrenceDeskVersion] = useState("");
  const [recurrenceProvenanceVerified, setRecurrenceProvenanceVerified] = useState(true);
  const [recurrenceBinaryFixed, setRecurrenceBinaryFixed] = useState(true);
  const [recurrenceKitFixed, setRecurrenceKitFixed] = useState(false);
  const [recurrenceDeskFixed, setRecurrenceDeskFixed] = useState<"" | "true" | "false">("");
  const [recurrenceSameViolation, setRecurrenceSameViolation] = useState(true);
  const [lastDecision, setLastDecision] = useState<AfIncidentReopenDecision | null>(
    tracking?.lastReopenDecision ?? null,
  );

  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setReproStatus(tracking?.reproduction.status ?? "unreproduced");
    setReproCondition(tracking?.reproduction.condition ?? "");
    setBaseSha(tracking?.reproduction.baseSha ?? "");
    setBaseFailedTest(tracking?.reproduction.baseFailedTest ?? "");
    setFixSha(tracking?.fixVerification.fixSha ?? "");
    setSameTestPassed(tracking?.fixVerification.sameTestPassed ?? false);
    setNormalControlPassed(tracking?.fixVerification.normalControlPassed ?? false);
    setNormalControlNote(tracking?.fixVerification.normalControlNote ?? "");
    setPrUrl(tracking?.pullRequest.url ?? "");
    setPrAuthor(tracking?.pullRequest.author ?? "");
    setCreationApproved(tracking?.pullRequest.creationApprovedByHuman ?? false);
    setPrMerged(tracking?.pullRequest.merged ?? false);
    setMergeSha(tracking?.pullRequest.mergeSha ?? "");
    setReviewer(tracking?.independentReview.reviewer ?? "");
    setReviewVerdict(tracking?.independentReview.verdict ?? "pending");
    setReviewedSha(tracking?.independentReview.reviewedSha ?? "");
    setBuildVersion(tracking?.rollout.buildVersion ?? "");
    setBuildSha256(tracking?.rollout.buildSha256 ?? "");
    setProvenanceVerified(tracking?.rollout.provenanceVerified ?? false);
    setSampleId(tracking?.rollout.sampleId ?? "");
    setObservedBuildRef(tracking?.rollout.observedBuildRef ?? "");
    setPremiseObserved(tracking?.rollout.contractPremiseObserved ?? false);
    setNormalConfirmed(tracking?.rollout.normalResultConfirmed ?? false);
    setCoreTrack(tracking?.coreTrack ?? emptyRepoTrack());
    setDeskTrack(tracking?.deskTrack ?? emptyRepoTrack());
    setLastDecision(tracking?.lastReopenDecision ?? null);
    setError(null);
    setFeedback(null);
  }, [tracking]);

  const stage = computeIncidentLifecycleStage(draft, tracking, dispatchRecords);
  const canAssign = draft.status === "confirmed";
  const isSelfReview =
    Boolean(prAuthor.trim()) &&
    Boolean(reviewer.trim()) &&
    prAuthor.trim().toLowerCase() === reviewer.trim().toLowerCase();

  async function saveTracking(assignOverride?: boolean) {
    setBusy(true);
    setError(null);
    setFeedback(null);
    try {
      await client.incidents.updateTracking({
        draftId: draft.draft_id,
        assigned: assignOverride ?? tracking?.assigned ?? false,
        assignedBy: (assignOverride ?? tracking?.assigned) ? "human" : null,
        reproduction: {
          status: reproStatus,
          condition: reproCondition.trim(),
          baseSha: baseSha.trim() || null,
          baseFailedTest: baseFailedTest.trim() || null,
        },
        fixVerification: {
          fixSha: fixSha.trim() || null,
          sameTestPassed,
          normalControlPassed,
          normalControlNote: normalControlNote.trim(),
        },
        independentReview: {
          reviewer: reviewer.trim() || null,
          verdict: reviewVerdict,
          reviewedSha: reviewedSha.trim() || null,
        },
        pullRequest: {
          url: prUrl.trim() || null,
          author: prAuthor.trim() || null,
          approvalPolicyRef: "chonamdoo/agentflow-core#153",
          creationApprovedByHuman: creationApproved,
          merged: prMerged,
          mergeSha: mergeSha.trim() || null,
        },
        rollout: {
          buildVersion: buildVersion.trim() || null,
          buildSha256: buildSha256.trim() || null,
          kitVersion: tracking?.rollout.kitVersion ?? null,
          kitSha256: tracking?.rollout.kitSha256 ?? null,
          deskVersion: tracking?.rollout.deskVersion ?? null,
          deskSha256: tracking?.rollout.deskSha256 ?? null,
          provenanceVerified,
          sampleId: sampleId.trim() || null,
          observedBuildRef: observedBuildRef.trim() || null,
          contractPremiseObserved: premiseObserved,
          normalResultConfirmed: normalConfirmed,
          verifiedAt: tracking?.rollout.verifiedAt ?? null,
        },
        ...(draft.owner_repo === "both" ? { coreTrack, deskTrack } : {}),
      });
      setFeedback("수정·배포 추적 기록을 저장했습니다.");
      await onChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  async function evaluateRecurrence() {
    setBusy(true);
    setError(null);
    setFeedback(null);
    try {
      const res = await client.incidents.evaluateReopen({
        draftId: draft.draft_id,
        binaryVersion: recurrenceBinaryVersion.trim() || "0.2.0",
        kitVersion: recurrenceKitVersion.trim() || null,
        deskVersion: recurrenceDeskVersion.trim() || null,
        provenanceVerified: recurrenceProvenanceVerified,
        binaryFixIncluded: recurrenceBinaryFixed,
        kitFixIncluded: recurrenceKitFixed,
        deskFixIncluded: recurrenceDeskFixed === "" ? null : recurrenceDeskFixed === "true",
        sameContractViolation: recurrenceSameViolation,
      });
      setLastDecision(res.evaluation.decision);
      setFeedback(AF_INCIDENT_REOPEN_DECISION_LABELS[res.evaluation.decision]);
      await onChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  const stageIndex = LIFECYCLE_STAGES.indexOf(stage);

  return (
    <div className="flex flex-col gap-4" data-testid="incident-tracking-panel">
      <section className="card p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h3 className="t-title text-fg">B. 수정·배포 추적</h3>
            <p className="mt-1 text-xs text-fg3">
              확인된 결함만 사람이 배정합니다. PR 생성 승인은 Core의 승인 절차를 따르며, Nara는 별도
              PR 생성·병합 도구나 이슈 기반 자동 run 시작을 제공하지 않습니다.
            </p>
          </div>
          <Badge
            tone={stage === "rollout_verified" ? "sealed" : "needs"}
            icon={stage === "rollout_verified" ? "check" : "working"}
            data-testid="incident-lifecycle-stage"
            data-stage={stage}
          >
            {AF_INCIDENT_LIFECYCLE_LABELS[stage]}
          </Badge>
        </div>

        <section
          className="flow mt-4 rounded-lg bg-sunk p-3 shadow-[inset_0_0_0_1px_var(--line)]"
          data-testid="incident-lifecycle-flow"
          aria-label="장애 수명주기 6단계"
        >
          {LIFECYCLE_STAGES.map((step, idx) => {
            const isCurrent = step === stage;
            const isDone = idx < stageIndex;
            const isEnd = step === "rollout_verified";
            return (
              <Fragment key={step}>
                {idx > 0 && (
                  <span className="a" aria-hidden="true">
                    <DsIcon name="chevR" />
                  </span>
                )}
                <span
                  className={`n ${
                    isCurrent
                      ? "bg-s3 font-semibold text-fg shadow-[inset_0_1px_0_var(--hl-2),inset_0_0_0_1.5px_color-mix(in_oklch,var(--ember)_62%,transparent)]"
                      : isDone
                        ? "text-fg2 opacity-90"
                        : "text-fg4"
                  }`}
                  data-t={isEnd ? "end" : undefined}
                  aria-current={isCurrent ? "step" : undefined}
                >
                  {AF_INCIDENT_LIFECYCLE_LABELS[step]}
                </span>
              </Fragment>
            );
          })}
        </section>

        <div className="well mt-3 flex flex-wrap items-center gap-2 p-3 text-xs">
          <span className="text-fg2">
            배정 상태:{" "}
            <strong className="text-fg" data-testid="incident-assigned-status">
              {tracking?.assigned ? `사람 배정 완료 (${tracking.assignedBy ?? "human"})` : "미배정"}
            </strong>
          </span>
          <Button
            size="sm"
            variant="outline"
            disabled={busy || !canAssign}
            data-testid="incident-assign-btn"
            onClick={() => void saveTracking(!tracking?.assigned)}
          >
            {tracking?.assigned ? "배정 해제" : "확인된 결함 배정"}
          </Button>
          {!canAssign && (
            <span className="text-[var(--needs)]" data-testid="incident-assign-blocked">
              미확정 초안({draft.status})은 배정할 수 없습니다.
            </span>
          )}
        </div>

        <div className="mt-4 grid gap-4 md:grid-cols-2">
          <div className="well p-3.5">
            <h4 className="text-xs font-semibold text-fg">1. 재현 증거 (기본: 미재현)</h4>
            <div className="mt-2 flex flex-col gap-2 text-xs">
              <select
                aria-label="재현 상태"
                data-testid="incident-repro-status-select"
                value={reproStatus}
                onChange={(e) => setReproStatus(e.target.value as "unreproduced" | "reproduced")}
                className="h-8 rounded-md border border-input bg-background px-2 text-xs"
              >
                <option value="unreproduced">미재현 (unreproduced)</option>
                <option value="reproduced">재현됨 (reproduced)</option>
              </select>
              <Input
                placeholder="재현 조건"
                data-testid="incident-repro-condition"
                value={reproCondition}
                onChange={(e) => setReproCondition(e.target.value)}
                className="h-8 text-xs"
              />
              <Input
                placeholder="기준 SHA (base SHA)"
                data-testid="incident-base-sha"
                value={baseSha}
                onChange={(e) => setBaseSha(e.target.value)}
                className="h-8 font-mono text-xs"
              />
              <Input
                placeholder="기준 SHA 실패 시험 명령/이름"
                data-testid="incident-base-failed-test"
                value={baseFailedTest}
                onChange={(e) => setBaseFailedTest(e.target.value)}
                className="h-8 text-xs"
              />
            </div>
          </div>

          <div className="well p-3.5">
            <h4 className="text-xs font-semibold text-fg">2. 수정 SHA 검증 · 정상 대조</h4>
            <div className="mt-2 flex flex-col gap-2 text-xs">
              <Input
                placeholder="수정 SHA (fix SHA)"
                data-testid="incident-fix-sha"
                value={fixSha}
                onChange={(e) => setFixSha(e.target.value)}
                className="h-8 font-mono text-xs"
              />
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={sameTestPassed}
                  data-testid="incident-same-test-passed"
                  onChange={(e) => setSameTestPassed(e.target.checked)}
                />
                수정 SHA에서 같은 시험 통과
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={normalControlPassed}
                  data-testid="incident-normal-control-passed"
                  onChange={(e) => setNormalControlPassed(e.target.checked)}
                />
                정상 대조(normal control) 통과
              </label>
              <Input
                placeholder="정상 대조 메모"
                value={normalControlNote}
                onChange={(e) => setNormalControlNote(e.target.value)}
                className="h-8 text-xs"
              />
            </div>
          </div>
        </div>

        <div className="mt-4 grid gap-4 md:grid-cols-2">
          <div className="well p-3.5">
            <h4 className="text-xs font-semibold text-fg">3. 독립 리뷰 · PR 링크 (Core #153)</h4>
            <div className="mt-2 flex flex-col gap-2 text-xs">
              <Input
                placeholder="PR 링크 (https://github.com/owner/repo/pull/N)"
                data-testid="incident-pr-url"
                value={prUrl}
                onChange={(e) => setPrUrl(e.target.value)}
                className="h-8 text-xs"
              />
              <Input
                placeholder="PR 작성 봇/작성자"
                data-testid="incident-pr-author"
                value={prAuthor}
                onChange={(e) => setPrAuthor(e.target.value)}
                className="h-8 text-xs"
              />
              <Input
                placeholder="독립 리뷰어 (작성자와 달라야 함)"
                data-testid="incident-reviewer"
                value={reviewer}
                onChange={(e) => setReviewer(e.target.value)}
                className="h-8 text-xs"
              />
              <div className="flex gap-2">
                <select
                  aria-label="리뷰 판정"
                  data-testid="incident-review-verdict"
                  value={reviewVerdict}
                  onChange={(e) =>
                    setReviewVerdict(e.target.value as "pending" | "approved" | "changes_requested")
                  }
                  className="h-8 flex-1 rounded-md border border-input bg-background px-2 text-xs"
                >
                  <option value="pending">리뷰 대기</option>
                  <option value="approved">독립 리뷰 승인</option>
                  <option value="changes_requested">수정 요청</option>
                </select>
                <Input
                  placeholder="리뷰 SHA"
                  value={reviewedSha}
                  onChange={(e) => setReviewedSha(e.target.value)}
                  className="h-8 w-36 font-mono text-xs"
                />
              </div>
              {isSelfReview && reviewVerdict === "approved" && (
                <p className="text-[var(--failed)]" data-testid="incident-self-review-warning">
                  작성 봇은 자기 PR을 승인·병합할 수 없습니다.
                </p>
              )}
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={creationApproved}
                  onChange={(e) => setCreationApproved(e.target.checked)}
                />
                Core #153 PR 생성 승인 조건 확인
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={prMerged}
                  data-testid="incident-pr-merged"
                  onChange={(e) => setPrMerged(e.target.checked)}
                />
                PR 병합 완료 (링크 기록만 저장 — Nara가 직접 병합하지 않음)
              </label>
              <Input
                placeholder="병합 SHA (merge SHA)"
                data-testid="incident-merge-sha"
                value={mergeSha}
                onChange={(e) => setMergeSha(e.target.value)}
                className="h-8 font-mono text-xs"
              />
            </div>
          </div>

          <div className="well p-3.5">
            <h4 className="text-xs font-semibold text-fg">
              4. 배포 확인 (#180 빌드 증거 + 계약 전제 표본)
            </h4>
            <p className="mt-1 text-[length:var(--t-2xs)] text-muted-foreground">
              병합만 됐거나 표본이 없으면 상태는 반드시 <strong>배포 확인 대기</strong>로 남습니다.
            </p>
            <div className="mt-2 flex flex-col gap-2 text-xs">
              <Input
                placeholder="실제 처리 빌드 버전 (예: 0.3.0)"
                data-testid="incident-rollout-build-version"
                value={buildVersion}
                onChange={(e) => setBuildVersion(e.target.value)}
                className="h-8 text-xs"
              />
              <Input
                placeholder="실제 처리 빌드 SHA-256 (64 hex)"
                data-testid="incident-rollout-build-sha256"
                value={buildSha256}
                onChange={(e) => setBuildSha256(e.target.value)}
                className="h-8 font-mono text-xs"
              />
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={provenanceVerified}
                  data-testid="incident-rollout-provenance-verified"
                  onChange={(e) => setProvenanceVerified(e.target.checked)}
                />
                #180 실제 처리 빌드 출처 검증됨
              </label>
              <Input
                placeholder="관측 표본 ID"
                data-testid="incident-rollout-sample-id"
                value={sampleId}
                onChange={(e) => setSampleId(e.target.value)}
                className="h-8 text-xs"
              />
              <Input
                placeholder="표본 관측 빌드 SHA-256 (위 빌드와 일치해야 함)"
                data-testid="incident-rollout-observed-build-ref"
                value={observedBuildRef}
                onChange={(e) => setObservedBuildRef(e.target.value)}
                className="h-8 font-mono text-xs"
              />
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={premiseObserved}
                  data-testid="incident-rollout-premise-observed"
                  onChange={(e) => setPremiseObserved(e.target.checked)}
                />
                해당 빌드에서 계약 전제 관측됨
              </label>
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={normalConfirmed}
                  data-testid="incident-rollout-normal-confirmed"
                  onChange={(e) => setNormalConfirmed(e.target.checked)}
                />
                정상 결과 확인됨
              </label>
            </div>
          </div>
        </div>

        {draft.owner_repo === "both" && (
          <div
            data-testid="incident-both-tracks"
            className="mt-4 grid gap-4 rounded-md border border-border/70 bg-muted/20 p-3 md:grid-cols-2"
          >
            {(
              [
                {
                  key: "core",
                  label: "Core",
                  issuePlaceholder: "Core 이슈 (chonamdoo/agentflow-core#N)",
                  track: coreTrack,
                  setTrack: setCoreTrack,
                  isDesk: false,
                },
                {
                  key: "desk",
                  label: "Nara",
                  issuePlaceholder: "Nara 이슈 (chonamdoo/agentflow-desk#N)",
                  track: deskTrack,
                  setTrack: setDeskTrack,
                  isDesk: true,
                },
              ] as const
            ).map(({ key, label, issuePlaceholder, track, setTrack, isDesk }) => (
              <div
                key={key}
                className="flex flex-col gap-2 text-xs"
                data-testid={`incident-track-${key}`}
              >
                <div className="font-semibold">
                  {label} 책임별 추적 (
                  {hasValidRolloutEvidence(track.rollout) ? "배포 확인 완료" : "배포 확인 대기"})
                </div>
                <Input
                  placeholder={issuePlaceholder}
                  data-testid={`incident-track-${key}-issue`}
                  value={track.issueRef ?? ""}
                  onChange={(e) =>
                    setTrack((prev) => ({ ...prev, issueRef: e.target.value || null }))
                  }
                  className="h-8 text-xs"
                />
                <Input
                  placeholder={`${label} 수정 PR URL`}
                  data-testid={`incident-track-${key}-pr-url`}
                  value={track.pullRequest.url ?? ""}
                  onChange={(e) =>
                    setTrack((prev) => ({
                      ...prev,
                      pullRequest: { ...prev.pullRequest, url: e.target.value || null },
                    }))
                  }
                  className="h-8 text-xs"
                />
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    data-testid={`incident-track-${key}-pr-merged`}
                    checked={track.pullRequest.merged}
                    onChange={(e) =>
                      setTrack((prev) => ({
                        ...prev,
                        pullRequest: { ...prev.pullRequest, merged: e.target.checked },
                      }))
                    }
                  />
                  {label} PR 병합 완료
                </label>
                <Input
                  placeholder={`${label} 병합 SHA`}
                  data-testid={`incident-track-${key}-merge-sha`}
                  value={track.pullRequest.mergeSha ?? ""}
                  onChange={(e) =>
                    setTrack((prev) => ({
                      ...prev,
                      pullRequest: { ...prev.pullRequest, mergeSha: e.target.value || null },
                    }))
                  }
                  className="h-8 font-mono text-xs"
                />
                <Input
                  placeholder={`${label} 배포 빌드 버전`}
                  data-testid={`incident-track-${key}-build-version`}
                  value={(isDesk ? track.rollout.deskVersion : track.rollout.buildVersion) ?? ""}
                  onChange={(e) =>
                    setTrack((prev) => ({
                      ...prev,
                      rollout: isDesk
                        ? { ...prev.rollout, deskVersion: e.target.value || null }
                        : { ...prev.rollout, buildVersion: e.target.value || null },
                    }))
                  }
                  className="h-8 text-xs"
                />
                <Input
                  placeholder={`${label} 배포 빌드 SHA-256 (64 hex)`}
                  data-testid={`incident-track-${key}-build-sha256`}
                  value={(isDesk ? track.rollout.deskSha256 : track.rollout.buildSha256) ?? ""}
                  onChange={(e) =>
                    setTrack((prev) => ({
                      ...prev,
                      rollout: isDesk
                        ? { ...prev.rollout, deskSha256: e.target.value || null }
                        : { ...prev.rollout, buildSha256: e.target.value || null },
                    }))
                  }
                  className="h-8 font-mono text-xs"
                />
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    data-testid={`incident-track-${key}-provenance-verified`}
                    checked={track.rollout.provenanceVerified}
                    onChange={(e) =>
                      setTrack((prev) => ({
                        ...prev,
                        rollout: { ...prev.rollout, provenanceVerified: e.target.checked },
                      }))
                    }
                  />
                  {label} #180 빌드 출처 검증됨
                </label>
                <Input
                  placeholder={`${label} 관측 표본 ID`}
                  data-testid={`incident-track-${key}-sample-id`}
                  value={track.rollout.sampleId ?? ""}
                  onChange={(e) =>
                    setTrack((prev) => ({
                      ...prev,
                      rollout: { ...prev.rollout, sampleId: e.target.value || null },
                    }))
                  }
                  className="h-8 text-xs"
                />
                <Input
                  placeholder={`${label} 표본 관측 빌드 SHA-256`}
                  data-testid={`incident-track-${key}-observed-build-ref`}
                  value={track.rollout.observedBuildRef ?? ""}
                  onChange={(e) =>
                    setTrack((prev) => ({
                      ...prev,
                      rollout: { ...prev.rollout, observedBuildRef: e.target.value || null },
                    }))
                  }
                  className="h-8 font-mono text-xs"
                />
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    data-testid={`incident-track-${key}-premise-observed`}
                    checked={track.rollout.contractPremiseObserved}
                    onChange={(e) =>
                      setTrack((prev) => ({
                        ...prev,
                        rollout: { ...prev.rollout, contractPremiseObserved: e.target.checked },
                      }))
                    }
                  />
                  {label} 계약 전제 관측됨
                </label>
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    data-testid={`incident-track-${key}-normal-confirmed`}
                    checked={track.rollout.normalResultConfirmed}
                    onChange={(e) =>
                      setTrack((prev) => ({
                        ...prev,
                        rollout: { ...prev.rollout, normalResultConfirmed: e.target.checked },
                      }))
                    }
                  />
                  {label} 정상 결과 확인됨
                </label>
              </div>
            ))}
          </div>
        )}

        <div className="mt-4 flex items-center gap-2">
          <Button
            size="sm"
            disabled={busy || (isSelfReview && reviewVerdict === "approved")}
            data-testid="incident-save-tracking-btn"
            className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
            onClick={() => void saveTracking()}
          >
            추적 정보 저장
          </Button>
        </div>
      </section>

      <section className="card p-5" data-testid="incident-recurrence-section">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h4 className="caps text-3xs font-bold text-fg4">
            구 kit 늦은 보고 집계 · 수정 포함 빌드 재발 판정 (#180 evaluate-reopen)
          </h4>
          <Chip
            data-testid="incident-late-old-kit-count"
            className="font-mono text-3xs tabular-nums"
          >
            구 kit 늦은 보고 집계: {tracking?.lateOldKitReports ?? 0}건
          </Chip>
        </div>

        <div className="mt-3 grid gap-2 text-xs md:grid-cols-2">
          <Input
            placeholder="보고된 바이너리 버전"
            data-testid="incident-recurrence-binary-version"
            value={recurrenceBinaryVersion}
            onChange={(e) => setRecurrenceBinaryVersion(e.target.value)}
            className="h-8 text-xs"
          />
          <Input
            placeholder="보고된 kit 버전"
            data-testid="incident-recurrence-kit-version"
            value={recurrenceKitVersion}
            onChange={(e) => setRecurrenceKitVersion(e.target.value)}
            className="h-8 text-xs"
          />
          <Input
            placeholder="보고된 Nara 버전 (선택)"
            data-testid="incident-recurrence-desk-version"
            value={recurrenceDeskVersion}
            onChange={(e) => setRecurrenceDeskVersion(e.target.value)}
            className="h-8 text-xs"
          />
          <select
            aria-label="Nara 수정 포함 여부"
            data-testid="incident-recurrence-desk-fixed"
            value={recurrenceDeskFixed}
            onChange={(e) => setRecurrenceDeskFixed(e.target.value as "" | "true" | "false")}
            className="h-8 rounded-md border border-input bg-background px-2 text-xs"
          >
            <option value="">Nara 수정 포함 여부: 미확인 (null)</option>
            <option value="true">Nara 수정 포함 (true)</option>
            <option value="false">Nara 수정 미포함 (false)</option>
          </select>
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={recurrenceProvenanceVerified}
              onChange={(e) => setRecurrenceProvenanceVerified(e.target.checked)}
            />
            빌드 출처 검증됨
          </label>
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={recurrenceBinaryFixed}
              onChange={(e) => setRecurrenceBinaryFixed(e.target.checked)}
            />
            바이너리에 수정 포함
          </label>
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={recurrenceKitFixed}
              data-testid="incident-recurrence-kit-fixed"
              onChange={(e) => setRecurrenceKitFixed(e.target.checked)}
            />
            kit에 수정 포함
          </label>
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={recurrenceSameViolation}
              onChange={(e) => setRecurrenceSameViolation(e.target.checked)}
            />
            동일 계약 위반
          </label>
        </div>

        <div className="mt-3 flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant="outline"
            disabled={busy}
            data-testid="incident-evaluate-reopen-btn"
            onClick={() => void evaluateRecurrence()}
          >
            재발/구 kit 판정
          </Button>
          {lastDecision && (
            <span
              data-testid="incident-reopen-decision-badge"
              data-decision={lastDecision}
              className="rounded border border-border bg-muted/60 px-2.5 py-1 text-xs font-medium"
            >
              {AF_INCIDENT_REOPEN_DECISION_LABELS[lastDecision]}
            </span>
          )}
          {lastDecision === "reopen_with_approval" && (
            <Button
              size="sm"
              data-testid="incident-goto-reopen-approval-btn"
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              onClick={() => onRequestReopenApproval(parseIssueNumber(draft.linked_issue))}
            >
              공용 발송 승인 절차로 같은 이슈 재오픈
            </Button>
          )}
        </div>
      </section>

      {feedback && (
        <div
          data-testid="incident-tracking-feedback"
          className="rounded-lg border border-[color-mix(in_oklch,var(--done,var(--status-done))_40%,transparent)] bg-[color-mix(in_oklch,var(--done,var(--status-done))_12%,transparent)] px-3 py-2 text-xs text-[var(--done,var(--status-done))]"
        >
          {feedback}
        </div>
      )}
      {error && (
        <div
          data-testid="incident-tracking-error"
          className="rounded-lg border border-[color-mix(in_oklch,var(--failed,var(--status-failed))_40%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_12%,transparent)] px-3 py-2 text-xs text-[var(--failed,var(--status-failed))]"
        >
          {error}
        </div>
      )}
    </div>
  );
}
