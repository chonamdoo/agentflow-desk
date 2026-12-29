import type { AfBoardRunReview, AfReviewStatusResponse } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ArrowDown, ArrowUp, Plus, RefreshCw, Trash2 } from "lucide-react";
import { useCallback, useMemo, useRef, useState } from "react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Well } from "@/components/ui/card";
import { DsIcon } from "@/components/ui/ds-icon";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import { useProviderAccountsList, useProviderUsageLimits } from "@/lib/api/provider-accounts-api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useOptionalSnapshotData, useSnapshotData } from "@/lib/queries";
import {
  addReviewerSlot,
  addSlotBackup,
  buildUpdatePolicyPayload,
  type CodeReviewPolicyDraft,
  classifyUnitLifecycleBadges,
  draftFromReviewStatus,
  type FormattedReviewPolicyError,
  formatReviewPolicyError,
  formatSubscriptionTier,
  getDraftAccountBlockers,
  getEffortsForModel,
  getModelsForProvider,
  getUnitAccountOptions,
  isPolicyDraftDirty,
  moveSlotBackup,
  normalizeProvider,
  removeReviewerSlot,
  removeSlotBackup,
  updateSlotBackup,
  updateSlotPrimary,
} from "./code-review-policy-state";
import { SettingRow, SettingsSection } from "./settings-ui";

const SELECT_CLS =
  "in nara-focus-inset h-[var(--sz-control-sm)] min-w-0 max-w-full rounded-[var(--r-md)] px-[var(--s2_5u)] text-[length:var(--t-ui)] outline-none disabled:cursor-not-allowed disabled:opacity-[var(--op-disabled)]";

function formatLockReasons(status: AfReviewStatusResponse): string[] {
  const reasons: string[] = [];
  if (!status.supportsPolicyConfig) {
    reasons.push("프로젝트 kit가 afdesk/9 확장 정책을 지원하지 않아 저장이 잠겨 있습니다.");
  }
  if (status.usableCount === 0) {
    reasons.push("사용 가능한 리뷰어 구독이 0개이므로 병렬 전환과 실행이 제한됩니다.");
  }
  if (status.stackConflict) {
    reasons.push("스택별 리뷰 정책이 서로 달라 통합 저장 전까지 af start가 거부됩니다.");
  }
  if (status.policyParseError) {
    reasons.push(`정책 해석 오류: ${status.policyParseError}`);
  }
  if (status.degradedReason) {
    reasons.push(`축소 상태 사유: ${status.degradedReason}`);
  }
  return reasons;
}

export function CodeReviewSettings() {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  if (!isCapabilityAvailable(capabilities, "af.parallel_review")) return null;
  return <CodeReviewSettingsContent />;
}

function CodeReviewSettingsContent() {
  const client = useClient();
  const queryClient = useQueryClient();

  const projects = useSnapshotData((s) => s.projects, []);
  const providerDescriptors = useOptionalSnapshotData((s) => s.providers, undefined);
  const afProjects = useSnapshotData((s) => s.af?.projects, []);
  const afRuns = useSnapshotData((s) => s.af?.runs, []);
  const afGlobalHold = useSnapshotData((s) => s.af?.hold, null);

  const projectOptions = useMemo(() => {
    const active = projects.filter((p) => !p.archivedAt);
    if (afProjects && afProjects.length > 0) {
      return afProjects.map((p) => ({
        id: p.id,
        name: active.find((ap) => ap.id === p.id)?.name ?? p.id,
      }));
    }
    return active.map((p) => ({ id: p.id, name: p.name }));
  }, [afProjects, projects]);

  const [selectedProjectId, setSelectedProjectId] = useState("");
  const activeProjectId = selectedProjectId || projectOptions[0]?.id || "";
  const activeProjectIdRef = useRef(activeProjectId);
  activeProjectIdRef.current = activeProjectId;
  const refreshSeqRef = useRef(0);
  const mutationSeqRef = useRef(0);

  const statusQuery = useQuery({
    queryKey: ["af", "review", "status", activeProjectId],
    queryFn: () => client.getAfReviewStatus(activeProjectId, { refresh: false }),
    enabled: Boolean(activeProjectId),
  });

  const accountsQuery = useProviderAccountsList();
  const usageLimitsQuery = useProviderUsageLimits();
  const dbAccounts = accountsQuery.data?.accounts ?? [];
  const rateWindows = usageLimitsQuery.data?.windows ?? [];

  const [draftOverride, setDraftOverride] = useState<{
    readonly projectId: string;
    readonly draft: CodeReviewPolicyDraft;
  } | null>(null);
  const [saving, setSaving] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [saveSuccessMsg, setSaveSuccessMsg] = useState<string | null>(null);
  const [policyError, setPolicyError] = useState<FormattedReviewPolicyError | null>(null);
  const [confirmFloor, setConfirmFloor] = useState<"single" | "cross_provider" | null>(null);

  const status = statusQuery.data ?? null;
  const baselineDraft = useMemo(
    () => (status ? draftFromReviewStatus(status, dbAccounts, providerDescriptors) : null),
    [dbAccounts, providerDescriptors, status],
  );
  const draft =
    draftOverride && draftOverride.projectId === activeProjectId
      ? draftOverride.draft
      : baselineDraft;

  const updateDraft = useCallback(
    (updater: (prev: CodeReviewPolicyDraft) => CodeReviewPolicyDraft) => {
      if (!activeProjectId || !baselineDraft) return;
      setSaveSuccessMsg(null);
      setDraftOverride((prev) => {
        const base = prev && prev.projectId === activeProjectId ? prev.draft : baselineDraft;
        return { projectId: activeProjectId, draft: updater(base) };
      });
    },
    [activeProjectId, baselineDraft],
  );

  const handleRefresh = useCallback(
    async (clearDraft: boolean) => {
      if (!activeProjectId) return;
      const targetProjectId = activeProjectId;
      const seq = ++refreshSeqRef.current;
      setRefreshing(true);
      setSaveSuccessMsg(null);
      try {
        const fresh = await client.getAfReviewStatus(targetProjectId, { refresh: true });
        if (activeProjectIdRef.current !== targetProjectId || seq !== refreshSeqRef.current) {
          return;
        }
        queryClient.setQueryData(["af", "review", "status", targetProjectId], fresh);
        if (clearDraft) {
          setDraftOverride((prev) => (prev && prev.projectId === targetProjectId ? null : prev));
          setPolicyError(null);
        }
      } catch (err) {
        if (activeProjectIdRef.current !== targetProjectId || seq !== refreshSeqRef.current) {
          return;
        }
        setPolicyError(formatReviewPolicyError(err));
      } finally {
        if (activeProjectIdRef.current === targetProjectId && seq === refreshSeqRef.current) {
          setRefreshing(false);
        }
      }
    },
    [activeProjectId, client, queryClient],
  );

  const handleSavePolicy = async () => {
    if (!activeProjectId || !status || !draft || !status.supportsPolicyConfig) return;
    if (getDraftAccountBlockers(draft, status, providerDescriptors).length > 0) return;
    const targetProjectId = activeProjectId;
    const savedDraftSnapshot = draft;
    const seq = ++mutationSeqRef.current;
    setSaving(true);
    setSaveSuccessMsg(null);
    setPolicyError(null);
    try {
      const payload = buildUpdatePolicyPayload(targetProjectId, savedDraftSnapshot);
      const res = await client.updateAfReviewConfig(payload);
      queryClient.setQueryData(["af", "review", "status", targetProjectId], res.status);
      if (activeProjectIdRef.current !== targetProjectId || seq !== mutationSeqRef.current) {
        return;
      }
      setDraftOverride((prev) =>
        prev && prev.projectId === targetProjectId && prev.draft === savedDraftSnapshot
          ? null
          : prev,
      );
      setSaveSuccessMsg("리뷰 정책을 저장했습니다.");
    } catch (err) {
      if (activeProjectIdRef.current !== targetProjectId || seq !== mutationSeqRef.current) {
        return;
      }
      setPolicyError(formatReviewPolicyError(err));
    } finally {
      if (activeProjectIdRef.current === targetProjectId && seq === mutationSeqRef.current) {
        setSaving(false);
      }
    }
  };

  const handleConfirmFloor = async () => {
    if (!activeProjectId || !confirmFloor) return;
    const targetProjectId = activeProjectId;
    const targetFloor = confirmFloor;
    const seq = ++mutationSeqRef.current;
    setSaving(true);
    setPolicyError(null);
    try {
      const res = await client.setAfReviewFloor({
        projectId: targetProjectId,
        floor: targetFloor,
        confirm: true,
      });
      queryClient.setQueryData(["af", "review", "status", targetProjectId], res.status);
      if (activeProjectIdRef.current !== targetProjectId || seq !== mutationSeqRef.current) {
        return;
      }
      setConfirmFloor(null);
    } catch (err) {
      if (activeProjectIdRef.current !== targetProjectId || seq !== mutationSeqRef.current) {
        return;
      }
      setPolicyError(formatReviewPolicyError(err));
    } finally {
      if (activeProjectIdRef.current === targetProjectId && seq === mutationSeqRef.current) {
        setSaving(false);
      }
    }
  };

  const activeRunReviews: AfBoardRunReview[] = (afRuns ?? [])
    .filter((run) => !activeProjectId || run.project === activeProjectId)
    .map((run) => run.review)
    .filter((rev): rev is AfBoardRunReview => Boolean(rev));
  const activeAfProject = afProjects?.find((p) => p.id === activeProjectId);
  const projectHeld = Boolean(afGlobalHold || activeAfProject?.hold);

  const usableAccountTotal = status
    ? status.units
        .filter((u) => u.usable)
        .reduce(
          (sum, u) =>
            sum + (u.accountIds !== undefined ? u.accountIds.length : Math.max(u.accountCount, 1)),
          0,
        )
    : 0;
  const subTier = formatSubscriptionTier(usableAccountTotal);
  const lockReasons = status ? formatLockReasons(status) : [];
  const supportsPolicy = Boolean(status?.supportsPolicyConfig);
  const policyEditable = supportsPolicy && !saving;
  const accountBlockers =
    draft && status ? getDraftAccountBlockers(draft, status, providerDescriptors) : [];
  const dirty = Boolean(draft && baselineDraft && isPolicyDraftDirty(draft, baselineDraft));
  const serverEffectiveParallel = status?.effectiveMaxParallel ?? 1;
  const serverRunnerCap = status?.runnerMaxParallelCap ?? status?.maxParallelCap ?? 1;
  const serverIndependentProviders = status?.independentProviderCount ?? 0;
  const minRounds = status?.minRoundsCap ?? 1;
  const maxRounds = status?.maxRoundsCap ?? 3;
  const roundOptions = Array.from({ length: maxRounds - minRounds + 1 }, (_, i) => minRounds + i);
  const allUnits = status?.units ?? [];

  return (
    <div className="space-y-[var(--s6u)]" data-testid="code-review-settings">
      <SettingsSection
        title="프로젝트 및 정책 상태"
        description="저장소별 병렬 리뷰 정책을 서버(af)에서 직접 조회하고 수정합니다."
        testId="code-review-project-section"
      >
        <SettingRow
          label="대상 프로젝트"
          help="정책은 프로젝트 단위로 af 원장에 저장되며 화면에서 별도로 복제 보관하지 않습니다."
        >
          <div className="flex flex-wrap items-center gap-[var(--s2u)]">
            <select
              aria-label="코드 리뷰 대상 프로젝트"
              data-testid="code-review-project-select"
              value={activeProjectId}
              disabled={projectOptions.length === 0}
              onChange={(e) => {
                refreshSeqRef.current += 1;
                mutationSeqRef.current += 1;
                setSelectedProjectId(e.target.value);
                setDraftOverride(null);
                setPolicyError(null);
                setSaveSuccessMsg(null);
                setConfirmFloor(null);
                setSaving(false);
                setRefreshing(false);
              }}
              className={SELECT_CLS}
            >
              {projectOptions.length === 0 ? (
                <option value="">등록된 프로젝트 없음</option>
              ) : (
                projectOptions.map((project) => (
                  <option key={project.id} value={project.id}>
                    {project.name}
                  </option>
                ))
              )}
            </select>
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={!activeProjectId || refreshing || statusQuery.isFetching}
              data-testid="code-review-refresh-btn"
              onClick={() => void handleRefresh(false)}
            >
              <RefreshCw className="size-[var(--sz-icon-sm)]" />
              새로고침
            </Button>
          </div>
        </SettingRow>

        {status && (
          <div
            className="space-y-[var(--s3u)] px-[var(--s4u)] py-[var(--s3_5u)]"
            data-testid="code-review-subscription-summary"
          >
            <div className="flex flex-wrap items-center gap-[var(--s2u)]">
              <Badge
                tone={
                  subTier.tier === "zero" ? "failed" : subTier.tier === "single" ? "needs" : "done"
                }
              >
                {subTier.label}
              </Badge>
              <Badge tone="running">
                실제 동시성 {serverEffectiveParallel} (실행기 상한 {serverRunnerCap})
              </Badge>
              <Badge tone={serverIndependentProviders >= status.required ? "done" : "needs"}>
                독립 제공자 {serverIndependentProviders} / 정족수 {status.required} (
                {status.floor === "single" ? "단일 하한" : "교차 제공자 하한"})
              </Badge>
              {status.revision && <Badge tone="idle">판 {status.revision}</Badge>}
            </div>
            <p className="t-2xs ink3 leading-relaxed">{subTier.summary}</p>

            {draft && draft.slots.length === 1 && (
              <p className="t-2xs text-[var(--fg2)]" data-testid="code-review-single-slot-notice">
                슬롯이 1개일 때는 병렬 켜짐 여부와 무관하게 실제 동시성 1로 실행됩니다.
              </p>
            )}

            {subTier.tier === "zero" && (
              <Well
                tone="failed"
                className="flex flex-wrap items-center justify-between gap-[var(--s2u)]"
              >
                <span className="t-2xs">
                  사용 가능한 구독이 없어 리뷰어 실행을 시작할 수 없습니다.
                </span>
                <Link
                  to="/settings/$section"
                  params={{ section: "providers" }}
                  replace
                  className="t-2xs font-semibold text-[var(--ember)] underline"
                >
                  프로바이더 계정 연결
                </Link>
              </Well>
            )}

            {!supportsPolicy && (
              <Well
                tone="needs"
                data-testid="code-review-kit-locked-banner"
                className="flex items-start gap-[var(--s2u)]"
              >
                <DsIcon
                  name="warn"
                  size={16}
                  className="mt-[var(--s0_5u)] shrink-0 text-[var(--needs)]"
                />
                <div className="space-y-[var(--s1u)]">
                  <div className="t-ui font-medium text-foreground">
                    구버전 kit에서는 계정별 확장 리뷰 정책을 저장할 수 없습니다
                  </div>
                  <p className="t-2xs ink3">
                    프로젝트 kit가 afdesk/9를 지원해야 저장이 활성화됩니다. 구버전 kit에는 거짓 저장
                    성공을 표시하지 않습니다.
                  </p>
                </div>
              </Well>
            )}

            {lockReasons.length > 0 && (
              <div
                className="space-y-[var(--s1u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] p-[var(--s3u)]"
                data-testid="code-review-lock-reasons"
              >
                <div className="t-2xs font-semibold text-[var(--fg2)]">잠금·제약 사유</div>
                <ul className="list-disc space-y-[var(--s0_5u)] pl-[var(--s4u)] t-2xs ink3">
                  {lockReasons.map((reason) => (
                    <li key={reason}>{reason}</li>
                  ))}
                </ul>
              </div>
            )}

            {(status.stackConflict || policyError?.isConflict) && (
              <Well
                tone="failed"
                data-testid="code-review-conflict-banner"
                className="space-y-[var(--s2u)]"
              >
                <div className="t-ui font-medium text-foreground">
                  {policyError?.isConflict
                    ? policyError.title
                    : "스택별 리뷰 정책 충돌이 감지되었습니다"}
                </div>
                <p className="t-2xs ink3">
                  {policyError?.isConflict
                    ? policyError.detail
                    : "각 스택의 현재 값을 확인한 뒤 이 판으로 전체 정책을 다시 저장해야 합니다."}
                </p>
                {status.stackPolicies && status.stackPolicies.length > 0 && (
                  <ul className="space-y-[var(--s1u)] t-2xs text-[var(--fg2)]">
                    {status.stackPolicies.map((sp) => (
                      <li key={sp.stack}>
                        스택 <code className="font-mono">{sp.stack}</code>: 병렬{" "}
                        {sp.policy.parallel ? "켜짐" : "꺼짐"} · 최대 라운드 {sp.policy.max_rounds}{" "}
                        · 슬롯 {sp.policy.slots.length}개
                      </li>
                    ))}
                  </ul>
                )}
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={refreshing}
                  data-testid="code-review-reload-conflict-btn"
                  onClick={() => void handleRefresh(true)}
                >
                  <RefreshCw className="size-[var(--sz-icon-sm)]" />
                  최신 정책 다시 불러오기
                </Button>
              </Well>
            )}

            {policyError && !policyError.isConflict && (
              <Well
                tone="failed"
                role="alert"
                data-testid="code-review-error-banner"
                className="space-y-[var(--s1u)]"
              >
                <div className="t-ui font-medium text-foreground">{policyError.title}</div>
                <p className="t-2xs ink3">{policyError.detail}</p>
              </Well>
            )}

            {saveSuccessMsg && (
              <Well tone="done" data-testid="code-review-save-success">
                <span className="t-2xs font-medium text-foreground">{saveSuccessMsg}</span>
              </Well>
            )}
          </div>
        )}
      </SettingsSection>

      {status && draft && (
        <>
          <SettingsSection
            title="실행 방식 및 라운드·정족수"
            description="병렬 여부와 최대 라운드(1~3)는 리뷰어 슬롯 수와 별도로 설정합니다."
            testId="code-review-execution-section"
          >
            <SettingRow
              label="병렬 리뷰 실행"
              help={
                !supportsPolicy
                  ? "afdesk/9 지원 kit에서만 전환할 수 있습니다."
                  : status.usableCount === 0
                    ? "사용 가능한 구독이 1개 이상일 때 선택할 수 있습니다."
                    : draft.slots.length <= 1
                      ? "병렬을 켜도 슬롯이 1개면 실제 동시성은 1입니다."
                      : `켜면 슬롯 수(${draft.slots.length})와 실행기 상한(${serverRunnerCap}) 중 작은 값으로 동시 실행합니다.`
              }
            >
              <Switch
                aria-label="병렬 리뷰 켜기/끄기"
                data-testid="code-review-parallel-switch"
                checked={draft.parallel}
                disabled={!policyEditable || status.usableCount === 0}
                onCheckedChange={(checked) =>
                  updateDraft((prev) => ({ ...prev, parallel: checked }))
                }
              />
            </SettingRow>

            <SettingRow
              label="최대 리뷰 라운드"
              help={`리뷰어 슬롯 수(${draft.slots.length}개)와 독립된 상한(${minRounds}~${maxRounds}라운드)입니다.`}
            >
              <select
                aria-label="최대 리뷰 라운드"
                data-testid="code-review-max-rounds-select"
                value={String(draft.maxRounds)}
                disabled={!policyEditable}
                onChange={(e) => {
                  const next = Number.parseInt(e.target.value, 10);
                  if (!Number.isNaN(next)) {
                    updateDraft((prev) => ({ ...prev, maxRounds: next }));
                  }
                }}
                className={SELECT_CLS}
              >
                {roundOptions.map((n) => (
                  <option key={n} value={String(n)}>
                    {n}라운드
                  </option>
                ))}
              </select>
            </SettingRow>

            <SettingRow
              label="독립 승인 정족수 하한"
              help={
                status.floor === "single"
                  ? "현재 단일 승인(1) 하한입니다. 교차 제공자 정족수(2)로 복구할 수 있습니다."
                  : "현재 교차 제공자 정족수(2) 하한입니다. 같은 제공자 계정 중복 승인은 1건으로만 집계됩니다."
              }
            >
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={saving || !status.supportsReviewConfig}
                data-testid="code-review-floor-toggle-btn"
                onClick={() =>
                  setConfirmFloor(status.floor === "single" ? "cross_provider" : "single")
                }
              >
                {status.floor === "single" ? "교차 제공자(2)로 복구" : "단일(1) 하한으로 낮추기"}
              </Button>
            </SettingRow>
          </SettingsSection>

          <SettingsSection
            title="구독·계정별 한도 및 실행 상태"
            description="5시간·주간 한도, 취소, 권한 상실, 대체 중, 보류, 재인증, 재개 상태를 서버 기준 그대로 구분해 표시합니다."
            testId="code-review-lifecycle-section"
          >
            <div className="divide-y divide-[var(--line)]">
              {allUnits.map((unit) => {
                const badges = classifyUnitLifecycleBadges({
                  unit,
                  accounts: dbAccounts,
                  windows: rateWindows,
                  projectHeld,
                  activeRunReviews,
                  descriptors: providerDescriptors,
                });
                const accountOpts = getUnitAccountOptions(unit, dbAccounts, providerDescriptors);
                return (
                  <div
                    key={unit.provider}
                    className="space-y-[var(--s2u)] px-[var(--s4u)] py-[var(--s3u)]"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                      <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                        <span className="t-ui font-medium text-foreground">{unit.provider}</span>
                        <span className="t-2xs ink3">
                          {accountOpts.length > 0
                            ? `계정 ${accountOpts.map((a) => a.label).join(", ")}`
                            : "허용된 계정 없음"}
                        </span>
                      </div>
                      <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
                        {badges.map((badge) => (
                          <Badge key={`${unit.provider}-${badge.kind}`} tone={badge.tone}>
                            {badge.label}
                          </Badge>
                        ))}
                      </div>
                    </div>
                    {badges.some((b) => b.detail) && (
                      <div className="space-y-[var(--s0_5u)]">
                        {badges
                          .filter((b) => b.detail)
                          .map((badge) => (
                            <p key={`${unit.provider}-${badge.kind}-detail`} className="t-2xs ink3">
                              {badge.label}: {badge.detail}
                            </p>
                          ))}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </SettingsSection>

          <SettingsSection
            title="리뷰어 슬롯 및 명시적 대체 순서"
            description="각 슬롯의 주 후보(제공자·계정·모델·추론 강도)와 소진·권한 상실 시 사용할 명시적 대체 후보 순서를 지정합니다."
            testId="code-review-slots-section"
          >
            <div className="space-y-[var(--s3_5u)] px-[var(--s4u)] py-[var(--s3_5u)]">
              <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                <span className="t-2xs ink3">
                  구성된 슬롯 {draft.slots.length}개 · 자동 계정 순환 금지(명시된 대체 순서만 사용)
                </span>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={!policyEditable || allUnits.length === 0}
                  data-testid="code-review-slot-add-btn"
                  onClick={() =>
                    updateDraft((prev) =>
                      addReviewerSlot(prev, status, dbAccounts, providerDescriptors),
                    )
                  }
                >
                  <Plus className="size-[var(--sz-icon-sm)]" />
                  리뷰어 슬롯 추가
                </Button>
              </div>

              <div className="space-y-[var(--s3u)]">
                {draft.slots.map((slot, slotIdx) => {
                  const primaryUnit = allUnits.find(
                    (u) =>
                      normalizeProvider(u.provider, providerDescriptors) ===
                      normalizeProvider(slot.primary.provider, providerDescriptors),
                  );
                  const primaryAccounts = getUnitAccountOptions(
                    primaryUnit,
                    dbAccounts,
                    providerDescriptors,
                  );
                  const primaryModels = getModelsForProvider(
                    status,
                    slot.primary.provider,
                    providerDescriptors,
                  );
                  const primaryEfforts = getEffortsForModel(
                    status,
                    slot.primary.provider,
                    slot.primary.model,
                    providerDescriptors,
                  );

                  return (
                    <div
                      key={slot.id}
                      data-slot-id={slot.id}
                      className="space-y-[var(--s3u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--sunk)] p-[var(--s3_5u)]"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                        <div className="flex items-center gap-[var(--s2u)]">
                          <Badge tone="idle">{slot.id}</Badge>
                          <span className="t-ui font-medium text-foreground">주 리뷰어</span>
                        </div>
                        <Button
                          type="button"
                          size="sm"
                          variant="ghost"
                          disabled={!policyEditable || draft.slots.length <= 1}
                          aria-label={`${slot.id} 슬롯 제거`}
                          data-testid="code-review-slot-remove-btn"
                          onClick={() => updateDraft((prev) => removeReviewerSlot(prev, slotIdx))}
                        >
                          <Trash2 className="size-[var(--sz-icon-sm)]" />
                          제거
                        </Button>
                      </div>

                      <div className="grid grid-cols-1 gap-[var(--s2u)] sm:grid-cols-4">
                        <select
                          aria-label={`${slot.id} 제공자`}
                          value={primaryUnit?.provider ?? slot.primary.provider}
                          disabled={!policyEditable}
                          onChange={(e) =>
                            updateDraft((prev) =>
                              updateSlotPrimary(
                                prev,
                                slotIdx,
                                { provider: e.target.value },
                                status,
                                dbAccounts,
                                providerDescriptors,
                              ),
                            )
                          }
                          className={SELECT_CLS}
                        >
                          {slot.primary.provider && !primaryUnit && (
                            <option value={slot.primary.provider}>{slot.primary.provider}</option>
                          )}
                          {allUnits.map((u) => (
                            <option key={u.provider} value={u.provider}>
                              {u.provider}
                            </option>
                          ))}
                        </select>

                        <select
                          aria-label={`${slot.id} 계정`}
                          value={slot.primary.account_id}
                          disabled={
                            !policyEditable ||
                            (primaryAccounts.length === 0 && !slot.primary.account_id)
                          }
                          onChange={(e) =>
                            updateDraft((prev) =>
                              updateSlotPrimary(
                                prev,
                                slotIdx,
                                { account_id: e.target.value },
                                status,
                                dbAccounts,
                                providerDescriptors,
                              ),
                            )
                          }
                          className={SELECT_CLS}
                        >
                          {primaryAccounts.length === 0 && !slot.primary.account_id && (
                            <option value="">허용된 계정 없음</option>
                          )}
                          {slot.primary.account_id &&
                            !primaryAccounts.some((acc) => acc.id === slot.primary.account_id) && (
                              <option value={slot.primary.account_id}>
                                {slot.primary.account_id}
                              </option>
                            )}
                          {primaryAccounts.map((acc) => (
                            <option key={acc.id} value={acc.id}>
                              {acc.label}
                            </option>
                          ))}
                        </select>

                        <select
                          aria-label={`${slot.id} 모델`}
                          value={slot.primary.model ?? ""}
                          disabled={
                            !policyEditable || (primaryModels.length === 0 && !slot.primary.model)
                          }
                          onChange={(e) =>
                            updateDraft((prev) =>
                              updateSlotPrimary(
                                prev,
                                slotIdx,
                                { model: e.target.value || null },
                                status,
                                dbAccounts,
                                providerDescriptors,
                              ),
                            )
                          }
                          className={SELECT_CLS}
                        >
                          <option value="">기본 모델</option>
                          {slot.primary.model &&
                            !primaryModels.some((m) => m.id === slot.primary.model) && (
                              <option value={slot.primary.model}>{slot.primary.model}</option>
                            )}
                          {primaryModels.map((m) => (
                            <option key={m.id} value={m.id}>
                              {m.label ?? m.id}
                            </option>
                          ))}
                        </select>

                        <select
                          aria-label={`${slot.id} 추론 강도`}
                          value={slot.primary.effort ?? ""}
                          disabled={
                            !policyEditable || (primaryEfforts.length === 0 && !slot.primary.effort)
                          }
                          onChange={(e) =>
                            updateDraft((prev) =>
                              updateSlotPrimary(
                                prev,
                                slotIdx,
                                { effort: e.target.value || null },
                                status,
                                dbAccounts,
                                providerDescriptors,
                              ),
                            )
                          }
                          className={SELECT_CLS}
                        >
                          <option value="">기본 강도</option>
                          {slot.primary.effort && !primaryEfforts.includes(slot.primary.effort) && (
                            <option value={slot.primary.effort}>{slot.primary.effort}</option>
                          )}
                          {primaryEfforts.map((eff) => (
                            <option key={eff} value={eff}>
                              {eff}
                            </option>
                          ))}
                        </select>
                      </div>

                      <div className="space-y-[var(--s2u)] border-t border-[var(--line)] pt-[var(--s2_5u)]">
                        <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                          <span className="t-2xs font-medium text-[var(--fg2)]">
                            대체 후보 순서 ({slot.backups.length}개)
                          </span>
                          <Button
                            type="button"
                            size="sm"
                            variant="outline"
                            disabled={!policyEditable || allUnits.length === 0}
                            aria-label={`${slot.id} 대체 후보 추가`}
                            data-testid="code-review-backup-add-btn"
                            onClick={() =>
                              updateDraft((prev) =>
                                addSlotBackup(
                                  prev,
                                  slotIdx,
                                  status,
                                  dbAccounts,
                                  providerDescriptors,
                                ),
                              )
                            }
                          >
                            <Plus className="size-[var(--sz-icon-sm)]" />
                            대체 후보 추가
                          </Button>
                        </div>

                        {slot.backups.map((backup, backupIdx) => {
                          const bUnit = allUnits.find(
                            (u) =>
                              normalizeProvider(u.provider, providerDescriptors) ===
                              normalizeProvider(backup.provider, providerDescriptors),
                          );
                          const bAccounts = getUnitAccountOptions(
                            bUnit,
                            dbAccounts,
                            providerDescriptors,
                          );
                          const bModels = getModelsForProvider(
                            status,
                            backup.provider,
                            providerDescriptors,
                          );
                          const bEfforts = getEffortsForModel(
                            status,
                            backup.provider,
                            backup.model,
                            providerDescriptors,
                          );
                          const baseKey = `${slot.id}-${backup.provider}-${backup.account_id}-${backup.model ?? ""}-${backup.effort ?? ""}`;
                          const dupRank = slot.backups
                            .slice(0, backupIdx)
                            .filter(
                              (prev) =>
                                `${slot.id}-${prev.provider}-${prev.account_id}-${prev.model ?? ""}-${prev.effort ?? ""}` ===
                                baseKey,
                            ).length;
                          const rowKey = dupRank > 0 ? `${baseKey}-${dupRank}` : baseKey;
                          return (
                            <div
                              key={rowKey}
                              className="space-y-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s2_5u)]"
                            >
                              <div className="flex items-center justify-between gap-[var(--s2u)]">
                                <Badge tone="idle">#{backupIdx + 1}</Badge>
                                <div className="flex items-center gap-[var(--s1u)]">
                                  <Button
                                    type="button"
                                    size="icon-sm"
                                    variant="ghost"
                                    disabled={!policyEditable || backupIdx === 0}
                                    aria-label={`${slot.id} 대체 ${backupIdx + 1} 위로 이동`}
                                    data-testid="code-review-backup-up-btn"
                                    onClick={() =>
                                      updateDraft((prev) =>
                                        moveSlotBackup(prev, slotIdx, backupIdx, "up"),
                                      )
                                    }
                                  >
                                    <ArrowUp className="size-[var(--sz-icon-sm)]" />
                                  </Button>
                                  <Button
                                    type="button"
                                    size="icon-sm"
                                    variant="ghost"
                                    disabled={
                                      !policyEditable || backupIdx === slot.backups.length - 1
                                    }
                                    aria-label={`${slot.id} 대체 ${backupIdx + 1} 아래로 이동`}
                                    data-testid="code-review-backup-down-btn"
                                    onClick={() =>
                                      updateDraft((prev) =>
                                        moveSlotBackup(prev, slotIdx, backupIdx, "down"),
                                      )
                                    }
                                  >
                                    <ArrowDown className="size-[var(--sz-icon-sm)]" />
                                  </Button>
                                  <Button
                                    type="button"
                                    size="icon-sm"
                                    variant="ghost"
                                    disabled={!policyEditable}
                                    aria-label={`${slot.id} 대체 ${backupIdx + 1} 삭제`}
                                    data-testid="code-review-backup-remove-btn"
                                    onClick={() =>
                                      updateDraft((prev) =>
                                        removeSlotBackup(prev, slotIdx, backupIdx),
                                      )
                                    }
                                  >
                                    <Trash2 className="size-[var(--sz-icon-sm)]" />
                                  </Button>
                                </div>
                              </div>
                              <div className="grid grid-cols-1 gap-[var(--s2u)] sm:grid-cols-2 lg:grid-cols-4">
                                <select
                                  aria-label={`${slot.id} 대체 ${backupIdx + 1} 제공자`}
                                  value={bUnit?.provider ?? backup.provider}
                                  disabled={!policyEditable}
                                  onChange={(e) =>
                                    updateDraft((prev) =>
                                      updateSlotBackup(
                                        prev,
                                        slotIdx,
                                        backupIdx,
                                        { provider: e.target.value },
                                        status,
                                        dbAccounts,
                                        providerDescriptors,
                                      ),
                                    )
                                  }
                                  className={SELECT_CLS}
                                >
                                  {backup.provider && !bUnit && (
                                    <option value={backup.provider}>{backup.provider}</option>
                                  )}
                                  {allUnits.map((u) => (
                                    <option key={u.provider} value={u.provider}>
                                      {u.provider}
                                    </option>
                                  ))}
                                </select>
                                <select
                                  aria-label={`${slot.id} 대체 ${backupIdx + 1} 계정`}
                                  value={backup.account_id}
                                  disabled={
                                    !policyEditable ||
                                    (bAccounts.length === 0 && !backup.account_id)
                                  }
                                  onChange={(e) =>
                                    updateDraft((prev) =>
                                      updateSlotBackup(
                                        prev,
                                        slotIdx,
                                        backupIdx,
                                        { account_id: e.target.value },
                                        status,
                                        dbAccounts,
                                        providerDescriptors,
                                      ),
                                    )
                                  }
                                  className={SELECT_CLS}
                                >
                                  {bAccounts.length === 0 && !backup.account_id && (
                                    <option value="">허용된 계정 없음</option>
                                  )}
                                  {backup.account_id &&
                                    !bAccounts.some((acc) => acc.id === backup.account_id) && (
                                      <option value={backup.account_id}>{backup.account_id}</option>
                                    )}
                                  {bAccounts.map((acc) => (
                                    <option key={acc.id} value={acc.id}>
                                      {acc.label}
                                    </option>
                                  ))}
                                </select>
                                <select
                                  aria-label={`${slot.id} 대체 ${backupIdx + 1} 모델`}
                                  value={backup.model ?? ""}
                                  disabled={
                                    !policyEditable || (bModels.length === 0 && !backup.model)
                                  }
                                  onChange={(e) =>
                                    updateDraft((prev) =>
                                      updateSlotBackup(
                                        prev,
                                        slotIdx,
                                        backupIdx,
                                        { model: e.target.value || null },
                                        status,
                                        dbAccounts,
                                        providerDescriptors,
                                      ),
                                    )
                                  }
                                  className={SELECT_CLS}
                                >
                                  <option value="">기본 모델</option>
                                  {backup.model && !bModels.some((m) => m.id === backup.model) && (
                                    <option value={backup.model}>{backup.model}</option>
                                  )}
                                  {bModels.map((m) => (
                                    <option key={m.id} value={m.id}>
                                      {m.label ?? m.id}
                                    </option>
                                  ))}
                                </select>
                                <select
                                  aria-label={`${slot.id} 대체 ${backupIdx + 1} 추론 강도`}
                                  value={backup.effort ?? ""}
                                  disabled={
                                    !policyEditable || (bEfforts.length === 0 && !backup.effort)
                                  }
                                  onChange={(e) =>
                                    updateDraft((prev) =>
                                      updateSlotBackup(
                                        prev,
                                        slotIdx,
                                        backupIdx,
                                        { effort: e.target.value || null },
                                        status,
                                        dbAccounts,
                                        providerDescriptors,
                                      ),
                                    )
                                  }
                                  className={SELECT_CLS}
                                >
                                  <option value="">기본 강도</option>
                                  {backup.effort && !bEfforts.includes(backup.effort) && (
                                    <option value={backup.effort}>{backup.effort}</option>
                                  )}
                                  {bEfforts.map((eff) => (
                                    <option key={eff} value={eff}>
                                      {eff}
                                    </option>
                                  ))}
                                </select>
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  );
                })}
              </div>

              {accountBlockers.length > 0 && (
                <div
                  role="status"
                  data-testid="code-review-account-blocked-banner"
                  className="rounded-[var(--r-md)] border border-[var(--status-needs-line)] bg-[var(--status-needs-bg)] px-[var(--s3u)] py-[var(--s2_5u)] t-2xs text-foreground"
                >
                  허용된 계정이 없는 프로바이더가 포함되어 있어 저장할 수 없습니다:{" "}
                  {accountBlockers.join(", ")}
                </div>
              )}

              <div className="flex flex-wrap items-center justify-end gap-[var(--s2u)] border-t border-[var(--line)] pt-[var(--s3u)]">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={!dirty || saving}
                  data-testid="code-review-reset-btn"
                  onClick={() => {
                    setDraftOverride(null);
                    setPolicyError(null);
                    setSaveSuccessMsg(null);
                  }}
                >
                  변경 취소
                </Button>
                <Button
                  type="button"
                  size="sm"
                  disabled={
                    !supportsPolicy ||
                    saving ||
                    accountBlockers.length > 0 ||
                    (!dirty && !status.stackConflict)
                  }
                  data-testid="code-review-save-btn"
                  onClick={() => void handleSavePolicy()}
                >
                  {saving ? "저장 중…" : "정책 저장"}
                </Button>
              </div>
            </div>
          </SettingsSection>
        </>
      )}

      <AlertDialog
        open={confirmFloor !== null}
        onOpenChange={(open) => {
          if (!open) setConfirmFloor(null);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {confirmFloor === "single"
                ? "독립 승인 하한을 단일(1)로 낮출까요?"
                : "독립 승인 하한을 교차 제공자(2)로 복구할까요?"}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {confirmFloor === "single"
                ? "단일 하한은 이 프로젝트의 모든 워크플로에 적용되며 1개 제공자 승인만으로 통과 기준이 낮아집니다."
                : "교차 제공자 하한은 서로 다른 제공자의 독립 승인 2건을 요구합니다."}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel data-testid="code-review-floor-cancel-btn">취소</AlertDialogCancel>
            <AlertDialogAction
              data-testid="code-review-floor-confirm-btn"
              onClick={() => void handleConfirmFloor()}
            >
              확인
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
