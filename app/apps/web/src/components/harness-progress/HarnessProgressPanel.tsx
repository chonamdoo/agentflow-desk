import {
  DEFAULT_VISIBLE_SUBAGENTS,
  type HarnessChildEntry,
  type HarnessChildStatus,
  type HarnessPlanItemStatus,
  type HarnessRunProgressSnapshot,
  type HarnessSupportState,
} from "@codeden/contracts";
import {
  AlertTriangle,
  Bot,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Circle,
  HelpCircle,
  ListTodo,
  Loader2,
  Lock,
  ShieldCheck,
  XCircle,
} from "lucide-react";
import { useState } from "react";
import { cn } from "@/lib/utils";

const SUPPORT_STATE_LABELS: Readonly<Record<HarnessSupportState, string>> = {
  supported: "수신 중",
  unsupported: "미지원",
  not_yet_received: "아직 미수신",
  disconnected_last_observed: "연결 끊김 · 마지막 관측",
  external_only_policy: "정책상 외부 전용",
  unverified_no_mapping: "대응표 없음(미검증)",
  syncing_last_observed: "동기화 중 · 마지막 관측",
};

const CHILD_STATUS_LABELS: Readonly<Record<HarnessChildStatus, string>> = {
  running: "실행 중",
  idle: "대기(idle)",
  discovered: "발견",
  completed: "완료",
  failed: "실패",
  interrupted: "중단됨",
  last_observed: "마지막 관측",
  previous_connection: "이전 연결",
  order_uncertain: "순서 불명",
  unknown: "미확인",
};

function supportStateBadgeClass(state: HarnessSupportState): string {
  switch (state) {
    case "supported":
      return "border-status-running/30 bg-status-running/10 text-status-running";
    case "external_only_policy":
      return "border-border bg-muted/60 text-muted-foreground";
    case "disconnected_last_observed":
    case "syncing_last_observed":
      return "border-status-waiting/30 bg-status-waiting/10 text-status-waiting";
    case "unsupported":
    case "unverified_no_mapping":
    case "not_yet_received":
      return "border-border bg-muted/40 text-muted-foreground";
  }
}

function childStatusBadgeClass(status: HarnessChildStatus): string {
  switch (status) {
    case "running":
      return "border-status-running/30 bg-status-running/10 text-status-running";
    case "completed":
      return "border-status-done/30 bg-status-done/10 text-status-done";
    case "failed":
    case "interrupted":
      return "border-status-failed/30 bg-status-failed/10 text-status-failed";
    case "idle":
    case "discovered":
    case "last_observed":
    case "order_uncertain":
      return "border-status-waiting/30 bg-status-waiting/10 text-status-waiting";
    case "previous_connection":
    case "unknown":
      return "border-border bg-muted/40 text-muted-foreground";
  }
}

function PlanStatusIcon({ status }: { status: HarnessPlanItemStatus }) {
  if (status === "completed") {
    return <CheckCircle2 className="mt-0.5 size-3.5 shrink-0 text-status-done" />;
  }
  if (status === "in_progress") {
    return <Loader2 className="mt-0.5 size-3.5 shrink-0 animate-spin text-status-running" />;
  }
  if (status === "unknown") {
    return <HelpCircle className="mt-0.5 size-3.5 shrink-0 text-status-waiting" />;
  }
  return <Circle className="mt-0.5 size-3.5 shrink-0 text-muted-foreground/50" />;
}

function ChildStatusIcon({ status }: { status: HarnessChildStatus }) {
  if (status === "running") {
    return <Loader2 className="size-3 shrink-0 animate-spin text-status-running" />;
  }
  if (status === "completed") {
    return <CheckCircle2 className="size-3 shrink-0 text-status-done" />;
  }
  if (status === "failed" || status === "interrupted") {
    return <XCircle className="size-3 shrink-0 text-status-failed" />;
  }
  if (status === "order_uncertain" || status === "last_observed") {
    return <AlertTriangle className="size-3 shrink-0 text-status-waiting" />;
  }
  return <HelpCircle className="size-3 shrink-0 text-muted-foreground" />;
}

function SubagentRow({
  entry,
  expanded,
  onToggle,
}: {
  entry: HarnessChildEntry;
  expanded: boolean;
  onToggle: () => void;
}) {
  return (
    <li className="rounded-lg border border-border/70 bg-background/50">
      <button
        type="button"
        onClick={onToggle}
        data-testid={`subagent-row-${entry.childId}`}
        className="flex w-full items-center gap-2 px-2.5 py-1.5 text-left text-xs hover:bg-muted/30"
      >
        <ChildStatusIcon status={entry.status} />
        <span className="min-w-0 flex-1 truncate font-medium text-foreground">
          {entry.displayName}
        </span>
        <span className="shrink-0 font-mono text-3xs text-muted-foreground">
          {`#${entry.shortIdTag}`}
        </span>
        {entry.role && (
          <span className="shrink-0 rounded bg-muted px-1.5 py-px font-mono text-3xs text-muted-foreground">
            {entry.role}
          </span>
        )}
        <span
          className={cn(
            "shrink-0 rounded border px-1.5 py-px text-3xs font-medium",
            childStatusBadgeClass(entry.status),
          )}
        >
          {CHILD_STATUS_LABELS[entry.status]}
        </span>
      </button>
      {expanded && (
        <div
          data-testid={`subagent-detail-${entry.childId}`}
          className="grid grid-cols-2 gap-x-3 gap-y-1 border-t border-border/50 px-3 py-2 text-2xs text-muted-foreground"
        >
          <div>
            <span>ID: </span>
            <span className="font-mono text-foreground">{entry.childId}</span>
          </div>
          <div>
            <span>연결 세대: </span>
            <span className="font-mono text-foreground">epoch {entry.epoch}</span>
          </div>
          <div>
            <span>마지막 관측: </span>
            <span className="font-mono text-foreground">{entry.lastObservedAt}</span>
          </div>
          <div>
            <span>프로바이더 버전: </span>
            <span className="font-mono text-foreground">{entry.providerVersion ?? "미확인"}</span>
          </div>
        </div>
      )}
    </li>
  );
}

export function HarnessProgressPanel({
  snapshot,
  className,
}: {
  snapshot: HarnessRunProgressSnapshot;
  className?: string;
}) {
  const [phaseOverrides, setPhaseOverrides] = useState<Record<string, boolean>>({});
  const [showAllChildren, setShowAllChildren] = useState(false);
  const [expandedChildKeys, setExpandedChildKeys] = useState<Record<string, boolean>>({});

  const isExternalOnly = snapshot.supportState === "external_only_policy";
  const allPlanDone =
    snapshot.plan.totalCount !== null &&
    snapshot.plan.totalCount > 0 &&
    snapshot.plan.completedCount === snapshot.plan.totalCount;

  const visibleChildren = showAllChildren
    ? snapshot.children.entries
    : snapshot.children.entries.slice(0, DEFAULT_VISIBLE_SUBAGENTS);
  const hiddenChildrenCount = Math.max(
    0,
    snapshot.children.entries.length - visibleChildren.length,
  );

  const togglePhase = (phaseId: string, currentlyExpanded: boolean) => {
    setPhaseOverrides((prev) => ({ ...prev, [phaseId]: !currentlyExpanded }));
  };

  const toggleChildDetail = (key: string) => {
    setExpandedChildKeys((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  return (
    <section
      data-testid="harness-progress-panel"
      className={cn(
        "space-y-3 rounded-xl border border-border bg-card p-3.5 text-foreground",
        className,
      )}
    >
      <header className="flex flex-wrap items-center gap-2 border-b border-border/60 pb-2.5">
        <span className="font-mono text-xs font-semibold">{snapshot.managedRun.runId}</span>
        <span className="rounded bg-muted px-1.5 py-0.5 font-mono text-3xs uppercase text-muted-foreground">
          {snapshot.provider}
        </span>
        <span
          data-testid="managed-run-completion-badge"
          className={cn(
            "inline-flex items-center gap-1 rounded border px-1.5 py-0.5 text-3xs font-medium",
            snapshot.managedRun.runDoneVerified
              ? "border-status-done/30 bg-status-done/10 text-status-done"
              : "border-border bg-muted/40 text-muted-foreground",
          )}
        >
          <ShieldCheck className="size-3" />
          {snapshot.managedRun.runDoneVerified ? "af run.done" : "미완료 (run.done 대기)"}
        </span>
        <span
          data-testid="managed-capacity-badge"
          className="rounded border border-border/60 bg-background/60 px-1.5 py-0.5 text-3xs text-muted-foreground tabular-nums"
        >
          관리 슬롯 {snapshot.managedRun.capacityCounted}
        </span>
        <span
          data-testid="harness-support-state"
          className={cn(
            "ml-auto inline-flex items-center gap-1 rounded border px-1.5 py-0.5 text-3xs font-medium",
            supportStateBadgeClass(snapshot.supportState),
          )}
        >
          {isExternalOnly && <Lock className="size-3" />}
          {SUPPORT_STATE_LABELS[snapshot.supportState]}
        </span>
      </header>

      {snapshot.compositeModel && (
        <div
          data-testid="composite-model-meta"
          className="flex flex-wrap items-center gap-2 rounded-lg border border-border/60 bg-muted/30 px-2.5 py-1.5 text-2xs text-muted-foreground"
        >
          {snapshot.compositeModel.requestedModel && (
            <span>
              설정/요청 모델:{" "}
              <strong className="font-mono text-foreground">
                {snapshot.compositeModel.requestedModel}
              </strong>
            </span>
          )}
          {snapshot.compositeModel.isCompositeOrchestrator && (
            <span className="rounded bg-secondary px-1.5 py-px text-3xs text-secondary-foreground">
              합성 모델 (독립 리뷰 {snapshot.compositeModel.independentReviewSlotsSatisfied})
            </span>
          )}
        </div>
      )}

      {isExternalOnly ? (
        <div
          data-testid="external-only-notice"
          className="rounded-lg border border-border/70 bg-muted/20 px-3 py-2.5 text-xs text-muted-foreground"
        >
          정책상 외부 전용 하네스입니다. 라이브 TODO·하위 에이전트 수치나 실행 영수증을 수집하지
          않으며, 공식 터미널의 외부 결과만 별도 참조합니다.
        </div>
      ) : (
        <>
          <div data-testid="harness-plan-section" className="space-y-2">
            <div className="flex items-center gap-2">
              <ListTodo className="size-3.5 text-muted-foreground" />
              <span className="text-xs font-medium">Provider Plan</span>
              {snapshot.plan.totalCount !== null && snapshot.plan.completedCount !== null ? (
                <span
                  data-testid="harness-plan-counts"
                  className="ml-auto text-2xs text-muted-foreground tabular-nums"
                >
                  {snapshot.plan.completedCount}/{snapshot.plan.totalCount}
                </span>
              ) : (
                <span
                  data-testid="harness-plan-state-label"
                  className="ml-auto text-2xs text-muted-foreground"
                >
                  {SUPPORT_STATE_LABELS[snapshot.plan.supportState]}
                </span>
              )}
            </div>

            {allPlanDone && !snapshot.managedRun.runDoneVerified && (
              <div
                data-testid="plan-not-run-done-notice"
                className="rounded-lg border border-status-waiting/30 bg-status-waiting/10 px-2.5 py-1.5 text-2xs text-status-waiting"
              >
                하네스 TODO가 모두 끝나도 af run.done 전까지 프로젝트 카드는 미완료입니다.
              </div>
            )}

            {snapshot.plan.phases.length > 0 ? (
              <div className="space-y-1.5">
                {snapshot.plan.phases.map((phase) => {
                  const isExpanded = phaseOverrides[phase.phaseId] ?? phase.active;
                  return (
                    <div
                      key={phase.phaseId}
                      className="rounded-lg border border-border/60 bg-background/40"
                    >
                      <button
                        type="button"
                        onClick={() => togglePhase(phase.phaseId, isExpanded)}
                        data-testid={`plan-phase-toggle-${phase.phaseId}`}
                        className="flex w-full items-center gap-1.5 px-2.5 py-1.5 text-left text-xs hover:bg-muted/30"
                      >
                        {isExpanded ? (
                          <ChevronDown className="size-3.5 text-muted-foreground" />
                        ) : (
                          <ChevronRight className="size-3.5 text-muted-foreground" />
                        )}
                        <span className="min-w-0 flex-1 truncate font-medium">{phase.title}</span>
                        <span className="text-2xs text-muted-foreground tabular-nums">
                          {phase.completedCount}/{phase.totalCount}
                        </span>
                      </button>
                      {isExpanded && (
                        <ul className="space-y-1 border-t border-border/50 px-3 py-2">
                          {phase.items.map((item, idx) => (
                            <li
                              key={item.itemId ?? `${phase.phaseId}-${idx}-${item.label}`}
                              className="flex items-start gap-2 text-xs"
                            >
                              <PlanStatusIcon status={item.status} />
                              <span
                                className={cn(
                                  "min-w-0 flex-1 wrap-break-word",
                                  item.status === "completed" &&
                                    "text-muted-foreground line-through",
                                )}
                              >
                                {item.label}
                              </span>
                              {item.status === "unknown" && (
                                <span className="shrink-0 rounded bg-status-waiting/15 px-1.5 py-px text-3xs text-status-waiting">
                                  미확인
                                </span>
                              )}
                            </li>
                          ))}
                        </ul>
                      )}
                    </div>
                  );
                })}
              </div>
            ) : (
              <div className="rounded-lg border border-dashed border-border/70 px-2.5 py-2 text-2xs text-muted-foreground">
                {snapshot.plan.authoritativeEmpty
                  ? "관측된 계획 항목 0건"
                  : SUPPORT_STATE_LABELS[snapshot.plan.supportState]}
              </div>
            )}
          </div>

          <div
            data-testid="harness-subagents-section"
            className="space-y-2 border-t border-border/60 pt-2.5"
          >
            <div className="flex flex-wrap items-center gap-2">
              <Bot className="size-3.5 text-muted-foreground" />
              <span data-testid="subagents-header" className="text-xs font-medium">
                {snapshot.children.runningCount !== null
                  ? snapshot.children.unconfirmedCount > 0
                    ? `Subagents · 실행 확인 ${snapshot.children.runningCount} · 상태 미확인 ${snapshot.children.unconfirmedCount}`
                    : `Subagents · ${snapshot.children.runningCount} running`
                  : `Subagents · ${SUPPORT_STATE_LABELS[snapshot.children.supportState]}`}
              </span>
              {snapshot.children.previousConnectionCount > 0 && (
                <span className="ml-auto text-3xs text-muted-foreground tabular-nums">
                  이전 연결 {snapshot.children.previousConnectionCount}
                </span>
              )}
            </div>

            {visibleChildren.length > 0 ? (
              <div className="space-y-1.5">
                <ul className="space-y-1">
                  {visibleChildren.map((entry) => (
                    <SubagentRow
                      key={entry.key}
                      entry={entry}
                      expanded={Boolean(expandedChildKeys[entry.key])}
                      onToggle={() => toggleChildDetail(entry.key)}
                    />
                  ))}
                </ul>
                {(hiddenChildrenCount > 0 || showAllChildren) &&
                  snapshot.children.entries.length > DEFAULT_VISIBLE_SUBAGENTS && (
                    <button
                      type="button"
                      data-testid="subagents-expand-toggle"
                      onClick={() => setShowAllChildren((prev) => !prev)}
                      className="w-full rounded-lg border border-border/60 py-1 text-2xs text-muted-foreground hover:bg-muted/30 hover:text-foreground"
                    >
                      {showAllChildren ? "접기" : `${hiddenChildrenCount} more — expand`}
                    </button>
                  )}
              </div>
            ) : (
              <div className="rounded-lg border border-dashed border-border/70 px-2.5 py-2 text-2xs text-muted-foreground">
                {snapshot.children.authoritativeEmpty
                  ? "관측된 하위 에이전트 0건"
                  : SUPPORT_STATE_LABELS[snapshot.children.supportState]}
              </div>
            )}
          </div>
        </>
      )}
    </section>
  );
}
