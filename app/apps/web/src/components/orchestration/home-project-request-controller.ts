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
  if (signal.includes("binding_already_consumed") || signal.includes("binding_not_pending")) {
    return "이미 처리된 요청이에요. 새 요청을 다시 보내 주세요.";
  }
  if (signal.includes("raw_sha256_mismatch")) {
    return "원래 요청 내용과 달라 확인하지 못했어요. 다시 요청해 주세요.";
  }
  if (signal.includes("target_not_candidate")) {
    return "선택한 프로젝트가 후보 목록에 없어요. 후보 중에서 다시 선택해 주세요.";
  }
  if (signal.includes("project_not_found")) {
    return "대상 프로젝트를 찾지 못했어요. 활성 프로젝트인지 확인해 주세요.";
  }
  if (raw.trim()) {
    return raw.trim();
  }
  return "요청을 처리하지 못했어요.";
}

export interface HomeProjectRequestController {
  projects: HomeProjectTargetOption[];
  selectedProjectId: string | null;
  setSelectedProjectId: (projectId: string | null) => void;
  state: HomeProjectRequestUiState;
  isBusy: boolean;
  shouldIntercept: (input: UserInputInit) => boolean;
  sendTargeted: (input: UserInputInit) => Promise<HomeProjectRequestResult | null>;
  confirmCandidate: (candidate: HomeProjectCandidate) => Promise<void>;
  dismiss: () => void;
}

export function useHomeProjectRequestController(): HomeProjectRequestController {
  const client = useClient();
  const snapshotProjects = useSnapshotData((s) => s.projects, []);
  const projects = useMemo<HomeProjectTargetOption[]>(
    () =>
      snapshotProjects
        .filter((p) => !p.archivedAt)
        .map((p) => ({ id: p.id, name: p.name, createdAt: p.createdAt })),
    [snapshotProjects],
  );
  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(null);
  const [state, setState] = useState<HomeProjectRequestUiState>({ phase: "idle" });
  const pendingSendRef = useRef(false);
  const pendingConfirmBindingRef = useRef<string | null>(null);
  const stateRef = useRef(state);
  stateRef.current = state;

  const activeSelectedProject = useMemo(
    () => (selectedProjectId ? (projects.find((p) => p.id === selectedProjectId) ?? null) : null),
    [projects, selectedProjectId],
  );

  const projectNameFor = useCallback(
    (projectId: string, fallback?: string) =>
      projects.find((p) => p.id === projectId)?.name ?? fallback ?? projectId,
    [projects],
  );

  const resolveTarget = useCallback(
    (input: UserInputInit) => {
      const trimmed = input.text.trim();
      if (!trimmed) return null;
      if (activeSelectedProject) {
        return {
          content: trimmed,
          targetProjectId: activeSelectedProject.id,
          targetEpoch: activeSelectedProject.createdAt,
          targetLabel: activeSelectedProject.name,
        };
      }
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

  const shouldIntercept = useCallback(
    (input: UserInputInit) => resolveTarget(input) !== null,
    [resolveTarget],
  );

  const sendTargeted = useCallback(
    async (input: UserInputInit): Promise<HomeProjectRequestResult | null> => {
      const target = resolveTarget(input);
      if (!target || pendingSendRef.current) return null;
      pendingSendRef.current = true;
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
        const message = formatHomeProjectRequestError(error);
        setState({
          phase: "error",
          targetLabel: target.targetLabel,
          content: target.content,
          message,
        });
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
      pendingConfirmBindingRef.current = current.bindingId;
      try {
        const result = await client.orchestration.confirmHomeProjectRequest(current.bindingId, {
          content: current.content,
          targetProjectId: candidate.projectId,
          targetEpoch: candidate.targetEpoch,
        });
        if (result.kind === "delivered") {
          setState({
            phase: "delivered",
            bindingId: result.bindingId,
            projectId: result.projectId,
            projectName: projectNameFor(result.projectId, candidate.projectName),
            sessionId: result.sessionId,
            content: current.content,
          });
        } else {
          setState({
            phase: "ambiguous",
            bindingId: result.bindingId,
            reason: result.reason,
            content: current.content,
            candidates: result.candidates,
            error: null,
          });
        }
      } catch (error) {
        const message = formatHomeProjectRequestError(error);
        setState((prev) =>
          prev.phase === "ambiguous" && prev.bindingId === current.bindingId
            ? { ...prev, error: message }
            : prev,
        );
      } finally {
        if (pendingConfirmBindingRef.current === current.bindingId) {
          pendingConfirmBindingRef.current = null;
        }
      }
    },
    [client, projectNameFor],
  );

  const dismiss = useCallback(() => {
    setState({ phase: "idle" });
  }, []);

  return {
    projects,
    selectedProjectId: activeSelectedProject?.id ?? null,
    setSelectedProjectId,
    state,
    isBusy: state.phase === "sending",
    shouldIntercept,
    sendTargeted,
    confirmCandidate,
    dismiss,
  };
}
