import {
  type WorkflowTrialAdoptResponse,
  WorkflowTrialAdoptResponseSchema,
  type WorkflowTrialDeleteResponse,
  WorkflowTrialDeleteResponseSchema,
  type WorkflowTrialDetailResponse,
  WorkflowTrialDetailResponseSchema,
  type WorkflowTrialRecord,
  type WorkflowTrialToolCatalog,
  WorkflowTrialToolCatalogSchema,
} from "@codeden/contracts/bots";
import { serverOrigin } from "@/lib/api";
import { botFetch } from "@/lib/view-only";
import { BotApiError, readJsonPayload } from "./bot-templates-api";

export type {
  WorkflowTrialAdoptResponse,
  WorkflowTrialDeleteResponse,
  WorkflowTrialDetailResponse,
  WorkflowTrialRecord,
  WorkflowTrialToolCatalog,
};

export type WorkflowTrialTriggerProfile = "manual" | "schedule" | "event" | "watch";

export interface CreateWorkflowTrialRequest {
  readonly requestId?: string;
  readonly triggerProfile?: WorkflowTrialTriggerProfile;
  readonly projectId?: string;
  readonly runImmediately?: boolean;
  readonly initialState?: Record<string, unknown>;
  readonly stubs?: Record<string, unknown>;
  readonly lockedSpec?: Record<string, unknown>;
  readonly baseLockedSpec?: Record<string, unknown>;
  readonly lockedSpecSha256?: string;
  readonly source:
    | {
        readonly kind: "workflow";
        readonly workflowId: string;
        readonly expectedSha256?: string;
        readonly definition?: Record<string, unknown> | null;
      }
    | {
        readonly kind: "definition";
        readonly name?: string;
        readonly trigger?: Record<string, unknown>;
        readonly skillIds?: readonly string[];
        readonly steps: readonly Record<string, unknown>[];
      };
}

export interface ConfirmWorkflowTrialRequest {
  readonly expectedRevision: number;
  readonly lockedSpecSha256: string;
  readonly initialState?: Record<string, unknown> | null;
  readonly stubs?: Record<string, unknown> | null;
}

export interface AdoptWorkflowTrialRequest {
  readonly expectedRevision: number;
  readonly name?: string;
  readonly description?: string;
  readonly workflowId?: string;
  readonly awaitingRevision?: number;
  readonly expectedSha256?: string;
}

function trialBase(botId: string): string {
  return `${serverOrigin}/api/bots/${encodeURIComponent(botId)}/workflow-trials`;
}

export async function getWorkflowTrialTools(
  botId: string,
  triggerProfile: WorkflowTrialTriggerProfile = "manual",
): Promise<WorkflowTrialToolCatalog> {
  const qs = new URLSearchParams({ triggerProfile });
  const res = await botFetch(`${trialBase(botId)}/tools?${qs.toString()}`, {
    credentials: "include",
  });
  const payload = await readJsonPayload<unknown>(res);
  return WorkflowTrialToolCatalogSchema.parse(payload);
}

export async function createWorkflowTrial(
  botId: string,
  input: CreateWorkflowTrialRequest,
): Promise<WorkflowTrialRecord> {
  const res = await botFetch(trialBase(botId), {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  const payload = await readJsonPayload<unknown>(res);
  return WorkflowTrialDetailResponseSchema.parse(payload).trial;
}

export async function getWorkflowTrial(
  botId: string,
  trialId: string,
  signal?: AbortSignal,
): Promise<WorkflowTrialRecord> {
  const res = await botFetch(`${trialBase(botId)}/${encodeURIComponent(trialId)}`, {
    credentials: "include",
    signal,
  });
  const payload = await readJsonPayload<unknown>(res);
  return WorkflowTrialDetailResponseSchema.parse(payload).trial;
}

export async function confirmWorkflowTrial(
  botId: string,
  trialId: string,
  input: ConfirmWorkflowTrialRequest,
): Promise<WorkflowTrialRecord> {
  const res = await botFetch(`${trialBase(botId)}/${encodeURIComponent(trialId)}/confirm`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  const payload = await readJsonPayload<unknown>(res);
  return WorkflowTrialDetailResponseSchema.parse(payload).trial;
}

export async function cancelWorkflowTrial(
  botId: string,
  trialId: string,
): Promise<WorkflowTrialRecord> {
  const res = await botFetch(`${trialBase(botId)}/${encodeURIComponent(trialId)}/cancel`, {
    method: "POST",
    credentials: "include",
  });
  const payload = await readJsonPayload<unknown>(res);
  return WorkflowTrialDetailResponseSchema.parse(payload).trial;
}

export async function adoptWorkflowTrial(
  botId: string,
  trialId: string,
  input: AdoptWorkflowTrialRequest,
): Promise<WorkflowTrialAdoptResponse> {
  const res = await botFetch(`${trialBase(botId)}/${encodeURIComponent(trialId)}/adopt`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  const payload = await readJsonPayload<unknown>(res);
  return WorkflowTrialAdoptResponseSchema.parse(payload);
}

export async function deleteWorkflowTrial(
  botId: string,
  trialId: string,
): Promise<WorkflowTrialDeleteResponse> {
  const res = await botFetch(`${trialBase(botId)}/${encodeURIComponent(trialId)}`, {
    method: "DELETE",
    credentials: "include",
  });
  const payload = await readJsonPayload<unknown>(res);
  return WorkflowTrialDeleteResponseSchema.parse(payload);
}

export function formatWorkflowTrialError(
  err: unknown,
  lang: "ko" | "en",
  fallbackKo = "시범 실행 요청을 처리하지 못했어요.",
): string {
  const fallback = lang === "ko" ? fallbackKo : "Could not process the workflow trial request.";
  if (err instanceof BotApiError) {
    if (err.status === 403 || err.code === "forbidden") {
      return lang === "ko"
        ? "소유자 권한에서만 시범 실행을 시작하거나 바꿀 수 있어요."
        : "Only the owner can start or modify workflow trials.";
    }
    if (err.code === "capability_unavailable") {
      return lang === "ko"
        ? "이 서버에서는 격리 시범 실행 기능을 지원하지 않아요."
        : "Isolated workflow trials are not available on this server.";
    }
    switch (err.code) {
      case "workflow_trial_running":
        return lang === "ko"
          ? "이미 진행 중인 시범 실행이 있어요. 먼저 취소하거나 끝난 뒤 다시 시도해 주세요."
          : "Another trial is already running for this bot. Cancel it or wait until it finishes.";
      case "workflow_trial_changed":
        return lang === "ko"
          ? "시범 실행 상태가 바뀌어 충돌이 발생했어요. 최신 상태를 다시 확인해 주세요."
          : "The trial state changed before your action completed. Reloaded the latest status.";
      case "workflow_definition_conflict":
        return lang === "ko"
          ? "원본 워크플로우가 그사이 바뀌어 반영할 수 없어요. 최신 정의로 다시 시범 실행해 주세요."
          : "The workflow changed since this trial started. Run a fresh trial on the latest version.";
      case "workflow_trial_not_passed":
        return lang === "ko"
          ? "통과한 시범 실행만 워크플로우로 반영할 수 있어요."
          : "Only passed trials can be adopted into a workflow.";
      case "workflow_trial_receipt_consumed":
        return lang === "ko"
          ? "이 시범 확인 기록은 이미 반영됐어요."
          : "This trial receipt has already been applied.";
      case "workflow_trial_receipt_expired":
        return lang === "ko"
          ? "반영 가능 시간(15분)이 지났어요. 다시 시범 실행해 주세요."
          : "The 15-minute adoption window has expired. Run the trial again.";
      case "workflow_trial_receipt_stale":
        return lang === "ko"
          ? "정책이나 도구 조건이 바뀌어 이전 시범 결과를 반영할 수 없어요. 다시 시범 실행해 주세요."
          : "Policy or allowed tools changed since the trial passed. Run the trial again.";
      case "request_id_reused":
        return lang === "ko"
          ? "같은 요청으로 다른 내용을 보낼 수 없어요. 다시 시도해 주세요."
          : "This request identifier was already used with a different payload.";
      case "invariant_violation":
        return lang === "ko"
          ? "잠긴 보호 규칙이나 허용 범위를 벗어나 시범 실행이 거절됐어요."
          : "The trial was rejected because it violated a locked protection rule or scope.";
      case "acceptance_vacuous":
        return lang === "ko"
          ? "실행 전부터 이미 통과하는 조건이라 시범 실행을 시작할 수 없어요."
          : "Acceptance checks were already satisfied before running any step.";
      case "workflow_model_policy_mismatch":
        return lang === "ko"
          ? "참여 봇의 제공자·모델·계정 설정이 달라 모델 시범을 실행할 수 없어요."
          : "Participating bots do not share the same provider, model, and account policy.";
      case "workflow_no_tools_unsupported":
        return lang === "ko"
          ? "도구 없음 모드를 지원하지 않는 모델 설정이라 시범 실행을 시작할 수 없어요."
          : "The selected provider does not support isolated no-tools execution.";
      case "workflow_trial_not_found":
        return lang === "ko"
          ? "시범 실행 기록을 찾을 수 없어요."
          : "Workflow trial could not be found.";
      default:
        return err.status === 409
          ? lang === "ko"
            ? "시범 실행 상태 충돌이 발생했어요. 최신 상태를 확인한 뒤 다시 시도해 주세요."
            : "A workflow trial conflict occurred. Refresh and try again."
          : err.message || fallback;
    }
  }
  return err instanceof Error && err.message ? err.message : fallback;
}
