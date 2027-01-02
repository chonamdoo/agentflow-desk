import type {
  WorkflowTrialEffect,
  WorkflowTrialReceipt,
  WorkflowTrialRecord,
  WorkflowTrialStep,
  WorkflowTrialToolCatalog,
} from "@codeden/contracts/bots";
import { Ellipsis } from "lucide-react";
import { useState } from "react";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useI18n } from "@/lib/i18n";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  ToneBadge,
  type ToneKey,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import type { WorkflowDefinitionRecordWeb } from "./bot-templates-api";

export interface WorkflowTrialPanelProps {
  readonly canMutate: boolean;
  readonly blockedByGuard: boolean;
  readonly definitions: readonly WorkflowDefinitionRecordWeb[];
  readonly trial: WorkflowTrialRecord | null;
  readonly toolCatalog: WorkflowTrialToolCatalog | null;
  readonly toolsLoading: boolean;
  readonly busy: boolean;
  readonly cancelling: boolean;
  readonly errorMsg: string | null;
  readonly noticeMsg: string | null;
  readonly runImmediately: boolean;
  readonly onRunImmediatelyChange: (value: boolean) => void;
  readonly onLoadTools: () => void;
  readonly onStartTrial: (workflow: WorkflowDefinitionRecordWeb) => void;
  readonly onInspectTrialById: (trialId: string) => void;
  readonly onConfirmTrial: () => void;
  readonly onCancelTrial: () => void;
  readonly onAdoptTrial: () => void;
  readonly onDeleteTrial: () => void;
  readonly onClearTrial: () => void;
}

const ACTIVE_TRIAL_STATUSES = new Set(["drafting", "running", "repairing", "confirming"]);

function resolveTrialStatusBadge(
  status: string,
  lang: "ko" | "en",
): { readonly tone: ToneKey; readonly label: string } {
  switch (status) {
    case "awaiting_confirmation":
      return {
        tone: "needs",
        label: lang === "ko" ? "확인 대기" : "Awaiting confirmation",
      };
    case "drafting":
    case "running":
    case "repairing":
    case "confirming":
      return {
        tone: "running",
        label: lang === "ko" ? "시범 실행 중" : "Trial running",
      };
    case "passed":
      return {
        tone: "done",
        label: lang === "ko" ? "시범 통과" : "Passed",
      };
    case "adopted":
      return {
        tone: "done",
        label: lang === "ko" ? "반영 완료" : "Adopted",
      };
    case "needs_human_review":
      return {
        tone: "needs",
        label: lang === "ko" ? "사람 확인 필요" : "Needs review",
      };
    case "exhausted":
      return {
        tone: "failed",
        label: lang === "ko" ? "예산 소진" : "Budget exhausted",
      };
    case "expired":
      return {
        tone: "failed",
        label: lang === "ko" ? "시간 초과" : "Timed out",
      };
    case "blocked":
      return {
        tone: "failed",
        label: lang === "ko" ? "도구 차단" : "Blocked",
      };
    case "cancelled":
      return {
        tone: "idle",
        label: lang === "ko" ? "취소됨" : "Cancelled",
      };
    case "interrupted":
      return {
        tone: "needs",
        label: lang === "ko" ? "서버 재시작으로 중단됨" : "Interrupted by restart",
      };
    case "failed":
      return {
        tone: "failed",
        label: lang === "ko" ? "실패" : "Failed",
      };
    default:
      return {
        tone: "needs",
        label: status,
      };
  }
}

function formatTrialReasonCode(
  reasonCode: string | null | undefined,
  lang: "ko" | "en",
): string | null {
  if (!reasonCode) return null;
  if (lang === "ko") {
    switch (reasonCode) {
      case "trial_timeout":
        return "제한 시간이 지나 시범 실행이 종료됐어요.";
      case "workflow_model_limit":
        return "허용된 모델 호출 또는 토큰 예산을 모두 사용했어요.";
      case "cancelled_by_owner":
        return "소유자가 시범 실행을 취소했어요.";
      case "server_restarted":
        return "서버 재시작으로 미완료 시범 실행이 안전하게 중단됐어요.";
      case "invariant_violation":
        return "잠긴 보호 규칙을 지키지 못해 중단됐어요.";
      case "acceptance_failed":
        return "종료 검증 조건을 통과하지 못했어요.";
      case "human_judgement_required":
        return "사람의 확인이 필요한 단계가 남아 있어요.";
      case "policy_or_tools_changed":
        return "실행 중 정책이나 도구 목록이 바뀌어 결과를 폐기했어요.";
      case "E_TRIAL_TOOL_BLOCKED":
        return "시범 실행에서 허용되지 않은 도구 호출이 차단됐어요.";
      default:
        return reasonCode;
    }
  }
  switch (reasonCode) {
    case "trial_timeout":
      return "The trial stopped after reaching its time limit.";
    case "workflow_model_limit":
      return "The model call or token budget was exhausted.";
    case "cancelled_by_owner":
      return "Cancelled by the owner.";
    case "server_restarted":
      return "Interrupted safely when the server restarted.";
    case "invariant_violation":
      return "Stopped because a locked protection rule was violated.";
    case "acceptance_failed":
      return "Acceptance checks did not pass.";
    case "human_judgement_required":
      return "Human judgement is required before adopting.";
    case "policy_or_tools_changed":
      return "Discarded because policy or allowed tools changed during the run.";
    case "E_TRIAL_TOOL_BLOCKED":
      return "Blocked by the trial tool fence.";
    default:
      return reasonCode;
  }
}

export function formatWorkflowStepKindLabel(kind: string, lang: "ko" | "en"): string {
  if (lang === "ko") {
    switch (kind) {
      case "check":
        return "사전 확인";
      case "file":
        return "파일 처리";
      case "tabular_query":
        return "표 데이터 조회";
      case "extract":
        return "값 추출";
      case "connector_read":
        return "연결 자료 조회";
      case "decide_rule":
        return "분기 규칙";
      case "code":
        return "읽기 전용 명령";
      case "ai":
        return "모델 단계";
      case "bot_turn":
        return "봇 한 번 답변";
      case "review":
        return "검토 요청";
      case "ask_owner":
        return "사람에게 묻기";
      case "delegate_af":
        return "코드 작업 위임";
      default:
        return `알 수 없는 단계 (${kind})`;
    }
  }
  switch (kind) {
    case "check":
      return "Pre-check";
    case "file":
      return "File step";
    case "tabular_query":
      return "Table query";
    case "extract":
      return "Extract value";
    case "connector_read":
      return "Connector read";
    case "decide_rule":
      return "Branch rule";
    case "code":
      return "Read-only command";
    case "ai":
      return "Model step";
    case "bot_turn":
      return "Single bot turn";
    case "review":
      return "Review";
    case "ask_owner":
      return "Ask owner";
    case "delegate_af":
      return "Coding delegation";
    default:
      return `Unknown step (${kind})`;
  }
}

function formatTrialEvidenceLabel(evidence: string, lang: "ko" | "en"): string {
  if (lang === "ko") {
    switch (evidence) {
      case "real":
        return "실제 실행";
      case "pure":
        return "규칙 계산";
      case "overlay":
        return "임시 사본";
      case "assumed":
        return "가정 응답";
      case "simulated":
        return "모의 실행";
      case "skipped":
        return "건너뜀";
      case "blocked":
        return "차단됨";
      default:
        return evidence;
    }
  }
  switch (evidence) {
    case "real":
      return "Real";
    case "pure":
      return "Computed";
    case "overlay":
      return "Overlay copy";
    case "assumed":
      return "Assumed";
    case "simulated":
      return "Simulated";
    case "skipped":
      return "Skipped";
    case "blocked":
      return "Blocked";
    default:
      return evidence;
  }
}

function formatToolModeLabel(mode: string, lang: "ko" | "en"): string {
  if (lang === "ko") {
    switch (mode) {
      case "real":
        return "실제 허용";
      case "overlay":
        return "임시 사본만";
      case "pure":
        return "순수 계산";
      case "assumed":
        return "가정 응답";
      case "simulated":
        return "모의 기록";
      case "blocked":
        return "차단";
      default:
        return mode;
    }
  }
  switch (mode) {
    case "real":
      return "Real";
    case "overlay":
      return "Overlay only";
    case "pure":
      return "Pure";
    case "assumed":
      return "Assumed";
    case "simulated":
      return "Simulated";
    case "blocked":
      return "Blocked";
    default:
      return mode;
  }
}

function formatToolDecisionLabel(decision: string, lang: "ko" | "en"): string {
  if (lang === "ko") {
    switch (decision) {
      case "allow":
        return "허용";
      case "ask":
        return "확인 필요";
      case "deny":
        return "거부";
      default:
        return decision;
    }
  }
  return decision;
}

function formatTriggerProfileLabel(profile: string, lang: "ko" | "en"): string {
  if (lang === "ko") {
    switch (profile) {
      case "manual":
        return "수동 실행";
      case "schedule":
        return "예약 실행";
      case "event":
        return "이벤트 실행";
      case "watch":
        return "감시 실행";
      default:
        return profile;
    }
  }
  switch (profile) {
    case "manual":
      return "Manual";
    case "schedule":
      return "Schedule";
    case "event":
      return "Event";
    case "watch":
      return "Watch";
    default:
      return profile;
  }
}

function formatTrialToolLabel(toolId: string, lang: "ko" | "en"): string {
  if (lang === "ko") {
    switch (toolId) {
      case "workspace.read":
        return "작업 폴더 읽기";
      case "workspace.write":
        return "작업 폴더 쓰기";
      case "data.compute":
        return "규칙·데이터 계산";
      case "model.text":
        return "모델 텍스트 단계";
      case "model.bot_turn":
        return "봇 한 번 답변";
      case "model.read":
        return "모델 조회";
      case "owner.ask":
        return "사람에게 묻기";
      case "model.review":
        return "검토 요청";
      case "af.delegate":
        return "코드 작업 위임";
      default:
        return toolId;
    }
  }
  switch (toolId) {
    case "workspace.read":
      return "Workspace read";
    case "workspace.write":
      return "Workspace write";
    case "data.compute":
      return "Data compute";
    case "model.text":
      return "Model text";
    case "model.bot_turn":
      return "Single bot turn";
    case "model.read":
      return "Model read";
    case "owner.ask":
      return "Ask owner";
    case "model.review":
      return "Model review";
    case "af.delegate":
      return "Coding delegation";
    default:
      return toolId;
  }
}

function formatTrialEffectKindLabel(effectKind: string, lang: "ko" | "en"): string {
  if (lang === "ko") {
    switch (effectKind) {
      case "file.write":
        return "파일 쓰기";
      case "file.read":
        return "파일 읽기";
      case "delegate_af":
      case "af.delegate":
        return "코드 작업 위임";
      case "message.send":
      case "channel.send":
        return "메시지 발송";
      case "connector.write":
        return "외부 연결 쓰기";
      default:
        return effectKind;
    }
  }
  switch (effectKind) {
    case "file.write":
      return "File write";
    case "file.read":
      return "File read";
    case "delegate_af":
    case "af.delegate":
      return "Coding delegation";
    case "message.send":
    case "channel.send":
      return "Message send";
    case "connector.write":
      return "Connector write";
    default:
      return effectKind;
  }
}

function formatReceiptVerdict(verdict: string, lang: "ko" | "en"): string {
  if (verdict === "passed_with_simulation") {
    return lang === "ko" ? "실제 모델 응답 포함 확인" : "Verified with model response";
  }
  if (verdict === "passed_wiring_only") {
    return lang === "ko" ? "배선·규칙 검사 통과" : "Wiring and rules check passed";
  }
  return verdict;
}

function formatTrialStepStateLabel(state: string, lang: "ko" | "en"): string {
  if (lang === "ko") {
    switch (state) {
      case "succeeded":
        return "완료";
      case "failed":
        return "실패";
      case "blocked":
        return "차단됨";
      case "skipped":
        return "건너뜀";
      case "running":
        return "실행 중";
      case "not_run":
        return "실행 안 함";
      case "cancelled":
        return "취소됨";
      default:
        return state;
    }
  }
  switch (state) {
    case "succeeded":
      return "Succeeded";
    case "failed":
      return "Failed";
    case "blocked":
      return "Blocked";
    case "skipped":
      return "Skipped";
    case "running":
      return "Running";
    case "not_run":
      return "Not run";
    case "cancelled":
      return "Cancelled";
    default:
      return state;
  }
}

function formatReceiptStatus(
  receipt: WorkflowTrialReceipt,
  lang: "ko" | "en",
): { readonly tone: ToneKey; readonly label: string } {
  if (receipt.consumed) {
    return {
      tone: "done",
      label: lang === "ko" ? "반영 완료" : "Applied",
    };
  }
  if (receipt.status === "expired") {
    return {
      tone: "failed",
      label: lang === "ko" ? "만료됨" : "Expired",
    };
  }
  if (receipt.status === "stale") {
    return {
      tone: "needs",
      label: lang === "ko" ? "다시 확인 필요" : "Stale",
    };
  }
  return {
    tone: "done",
    label: lang === "ko" ? "유효한 시범 영수증" : "Valid trial receipt",
  };
}

function isSimulatedStep(
  step: WorkflowTrialStep,
  effectsForStep: readonly WorkflowTrialEffect[],
): boolean {
  return step.evidence === "simulated" || step.evidence === "overlay" || effectsForStep.length > 0;
}

export function WorkflowTrialPanel({
  canMutate,
  blockedByGuard,
  definitions,
  trial,
  toolCatalog,
  toolsLoading,
  busy,
  cancelling,
  errorMsg,
  noticeMsg,
  runImmediately,
  onRunImmediatelyChange,
  onLoadTools,
  onStartTrial,
  onInspectTrialById,
  onConfirmTrial,
  onCancelTrial,
  onAdoptTrial,
  onDeleteTrial,
  onClearTrial,
}: WorkflowTrialPanelProps) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const [lookupId, setLookupId] = useState("");
  const [moreMenuOpen, setMoreMenuOpen] = useState(false);
  const isActive = trial ? ACTIVE_TRIAL_STATUSES.has(trial.status) : false;
  const canConfirm = Boolean(
    canMutate &&
      !blockedByGuard &&
      trial?.status === "awaiting_confirmation" &&
      trial.lockedSpecSha256,
  );
  const canCancel = Boolean(
    canMutate &&
      trial &&
      (isActive || trial.status === "awaiting_confirmation" || trial.status === "passed"),
  );
  const receipt = trial?.verifiedTrialReceipt ?? null;
  const canAdopt = Boolean(
    canMutate &&
      !blockedByGuard &&
      trial?.status === "passed" &&
      receipt &&
      !receipt.consumed &&
      !receipt.adoptionExpired &&
      receipt.status === "valid",
  );
  const canDelete = Boolean(canMutate && trial && !isActive);

  return (
    <div
      data-testid="workflow-trial-section"
      className="flex flex-col gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-[var(--s2_5u)] text-[length:var(--t-2xs)]"
    >
      <div className="flex flex-wrap items-center justify-between gap-[var(--s1_5u)]">
        <span className="font-semibold text-foreground">
          {isKo ? "격리 시범 실행" : "Isolated workflow trial"}
        </span>
        {canMutate ? (
          <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
            <label className="inline-flex cursor-pointer items-center gap-[var(--s1u)] text-muted-foreground">
              <input
                type="checkbox"
                data-testid="workflow-trial-run-immediately"
                checked={runImmediately}
                onChange={(e) => onRunImmediatelyChange(e.target.checked)}
              />
              <span>{isKo ? "즉시 실행" : "Run immediately"}</span>
            </label>
            <button
              type="button"
              data-testid="workflow-trial-load-tools-btn"
              disabled={toolsLoading || busy || cancelling}
              onClick={onLoadTools}
              className={`${AF_BTN_SECONDARY} px-[var(--s2u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)]`}
            >
              {toolsLoading
                ? isKo
                  ? "도구 확인 중..."
                  : "Loading tools..."
                : isKo
                  ? "허용 도구 확인"
                  : "Inspect tools"}
            </button>
          </div>
        ) : (
          <ToneBadge tone="idle" testId="workflow-trial-readonly-badge">
            {isKo ? "읽기 전용" : "Read only"}
          </ToneBadge>
        )}
      </div>

      {!canMutate ? (
        <p data-testid="workflow-trial-readonly-notice" className="text-muted-foreground">
          {isKo
            ? "모바일·읽기 전용 연결에서는 시범 실행 변경과 도구 조작이 잠겨 있어요. 저장된 시범 요약만 확인할 수 있어요."
            : "Trial mutations and tool controls are locked in mobile or read-only sessions. You can inspect saved trial summaries."}
        </p>
      ) : null}

      {errorMsg ? (
        <div
          role="alert"
          data-testid="workflow-trial-error"
          style={toneSurfaceStyle()}
          className="rounded-[var(--r-md)] px-[var(--s2_5u)] py-[var(--s1_5u)] text-[var(--failed,var(--status-failed))]"
        >
          {errorMsg}
        </div>
      ) : null}

      {noticeMsg ? (
        <div
          role="status"
          data-testid="workflow-trial-notice"
          style={toneSurfaceStyle()}
          className="rounded-[var(--r-md)] px-[var(--s2_5u)] py-[var(--s1_5u)] text-foreground"
        >
          {noticeMsg}
        </div>
      ) : null}

      {canMutate && toolCatalog ? (
        <div
          data-testid="workflow-trial-tools-panel"
          data-trigger-profile={toolCatalog.triggerProfile}
          className="flex flex-col gap-[var(--s1_5u)] rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-[var(--s2u)]"
        >
          <div className="flex flex-wrap items-center justify-between gap-[var(--s1u)]">
            <span className="font-semibold text-foreground">
              {isKo
                ? `허용 도구 목록 (판 ${toolCatalog.catalogVersion})`
                : `Allowed tools (v${toolCatalog.catalogVersion})`}
            </span>
            <span
              data-testid="workflow-trial-tools-profile"
              data-trigger-profile={toolCatalog.triggerProfile}
              className="text-[length:var(--t-3xs)] text-muted-foreground"
            >
              {formatTriggerProfileLabel(toolCatalog.triggerProfile, lang)}
            </span>
          </div>
          <div className="flex flex-col gap-[var(--s1u)]">
            {toolCatalog.tools.map((tool) => (
              <div
                key={tool.toolId}
                data-testid={`workflow-trial-tool-${tool.toolId}`}
                data-tool-id={tool.toolId}
                className="flex flex-wrap items-center justify-between gap-[var(--s1_5u)] border-t border-[var(--line,var(--border))] pt-[var(--s1u)]"
              >
                <span className="text-foreground" title={tool.toolId}>
                  {formatTrialToolLabel(tool.toolId, lang)}
                </span>
                <div className="flex flex-wrap items-center gap-[var(--s1u)]">
                  <ToneBadge
                    tone={
                      tool.decision === "allow"
                        ? "done"
                        : tool.decision === "deny"
                          ? "failed"
                          : "needs"
                    }
                  >
                    {formatToolDecisionLabel(tool.decision, lang)}
                  </ToneBadge>
                  <span className="text-[length:var(--t-3xs)] text-muted-foreground">
                    {formatToolModeLabel(tool.trialMode, lang)}
                  </span>
                </div>
              </div>
            ))}
          </div>
        </div>
      ) : null}

      {!trial ? (
        <div className="flex flex-col gap-[var(--s1_5u)]">
          {canMutate && definitions.length > 0 ? (
            <p className="text-muted-foreground">
              {isKo
                ? "위 워크플로우 카드의 '시범 실행' 버튼을 눌러 실제 발송이나 파일 덮어쓰기 없이 안전하게 검증하세요."
                : "Click 'Run trial' on a workflow card above to test safely without live dispatches or file writes."}
            </p>
          ) : null}
          <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
            <input
              type="text"
              data-testid="workflow-trial-lookup-input"
              value={lookupId}
              onChange={(e) => setLookupId(e.target.value)}
              placeholder={isKo ? "시범 ID로 조회 (예: wft_...)" : "Lookup trial ID (e.g. wft_...)"}
              className={`${AF_INPUT_CLASS} min-w-0 flex-1 font-mono`}
            />
            <button
              type="button"
              data-testid="workflow-trial-lookup-btn"
              disabled={busy || cancelling || lookupId.trim().length === 0}
              onClick={() => onInspectTrialById(lookupId.trim())}
              className={`${AF_BTN_SECONDARY} px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-2xs)]`}
            >
              {isKo ? "조회" : "Inspect"}
            </button>
          </div>
        </div>
      ) : (
        <div
          data-testid="workflow-trial-panel"
          data-trial-id={trial.trialId}
          data-trial-status={trial.status}
          className="flex flex-col gap-[var(--s2_5u)] border-t border-[var(--line,var(--border))] pt-[var(--s2_5u)]"
        >
          {(() => {
            const statusBadge = resolveTrialStatusBadge(trial.status, lang);
            const reasonText = formatTrialReasonCode(trial.reasonCode, lang);
            const receiptBadge = receipt ? formatReceiptStatus(receipt, lang) : null;
            const sourceDef = trial.sourceWorkflowId
              ? definitions.find((d) => d.workflowId === trial.sourceWorkflowId)
              : undefined;
            const showRerunPrimary = Boolean(!canConfirm && !canAdopt && sourceDef && !isActive);
            const showRerunInMore = Boolean(sourceDef && !isActive && !showRerunPrimary);
            const hasMoreMenu = Boolean(canDelete || showRerunInMore);
            const summaryParts = [
              sourceDef?.name,
              isKo ? `호출 ${trial.usage.modelCalls}회` : `${trial.usage.modelCalls} calls`,
              typeof trial.usage.elapsedMs === "number" ? `${trial.usage.elapsedMs}ms` : null,
              receipt ? formatReceiptVerdict(receipt.verdict, lang) : null,
            ].filter(Boolean);

            return (
              <>
                <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                  <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <div className="flex min-w-0 flex-wrap items-center gap-[var(--s1_5u)]">
                      <ToneBadge
                        tone={statusBadge.tone}
                        testId="workflow-trial-status-badge"
                        dataAttr={{ "data-status": trial.status, "data-tone": statusBadge.tone }}
                      >
                        {statusBadge.label}
                      </ToneBadge>
                      <span className="min-w-0 truncate font-semibold text-foreground">
                        {summaryParts.join(" · ") || trial.trialId}
                      </span>
                    </div>
                    <span className="truncate font-mono text-[length:var(--t-3xs)] text-muted-foreground">
                      {trial.trialId} · r{trial.revision}
                      {typeof trial.usage.tokens === "number"
                        ? isKo
                          ? ` · 토큰 ${trial.usage.tokens}`
                          : ` · ${trial.usage.tokens} tokens`
                        : ""}
                    </span>
                  </div>
                  {canMutate ? (
                    <div
                      data-testid="workflow-trial-decision-actions"
                      className="flex shrink-0 flex-wrap items-center gap-[var(--s1_5u)]"
                    >
                      {canConfirm ? (
                        <button
                          type="button"
                          data-testid="workflow-trial-confirm-btn"
                          data-emphasis="primary"
                          disabled={busy || cancelling}
                          onClick={onConfirmTrial}
                          className={`${AF_BTN_ACTION} px-[var(--s2_5u)] py-[var(--s1u)] text-[length:var(--t-2xs)]`}
                        >
                          {isKo ? "시범 실행 확인" : "Confirm trial"}
                        </button>
                      ) : canAdopt ? (
                        <button
                          type="button"
                          data-testid="workflow-trial-adopt-btn"
                          data-emphasis="primary"
                          disabled={busy || cancelling}
                          onClick={onAdoptTrial}
                          className={`${AF_BTN_ACTION} px-[var(--s2_5u)] py-[var(--s1u)] text-[length:var(--t-2xs)]`}
                        >
                          {isKo ? "워크플로우로 반영" : "Adopt workflow"}
                        </button>
                      ) : showRerunPrimary && sourceDef ? (
                        <button
                          type="button"
                          data-testid="workflow-trial-rerun-btn"
                          data-emphasis="primary"
                          disabled={busy || cancelling || blockedByGuard}
                          onClick={() => onStartTrial(sourceDef)}
                          className={`${AF_BTN_ACTION} px-[var(--s2_5u)] py-[var(--s1u)] text-[length:var(--t-2xs)]`}
                        >
                          {isKo ? "새 시범 실행" : "New trial"}
                        </button>
                      ) : null}
                      {canCancel ? (
                        <button
                          type="button"
                          data-testid="workflow-trial-cancel-btn"
                          disabled={cancelling}
                          onClick={onCancelTrial}
                          className={`${AF_BTN_SECONDARY} px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-2xs)]`}
                        >
                          {cancelling
                            ? isKo
                              ? "취소 중..."
                              : "Cancelling..."
                            : isKo
                              ? "시범 취소"
                              : "Cancel trial"}
                        </button>
                      ) : null}
                      {hasMoreMenu ? (
                        <Popover open={moreMenuOpen} onOpenChange={setMoreMenuOpen}>
                          <PopoverTrigger asChild>
                            <button
                              type="button"
                              data-testid="workflow-trial-more-btn"
                              aria-label={isKo ? "더 보기" : "More actions"}
                              className={`${AF_BTN_SECONDARY} px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-2xs)]`}
                            >
                              <Ellipsis className="size-3.5" aria-hidden="true" />
                              <span>{isKo ? "더 보기" : "More"}</span>
                            </button>
                          </PopoverTrigger>
                          <PopoverContent align="end" className="w-44 p-1">
                            <div className="flex flex-col gap-0.5">
                              {showRerunInMore && sourceDef ? (
                                <button
                                  type="button"
                                  data-testid="workflow-trial-rerun-btn"
                                  disabled={busy || cancelling || blockedByGuard}
                                  onClick={() => {
                                    setMoreMenuOpen(false);
                                    onStartTrial(sourceDef);
                                  }}
                                  className="nara-focus-inset flex min-h-8 w-full items-center rounded-[var(--r-sm)] px-2.5 text-left text-2xs text-[var(--fg)] hover:bg-[var(--hov)] disabled:opacity-45"
                                >
                                  {isKo ? "새 시범 실행" : "New trial"}
                                </button>
                              ) : null}
                              {canDelete ? (
                                <button
                                  type="button"
                                  data-testid="workflow-trial-delete-btn"
                                  disabled={busy || cancelling}
                                  onClick={() => {
                                    setMoreMenuOpen(false);
                                    onDeleteTrial();
                                  }}
                                  className="nara-focus-inset flex min-h-8 w-full items-center rounded-[var(--r-sm)] px-2.5 text-left text-2xs text-[var(--failed)] hover:bg-[var(--hov)] disabled:opacity-45"
                                >
                                  {isKo ? "시범 기록 삭제" : "Delete trial"}
                                </button>
                              ) : null}
                              <button
                                type="button"
                                data-testid="workflow-trial-close-btn"
                                onClick={() => {
                                  setMoreMenuOpen(false);
                                  onClearTrial();
                                }}
                                className="nara-focus-inset flex min-h-8 w-full items-center rounded-[var(--r-sm)] px-2.5 text-left text-2xs text-[var(--fg2)] hover:bg-[var(--hov)]"
                              >
                                {isKo ? "시범 닫기" : "Close trial"}
                              </button>
                            </div>
                          </PopoverContent>
                        </Popover>
                      ) : (
                        <button
                          type="button"
                          data-testid="workflow-trial-close-btn"
                          onClick={onClearTrial}
                          className={`${AF_BTN_SECONDARY} px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-2xs)]`}
                        >
                          {isKo ? "닫기" : "Close"}
                        </button>
                      )}
                    </div>
                  ) : (
                    <button
                      type="button"
                      data-testid="workflow-trial-close-btn"
                      onClick={onClearTrial}
                      className={`${AF_BTN_SECONDARY} px-[var(--s1_5u)] py-[var(--s0_5u)] text-[length:var(--t-3xs)]`}
                    >
                      {isKo ? "닫기" : "Close"}
                    </button>
                  )}
                </div>

                {reasonText ? (
                  <p
                    data-testid="workflow-trial-reason"
                    className="text-[length:var(--t-2xs)] text-[var(--fg2)]"
                  >
                    {reasonText}
                  </p>
                ) : null}

                {receipt && receiptBadge ? (
                  <div
                    data-testid="workflow-trial-receipt"
                    data-receipt-verdict={receipt.verdict}
                    data-receipt-status={receipt.status}
                    className="flex flex-wrap items-center justify-between gap-[var(--s1_5u)] border-t border-[var(--line,var(--border))] pt-[var(--s2u)]"
                  >
                    <div className="min-w-0 flex-1">
                      <span className="font-semibold text-foreground">
                        {formatReceiptVerdict(receipt.verdict, lang)}
                      </span>
                      <span className="ml-2 text-[length:var(--t-3xs)] text-muted-foreground">
                        {isKo
                          ? "시범 확인 기록 · 실제 운영 완료와 구분"
                          : "Trial verification receipt only"}
                      </span>
                    </div>
                    <ToneBadge
                      tone={receiptBadge.tone}
                      testId="workflow-trial-receipt-badge"
                      dataAttr={{
                        "data-verdict": receipt.verdict,
                        "data-status": receipt.status,
                      }}
                    >
                      {receiptBadge.label}
                    </ToneBadge>
                  </div>
                ) : null}

                {trial.steps.length > 0 ? (
                  <div className="flex flex-col divide-y divide-[var(--line,var(--border))] border-t border-[var(--line,var(--border))] pt-[var(--s1_5u)]">
                    <span className="pb-[var(--s1_5u)] font-semibold text-muted-foreground">
                      {isKo
                        ? `시범 단계 (${trial.steps.length})`
                        : `Trial steps (${trial.steps.length})`}
                    </span>
                    {trial.steps.map((step) => {
                      const stepEffects = trial.effects.filter(
                        (eff) =>
                          eff.stepIndex === step.index &&
                          eff.attempt === step.attempt &&
                          eff.inputRole === step.inputRole,
                      );
                      const simulated = isSimulatedStep(step, stepEffects);
                      const stepTone: ToneKey =
                        step.state === "succeeded"
                          ? "done"
                          : step.state === "failed" || step.state === "blocked"
                            ? "failed"
                            : step.state === "skipped" ||
                                step.state === "not_run" ||
                                step.state === "cancelled"
                              ? "idle"
                              : "needs";
                      return (
                        <div
                          key={`${step.attempt}-${step.inputRole}-${step.index}`}
                          data-testid={`workflow-trial-step-${step.index}`}
                          data-step-kind={step.kind}
                          data-step-state={step.state}
                          data-input-role={step.inputRole}
                          data-evidence={step.evidence}
                          className="flex flex-col gap-[var(--s1u)] py-[var(--s2u)]"
                        >
                          <div className="flex flex-wrap items-center justify-between gap-[var(--s1_5u)]">
                            <div className="flex min-w-0 flex-wrap items-center gap-[var(--s1_5u)]">
                              <span className="font-mono text-[length:var(--t-3xs)] text-muted-foreground">
                                #{step.index + 1}
                              </span>
                              <span className="font-semibold text-foreground">
                                {step.name || formatWorkflowStepKindLabel(step.kind, lang)}
                              </span>
                              <span className="text-[length:var(--t-3xs)] text-muted-foreground">
                                {formatWorkflowStepKindLabel(step.kind, lang)} ·{" "}
                                {formatTrialEvidenceLabel(step.evidence, lang)}
                              </span>
                            </div>
                            <ToneBadge tone={stepTone}>
                              {formatTrialStepStateLabel(step.state, lang)}
                            </ToneBadge>
                          </div>
                          {step.errorCode ? (
                            <span className="font-mono text-[length:var(--t-3xs)] text-[var(--failed,var(--status-failed))]">
                              {step.errorCode}
                            </span>
                          ) : null}
                          {simulated
                            ? (() => {
                                const trialPassed =
                                  (trial.status === "passed" || trial.status === "adopted") &&
                                  step.state === "succeeded";
                                const stepStopped =
                                  step.state === "failed" || step.state === "blocked";
                                const simulatedSummary = trialPassed
                                  ? isKo
                                    ? "시범 검사 통과 · 실제 발송 없음"
                                    : "Trial check passed · no live dispatch"
                                  : stepStopped
                                    ? isKo
                                      ? "모의 단계 중단 · 실제 발송 없음"
                                      : "Simulated step stopped · no live dispatch"
                                    : isKo
                                      ? "모의 실행됨 · 실제 발송 없음"
                                      : "Simulated step · no live dispatch";
                                return (
                                  <details
                                    data-testid={`workflow-trial-simulated-step-${step.index}`}
                                    data-trial-passed={trialPassed ? "true" : "false"}
                                    className="pl-4 text-[length:var(--t-3xs)] text-muted-foreground"
                                  >
                                    <summary className="cursor-pointer font-medium text-[var(--fg2)]">
                                      {simulatedSummary}
                                    </summary>
                                    <div className="mt-[var(--s1u)] flex flex-col gap-[var(--s1u)]">
                                      {stepEffects.length > 0 ? (
                                        stepEffects.map((eff) => (
                                          <div
                                            key={`${eff.attempt}-${eff.inputRole}-${eff.stepIndex}-${eff.effectIndex}`}
                                            data-effect-kind={eff.effectKind}
                                            className="flex flex-wrap items-center justify-between gap-[var(--s1_5u)]"
                                          >
                                            <span
                                              className="text-foreground"
                                              title={eff.effectKind}
                                            >
                                              {formatTrialEffectKindLabel(eff.effectKind, lang)} ·{" "}
                                              <span className="font-mono">{eff.targetLabel}</span>
                                            </span>
                                            <span>
                                              {eff.payloadBytes}B ·{" "}
                                              {eff.dispatchable
                                                ? isKo
                                                  ? "발송 가능"
                                                  : "Dispatchable"
                                                : isKo
                                                  ? "실제 발송 없음"
                                                  : "Not dispatched"}
                                            </span>
                                          </div>
                                        ))
                                      ) : (
                                        <span>
                                          {isKo
                                            ? "가상 격리 환경에서만 확인했으며 외부 발송이나 실제 파일 쓰기는 실행하지 않았어요."
                                            : "Verified inside the isolated sandbox with zero live dispatch or disk writes."}
                                        </span>
                                      )}
                                    </div>
                                  </details>
                                );
                              })()
                            : null}
                        </div>
                      );
                    })}
                  </div>
                ) : null}
              </>
            );
          })()}
        </div>
      )}
    </div>
  );
}
