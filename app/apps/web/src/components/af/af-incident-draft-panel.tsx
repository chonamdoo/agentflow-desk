import {
  type AfIncidentApprovalRecord,
  type AfIncidentDispatchRecord,
  type AfIncidentDraft,
  type AfIncidentOwnerRepo,
  type AfIncidentPublishAction,
  type AfIncidentPublishConfig,
  type AfIncidentPublishOutcome,
  defaultTargetRepoForOwner,
  deriveDraftExpectationSummary,
  deriveDraftUnknowns,
  isApprovalValidForDraft,
  issueUrlFromRef,
  issueUrlFromRepoNumber,
} from "@codeden/contracts";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Badge,
  Chip,
  DsIcon,
  type DsIconName,
  type DsStatusTone,
} from "@/components/ui/design-system";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";

interface AfIncidentDraftPanelProps {
  draft: AfIncidentDraft;
  allShareableDrafts: readonly AfIncidentDraft[];
  publishSupported: boolean;
  publishConfig: AfIncidentPublishConfig;
  dispatchRecords: readonly AfIncidentDispatchRecord[];
  approval: AfIncidentApprovalRecord | null;
  requestedAction?: { action: AfIncidentPublishAction; issueNumber: number | null } | null;
  onChanged: () => Promise<void>;
}

function parseIssueNumber(issueRef: string | null | undefined): number | null {
  if (!issueRef) return null;
  const idx = issueRef.indexOf("#");
  if (idx < 0) return null;
  const num = Number(issueRef.slice(idx + 1));
  return Number.isInteger(num) && num > 0 ? num : null;
}

const DISPATCH_FAILURE_DISPLAY: Readonly<
  Record<string, { label: string; tone: DsStatusTone; icon: DsIconName }>
> = {
  permission_denied: { label: "권한 거부", tone: "failed", icon: "blocked" },
  offline: { label: "오프라인", tone: "idle", icon: "idle" },
  rate_limited: { label: "요청 제한", tone: "refusal", icon: "backoff" },
  queue_saturated: { label: "대기열 포화", tone: "refusal", icon: "layers" },
  response_lost: { label: "응답 유실", tone: "needs", icon: "warn" },
  other: { label: "전송 실패", tone: "failed", icon: "blocked" },
};

function dispatchStateDisplay(state: AfIncidentDispatchRecord["state"]): {
  label: string;
  tone: DsStatusTone;
  icon: DsIconName;
  code: string;
} {
  if (state === "pending_confirmation") {
    return {
      label: "확인 대기",
      tone: "refusal",
      icon: "aborting",
      code: "pending_confirmation",
    };
  }
  if (state === "confirmed") {
    return {
      label: "등록 완료",
      tone: "done",
      icon: "check",
      code: "confirmed",
    };
  }
  const kind = state.failed;
  const spec = DISPATCH_FAILURE_DISPLAY[kind] ?? {
    label: "전송 실패",
    tone: "failed" as const,
    icon: "blocked" as const,
  };
  return {
    ...spec,
    code: kind,
  };
}

function parseAllowlistedFields(body: string): Record<string, unknown> | null {
  try {
    const parsed = JSON.parse(body) as unknown;
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

export function AfIncidentDraftPanel({
  draft,
  allShareableDrafts,
  publishSupported,
  publishConfig,
  dispatchRecords,
  approval,
  requestedAction,
  onChanged,
}: AfIncidentDraftPanelProps) {
  const client = useClient();
  const [ownerRepo, setOwnerRepo] = useState<AfIncidentOwnerRepo>(draft.owner_repo);
  const [targetRepo, setTargetRepo] = useState(defaultTargetRepoForOwner(draft.owner_repo));
  const [writerId, setWriterId] = useState("desk-local-writer");
  const [issueRef, setIssueRef] = useState(draft.linked_issue ?? "");
  const [mergeSourceId, setMergeSourceId] = useState("");
  const [selectedOccurrences, setSelectedOccurrences] = useState<string[]>([]);
  const [action, setAction] = useState<AfIncidentPublishAction>("create");
  const [issueNumberInput, setIssueNumberInput] = useState(
    String(parseIssueNumber(draft.linked_issue) ?? ""),
  );
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [lastOutcome, setLastOutcome] = useState<AfIncidentPublishOutcome | null>(null);

  useEffect(() => {
    setOwnerRepo(draft.owner_repo);
    setTargetRepo(defaultTargetRepoForOwner(draft.owner_repo));
    setIssueRef(draft.linked_issue ?? "");
    setSelectedOccurrences([]);
    setIssueNumberInput(String(parseIssueNumber(draft.linked_issue) ?? ""));
    setLastOutcome(null);
    setError(null);
    setFeedback(null);
  }, [draft.owner_repo, draft.linked_issue]);

  useEffect(() => {
    if (!requestedAction) return;
    setAction(requestedAction.action);
    if (requestedAction.issueNumber) {
      setIssueNumberInput(String(requestedAction.issueNumber));
    }
  }, [requestedAction]);

  const parsedIssueNumber = issueNumberInput.trim() ? Number(issueNumberInput.trim()) : null;
  const validIssueNumber =
    parsedIssueNumber !== null && Number.isInteger(parsedIssueNumber) && parsedIssueNumber > 0
      ? parsedIssueNumber
      : null;
  const effectiveIssueNumber = action === "create" ? null : validIssueNumber;

  const isPrivate = draft.visibility !== "shareable" || draft.draft_id.startsWith("priv-");
  const isUnclassified = !draft.fingerprint;
  const publishBlocked = isPrivate || isUnclassified;
  const targetConfig = publishConfig.targets[targetRepo];
  const externalEnabledForTarget = Boolean(publishConfig.enabled && targetConfig?.enabled);
  const approvalValid = isApprovalValidForDraft(
    approval,
    draft,
    targetRepo,
    action,
    effectiveIssueNumber,
  );
  const needsReapproval = Boolean(approval && !approval.used && !approvalValid);

  const expectation = deriveDraftExpectationSummary(draft);
  const unknowns = deriveDraftUnknowns(draft);
  const sharedFields = parseAllowlistedFields(draft.body);
  const draftDispatches = dispatchRecords.filter((r) => r.draft_id === draft.draft_id);
  const linkedIssueUrl = issueUrlFromRef(draft.linked_issue);
  const mergeCandidates = allShareableDrafts.filter((d) => d.draft_id !== draft.draft_id);

  async function runAction(task: () => Promise<void>) {
    setBusy(true);
    setError(null);
    setFeedback(null);
    try {
      await task();
      await onChanged();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-4" data-testid="incident-draft-panel">
      <section className="card p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h3 className="t-title text-fg">A. 공유 초안 확인</h3>
            <p className="mt-1 font-mono text-2xs text-fg4">
              초안 ID:{" "}
              <code className="font-mono text-fg3" data-testid="incident-selected-id">
                {draft.draft_id}
              </code>{" "}
              · 상태: <span>{draft.status}</span> · 가시성: <span>{draft.visibility}</span>
            </p>
          </div>
          {externalEnabledForTarget ? (
            <Badge tone="done" icon="check" data-testid="incident-external-status-badge">
              외부 전송 켜짐
            </Badge>
          ) : (
            <Chip data-testid="incident-external-status-badge" className="px-2.5 py-0.5 text-3xs">
              외부 전송 꺼짐 (기본값)
            </Chip>
          )}
        </div>

        {isPrivate && (
          <div
            data-testid="incident-private-block-banner"
            className="mt-3 rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_12%,transparent)] px-3 py-2 text-xs text-[var(--failed)]"
          >
            민감 신고 — 외부 전송 차단: 민감한 신고는 로컬 비공개 저장소에만 보관되며 승인·외부
            발송할 수 없습니다.
          </div>
        )}

        {!isPrivate && isUnclassified && (
          <div
            data-testid="incident-unclassified-block-banner"
            className="mt-3 rounded-lg border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-3 py-2 text-xs text-[var(--needs)]"
          >
            미분류 초안 — 외부 전송 차단: 계약 지문(fingerprint)이 없는 초안은 승인·외부 발송할 수
            없습니다.
          </div>
        )}

        <div className="mt-4 grid gap-3.5 md:grid-cols-2">
          <div className="well p-3.5">
            <div className="caps text-3xs font-bold text-fg4">기대 결과</div>
            <p className="mt-2 text-2xs text-fg2" data-testid="incident-expected-result">
              {expectation.expected}
            </p>
          </div>
          <div className="well p-3.5">
            <div className="caps text-3xs font-bold text-fg4">실제 결과</div>
            <p className="mt-2 text-2xs text-fg2" data-testid="incident-actual-result">
              {expectation.actual}
            </p>
          </div>
        </div>

        <div className="mt-4">
          <div className="caps mb-2 text-3xs font-bold text-fg4">미확인 항목</div>
          <div className="well p-3.5">
            {unknowns.length === 0 ? (
              <p className="text-2xs text-fg3" data-testid="incident-unknowns-empty">
                미확인 항목 없음
              </p>
            ) : (
              <ul className="space-y-1.5 text-2xs text-fg2" data-testid="incident-unknowns-list">
                {unknowns.map((item) => (
                  <li key={item} className="flex items-start gap-2">
                    <DsIcon name="warn" size={14} className="mt-0.5 shrink-0 text-fg4" />
                    <span>{item}</span>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </div>

        <div className="mt-4">
          <div className="caps mb-2 text-3xs font-bold text-fg4">공유 필드 (허용 목록)</div>
          {sharedFields && (
            <div className="mb-2.5 flex flex-wrap gap-1.5" data-testid="incident-shared-fields">
              {Object.keys(sharedFields).map((field) => (
                <Chip key={field} className="px-2 py-0.5 font-mono text-3xs">
                  {field}
                </Chip>
              ))}
            </div>
          )}
          <pre
            data-testid="incident-body-preview"
            className="term max-h-48 overflow-auto whitespace-pre-wrap"
          >
            {draft.body}
          </pre>
        </div>
      </section>

      <section className="card p-5">
        <h4 className="caps text-3xs font-bold text-fg4">
          저장소 배정 · 기존 이슈 연결 · 신고 분리/병합
        </h4>

        <div className="mt-3 grid gap-3 md:grid-cols-2">
          <div className="flex min-w-0 flex-col gap-2">
            <label className="text-xs font-medium" htmlFor="incident-owner-repo">
              책임 저장소 (owner_repo)
            </label>
            <div className="flex flex-col gap-2 sm:flex-row">
              <select
                id="incident-owner-repo"
                data-testid="incident-owner-repo-select"
                value={ownerRepo}
                onChange={(e) => setOwnerRepo(e.target.value as AfIncidentOwnerRepo)}
                className="h-9 w-full min-w-0 rounded-md border border-input bg-background px-2 text-xs sm:flex-1"
              >
                <option value="core">core (agentflow-core)</option>
                <option value="desk">desk (agentflow-desk)</option>
                <option value="both">both (Core + Nara 양쪽)</option>
              </select>
              <Button
                size="sm"
                variant="outline"
                disabled={busy}
                data-testid="incident-reassign-btn"
                className="w-full shrink-0 sm:w-auto"
                onClick={() =>
                  runAction(async () => {
                    await client.incidents.reassign({ draftId: draft.draft_id, ownerRepo });
                    setFeedback("책임 저장소를 변경했습니다 (재승인 필요).");
                  })
                }
              >
                저장소 변경
              </Button>
            </div>
          </div>

          <div className="flex flex-col gap-2">
            <label className="text-xs font-medium" htmlFor="incident-issue-ref">
              기존 이슈 연결 (owner/repo#number)
            </label>
            <div className="flex gap-2">
              <Input
                id="incident-issue-ref"
                data-testid="incident-link-input"
                placeholder="chonamdoo/agentflow-desk#78"
                value={issueRef}
                onChange={(e) => setIssueRef(e.target.value)}
                className="h-9 text-xs"
              />
              <Button
                size="sm"
                variant="outline"
                disabled={busy || !issueRef.trim()}
                data-testid="incident-link-btn"
                onClick={() =>
                  runAction(async () => {
                    await client.incidents.link({
                      draftId: draft.draft_id,
                      issueRef: issueRef.trim(),
                    });
                    setFeedback(`기존 이슈 ${issueRef.trim()}에 연결했습니다.`);
                  })
                }
              >
                이슈 연결
              </Button>
            </div>
            {linkedIssueUrl && (
              <a
                href={linkedIssueUrl}
                target="_blank"
                rel="noreferrer"
                data-testid="incident-linked-issue-url"
                className="text-xs text-primary underline"
              >
                연결된 이슈 열기: {draft.linked_issue}
              </a>
            )}
          </div>
        </div>

        <div className="mt-4 border-t border-line pt-4">
          <div className="caps mb-2 text-3xs font-bold text-fg4">
            잘못 묶인 신고 나누기 (발생 ID {draft.occurrences.length}건)
          </div>
          <div className="lst">
            {draft.occurrences.map((occ) => {
              const checked = selectedOccurrences.includes(occ.occurrence_id);
              return (
                <label
                  key={occ.occurrence_id}
                  style={{ gridTemplateColumns: "18px minmax(0, 1fr)" }}
                  className="lrow cursor-pointer text-xs"
                >
                  <input
                    type="checkbox"
                    checked={checked}
                    data-testid={`incident-occ-checkbox-${occ.occurrence_id}`}
                    onChange={(e) => {
                      setSelectedOccurrences((prev) =>
                        e.target.checked
                          ? [...prev, occ.occurrence_id]
                          : prev.filter((id) => id !== occ.occurrence_id),
                      );
                    }}
                  />
                  <span className="flex flex-wrap items-center gap-2">
                    <span className="font-mono text-2xs text-fg">{occ.occurrence_id}</span>
                    <span className="text-3xs text-fg4">
                      ({occ.observed_repo} · v{occ.version} · {occ.source})
                    </span>
                  </span>
                </label>
              );
            })}
          </div>
          <div className="mt-2 flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              variant="outline"
              disabled={
                busy ||
                selectedOccurrences.length === 0 ||
                selectedOccurrences.length >= draft.occurrences.length
              }
              data-testid="incident-split-btn"
              onClick={() =>
                runAction(async () => {
                  const res = await client.incidents.split({
                    draftId: draft.draft_id,
                    occurrences: selectedOccurrences,
                  });
                  setSelectedOccurrences([]);
                  setFeedback(`새 초안 ${res.split.draft_id}(으)로 분리했습니다 (재승인 필요).`);
                })
              }
            >
              선택한 신고 분리
            </Button>

            {mergeCandidates.length > 0 && (
              <>
                <select
                  aria-label="합칠 초안 선택"
                  data-testid="incident-merge-select"
                  value={mergeSourceId}
                  onChange={(e) => setMergeSourceId(e.target.value)}
                  className="h-8 rounded-md border border-input bg-background px-2 text-xs"
                >
                  <option value="">합칠 원본 초안 선택…</option>
                  {mergeCandidates.map((cand) => (
                    <option key={cand.draft_id} value={cand.draft_id}>
                      {cand.draft_id} ({cand.contract_id} / {cand.reason_code})
                    </option>
                  ))}
                </select>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy || !mergeSourceId}
                  data-testid="incident-merge-btn"
                  onClick={() =>
                    runAction(async () => {
                      await client.incidents.merge({
                        targetId: draft.draft_id,
                        sourceId: mergeSourceId,
                      });
                      setMergeSourceId("");
                      setFeedback("초안을 합쳤습니다 (재승인 필요).");
                    })
                  }
                >
                  이 초안으로 합치기
                </Button>
              </>
            )}
          </div>
        </div>
      </section>

      <section className="card p-5" data-testid="incident-publish-section">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h4 className="caps text-3xs font-bold text-fg4">
            공용 발송 (#180 승인 · 발송 · 재시도)
          </h4>
          {!publishSupported && (
            <Badge
              tone="needs"
              icon="warn"
              data-testid="incident-local-only-badge"
              className="max-w-full whitespace-normal rounded-lg"
            >
              외부 발행을 지원하지 않는 서버입니다. 로컬 초안은 계속 관리할 수 있습니다.
            </Badge>
          )}
        </div>

        <div className="mt-3 grid gap-3 md:grid-cols-3">
          <div className="flex flex-col gap-1">
            <label className="text-xs font-medium" htmlFor="incident-target-repo">
              대상 저장소
            </label>
            <Input
              id="incident-target-repo"
              data-testid="incident-target-repo-input"
              disabled={!publishSupported}
              value={targetRepo}
              onChange={(e) => setTargetRepo(e.target.value)}
              className="h-9 text-xs"
            />
          </div>
          <div className="flex flex-col gap-1">
            <label className="text-xs font-medium" htmlFor="incident-publish-action">
              발송 동작
            </label>
            <select
              id="incident-publish-action"
              data-testid="incident-publish-action-select"
              disabled={!publishSupported}
              value={action}
              onChange={(e) => setAction(e.target.value as AfIncidentPublishAction)}
              className="h-9 rounded-md border border-input bg-background px-2 text-xs"
            >
              <option value="create">새 이슈 등록 (create)</option>
              <option value="update">기존 이슈 댓글 갱신 (update)</option>
              <option value="reopen">수정 포함 빌드 재발 재오픈 (reopen)</option>
            </select>
          </div>
          <div className="flex flex-col gap-1">
            <label className="text-xs font-medium" htmlFor="incident-issue-number">
              기존 이슈 번호 (update/reopen 필수)
            </label>
            <Input
              id="incident-issue-number"
              data-testid="incident-issue-number-input"
              placeholder="예: 78"
              disabled={!publishSupported || action === "create"}
              value={issueNumberInput}
              onChange={(e) => setIssueNumberInput(e.target.value)}
              className="h-9 text-xs"
            />
          </div>
        </div>

        <div className="mt-3 flex flex-wrap items-center gap-2 rounded-md border border-border/70 bg-background/50 p-2.5 text-xs">
          <span className="font-medium">외부 전송 설정:</span>
          <Input
            aria-label="단일 작성자 ID"
            data-testid="incident-writer-id-input"
            disabled={!publishSupported}
            value={writerId}
            onChange={(e) => setWriterId(e.target.value)}
            className="h-7 w-44 text-xs"
          />
          <Button
            size="sm"
            variant="outline"
            disabled={busy || !publishSupported}
            data-testid="incident-toggle-publish-btn"
            onClick={() =>
              runAction(async () => {
                await client.incidents.configurePublish({
                  targetRepo,
                  writerId: writerId.trim() || "desk-local-writer",
                  enable: !externalEnabledForTarget,
                });
                setFeedback(
                  externalEnabledForTarget
                    ? `${targetRepo} 외부 전송을 껐습니다.`
                    : `${targetRepo} 외부 전송을 켰습니다.`,
                );
              })
            }
          >
            {externalEnabledForTarget ? "외부 전송 끄기" : "외부 전송 켜기"}
          </Button>
        </div>

        <div className="mt-3 flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant="outline"
            disabled={
              busy ||
              !publishSupported ||
              publishBlocked ||
              ((action === "update" || action === "reopen") && !validIssueNumber)
            }
            data-testid="incident-approve-btn"
            onClick={() =>
              runAction(async () => {
                const rec = await client.incidents.approve({
                  draftId: draft.draft_id,
                  targetRepo,
                  action,
                  issueNumber: effectiveIssueNumber,
                });
                setFeedback(
                  `승인 완료 (${rec.approval_id}). 대상/내용 변경 시 재승인이 필요합니다.`,
                );
              })
            }
          >
            공유 내용 승인
          </Button>

          <Button
            size="sm"
            disabled={busy || !publishSupported || publishBlocked || !approvalValid || !approval}
            data-testid="incident-publish-btn"
            className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
            onClick={() => {
              if (!approval) return;
              void runAction(async () => {
                const out = await client.incidents.publish({
                  draftId: draft.draft_id,
                  targetRepo,
                  action,
                  approvalId: approval.approval_id,
                  issueNumber: effectiveIssueNumber,
                });
                setLastOutcome(out);
                setFeedback(`공용 발송 결과: ${out.outcome}`);
              });
            }}
          >
            공용 발송기 실행
          </Button>

          {approvalValid && approval && (
            <Badge tone="done" icon="check" data-testid="incident-approval-valid-badge">
              승인 유효: {approval.approval_id}
            </Badge>
          )}

          {needsReapproval && (
            <Badge tone="needs" icon="warn" data-testid="incident-reapproval-required-badge">
              재승인 필요: 대상 저장소·동작·이슈 또는 공유 내용이 변경되었습니다.
            </Badge>
          )}
        </div>

        {lastOutcome && (
          <div data-testid="incident-last-outcome" className="well mt-3 px-3 py-2 text-xs text-fg2">
            최근 발송 결과: <strong className="text-fg">{lastOutcome.outcome}</strong> · 외부 요청
            수: {lastOutcome.external_requests_sent}
            {lastOutcome.issue_number && (
              <>
                {" · "}
                <a
                  href={
                    issueUrlFromRepoNumber(lastOutcome.target_repo, lastOutcome.issue_number) ?? "#"
                  }
                  target="_blank"
                  rel="noreferrer"
                  className="text-[var(--ember)] underline"
                >
                  {lastOutcome.target_repo}#{lastOutcome.issue_number}
                </a>
              </>
            )}
          </div>
        )}

        <div className="mt-5">
          <div className="caps mb-2 text-3xs font-bold text-fg4">공용 발송 원장 상태</div>
          {draftDispatches.length === 0 ? (
            <p className="text-xs text-fg3">아직 발송 기록이 없습니다.</p>
          ) : (
            <div className="card overflow-x-auto" data-testid="incident-dispatch-list">
              <table className="dt">
                <thead>
                  <tr>
                    <th>상태</th>
                    <th>request_marker</th>
                    <th>발생 ID</th>
                    <th className="text-right">동작</th>
                  </tr>
                </thead>
                <tbody>
                  {draftDispatches.map((rec) => {
                    const badge = dispatchStateDisplay(rec.state);
                    const url = issueUrlFromRepoNumber(rec.target_repo, rec.issue_number);
                    const recIssueNumber =
                      rec.action === "create" ? null : (rec.issue_number ?? null);
                    const canRetry = Boolean(
                      publishSupported &&
                        rec.state !== "confirmed" &&
                        approval &&
                        isApprovalValidForDraft(
                          approval,
                          draft,
                          rec.target_repo,
                          rec.action,
                          recIssueNumber,
                        ),
                    );
                    return (
                      <tr
                        key={rec.request_marker}
                        data-testid={`incident-dispatch-row-${badge.code}`}
                      >
                        <td>
                          <Badge tone={badge.tone} icon={badge.icon}>
                            {badge.label}
                          </Badge>
                        </td>
                        <td>
                          <span className="font-mono text-3xs text-fg">{rec.request_marker}</span>
                        </td>
                        <td>
                          <span className="font-mono text-3xs text-fg3">
                            {rec.occurrence_ids.join(", ") || "-"}
                          </span>
                        </td>
                        <td className="text-right">
                          <div className="inline-flex items-center justify-end gap-2">
                            {url && rec.issue_number && (
                              <a
                                href={url}
                                target="_blank"
                                rel="noreferrer"
                                data-testid="incident-confirmed-issue-link"
                                className="font-mono text-3xs font-medium text-[var(--ember)] underline"
                              >
                                {rec.target_repo}#{rec.issue_number}
                              </a>
                            )}
                            {canRetry && approval && (
                              <Button
                                size="sm"
                                variant="outline"
                                disabled={busy || publishBlocked}
                                data-testid="incident-retry-dispatch-btn"
                                onClick={() =>
                                  runAction(async () => {
                                    const out = await client.incidents.publish({
                                      draftId: draft.draft_id,
                                      targetRepo: rec.target_repo,
                                      action: rec.action,
                                      approvalId: approval.approval_id,
                                      issueNumber: recIssueNumber,
                                    });
                                    setLastOutcome(out);
                                    setFeedback(
                                      `같은 발생 ID로 공용 발송기 재시도 완료: ${out.outcome} (새 이슈 직접 생성 안 함)`,
                                    );
                                  })
                                }
                              >
                                같은 발생 ID로 재시도
                              </Button>
                            )}
                          </div>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
      </section>

      {feedback && (
        <div
          data-testid="incident-draft-feedback"
          className="rounded-lg border border-[color-mix(in_oklch,var(--done,var(--status-done))_40%,transparent)] bg-[color-mix(in_oklch,var(--done,var(--status-done))_12%,transparent)] px-3 py-2 text-xs text-[var(--done,var(--status-done))]"
        >
          {feedback}
        </div>
      )}
      {error && (
        <div
          data-testid="incident-draft-error"
          className="rounded-lg border border-[color-mix(in_oklch,var(--failed,var(--status-failed))_40%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_12%,transparent)] px-3 py-2 text-xs text-[var(--failed,var(--status-failed))]"
        >
          {error}
        </div>
      )}
    </div>
  );
}
