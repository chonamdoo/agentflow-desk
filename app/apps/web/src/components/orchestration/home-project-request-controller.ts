import type { UserInputInit } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useMemo, useRef, useState } from "react";
import { useHostControlLocks } from "@/components/shell/host-mode-banner";
import {
  type HomeProjectRequestUiState,
  type HomeProjectTargetOption,
  parseHomeProjectDirective,
} from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import type { HomeProjectCandidate, HomeProjectRequestResult } from "@/lib/api/feature-apis";
import { ApiRequestError } from "@/lib/api/http";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";

export const HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE =
  "PM 직접 요청에는 첨부 파일을 함께 보낼 수 없어요. 첨부를 빼고 보내거나 프로젝트 PM 대화에서 보내 주세요.";

const HOME_PROJECT_READONLY_BLOCKED_MESSAGE = "읽기 전용 권한에서는 PM 요청을 보낼 수 없어요.";

const HOME_PROJECT_LOCKED_BLOCKED_MESSAGE =
  "읽기 전용 또는 잠금 상태에서는 PM 요청을 보낼 수 없어요.";

function nextRequestId(prefix: string): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `${prefix}-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

function extractWakeProvenance(wake?: Record<string, unknown>): string | null {
  const raw = wake?.provenance;
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  return trimmed.length > 0 ? trimmed : null;
}

interface ClassifiedError {
  readonly code: string | null;
  readonly message: string;
  readonly canRetry: boolean;
  readonly readOnly: boolean;
}

function classifyHomeProjectRequestError(error: unknown): ClassifiedError {
  const status = error instanceof ApiRequestError ? error.status : null;
  const code = error instanceof ApiRequestError ? error.code : "";
  const normalizedCode = code.trim().toLowerCase();
  const raw = error instanceof Error ? error.message : "";
  const signal = `${normalizedCode} ${raw}`.toLowerCase();

  if (normalizedCode === "offline" || signal.includes("offline")) {
    return {
      code: "offline",
      message: raw.trim() || offlineActionErrorMessage(),
      canRetry: true,
      readOnly: false,
    };
  }
  if (normalizedCode === "estop_active" || signal.includes("estop_active")) {
    return {
      code: "estop_active",
      message:
        "전체 정지가 켜져 있어 요청을 전달할 수 없어요. 정지를 해제한 뒤 다시 시도해 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (normalizedCode === "protected_path" || signal.includes("protected_path")) {
    return {
      code: "protected_path",
      message: "보호된 경로 정책으로 요청이 차단되었어요. 허용된 프로젝트에서 다시 시도해 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (normalizedCode === "forbidden_origin" || signal.includes("forbidden_origin")) {
    return {
      code: "forbidden_origin",
      message:
        "허용되지 않은 출처에서 보낸 요청이에요. 앱 화면을 새로고침한 뒤 다시 시도해 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (status === 401 || normalizedCode === "unauthorized" || signal.includes("unauthorized")) {
    return {
      code: normalizedCode || "unauthorized",
      message: "인증이 만료되거나 철회되어 요청을 전달할 수 없어요. 다시 로그인해 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (status === 403 && (normalizedCode === "forbidden" || normalizedCode === "")) {
    return {
      code: "forbidden",
      message: HOME_PROJECT_READONLY_BLOCKED_MESSAGE,
      canRetry: false,
      readOnly: true,
    };
  }
  if (signal.includes("target_epoch_mismatch")) {
    return {
      code: "target_epoch_mismatch",
      message:
        "프로젝트 상태가 바뀌어 요청을 전달하지 못했어요. 목록을 확인한 뒤 다시 시도해 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (
    signal.includes("binding_already_consumed") ||
    signal.includes("binding_not_pending") ||
    signal.includes("request_id_reused") ||
    signal.includes("home_message_already_bound")
  ) {
    const conflictCode =
      normalizedCode ||
      (signal.includes("request_id_reused")
        ? "request_id_reused"
        : signal.includes("binding_not_pending")
          ? "binding_not_pending"
          : signal.includes("home_message_already_bound")
            ? "home_message_already_bound"
            : "binding_already_consumed");
    return {
      code: conflictCode,
      message: "이미 처리된 요청이에요. 새 요청을 다시 보내 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (signal.includes("binding_not_found")) {
    return {
      code: "binding_not_found",
      message: "요청 정보를 찾지 못했어요. 새 요청을 다시 보내 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (signal.includes("raw_sha256_mismatch")) {
    return {
      code: "raw_sha256_mismatch",
      message: "원래 요청 내용과 달라 확인하지 못했어요. 다시 요청해 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (signal.includes("target_not_candidate")) {
    return {
      code: "target_not_candidate",
      message: "선택한 프로젝트가 후보 목록에 없어요. 후보 중에서 다시 선택해 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (signal.includes("target_required")) {
    return {
      code: "target_required",
      message: "요청을 보낼 프로젝트를 선택하거나 이름을 입력해 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (signal.includes("turn_budget_exhausted")) {
    return {
      code: "turn_budget_exhausted",
      message: "이 요청의 자동 전달 한도에 도달했어요. 프로젝트 PM 대화에서 이어서 진행해 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (signal.includes("project_not_found")) {
    return {
      code: "project_not_found",
      message: "대상 프로젝트를 찾지 못했어요. 활성 프로젝트인지 확인해 주세요.",
      canRetry: false,
      readOnly: false,
    };
  }
  if (raw.trim()) {
    return {
      code: normalizedCode || null,
      message: raw.trim(),
      canRetry: status === null || status >= 500 || status === 0,
      readOnly: false,
    };
  }
  return {
    code: normalizedCode || null,
    message: "요청을 처리하지 못했어요.",
    canRetry: status === null || status >= 500 || status === 0,
    readOnly: false,
  };
}

export function formatHomeProjectRequestError(error: unknown): string {
  return classifyHomeProjectRequestError(error).message;
}

interface PendingRetryRequest {
  readonly requestId: string;
  readonly homeMessageId: string;
  readonly targetKey: string;
  readonly content: string;
  readonly targetProjectId?: string;
  readonly projectName?: string;
  readonly targetEpoch?: string;
  readonly targetLabel: string;
}

export type HomeProjectInterceptDecision =
  | { kind: "none" }
  | { kind: "send" }
  | { kind: "blocked"; targetLabel: string; content: string; message: string };

export interface HomeProjectRequestController {
  projects: HomeProjectTargetOption[];
  selectedProjectId: string | null;
  setSelectedProjectId: (projectId: string | null) => void;
  state: HomeProjectRequestUiState;
  isBusy: boolean;
  isLocked: boolean;
  checkIntercept: (input: UserInputInit) => HomeProjectInterceptDecision;
  reportBlocked: (targetLabel: string, content: string, message: string) => void;
  sendTargeted: (input: UserInputInit) => Promise<HomeProjectRequestResult | null>;
  confirmCandidate: (candidate: HomeProjectCandidate) => Promise<void>;
  dismiss: () => void;
}

export function useHomeProjectRequestController(draftKey: string): HomeProjectRequestController {
  const client = useClient();
  const queryClient = useQueryClient();
  const hostLocks = useHostControlLocks();
  const snapshotProjects = useSnapshotData((s) => s.projects, []);
  const projects = useMemo<HomeProjectTargetOption[]>(
    () =>
      snapshotProjects
        .filter((p) => !p.archivedAt)
        .map((p) => ({ id: p.id, name: p.name, createdAt: p.createdAt })),
    [snapshotProjects],
  );
  const selection = useComposerStore((s) => getDraft(s, draftKey).recipient);
  const setSelectedProjectId = useCallback((id: string | null) => {
    const selected = snapshotProjects.find((project) => project.id === id);
    if (id && !selected) return;
    useComposerStore.getState().setRecipient(
      draftKey,
      selected ? { id: selected.id, createdAt: selected.createdAt } : undefined,
    );
  }, [draftKey, snapshotProjects]);
  const [state, setState] = useState<HomeProjectRequestUiState>({ phase: "idle" });
  const [confirmingBindingId, setConfirmingBindingId] = useState<string | null>(null);
  const [readOnlyDenied, setReadOnlyDenied] = useState(false);
  const pendingSendRef = useRef(false);
  const pendingConfirmBindingRef = useRef<string | null>(null);
  const lastFailedRequestRef = useRef<PendingRetryRequest | null>(null);
  const requestSeqRef = useRef(0);
  const stateRef = useRef(state);
  stateRef.current = state;

  const authLocked = useConnectionStore((s) => s.auth === "unauthorized");
  const isLocked = readOnlyDenied || authLocked || hostLocks.hostMode !== "normal";
  const activeSelectedProject = selection && snapshotProjects.find(
    (p) => p.id === selection.id && p.createdAt === selection.createdAt && !p.archivedAt && !p.killSwitch,
  );

  const projectNameFor = useCallback(
    (projectId: string, fallback?: string) =>
      projects.find((p) => p.id === projectId)?.name ?? fallback ?? projectId,
    [projects],
  );

  const resolveTarget = useCallback(
    (input: UserInputInit) => {
      const trimmed = input.text.trim();
      if (activeSelectedProject) {
        if (!trimmed) return null;
        return {
          content: trimmed,
          targetProjectId: activeSelectedProject.id,
          targetEpoch: activeSelectedProject.createdAt,
          targetLabel: activeSelectedProject.name,
        };
      }
      if (!trimmed) return null;
      const directive = parseHomeProjectDirective(trimmed);
      if (!directive) return null;
      return {
        content: directive.content,
        projectName: directive.projectName,
        targetLabel: directive.projectName,
      };
    },
    [activeSelectedProject],
  );

  const checkIntercept = useCallback(
    (input: UserInputInit): HomeProjectInterceptDecision => {
      const hasAttachments = (input.attachments?.length ?? 0) > 0;
      const trimmed = input.text.trim();
      if (selection && !activeSelectedProject) {
        return {
          kind: "blocked",
          targetLabel: projectNameFor(selection.id),
          content: trimmed,
          message: "선택한 프로젝트에 보낼 수 없어요. 대상을 다시 선택하거나 지정을 해제해 주세요.",
        };
      }
      const target = activeSelectedProject
        ? { targetLabel: activeSelectedProject.name, content: trimmed }
        : (() => {
            const directive = parseHomeProjectDirective(trimmed);
            return directive
              ? { targetLabel: directive.projectName, content: directive.content }
              : null;
          })();
      if (!target) return { kind: "none" };
      if (hasAttachments) {
        return {
          kind: "blocked",
          targetLabel: target.targetLabel,
          content: target.content,
          message: HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE,
        };
      }
      if (!target.content) return { kind: "none" };
      if (isClientDisconnected()) {
        return {
          kind: "blocked",
          targetLabel: target.targetLabel,
          content: target.content,
          message: offlineActionErrorMessage(),
        };
      }
      if (isLocked) {
        return {
          kind: "blocked",
          targetLabel: target.targetLabel,
          content: target.content,
          message: readOnlyDenied
            ? HOME_PROJECT_READONLY_BLOCKED_MESSAGE
            : HOME_PROJECT_LOCKED_BLOCKED_MESSAGE,
        };
      }
      return { kind: "send" };
    },
    [activeSelectedProject, isLocked, projectNameFor, readOnlyDenied, selection],
  );

  const reportBlocked = useCallback((targetLabel: string, content: string, message: string) => {
    requestSeqRef.current += 1;
    const isOffline = isClientDisconnected();
    const errorCode =
      message === HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE
        ? "attachments_unsupported"
        : isOffline
          ? "offline"
          : message === HOME_PROJECT_READONLY_BLOCKED_MESSAGE
            ? "forbidden"
            : message === HOME_PROJECT_LOCKED_BLOCKED_MESSAGE
              ? "host_locked"
              : "blocked";
    setState({
      phase: "error",
      targetLabel,
      content,
      message,
      errorCode,
      failedAt: new Date().toISOString(),
      canRetry: errorCode === "offline",
    });
  }, []);

  const sendTargeted = useCallback(
    async (input: UserInputInit): Promise<HomeProjectRequestResult | null> => {
      const target = resolveTarget(input);
      if (!target || pendingSendRef.current || (input.attachments?.length ?? 0) > 0) {
        return null;
      }
      const targetKey = target.targetProjectId
        ? `id:${target.targetProjectId}:${target.targetEpoch ?? ""}`
        : `name:${target.projectName ?? ""}`;
      const previous = lastFailedRequestRef.current;
      const reusePrevious =
        previous !== null &&
        previous.targetKey === targetKey &&
        previous.content === target.content;
      const requestId = reusePrevious ? previous.requestId : nextRequestId("home-req");
      const homeMessageId = reusePrevious ? previous.homeMessageId : nextRequestId("home-msg");

      if (isClientDisconnected()) {
        const offlineError = createOfflineApiError();
        lastFailedRequestRef.current = {
          requestId,
          homeMessageId,
          targetKey,
          content: target.content,
          targetProjectId: target.targetProjectId,
          projectName: target.projectName,
          targetEpoch: target.targetEpoch,
          targetLabel: target.targetLabel,
        };
        requestSeqRef.current += 1;
        setState({
          phase: "error",
          targetLabel: target.targetLabel,
          projectId: target.targetProjectId ?? null,
          content: target.content,
          message: offlineError.message,
          errorCode: "offline",
          failedAt: new Date().toISOString(),
          canRetry: true,
        });
        throw offlineError;
      }
      if (isLocked) {
        const lockCode = readOnlyDenied ? "forbidden" : "host_locked";
        const lockError = new ApiRequestError(
          403,
          lockCode,
          readOnlyDenied
            ? HOME_PROJECT_READONLY_BLOCKED_MESSAGE
            : HOME_PROJECT_LOCKED_BLOCKED_MESSAGE,
        );
        requestSeqRef.current += 1;
        setState({
          phase: "error",
          targetLabel: target.targetLabel,
          projectId: target.targetProjectId ?? null,
          content: target.content,
          message: lockError.message,
          errorCode: lockCode,
          failedAt: new Date().toISOString(),
          canRetry: false,
        });
        throw lockError;
      }

      pendingSendRef.current = true;
      const seq = ++requestSeqRef.current;
      setState({
        phase: "sending",
        targetLabel: target.targetLabel,
        content: target.content,
      });
      try {
        const result = await client.orchestration.sendHomeProjectRequest({
          content: target.content,
          targetProjectId: target.targetProjectId,
          projectName: target.projectName,
          targetEpoch: target.targetEpoch,
          homeMessageId,
          requestId,
        });
        lastFailedRequestRef.current = null;
        if (result.kind === "delivered") {
          void queryClient.invalidateQueries({ queryKey: snapshotKey });
          void queryClient.invalidateQueries({ queryKey: ["session", result.sessionId] });
        }
        if (requestSeqRef.current !== seq) {
          return result;
        }
        if (result.kind === "delivered") {
          setState({
            phase: "delivered",
            bindingId: result.bindingId,
            homeMessageId: result.homeMessageId,
            projectId: result.projectId,
            projectName: projectNameFor(result.projectId, target.targetLabel),
            sessionId: result.sessionId,
            provenance: extractWakeProvenance(result.wake),
            deliveredAt: new Date().toISOString(),
            content: target.content,
          });
        } else {
          setState({
            phase: "ambiguous",
            bindingId: result.bindingId,
            reason: result.reason,
            content: target.content,
            candidates: result.candidates,
            error: null,
            errorFailedAt: null,
          });
        }
        return result;
      } catch (error) {
        const classified = classifyHomeProjectRequestError(error);
        if (classified.readOnly) {
          setReadOnlyDenied(true);
        }
        if (classified.canRetry) {
          lastFailedRequestRef.current = {
            requestId,
            homeMessageId,
            targetKey,
            content: target.content,
            targetProjectId: target.targetProjectId,
            projectName: target.projectName,
            targetEpoch: target.targetEpoch,
            targetLabel: target.targetLabel,
          };
        } else {
          lastFailedRequestRef.current = null;
          if (
            classified.code === "binding_already_consumed" ||
            classified.code === "binding_not_pending" ||
            classified.code === "home_message_already_bound"
          ) {
            void queryClient.invalidateQueries({ queryKey: snapshotKey });
          }
        }
        if (requestSeqRef.current === seq) {
          setState({
            phase: "error",
            targetLabel: target.targetLabel,
            projectId: target.targetProjectId ?? null,
            content: target.content,
            message: classified.message,
            errorCode: classified.code,
            failedAt: new Date().toISOString(),
            canRetry: classified.canRetry,
          });
        }
        throw error;
      } finally {
        pendingSendRef.current = false;
      }
    },
    [client, isLocked, projectNameFor, queryClient, readOnlyDenied, resolveTarget],
  );

  const confirmCandidate = useCallback(
    async (candidate: HomeProjectCandidate): Promise<void> => {
      const current = stateRef.current;
      if (current.phase !== "ambiguous") return;
      if (pendingConfirmBindingRef.current === current.bindingId) return;
      const bindingId = current.bindingId;
      const originalContent = current.content;
      if (isClientDisconnected()) {
        const failedAt = new Date().toISOString();
        setState((prev) =>
          prev.phase === "ambiguous" && prev.bindingId === bindingId
            ? { ...prev, error: offlineActionErrorMessage(), errorFailedAt: failedAt }
            : prev,
        );
        return;
      }
      if (isLocked || snapshotProjects.some((p) => p.id === candidate.projectId && (p.archivedAt || p.killSwitch))) {
        const failedAt = new Date().toISOString();
        setState((prev) =>
          prev.phase === "ambiguous" && prev.bindingId === bindingId
            ? {
                ...prev,
                error: readOnlyDenied
                  ? HOME_PROJECT_READONLY_BLOCKED_MESSAGE
                  : HOME_PROJECT_LOCKED_BLOCKED_MESSAGE,
                errorFailedAt: failedAt,
              }
            : prev,
        );
        return;
      }
      pendingConfirmBindingRef.current = bindingId;
      setConfirmingBindingId(bindingId);
      try {
        const result = await client.orchestration.confirmHomeProjectRequest(bindingId, {
          content: originalContent,
          targetProjectId: candidate.projectId,
          targetEpoch: candidate.targetEpoch,
        });
        if (result.kind === "delivered") {
          void queryClient.invalidateQueries({ queryKey: snapshotKey });
          void queryClient.invalidateQueries({ queryKey: ["session", result.sessionId] });
        }
        setState((prev) => {
          if (prev.phase !== "ambiguous" || prev.bindingId !== bindingId) {
            return prev;
          }
          if (result.kind === "delivered") {
            return {
              phase: "delivered",
              bindingId: result.bindingId,
              homeMessageId: result.homeMessageId,
              projectId: result.projectId,
              projectName: projectNameFor(result.projectId, candidate.projectName),
              sessionId: result.sessionId,
              provenance: extractWakeProvenance(result.wake),
              deliveredAt: new Date().toISOString(),
              content: originalContent,
            };
          }
          return {
            phase: "ambiguous",
            bindingId: result.bindingId,
            reason: result.reason,
            content: originalContent,
            candidates: result.candidates,
            error: null,
            errorFailedAt: null,
          };
        });
      } catch (error) {
        const classified = classifyHomeProjectRequestError(error);
        if (classified.readOnly) {
          setReadOnlyDenied(true);
        }
        const failedAt = new Date().toISOString();
        setState((prev) =>
          prev.phase === "ambiguous" && prev.bindingId === bindingId
            ? { ...prev, error: classified.message, errorFailedAt: failedAt }
            : prev,
        );
      } finally {
        if (pendingConfirmBindingRef.current === bindingId) {
          pendingConfirmBindingRef.current = null;
        }
        setConfirmingBindingId((prev) => (prev === bindingId ? null : prev));
      }
    },
    [client, isLocked, projectNameFor, queryClient, readOnlyDenied, snapshotProjects],
  );

  const dismiss = useCallback(() => {
    requestSeqRef.current += 1;
    lastFailedRequestRef.current = null;
    setState({ phase: "idle" });
  }, []);

  return {
    projects: selection && !activeSelectedProject
      ? projects.filter((project) => project.id !== selection.id)
      : projects,
    selectedProjectId: selection?.id ?? null,
    setSelectedProjectId,
    state,
    isBusy: state.phase === "sending" || confirmingBindingId !== null,
    isLocked,
    checkIntercept,
    reportBlocked,
    sendTargeted,
    confirmCandidate,
    dismiss,
  };
}
