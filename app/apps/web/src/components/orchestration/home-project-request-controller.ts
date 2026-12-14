import type { UserInputInit } from "@codeden/contracts";
import { useCallback, useMemo, useRef, useState } from "react";
import {
  type HomeProjectRequestUiState,
  type HomeProjectTargetOption,
  parseHomeProjectDirective,
} from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import type { HomeProjectCandidate, HomeProjectRequestResult } from "@/lib/api/feature-apis";
import { ApiRequestError } from "@/lib/api/http";
import { useSnapshotData } from "@/lib/queries";
import { getDraft, useComposerStore } from "@/stores/composer";

export const HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE =
  "PM 직접 요청에는 첨부 파일을 함께 보낼 수 없어요. 첨부를 빼고 보내거나 프로젝트 PM 대화에서 보내 주세요.";

function nextRequestId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `home-req-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

export function formatHomeProjectRequestError(error: unknown): string {
  const code = error instanceof ApiRequestError ? error.code : "";
  const raw = error instanceof Error ? error.message : "";
  const signal = `${code} ${raw}`.toLowerCase();
  if (signal.includes("estop_active")) {
    return "전체 정지가 켜져 있어 요청을 전달할 수 없어요. 정지를 해제한 뒤 다시 시도해 주세요.";
  }
  if (signal.includes("target_epoch_mismatch")) {
    return "프로젝트 상태가 바뀌어 요청을 전달하지 못했어요. 목록을 확인한 뒤 다시 시도해 주세요.";
  }
  if (
    signal.includes("binding_already_consumed") ||
    signal.includes("binding_not_pending") ||
    signal.includes("request_id_reused") ||
    signal.includes("home_message_already_bound")
  ) {
    return "이미 처리된 요청이에요. 새 요청을 다시 보내 주세요.";
  }
  if (signal.includes("binding_not_found")) {
    return "요청 정보를 찾지 못했어요. 새 요청을 다시 보내 주세요.";
  }
  if (signal.includes("raw_sha256_mismatch")) {
    return "원래 요청 내용과 달라 확인하지 못했어요. 다시 요청해 주세요.";
  }
  if (signal.includes("target_not_candidate")) {
    return "선택한 프로젝트가 후보 목록에 없어요. 후보 중에서 다시 선택해 주세요.";
  }
  if (signal.includes("target_required")) {
    return "요청을 보낼 프로젝트를 선택하거나 이름을 입력해 주세요.";
  }
  if (signal.includes("turn_budget_exhausted")) {
    return "이 요청의 자동 전달 한도에 도달했어요. 프로젝트 PM 대화에서 이어서 진행해 주세요.";
  }
  if (signal.includes("project_not_found")) {
    return "대상 프로젝트를 찾지 못했어요. 활성 프로젝트인지 확인해 주세요.";
  }
  if (raw.trim()) {
    return raw.trim();
  }
  return "요청을 처리하지 못했어요.";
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
  checkIntercept: (input: UserInputInit) => HomeProjectInterceptDecision;
  reportBlocked: (targetLabel: string, content: string, message: string) => void;
  sendTargeted: (input: UserInputInit) => Promise<HomeProjectRequestResult | null>;
  confirmCandidate: (candidate: HomeProjectCandidate) => Promise<void>;
  dismiss: () => void;
}

export function useHomeProjectRequestController(
  draftKey = "role:orchestrator",
): HomeProjectRequestController {
  const client = useClient();
  const snapshotProjects = useSnapshotData((s) => s.projects, []);
  const projects = useMemo(
    () =>
      snapshotProjects
        .filter((p) => !p.archivedAt)
        .map((p) => ({ id: p.id, name: p.name, createdAt: p.createdAt })),
    [snapshotProjects],
  );
  const recipient = useComposerStore((s) => getDraft(s, draftKey).recipient);
  const setSelectedProjectId = useCallback(
    (id: string | null) => {
      const project = projects.find((p) => p.id === id);
      useComposerStore.getState().setRecipient(
        draftKey,
        project ? { id: project.id, createdAt: project.createdAt } : undefined,
      );
    },
    [draftKey, projects],
  );
  const [state, setState] = useState<HomeProjectRequestUiState>({ phase: "idle" });
  const [confirmingBindingId, setConfirmingBindingId] = useState<string | null>(null);
  const pendingSendRef = useRef(false);
  const pendingConfirmBindingRef = useRef<string | null>(null);
  const requestSeqRef = useRef(0);
  const stateRef = useRef(state);
  stateRef.current = state;

  const activeSelectedProject = projects.find(
    (p) => p.id === recipient?.id && p.createdAt === recipient.createdAt,
  );
  const targetPaused =
    activeSelectedProject &&
    snapshotProjects.some((p) => p.id === activeSelectedProject.id && p.killSwitch);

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
      if (recipient && !activeSelectedProject) {
        return {
          kind: "blocked",
          targetLabel: recipient.id,
          content: trimmed,
          message: "저장된 프로젝트를 찾을 수 없어요. 요청을 보낼 대상을 다시 선택해 주세요.",
        };
      }
      if (activeSelectedProject) {
        if (targetPaused) {
          return {
            kind: "blocked",
            targetLabel: activeSelectedProject.name,
            content: trimmed,
            message: "프로젝트가 일시 정지 상태예요. 정지를 해제한 뒤 다시 보내 주세요.",
          };
        }
        if (hasAttachments) {
          return {
            kind: "blocked",
            targetLabel: activeSelectedProject.name,
            content: trimmed,
            message: HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE,
          };
        }
        return trimmed ? { kind: "send" } : { kind: "none" };
      }
      const directive = parseHomeProjectDirective(trimmed);
      if (!directive) return { kind: "none" };
      if (hasAttachments) {
        return {
          kind: "blocked",
          targetLabel: directive.projectName,
          content: directive.content,
          message: HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE,
        };
      }
      return { kind: "send" };
    },
    [activeSelectedProject, recipient, targetPaused],
  );

  const reportBlocked = useCallback((targetLabel: string, content: string, message: string) => {
    requestSeqRef.current += 1;
    setState({ phase: "error", targetLabel, content, message });
  }, []);

  const sendTargeted = useCallback(
    async (input: UserInputInit): Promise<HomeProjectRequestResult | null> => {
      const target = resolveTarget(input);
      if (!target || pendingSendRef.current || (input.attachments?.length ?? 0) > 0) {
        return null;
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
          requestId: nextRequestId(),
        });
        if (requestSeqRef.current !== seq) {
          return result;
        }
        if (result.kind === "delivered") {
          setState({
            phase: "delivered",
            bindingId: result.bindingId,
            projectId: result.projectId,
            projectName: projectNameFor(result.projectId, target.targetLabel),
            sessionId: result.sessionId,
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
          });
        }
        return result;
      } catch (error) {
        if (requestSeqRef.current === seq) {
          const message = formatHomeProjectRequestError(error);
          setState({
            phase: "error",
            targetLabel: target.targetLabel,
            content: target.content,
            message,
          });
        }
        throw error;
      } finally {
        pendingSendRef.current = false;
      }
    },
    [client, projectNameFor, resolveTarget],
  );

  const confirmCandidate = useCallback(
    async (candidate: HomeProjectCandidate): Promise<void> => {
      const current = stateRef.current;
      if (current.phase !== "ambiguous") return;
      if (pendingConfirmBindingRef.current === current.bindingId) return;
      const bindingId = current.bindingId;
      const originalContent = current.content;
      pendingConfirmBindingRef.current = bindingId;
      setConfirmingBindingId(bindingId);
      try {
        const result = await client.orchestration.confirmHomeProjectRequest(bindingId, {
          content: originalContent,
          targetProjectId: candidate.projectId,
          targetEpoch: candidate.targetEpoch,
        });
        setState((prev) => {
          if (prev.phase !== "ambiguous" || prev.bindingId !== bindingId) {
            return prev;
          }
          if (result.kind === "delivered") {
            return {
              phase: "delivered",
              bindingId: result.bindingId,
              projectId: result.projectId,
              projectName: projectNameFor(result.projectId, candidate.projectName),
              sessionId: result.sessionId,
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
          };
        });
      } catch (error) {
        const message = formatHomeProjectRequestError(error);
        setState((prev) =>
          prev.phase === "ambiguous" && prev.bindingId === bindingId
            ? { ...prev, error: message }
            : prev,
        );
      } finally {
        if (pendingConfirmBindingRef.current === bindingId) {
          pendingConfirmBindingRef.current = null;
        }
        setConfirmingBindingId((prev) => (prev === bindingId ? null : prev));
      }
    },
    [client, projectNameFor],
  );

  const dismiss = useCallback(() => {
    requestSeqRef.current += 1;
    setState({ phase: "idle" });
  }, []);

  return {
    projects:
      recipient && !activeSelectedProject ? projects.filter((p) => p.id !== recipient.id) : projects,
    selectedProjectId: recipient?.id ?? null,
    setSelectedProjectId,
    state,
    isBusy: state.phase === "sending" || confirmingBindingId !== null,
    checkIntercept,
    reportBlocked,
    sendTargeted,
    confirmCandidate,
    dismiss,
  };
}
