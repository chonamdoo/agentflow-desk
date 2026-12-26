import { useState } from "react";
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Chip,
  DsIcon,
  type DsStatusTone,
  EmptyView,
  Input,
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
} from "./health-studio-api";
import { OncallReproForm } from "./oncall-repro-form";
import { OncallReproRun } from "./oncall-repro-run";

const APPROVAL_META: Readonly<
  Record<ReproApprovalStatus, { readonly label: string; readonly tone: DsStatusTone }>
> = {
  awaiting_owner_approval: { label: "사람 승인 대기", tone: "needs" },
  approved_for_sandbox: { label: "계획 승인됨", tone: "done" },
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

export interface OncallReproPanelProps {
  readonly data: OncallReproRunsResponse | null;
  readonly loading: boolean;
  readonly error: string | null;
  readonly loadError?: string | null;
  readonly decisionError?: string | null;
  readonly submitting: boolean;
  readonly decidingPlanId: string | null;
  readonly onCreatePlan: (input: CreateReproPlanInput) => Promise<OncallReproPlan | null>;
  readonly onDecidePlan: (
    planId: string,
    decision: "approve" | "reject",
    reason?: string,
  ) => Promise<boolean>;
  readonly onRunChanged: () => Promise<unknown>;
}

export function OncallReproPanel({
  data,
  loading,
  error,
  loadError = null,
  decisionError = null,
  submitting,
  decidingPlanId,
  onCreatePlan,
  onDecidePlan,
  onRunChanged,
}: OncallReproPanelProps) {
  const [selectedPlanId, setSelectedPlanId] = useState<string | null>(null);
  const [decisionReasons, setDecisionReasons] = useState<Readonly<Record<string, string>>>({});

  const runs = data?.runs ?? [];
  const selectedPlan = runs.find((run) => run.planId === selectedPlanId) ?? runs[0] ?? null;
  const activeReason = selectedPlan ? (decisionReasons[selectedPlan.planId] ?? "") : "";

  if (loading && !data) {
    return (
      <div className="space-y-4" data-testid="health-studio-repro-loading">
        <RowSkeleton count={2} />
      </div>
    );
  }

  if (loadError && !data) {
    return (
      <EmptyView
        iconName="warn"
        title="온콜 자동 재현을 사용할 수 없습니다"
        description={loadError}
        data-testid="health-studio-repro-error"
      />
    );
  }

  function updateReason(planId: string, value: string) {
    setDecisionReasons((prev) => ({ ...prev, [planId]: value }));
  }

  async function handleDecision(planId: string, decision: "approve" | "reject") {
    const ok = await onDecidePlan(planId, decision, decisionReasons[planId] ?? "");
    if (ok) {
      setDecisionReasons((prev) => {
        const next = { ...prev };
        delete next[planId];
        return next;
      });
    }
  }

  return (
    <div className="space-y-5" data-testid="health-studio-repro-panel">
      <Well
        tone="needs"
        className="flex items-start gap-2.5 border border-line text-xs text-fg2"
        data-testid="oncall-repro-safety-banner"
      >
        <DsIcon name="shield" size={16} className="mt-0.5 shrink-0 text-[var(--needs)]" />
        <span>
          온콜 자동 재현은 저장소·원장을 수정하지 않습니다. 승인만으로 실행되지 않으며, Android·iOS
          계획은 승인 뒤 QA 노드를 골라 직접 실행합니다. 민감 정보는 저장 전에 마스킹되며, 재현
          결과는 완료 판정이나 PR 머지 승인을 대신하지 않습니다.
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
          <StatCard label="계획 승인됨" value={data.approved} data-testid="repro-stat-approved" />
          <StatCard label="거절됨" value={data.rejected} data-testid="repro-stat-rejected" />
        </div>
      )}

      <OncallReproForm
        submitting={submitting}
        error={error}
        onCreatePlan={onCreatePlan}
        onCreated={(created) => setSelectedPlanId(created.planId)}
      />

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
                      이 읽기 전용 재현 계획을 승인할까요? 승인만으로 실행되지는 않습니다.
                    </p>
                    <Input
                      type="text"
                      value={activeReason}
                      onChange={(e) => updateReason(selectedPlan.planId, e.target.value)}
                      placeholder="승인·거절 사유 (선택)"
                      data-testid="oncall-repro-decision-reason"
                    />
                    {decisionError && (
                      <Well
                        tone="failed"
                        role="alert"
                        className="px-3 py-2 text-xs text-fg"
                        data-testid="oncall-repro-decision-error"
                      >
                        {decisionError}
                      </Well>
                    )}
                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        size="sm"
                        disabled={decidingPlanId === selectedPlan.planId}
                        onClick={() => void handleDecision(selectedPlan.planId, "approve")}
                        data-testid="oncall-repro-approve-btn"
                      >
                        승인 기록
                      </Button>
                      <Button
                        size="sm"
                        variant="outline"
                        disabled={decidingPlanId === selectedPlan.planId}
                        onClick={() => void handleDecision(selectedPlan.planId, "reject")}
                        data-testid="oncall-repro-reject-btn"
                      >
                        거절
                      </Button>
                    </div>
                  </Well>
                )}

                {selectedPlan.approvalStatus !== "awaiting_owner_approval" &&
                  (selectedPlan.decisionActor || selectedPlan.decisionReason) && (
                    <Well
                      tone={APPROVAL_META[selectedPlan.approvalStatus].tone}
                      className="space-y-1 border border-line text-xs text-fg2"
                      data-testid="oncall-repro-decision-summary"
                    >
                      <p className="font-medium text-fg">
                        {APPROVAL_META[selectedPlan.approvalStatus].label}
                        {selectedPlan.decisionActor ? ` · ${selectedPlan.decisionActor}` : ""}
                      </p>
                      {selectedPlan.decisionReason && <p>{selectedPlan.decisionReason}</p>}
                    </Well>
                  )}

                <OncallReproRun
                  key={selectedPlan.planId}
                  plan={selectedPlan}
                  onChanged={onRunChanged}
                />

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
