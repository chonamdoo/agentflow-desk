import { type FormEvent, useState } from "react";
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
  Chip,
  DsIcon,
  type DsStatusTone,
  EmptyView,
  KeyValueList,
  RowSkeleton,
  StatCard,
  Well,
} from "@/components/ui/design-system";
import type {
  CreateReproPlanInput,
  IncidentSeverity,
  OncallReproPlan,
  OncallReproRunsResponse,
  ReproApprovalStatus,
  ReproSurface,
} from "./health-studio-api";

const APPROVAL_META: Readonly<
  Record<ReproApprovalStatus, { readonly label: string; readonly tone: DsStatusTone }>
> = {
  awaiting_owner_approval: { label: "사람 승인 대기", tone: "needs" },
  approved_for_sandbox: { label: "샌드박스 승인됨", tone: "done" },
  rejected: { label: "거절됨", tone: "refusal" },
};

const SEVERITY_META: Readonly<
  Record<IncidentSeverity, { readonly label: string; readonly tone: DsStatusTone }>
> = {
  critical: { label: "치명", tone: "failed" },
  high: { label: "높음", tone: "needs" },
  medium: { label: "보통", tone: "running" },
  low: { label: "낮음", tone: "idle" },
};

const SURFACE_OPTIONS: ReadonlyArray<{ readonly id: ReproSurface; readonly label: string }> = [
  { id: "web", label: "웹" },
  { id: "gpui", label: "데스크톱" },
  { id: "api", label: "서버 API" },
  { id: "ios", label: "iOS" },
  { id: "android", label: "Android" },
];

export interface OncallReproPanelProps {
  readonly data: OncallReproRunsResponse | null;
  readonly loading: boolean;
  readonly error: string | null;
  readonly submitting: boolean;
  readonly decidingPlanId: string | null;
  readonly onCreatePlan: (input: CreateReproPlanInput) => Promise<OncallReproPlan | null>;
  readonly onDecidePlan: (
    planId: string,
    decision: "approve" | "reject",
    reason?: string,
  ) => Promise<void>;
}

export function OncallReproPanel({
  data,
  loading,
  error,
  submitting,
  decidingPlanId,
  onCreatePlan,
  onDecidePlan,
}: OncallReproPanelProps) {
  const [title, setTitle] = useState("");
  const [incidentSummary, setIncidentSummary] = useState("");
  const [errorLog, setErrorLog] = useState("");
  const [surface, setSurface] = useState<ReproSurface>("web");
  const [baselineRef, setBaselineRef] = useState("HEAD~1");
  const [targetRef, setTargetRef] = useState("main");
  const [affectedRoute, setAffectedRoute] = useState("");
  const [decisionReason, setDecisionReason] = useState("");
  const [selectedPlanId, setSelectedPlanId] = useState<string | null>(null);
  const [formError, setFormError] = useState<string | null>(null);

  const runs = data?.runs ?? [];
  const selectedPlan = runs.find((run) => run.planId === selectedPlanId) ?? runs[0] ?? null;

  async function handleSubmit(event: FormEvent) {
    event.preventDefault();
    setFormError(null);
    if (!title.trim() && !incidentSummary.trim() && !errorLog.trim()) {
      setFormError("장애 제목이나 요약, 오류 로그 중 하나 이상을 입력해 주세요.");
      return;
    }
    const created = await onCreatePlan({
      title: title.trim(),
      incidentSummary: incidentSummary.trim(),
      ...(errorLog.trim() ? { errorLog: errorLog.trim() } : {}),
      surface,
      baselineRef: baselineRef.trim() || "HEAD~1",
      targetRef: targetRef.trim() || "main",
      ...(affectedRoute.trim() ? { affectedRoute: affectedRoute.trim() } : {}),
    });
    if (created) {
      setSelectedPlanId(created.planId);
      setTitle("");
      setIncidentSummary("");
      setErrorLog("");
      setAffectedRoute("");
    }
  }

  return (
    <div className="space-y-5" data-testid="health-studio-repro-panel">
      <Well
        className="flex items-start gap-2.5 border border-line bg-[color-mix(in_oklch,var(--needs)_9%,var(--s1))] text-xs text-fg2"
        data-testid="oncall-repro-safety-banner"
      >
        <DsIcon name="shield" size={16} className="mt-0.5 shrink-0 text-[var(--needs)]" />
        <span>
          온콜 자동 재현은 읽기 전용 샌드박스 계획만 생성하며 저장소·원장을 자동으로 수정하지
          않습니다. 민감 정보는 저장 전에 마스킹되며, 모든 실행은 사람 승인 후 진행되고 완료
          판정이나 머지 승인을 대신하지 않습니다.
        </span>
      </Well>

      {data && (
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
          <StatCard label="전체 재현 계획" value={data.total} data-testid="repro-stat-total" />
          <StatCard
            label="승인 대기"
            value={data.awaitingApproval}
            data-testid="repro-stat-awaiting"
          />
          <StatCard label="승인됨" value={data.approved} data-testid="repro-stat-approved" />
          <StatCard label="거절됨" value={data.rejected} data-testid="repro-stat-rejected" />
        </div>
      )}

      <Card className="border border-line">
        <CardHeader>
          <CardTitle>새 온콜 재현 계획 만들기</CardTitle>
          <CardDescription>
            장애 보고와 비교할 커밋을 입력하면 시크릿을 마스킹한 뒤 읽기 전용 재현 단계를
            구성합니다.
          </CardDescription>
        </CardHeader>
        <form onSubmit={(event) => void handleSubmit(event)} data-testid="oncall-repro-form">
          <CardContent className="space-y-3">
            <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
              <label className="space-y-1 text-xs">
                <span className="font-medium text-fg2">장애 제목</span>
                <input
                  type="text"
                  value={title}
                  onChange={(e) => setTitle(e.target.value)}
                  placeholder="예: 봇 대화 화면에서 503 오류 발생"
                  data-testid="oncall-repro-title-input"
                  className="w-full rounded-[var(--r-md)] border border-line bg-s2 px-3 py-2 text-xs text-fg placeholder:text-fg4 focus:border-line-2 focus:outline-none"
                />
              </label>
              <label className="space-y-1 text-xs">
                <span className="font-medium text-fg2">대상 표면</span>
                <select
                  value={surface}
                  onChange={(e) => setSurface(e.target.value as ReproSurface)}
                  data-testid="oncall-repro-surface-select"
                  className="w-full rounded-[var(--r-md)] border border-line bg-s2 px-3 py-2 text-xs text-fg focus:border-line-2 focus:outline-none"
                >
                  {SURFACE_OPTIONS.map((opt) => (
                    <option key={opt.id} value={opt.id}>
                      {opt.label}
                    </option>
                  ))}
                </select>
              </label>
            </div>

            <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
              <label className="space-y-1 text-xs">
                <span className="font-medium text-fg2">기준 커밋</span>
                <input
                  type="text"
                  value={baselineRef}
                  onChange={(e) => setBaselineRef(e.target.value)}
                  data-testid="oncall-repro-baseline-input"
                  className="w-full rounded-[var(--r-md)] border border-line bg-s2 px-3 py-2 font-mono text-xs text-fg focus:border-line-2 focus:outline-none"
                />
              </label>
              <label className="space-y-1 text-xs">
                <span className="font-medium text-fg2">비교 대상</span>
                <input
                  type="text"
                  value={targetRef}
                  onChange={(e) => setTargetRef(e.target.value)}
                  data-testid="oncall-repro-target-input"
                  className="w-full rounded-[var(--r-md)] border border-line bg-s2 px-3 py-2 font-mono text-xs text-fg focus:border-line-2 focus:outline-none"
                />
              </label>
              <label className="space-y-1 text-xs">
                <span className="font-medium text-fg2">영향 경로 (선택)</span>
                <input
                  type="text"
                  value={affectedRoute}
                  onChange={(e) => setAffectedRoute(e.target.value)}
                  placeholder="/bots 또는 /api/bots/health-summary"
                  data-testid="oncall-repro-route-input"
                  className="w-full rounded-[var(--r-md)] border border-line bg-s2 px-3 py-2 font-mono text-xs text-fg placeholder:text-fg4 focus:border-line-2 focus:outline-none"
                />
              </label>
            </div>

            <label className="block space-y-1 text-xs">
              <span className="font-medium text-fg2">장애 요약</span>
              <textarea
                rows={2}
                value={incidentSummary}
                onChange={(e) => setIncidentSummary(e.target.value)}
                placeholder="발생 조건, 기대 동작, 실제 증상을 적어 주세요."
                data-testid="oncall-repro-summary-input"
                className="w-full rounded-[var(--r-md)] border border-line bg-s2 px-3 py-2 text-xs text-fg placeholder:text-fg4 focus:border-line-2 focus:outline-none"
              />
            </label>

            <label className="block space-y-1 text-xs">
              <span className="font-medium text-fg2">오류 로그 (선택 · 시크릿 자동 마스킹)</span>
              <textarea
                rows={2}
                value={errorLog}
                onChange={(e) => setErrorLog(e.target.value)}
                placeholder="오류 메시지나 스택 일부를 붙여 넣으면 상태 코드와 셀렉터를 추출합니다."
                data-testid="oncall-repro-log-input"
                className="w-full rounded-[var(--r-md)] border border-line bg-s2 px-3 py-2 font-mono text-xs text-fg placeholder:text-fg4 focus:border-line-2 focus:outline-none"
              />
            </label>

            {(formError || error) && (
              <p className="text-xs text-[var(--failed)]" role="alert">
                {formError ?? error}
              </p>
            )}
          </CardContent>
          <CardFooter className="justify-between">
            <span className="text-2xs text-fg3">유료 모델 호출 0회 · 읽기 전용 계획</span>
            <Button type="submit" disabled={submitting} data-testid="oncall-repro-submit-btn">
              {submitting ? "계획 생성 중…" : "재현 계획 생성"}
            </Button>
          </CardFooter>
        </form>
      </Card>

      {loading && runs.length === 0 ? (
        <RowSkeleton count={2} />
      ) : runs.length === 0 ? (
        <EmptyView
          iconName="search"
          title="저장된 온콜 재현 계획이 없습니다"
          description="위 양식에서 장애 내용을 입력하면 이전 커밋과 main의 비교 재현 계획을 만듭니다."
          data-testid="oncall-repro-empty"
        />
      ) : (
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-[320px_minmax(0,1fr)]">
          <div className="space-y-2" data-testid="oncall-repro-list">
            {runs.map((plan) => {
              const approval = APPROVAL_META[plan.approvalStatus];
              const severity = SEVERITY_META[plan.severity];
              const isSelected = selectedPlan?.planId === plan.planId;
              return (
                <button
                  key={plan.planId}
                  type="button"
                  onClick={() => setSelectedPlanId(plan.planId)}
                  aria-current={isSelected ? "true" : undefined}
                  data-testid={`oncall-repro-item-${plan.planId}`}
                  className={`w-full rounded-[var(--r-lg)] border p-3 text-left transition-colors ${
                    isSelected ? "border-line-2 bg-s2" : "border-line bg-s1 hover:bg-s2"
                  }`}
                >
                  <div className="flex flex-wrap items-center justify-between gap-1.5">
                    <Badge tone={approval.tone}>{approval.label}</Badge>
                    <Chip tone={severity.tone}>{severity.label}</Chip>
                  </div>
                  <p className="mt-2 line-clamp-2 text-xs font-medium text-fg">{plan.title}</p>
                  <p className="mt-1 font-mono text-3xs text-fg3">
                    {plan.baselineRef} → {plan.targetRef} · {plan.steps.length}단계
                  </p>
                </button>
              );
            })}
          </div>

          {selectedPlan && (
            <Card className="border border-line" data-testid="oncall-repro-detail">
              <CardHeader>
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Badge tone={APPROVAL_META[selectedPlan.approvalStatus].tone}>
                      {APPROVAL_META[selectedPlan.approvalStatus].label}
                    </Badge>
                    <Chip tone={SEVERITY_META[selectedPlan.severity].tone}>
                      심각도 {SEVERITY_META[selectedPlan.severity].label}
                    </Chip>
                    <Chip>
                      {selectedPlan.baselineRef} → {selectedPlan.targetRef}
                    </Chip>
                  </div>
                  {selectedPlan.evidenceReceipt.redactionApplied && (
                    <Chip tone="done">
                      시크릿 {selectedPlan.evidenceReceipt.redactedFieldCount}건 마스킹됨
                    </Chip>
                  )}
                </div>
                <CardTitle className="mt-1">{selectedPlan.title}</CardTitle>
                <CardDescription>{selectedPlan.incidentSummary}</CardDescription>
              </CardHeader>
              <CardContent className="space-y-4">
                {selectedPlan.approvalStatus === "awaiting_owner_approval" && (
                  <Well
                    className="space-y-2.5 border border-line"
                    data-testid="oncall-repro-approval-box"
                  >
                    <p className="text-xs font-medium text-fg">
                      이 읽기 전용 재현 계획을 격리 샌드박스에서 실행하도록 승인할까요?
                    </p>
                    <input
                      type="text"
                      value={decisionReason}
                      onChange={(e) => setDecisionReason(e.target.value)}
                      placeholder="승인·거절 사유 (선택)"
                      data-testid="oncall-repro-decision-reason"
                      className="w-full rounded-[var(--r-md)] border border-line bg-s1 px-3 py-1.5 text-xs text-fg placeholder:text-fg4 focus:outline-none"
                    />
                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        size="sm"
                        disabled={decidingPlanId === selectedPlan.planId}
                        onClick={() => {
                          void onDecidePlan(selectedPlan.planId, "approve", decisionReason).then(
                            () => setDecisionReason(""),
                          );
                        }}
                        data-testid="oncall-repro-approve-btn"
                      >
                        승인
                      </Button>
                      <Button
                        size="sm"
                        variant="outline"
                        disabled={decidingPlanId === selectedPlan.planId}
                        onClick={() => {
                          void onDecidePlan(selectedPlan.planId, "reject", decisionReason).then(
                            () => setDecisionReason(""),
                          );
                        }}
                        data-testid="oncall-repro-reject-btn"
                      >
                        거절
                      </Button>
                    </div>
                  </Well>
                )}

                <div className="space-y-2">
                  <h3 className="text-xs font-semibold text-fg">
                    읽기 전용 재현 단계 ({selectedPlan.steps.length})
                  </h3>
                  <ol className="space-y-2" data-testid="oncall-repro-steps">
                    {selectedPlan.steps.map((step) => (
                      <li
                        key={step.id}
                        className="rounded-[var(--r-md)] border border-line bg-s2 px-3 py-2.5 text-xs"
                      >
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="font-medium text-fg">
                            {step.stepIndex}. {step.title}
                          </span>
                          <span className="font-mono text-3xs text-fg3">
                            최대 {step.maxDurationSec}초 · 읽기 전용
                          </span>
                        </div>
                        <p className="mt-1 text-2xs text-fg3">{step.actionSummary}</p>
                      </li>
                    ))}
                  </ol>
                </div>

                <details
                  className="rounded-[var(--r-md)] border border-line bg-s2 px-3.5 py-2.5 text-xs text-fg2"
                  data-testid="oncall-repro-diagnostics"
                >
                  <summary className="cursor-pointer font-medium text-fg">
                    진단 및 증거 영수증
                  </summary>
                  <div className="mt-2.5">
                    <KeyValueList
                      items={[
                        { key: "planId", label: "계획 ID", value: selectedPlan.planId },
                        {
                          key: "sha",
                          label: "사양 해시",
                          value: selectedPlan.evidenceReceipt.specSha256,
                        },
                        {
                          key: "paid",
                          label: "유료 모델 호출",
                          value: String(selectedPlan.evidenceReceipt.paidLlmCalls),
                        },
                        {
                          key: "verified",
                          label: "검증 완료 범위",
                          value: selectedPlan.evidenceReceipt.verifiedScope.join(", "),
                        },
                        {
                          key: "unverified",
                          label: "미검증 범위",
                          value: selectedPlan.evidenceReceipt.unverifiedScope.join(", "),
                        },
                      ]}
                    />
                  </div>
                </details>
              </CardContent>
            </Card>
          )}
        </div>
      )}
    </div>
  );
}
