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

function dispatchStateDisplay(state: AfIncidentDispatchRecord["state"]): {
  label: string;
  tone: string;
  code: string;
} {
  if (state === "pending_confirmation") {
    return {
      label: "확인 대기",
      tone: "border-amber-500/40 bg-amber-500/10 text-amber-700 dark:text-amber-300",
      code: "pending_confirmation",
    };
  }
  if (state === "confirmed") {
    return {
      label: "등록 완료",
      tone: "border-emerald-500/40 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300",
      code: "confirmed",
    };
  }
  const kind = state.failed;
  const labels: Record<string, string> = {
    permission_denied: "권한 거부",
    offline: "오프라인",
    rate_limited: "요청 제한",
    queue_saturated: "대기열 포화",
    response_lost: "응답 유실",
    other: "전송 실패",
  };
  return {
    label: labels[kind] ?? "전송 실패",
    tone: "border-red-500/40 bg-red-500/10 text-red-700 dark:text-red-300",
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
      <section className="rounded-lg border border-border bg-card p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h3 className="text-sm font-semibold">A. 공유 초안 확인</h3>
            <p className="text-xs text-muted-foreground">
              초안 ID: <code data-testid="incident-selected-id">{draft.draft_id}</code> · 상태:{" "}
              <span>{draft.status}</span> · 가시성: <span>{draft.visibility}</span>
            </p>
          </div>
          <span
            data-testid="incident-external-status-badge"
            className={
              externalEnabledForTarget
                ? "rounded-full border border-emerald-500/40 bg-emerald-500/10 px-2.5 py-0.5 text-xs font-medium text-emerald-700 dark:text-emerald-300"
                : "rounded-full border border-border bg-muted px-2.5 py-0.5 text-xs font-medium text-muted-foreground"
            }
          >
            {externalEnabledForTarget ? "외부 전송 켜짐" : "외부 전송 꺼짐 (기본값)"}
          </span>
        </div>

        {isPrivate && (
          <div
            data-testid="incident-private-block-banner"
            className="mt-3 rounded-md border border-red-500/40 bg-red-500/10 px-3 py-2 text-xs text-red-700 dark:text-red-300"
          >
            민감 신고 — 외부 전송 차단: 민감한 신고는 로컬 비공개 저장소에만 보관되며 승인·외부
            발송할 수 없습니다.
          </div>
        )}

        {!isPrivate && isUnclassified && (
          <div
            data-testid="incident-unclassified-block-banner"
            className="mt-3 rounded-md border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs text-amber-700 dark:text-amber-300"
          >
            미분류 초안 — 외부 전송 차단: 계약 지문(fingerprint)이 없는 초안은 승인·외부 발송할 수
            없습니다.
          </div>
        )}

        <div className="mt-4 grid gap-3 md:grid-cols-2">
          <div className="rounded-md border border-border/70 bg-background/50 p-3">
            <div className="text-xs font-medium text-muted-foreground">기대 결과</div>
            <p className="mt-1 text-xs" data-testid="incident-expected-result">
              {expectation.expected}
            </p>
          </div>
          <div className="rounded-md border border-border/70 bg-background/50 p-3">
            <div className="text-xs font-medium text-muted-foreground">실제 결과</div>
            <p className="mt-1 text-xs" data-testid="incident-actual-result">
              {expectation.actual}
            </p>
          </div>
        </div>

        <div className="mt-3 rounded-md border border-border/70 bg-background/50 p-3">
          <div className="text-xs font-medium text-muted-foreground">미확인 항목</div>
          {unknowns.length === 0 ? (
            <p className="mt-1 text-xs text-muted-foreground" data-testid="incident-unknowns-empty">
              미확인 항목 없음
            </p>
          ) : (
            <ul
              className="mt-1 list-disc space-y-1 pl-4 text-xs"
              data-testid="incident-unknowns-list"
            >
              {unknowns.map((item) => (
                <li key={item}>{item}</li>
              ))}
            </ul>
          )}
        </div>

        <div className="mt-3 rounded-md border border-border/70 bg-background/50 p-3">
          <div className="text-xs font-medium text-muted-foreground">공유 필드 (허용 목록)</div>
          {sharedFields && (
            <div className="mt-2 flex flex-wrap gap-1.5" data-testid="incident-shared-fields">
              {Object.keys(sharedFields).map((field) => (
                <span
                  key={field}
                  className="rounded border border-border bg-muted/60 px-2 py-0.5 font-mono text-[11px]"
                >
                  {field}
                </span>
              ))}
            </div>
          )}
          <pre
            data-testid="incident-body-preview"
            className="mt-2 max-h-48 overflow-auto rounded bg-muted/50 p-2 font-mono text-[11px] whitespace-pre-wrap"
          >
            {draft.body}
          </pre>
        </div>
      </section>

      <section className="rounded-lg border border-border bg-card p-4">
        <h4 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
          저장소 배정 · 기존 이슈 연결 · 신고 분리/병합
        </h4>

        <div className="mt-3 grid gap-3 md:grid-cols-2">
          <div className="flex flex-col gap-2">
            <label className="text-xs font-medium" htmlFor="incident-owner-repo">
              책임 저장소 (owner_repo)
            </label>
            <div className="flex gap-2">
              <select
                id="incident-owner-repo"
                data-testid="incident-owner-repo-select"
                value={ownerRepo}
                onChange={(e) => setOwnerRepo(e.target.value as AfIncidentOwnerRepo)}
                className="h-9 flex-1 rounded-md border border-input bg-background px-2 text-xs"
              >
                <option value="core">core (agentflow-core)</option>
                <option value="desk">desk (agentflow-desk)</option>
                <option value="both">both (Core + Desk 양쪽)</option>
              </select>
              <Button
                size="sm"
                variant="outline"
                disabled={busy}
                data-testid="incident-reassign-btn"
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

        <div className="mt-4 border-t border-border/70 pt-3">
          <div className="text-xs font-medium">
            잘못 묶인 신고 나누기 (발생 ID {draft.occurrences.length}건)
          </div>
          <div className="mt-2 flex flex-col gap-1.5">
            {draft.occurrences.map((occ) => {
              const checked = selectedOccurrences.includes(occ.occurrence_id);
              return (
                <label
                  key={occ.occurrence_id}
                  className="flex items-center gap-2 rounded border border-border/60 px-2.5 py-1.5 text-xs"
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
                  <span className="font-mono">{occ.occurrence_id}</span>
                  <span className="text-muted-foreground">
                    ({occ.observed_repo} · v{occ.version} · {occ.source})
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

      <section
        className="rounded-lg border border-border bg-card p-4"
        data-testid="incident-publish-section"
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h4 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
            공용 발송 (#180 승인 · 발송 · 재시도)
          </h4>
          {!publishSupported && (
            <span
              data-testid="incident-local-only-badge"
              className="rounded border border-amber-500/40 bg-amber-500/10 px-2 py-0.5 text-[11px] text-amber-700 dark:text-amber-300"
            >
              #180 공용 발송기 미연결 — 로컬 초안 동작만 확인 가능
            </span>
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
              disabled={action === "create"}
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
            <span
              data-testid="incident-approval-valid-badge"
              className="rounded border border-emerald-500/40 bg-emerald-500/10 px-2 py-0.5 font-mono text-[11px] text-emerald-700 dark:text-emerald-300"
            >
              승인 유효: {approval.approval_id}
            </span>
          )}

          {needsReapproval && (
            <span
              data-testid="incident-reapproval-required-badge"
              className="rounded border border-amber-500/40 bg-amber-500/10 px-2 py-0.5 text-xs font-medium text-amber-700 dark:text-amber-300"
            >
              재승인 필요: 대상 저장소·동작·이슈 또는 공유 내용이 변경되었습니다.
            </span>
          )}
        </div>

        {lastOutcome && (
          <div
            data-testid="incident-last-outcome"
            className="mt-3 rounded-md border border-border bg-muted/40 px-3 py-2 text-xs"
          >
            최근 발송 결과: <strong>{lastOutcome.outcome}</strong> · 외부 요청 수:{" "}
            {lastOutcome.external_requests_sent}
            {lastOutcome.issue_number && (
              <>
                {" · "}
                <a
                  href={
                    issueUrlFromRepoNumber(lastOutcome.target_repo, lastOutcome.issue_number) ?? "#"
                  }
                  target="_blank"
                  rel="noreferrer"
                  className="text-primary underline"
                >
                  {lastOutcome.target_repo}#{lastOutcome.issue_number}
                </a>
              </>
            )}
          </div>
        )}

        <div className="mt-3">
          <div className="text-xs font-medium text-muted-foreground">공용 발송 원장 상태</div>
          {draftDispatches.length === 0 ? (
            <p className="mt-1 text-xs text-muted-foreground">아직 발송 기록이 없습니다.</p>
          ) : (
            <div className="mt-2 flex flex-col gap-2" data-testid="incident-dispatch-list">
              {draftDispatches.map((rec) => {
                const badge = dispatchStateDisplay(rec.state);
                const url = issueUrlFromRepoNumber(rec.target_repo, rec.issue_number);
                const recIssueNumber = rec.action === "create" ? null : (rec.issue_number ?? null);
                const canRetry = Boolean(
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
                  <div
                    key={rec.request_marker}
                    data-testid={`incident-dispatch-row-${badge.code}`}
                    className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border/70 px-3 py-2 text-xs"
                  >
                    <div className="flex flex-wrap items-center gap-2">
                      <span className={`rounded-full border px-2 py-0.5 font-medium ${badge.tone}`}>
                        {badge.label}
                      </span>
                      <span className="font-mono text-[11px]">{rec.request_marker}</span>
                      <span className="text-muted-foreground">
                        발생 ID: {rec.occurrence_ids.join(", ") || "-"}
                      </span>
                      {url && rec.issue_number && (
                        <a
                          href={url}
                          target="_blank"
                          rel="noreferrer"
                          data-testid="incident-confirmed-issue-link"
                          className="font-medium text-primary underline"
                        >
                          {rec.target_repo}#{rec.issue_number}
                        </a>
                      )}
                    </div>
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
                );
              })}
            </div>
          )}
        </div>
      </section>

      {feedback && (
        <div
          data-testid="incident-draft-feedback"
          className="rounded-md border border-emerald-500/40 bg-emerald-500/10 px-3 py-2 text-xs text-emerald-700 dark:text-emerald-300"
        >
          {feedback}
        </div>
      )}
      {error && (
        <div
          data-testid="incident-draft-error"
          className="rounded-md border border-red-500/40 bg-red-500/10 px-3 py-2 text-xs text-red-700 dark:text-red-300"
        >
          {error}
        </div>
      )}
    </div>
  );
}
