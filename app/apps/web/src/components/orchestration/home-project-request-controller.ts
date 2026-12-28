import type { Snapshot, UserInputInit } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useHostControlLocks } from "@/components/shell/host-mode-banner";
import {
  type HomeProjectRequestUiState,
  type HomeProjectTargetOption,
  parseHomeProjectDirective,
} from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import type {
  HomeProjectCandidate,
  HomeProjectRequestInput,
  HomeProjectRequestResult,
} from "@/lib/api/feature-apis";
import { ApiRequestError } from "@/lib/api/http";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import {
  type BlockedMaterialSend,
  classifyMaterialApiError,
  getProjectMaterialsCopy,
  type MaterialDraftRef,
  toMaterialDraftRef,
  toWireMaterialRef,
} from "@/lib/project-materials";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { draftActionAllowed, getDraft, useComposerStore } from "@/stores/composer";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import { draftsLocked, useConnectionStore } from "@/stores/connection";

export const HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE =
  "프로젝트 담당자 직접 요청에는 첨부 파일을 함께 보낼 수 없어요. 첨부를 빼고 보내거나 프로젝트 담당자 대화에서 보내 주세요.";

const HOME_PROJECT_READONLY_BLOCKED_MESSAGE =
  "읽기 전용 권한에서는 프로젝트 담당자 요청을 보낼 수 없어요.";

const HOME_PROJECT_LOCKED_BLOCKED_MESSAGE =
  "읽기 전용 또는 잠금 상태에서는 프로젝트 담당자 요청을 보낼 수 없어요.";

const HOME_MATERIAL_ROUTE_UNSUPPORTED_MESSAGE =
  getProjectMaterialsCopy("ko").errorNotices.route_unsupported;

function materialRetryKey(material: MaterialDraftRef | null): string {
  return material
    ? `${material.projectId}:${material.id}:${material.sha256}:${material.kind}`
    : "none";
}

const HOME_PROJECT_INVALID_TARGET_MESSAGE =
  "저장된 프로젝트에 보낼 수 없어요. 대상을 다시 선택하거나 지정을 해제해 주세요.";

const HOME_PROJECT_PAUSED_MESSAGE =
  "프로젝트가 일시 정지 상태예요. 정지를 해제한 뒤 다시 보내 주세요.";

const IDLE: HomeProjectRequestUiState = { phase: "idle" };

export function isHomeProjectTargetTrigger(text: string): boolean {
  const trimmed = text.trim();
  return trimmed === "/pm" || trimmed === "/project";
}

function nonChipDraftText(draft: {
  readonly text: string;
  readonly segments?: ReadonlyArray<{ readonly kind: "text"; readonly text: string } | { readonly kind: "chip"; readonly id: string }>;
}): string {
  if (!draft.segments) return draft.text;
  return draft.segments
    .filter((seg): seg is { readonly kind: "text"; readonly text: string } => seg.kind === "text")
    .map((seg) => seg.text)
    .join("");
}

const inlineReportedHomeProjectErrors = new WeakSet<object>();

function markHomeProjectErrorShownInline<T>(error: T): T {
  if (typeof error === "object" && error !== null) {
    inlineReportedHomeProjectErrors.add(error);
  }
  return error;
}

export function wasHomeProjectErrorShownInline(error: unknown): boolean {
  return typeof error === "object" && error !== null && inlineReportedHomeProjectErrors.has(error);
}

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
  const materialCode = classifyMaterialApiError(error);
  if (
    materialCode &&
    materialCode !== "offline" &&
    materialCode !== "unsupported" &&
    materialCode !== "request_failed"
  ) {
    const koCopy = getProjectMaterialsCopy("ko");
    return {
      code: materialCode,
      message: koCopy.errorNotices[materialCode],
      canRetry: false,
      readOnly: false,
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
      message:
        "이 요청의 자동 전달 한도에 도달했어요. 프로젝트 담당자 대화에서 이어서 진행해 주세요.",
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
  const transient = status === null || status === 0 || status >= 500 || status === 408;
  return {
    code: normalizedCode || (status !== null ? `http_${status}` : null),
    message: raw.trim() || "요청을 처리하지 못했어요.",
    canRetry: transient,
    readOnly: false,
  };
}

export function formatHomeProjectRequestError(error: unknown): string {
  return classifyHomeProjectRequestError(error).message;
}

export type HomeProjectInterceptDecision =
  | { kind: "none" }
  | { kind: "send" }
  | { kind: "blocked"; targetLabel: string; content: string; message: string };

interface PendingRetryRequest {
  readonly requestId: string;
  readonly homeMessageId: string;
  readonly targetKey: string;
  readonly content: string;
  readonly materialKey: string;
}

export interface HomeProjectRequestController {
  projects: HomeProjectTargetOption[];
  selectedProjectId: string | null;
  showTargetPicker: boolean;
  setSelectedProjectId: (projectId: string | null) => void;
  selectedMaterial: MaterialDraftRef | null;
  setSelectedMaterial: (material: MaterialDraftRef | null) => void;
  materialBlocked: BlockedMaterialSend | null;
  refreshingMaterial: boolean;
  refreshMaterial: () => Promise<void>;
  unlinkMaterial: () => void;
  state: HomeProjectRequestUiState;
  isBusy: boolean;
  isLocked: boolean;
  checkIntercept: (input: UserInputInit) => HomeProjectInterceptDecision;
  reportBlocked: (targetLabel: string, content: string, message: string) => void;
  sendTargeted: (input: UserInputInit) => Promise<HomeProjectRequestResult | null>;
  confirmCandidate: (candidate: HomeProjectCandidate) => Promise<void>;
  dismiss: () => void;
}

type ResolvedRequest =
  | Exclude<HomeProjectInterceptDecision, { kind: "send" }>
  | { kind: "send"; targetLabel: string; request: HomeProjectRequestInput };

export function useHomeProjectRequestController(
  draftKey = "role:orchestrator",
): HomeProjectRequestController {
  const client = useClient();
  const queryClient = useQueryClient();
  const hostLocks = useHostControlLocks();
  const epoch = useComposerDraftAuthEpoch();
  const authReset = useConnectionStore(
    (s) => s.auth === "unauthorized" || (Boolean(client.draftIdentity) && s.auth !== "ok"),
  );
  const authLocked = useConnectionStore(
    (s) => draftsLocked(s) || (Boolean(client.draftIdentity) && s.auth !== "ok"),
  );
  const hostLocked = useConnectionStore((s) => s.hostMode !== "normal");
  const [readOnlyEpoch, setReadOnlyEpoch] = useState<number | null>(null);
  const readOnlyDenied = readOnlyEpoch === epoch;
  const isLocked = authLocked || readOnlyDenied || hostLocked || hostLocks.hostMode !== "normal";
  const scope = useMemo(() => ({ draftKey, epoch, authReset }), [draftKey, epoch, authReset]);
  const activeScope = useRef<typeof scope | null>(null);
  const [selectedMaterial, setSelectedMaterialState] = useState<MaterialDraftRef | null>(null);
  const [materialBlocked, setMaterialBlocked] = useState<BlockedMaterialSend | null>(null);
  const [refreshingMaterial, setRefreshingMaterial] = useState(false);
  const [state, setState] = useState<HomeProjectRequestUiState>(IDLE);
  const stateRef = useRef(state);
  const [confirmingBindingId, setConfirmingBindingId] = useState<string | null>(null);
  const pendingSendRef = useRef<number | null>(null);
  const pendingConfirmRef = useRef<number | null>(null);
  const lastFailedRequestRef = useRef<PendingRetryRequest | null>(null);
  const requestSeqRef = useRef(0);
  const materialSeqRef = useRef(0);
  const materialRefreshSeqRef = useRef(0);
  const selectedMaterialRef = useRef(selectedMaterial);
  selectedMaterialRef.current = selectedMaterial;

  const setSelectedMaterial = useCallback((material: MaterialDraftRef | null) => {
    materialSeqRef.current += 1;
    materialRefreshSeqRef.current += 1;
    lastFailedRequestRef.current = null;
    selectedMaterialRef.current = material;
    setSelectedMaterialState(material);
    setMaterialBlocked(null);
    setRefreshingMaterial(false);
  }, []);

  const unlinkMaterial = useCallback(() => {
    materialSeqRef.current += 1;
    materialRefreshSeqRef.current += 1;
    lastFailedRequestRef.current = null;
    selectedMaterialRef.current = null;
    setSelectedMaterialState(null);
    setMaterialBlocked(null);
    setRefreshingMaterial(false);
  }, []);

  const refreshMaterial = useCallback(async () => {
    const linked = selectedMaterialRef.current;
    if (!linked || !client.projectMaterials) return;
    const capturedMaterialSeq = materialSeqRef.current;
    const refreshSeq = ++materialRefreshSeqRef.current;
    setRefreshingMaterial(true);
    try {
      const fresh = await client.projectMaterials.preview(linked.projectId, linked.id, {
        forSend: false,
      });
      if (
        materialSeqRef.current !== capturedMaterialSeq ||
        materialRefreshSeqRef.current !== refreshSeq ||
        activeScope.current !== scope ||
        scope.authReset ||
        draftsLocked(useConnectionStore.getState()) ||
        scope.epoch !== getComposerDraftAuthEpoch()
      ) {
        return;
      }
      const refreshed = toMaterialDraftRef(fresh);
      materialSeqRef.current += 1;
      lastFailedRequestRef.current = null;
      selectedMaterialRef.current = refreshed;
      setSelectedMaterialState(refreshed);
      setMaterialBlocked(null);
    } catch (error) {
      if (
        materialSeqRef.current !== capturedMaterialSeq ||
        materialRefreshSeqRef.current !== refreshSeq ||
        activeScope.current !== scope ||
        scope.authReset ||
        draftsLocked(useConnectionStore.getState()) ||
        scope.epoch !== getComposerDraftAuthEpoch()
      ) {
        return;
      }
      setMaterialBlocked({
        projectId: linked.projectId,
        reason: classifyMaterialApiError(error) ?? "request_failed",
        material: linked,
        serverMessage: error instanceof Error ? error.message : undefined,
      });
    } finally {
      if (materialRefreshSeqRef.current === refreshSeq) {
        setRefreshingMaterial(false);
      }
    }
  }, [client.projectMaterials, scope]);

  const show = useCallback((next: HomeProjectRequestUiState) => {
    stateRef.current = next;
    setState(next);
  }, []);

  useLayoutEffect(() => {
    activeScope.current = scope;
    show(IDLE);
    setConfirmingBindingId(null);
    return () => {
      activeScope.current = null;
      requestSeqRef.current += 1;
      materialSeqRef.current += 1;
      materialRefreshSeqRef.current += 1;
      pendingSendRef.current = null;
      pendingConfirmRef.current = null;
      lastFailedRequestRef.current = null;
      setRefreshingMaterial(false);
    };
  }, [scope, show]);

  const isCurrent = useCallback(() => {
    const connection = useConnectionStore.getState();
    return (
      activeScope.current === scope &&
      !scope.authReset &&
      scope.epoch === getComposerDraftAuthEpoch() &&
      !draftsLocked(connection) &&
      (!client.draftIdentity || connection.auth === "ok")
    );
  }, [client, scope]);
  const snapshotProjects = useSnapshotData((s) => s.projects, []);
  const recipient = useComposerStore((s) => getDraft(s, draftKey).recipient);
  const hasTargetTrigger = useComposerStore((s) =>
    isHomeProjectTargetTrigger(nonChipDraftText(getDraft(s, draftKey))),
  );
  const projects = useMemo(
    () =>
      snapshotProjects
        .filter(
          (p) =>
            !p.archivedAt &&
            (p.id !== recipient?.id || (p.createdAt === recipient.createdAt && !p.killSwitch)),
        )
        .map((p) => ({ id: p.id, name: p.name, createdAt: p.createdAt })),
    [recipient, snapshotProjects],
  );
  const selectedProjectId = recipient?.id ?? null;
  const showTargetPicker =
    Boolean(selectedProjectId) ||
    (projects.length > 0 && (selectedMaterial !== null || hasTargetTrigger));
  const setSelectedProjectId = useCallback(
    (id: string | null) => {
      if (!isCurrent() || !draftActionAllowed(epoch)) return;
      const store = useComposerStore.getState();
      if (id === null) {
        store.setRecipient(draftKey, undefined);
        return;
      }
      const selected = projects.find((p) => p.id === id);
      if (!selected) return;
      const live = queryClient
        .getQueryData<Snapshot>(snapshotKey)
        ?.projects.find((p) => p.id === id);
      if (!live || live.archivedAt || live.createdAt !== selected.createdAt) return;
      store.setRecipient(draftKey, { id, createdAt: live.createdAt });
      const updated = getDraft(useComposerStore.getState(), draftKey);
      if (
        updated.recipient?.id === id &&
        updated.recipient.createdAt === live.createdAt &&
        isHomeProjectTargetTrigger(nonChipDraftText(updated))
      ) {
        if (updated.segments) {
          const chipsOnly = updated.segments.filter((seg) => seg.kind === "chip");
          store.setDocument(draftKey, chipsOnly, updated.attachments);
        } else {
          store.setText(draftKey, "");
        }
      }
    },
    [draftKey, epoch, isCurrent, projects, queryClient],
  );

  const lockMessage = useCallback(() => {
    if (isClientDisconnected()) return offlineActionErrorMessage();
    if (readOnlyDenied) return HOME_PROJECT_READONLY_BLOCKED_MESSAGE;
    const hostMode = queryClient.getQueryData<Snapshot>(snapshotKey)?.hostMode;
    if (!draftActionAllowed(epoch) || (hostMode && hostMode !== "normal")) {
      return HOME_PROJECT_LOCKED_BLOCKED_MESSAGE;
    }
    return null;
  }, [epoch, queryClient, readOnlyDenied]);

  const resolveRequest = useCallback(
    (input: UserInputInit): ResolvedRequest => {
      if (!isCurrent()) {
        return {
          kind: "blocked",
          targetLabel: "프로젝트 담당자",
          content: "",
          message: HOME_PROJECT_LOCKED_BLOCKED_MESSAGE,
        };
      }
      const live = getDraft(useComposerStore.getState(), draftKey).recipient;
      const directive = recipient ? null : parseHomeProjectDirective(input.text);
      if (!recipient && !live && !directive) {
        if (selectedMaterialRef.current) {
          return {
            kind: "blocked",
            targetLabel: "홈",
            content: input.text.trim(),
            message: HOME_MATERIAL_ROUTE_UNSUPPORTED_MESSAGE,
          };
        }
        return { kind: "none" };
      }
      const content = directive?.content ?? input.text.trim();
      const project = recipient
        ? queryClient
            .getQueryData<Snapshot>(snapshotKey)
            ?.projects.find((p) => p.id === recipient.id)
        : undefined;
      const targetLabel =
        project?.name ?? recipient?.id ?? directive?.projectName ?? "프로젝트 담당자";
      const blocked = (message: string) => ({
        kind: "blocked" as const,
        targetLabel,
        content,
        message,
      });
      if (live?.id !== recipient?.id || live?.createdAt !== recipient?.createdAt) {
        return blocked(HOME_PROJECT_INVALID_TARGET_MESSAGE);
      }
      if (
        recipient &&
        (!project || project.archivedAt || project.createdAt !== recipient.createdAt)
      ) {
        return blocked(HOME_PROJECT_INVALID_TARGET_MESSAGE);
      }
      if (project?.killSwitch) return blocked(HOME_PROJECT_PAUSED_MESSAGE);
      if (input.attachments?.length) return blocked(HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE);
      if (!content) return { kind: "none" };
      const reason = lockMessage();
      if (reason) return blocked(reason);
      return {
        kind: "send",
        targetLabel,
        request: recipient
          ? { content, targetProjectId: recipient.id, targetEpoch: recipient.createdAt }
          : { content, projectName: targetLabel },
      };
    },
    [draftKey, isCurrent, lockMessage, queryClient, recipient],
  );

  const checkIntercept = useCallback(
    (input: UserInputInit): HomeProjectInterceptDecision => {
      const decision = resolveRequest(input);
      return decision.kind === "send" ? { kind: "send" } : decision;
    },
    [resolveRequest],
  );

  const reportBlocked = useCallback(
    (targetLabel: string, content: string, message: string) => {
      if (!isCurrent()) return;
      requestSeqRef.current += 1;
      const errorCode =
        message === HOME_MATERIAL_ROUTE_UNSUPPORTED_MESSAGE
          ? "route_unsupported"
          : message === HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE
            ? "attachments_unsupported"
            : message === offlineActionErrorMessage()
              ? "offline"
              : message === HOME_PROJECT_READONLY_BLOCKED_MESSAGE
                ? "forbidden"
                : message === HOME_PROJECT_LOCKED_BLOCKED_MESSAGE
                  ? "host_locked"
                  : "blocked";
      if (errorCode === "route_unsupported" && selectedMaterialRef.current) {
        const linked = selectedMaterialRef.current;
        setMaterialBlocked({
          projectId: linked.projectId,
          reason: "route_unsupported",
          material: linked,
        });
      }
      show({
        phase: "error",
        targetLabel,
        content,
        message,
        errorCode,
        failedAt: new Date().toISOString(),
        canRetry: errorCode === "offline",
      });
    },
    [isCurrent, show],
  );

  const showResult = useCallback(
    (result: HomeProjectRequestResult, content: string, targetLabel: string) => {
      if (result.kind === "ambiguous_project_target") {
        show({
          phase: "ambiguous",
          bindingId: result.bindingId,
          reason: result.reason,
          content,
          candidates: result.candidates,
          ...(result.a2ui !== undefined ? { a2ui: result.a2ui } : {}),
          error: null,
          errorFailedAt: null,
        });
        return;
      }
      const snapshot = queryClient.getQueryData<Snapshot>(snapshotKey);
      const project = snapshot?.projects.find((p) => p.id === result.projectId);
      show({
        phase: "delivered",
        bindingId: result.bindingId,
        homeMessageId: result.homeMessageId,
        projectId: result.projectId,
        projectName: project?.name ?? targetLabel,
        sessionId: result.sessionId,
        provenance: extractWakeProvenance(result.wake),
        deliveredAt: new Date().toISOString(),
        content,
      });
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", result.sessionId] });
    },
    [queryClient, show],
  );

  const sendTargeted = useCallback(
    async (input: UserInputInit): Promise<HomeProjectRequestResult | null> => {
      if (pendingSendRef.current !== null) return null;
      const decision = resolveRequest(input);
      if (decision.kind === "none") return null;
      if (decision.kind === "blocked") {
        const { targetLabel, content, message } = decision;
        reportBlocked(targetLabel, content, message);
        if (message === HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MESSAGE) return null;
        if (message === offlineActionErrorMessage()) {
          throw markHomeProjectErrorShownInline(createOfflineApiError());
        }
        if (message === HOME_PROJECT_READONLY_BLOCKED_MESSAGE) {
          throw markHomeProjectErrorShownInline(new ApiRequestError(403, "forbidden", message));
        }
        if (message === HOME_PROJECT_LOCKED_BLOCKED_MESSAGE) {
          throw markHomeProjectErrorShownInline(new ApiRequestError(403, "host_locked", message));
        }
        throw markHomeProjectErrorShownInline(
          new ApiRequestError(409, "target_unavailable", message),
        );
      }
      const { request, targetLabel } = decision;
      const { content, targetProjectId, targetEpoch, projectName } = request;
      const targetKey = targetProjectId
        ? `id:${targetProjectId}:${targetEpoch}`
        : `name:${projectName}`;
      const linkedMaterial = selectedMaterialRef.current;
      const capturedMaterialSeq = materialSeqRef.current;
      const materialKey = materialRetryKey(linkedMaterial);
      const previous = lastFailedRequestRef.current;
      const retry =
        previous?.targetKey === targetKey &&
        previous.content === content &&
        previous.materialKey === materialKey
          ? previous
          : {
              requestId: nextRequestId("home-req"),
              homeMessageId: nextRequestId("home-msg"),
              targetKey,
              content,
              materialKey,
            };
      const seq = ++requestSeqRef.current;
      pendingSendRef.current = seq;
      setMaterialBlocked(null);
      show({ phase: "sending", targetLabel, content });
      try {
        const result = await client.orchestration.sendHomeProjectRequest({
          ...request,
          requestId: retry.requestId,
          homeMessageId: retry.homeMessageId,
          ...(linkedMaterial ? { materialRef: toWireMaterialRef(linkedMaterial) } : {}),
        });
        if (requestSeqRef.current !== seq || !isCurrent()) return null;
        lastFailedRequestRef.current = null;
        if (result.kind === "delivered" && materialSeqRef.current === capturedMaterialSeq) {
          materialSeqRef.current += 1;
          selectedMaterialRef.current = null;
          setSelectedMaterialState(null);
          setMaterialBlocked(null);
        }
        showResult(result, content, targetLabel);
        return result;
      } catch (error) {
        if (requestSeqRef.current !== seq || !isCurrent()) throw error;
        const classified = classifyHomeProjectRequestError(error);
        const materialReason = linkedMaterial ? classifyMaterialApiError(error) : null;
        if (linkedMaterial && materialReason) {
          setMaterialBlocked({
            projectId: linkedMaterial.projectId,
            reason: materialReason,
            material: linkedMaterial,
            serverMessage: error instanceof Error ? error.message : undefined,
          });
        }
        if (classified.readOnly) setReadOnlyEpoch(epoch);
        lastFailedRequestRef.current = classified.canRetry ? retry : null;
        if (
          classified.code === "binding_already_consumed" ||
          classified.code === "binding_not_pending" ||
          classified.code === "home_message_already_bound"
        ) {
          void queryClient.invalidateQueries({ queryKey: snapshotKey });
        }
        show({
          phase: "error",
          targetLabel,
          projectId: targetProjectId ?? null,
          content,
          message: classified.message,
          errorCode: classified.code,
          failedAt: new Date().toISOString(),
          canRetry: classified.canRetry,
        });
        throw markHomeProjectErrorShownInline(error);
      } finally {
        if (pendingSendRef.current === seq) pendingSendRef.current = null;
      }
    },
    [client, epoch, isCurrent, queryClient, reportBlocked, resolveRequest, show, showResult],
  );

  const confirmCandidate = useCallback(
    async (candidate: HomeProjectCandidate): Promise<void> => {
      if (!isCurrent() || state.phase !== "ambiguous" || stateRef.current !== state) return;
      if (pendingConfirmRef.current !== null) return;
      const { bindingId, content, candidates } = state;
      const selected = candidates.find(
        (c) => c.projectId === candidate.projectId && c.targetEpoch === candidate.targetEpoch,
      );
      if (!selected) return;
      const project = queryClient
        .getQueryData<Snapshot>(snapshotKey)
        ?.projects.find((p) => p.id === selected.projectId);
      const reason =
        lockMessage() ??
        (project?.archivedAt
          ? HOME_PROJECT_INVALID_TARGET_MESSAGE
          : project?.killSwitch
            ? HOME_PROJECT_PAUSED_MESSAGE
            : null);
      if (reason) {
        show({ ...state, error: reason, errorFailedAt: new Date().toISOString() });
        return;
      }
      const linkedMaterial = selectedMaterialRef.current;
      if (linkedMaterial) {
        setMaterialBlocked({
          projectId: linkedMaterial.projectId,
          reason: "route_unsupported",
          material: linkedMaterial,
        });
        show({
          ...state,
          error: HOME_MATERIAL_ROUTE_UNSUPPORTED_MESSAGE,
          errorFailedAt: new Date().toISOString(),
        });
        return;
      }
      const seq = ++requestSeqRef.current;
      pendingConfirmRef.current = seq;
      setConfirmingBindingId(bindingId);
      try {
        const result = await client.orchestration.confirmHomeProjectRequest(bindingId, {
          content,
          targetProjectId: selected.projectId,
          targetEpoch: selected.targetEpoch,
        });
        if (requestSeqRef.current !== seq || !isCurrent()) return;
        showResult(result, content, selected.projectName);
      } catch (error) {
        if (requestSeqRef.current !== seq || !isCurrent()) return;
        const classified = classifyHomeProjectRequestError(error);
        if (classified.readOnly) setReadOnlyEpoch(epoch);
        show({ ...state, error: classified.message, errorFailedAt: new Date().toISOString() });
      } finally {
        if (pendingConfirmRef.current === seq) {
          pendingConfirmRef.current = null;
          setConfirmingBindingId(null);
        }
      }
    },
    [client, epoch, isCurrent, lockMessage, queryClient, show, showResult, state],
  );

  const dismiss = useCallback(() => {
    if (!isCurrent()) return;
    requestSeqRef.current += 1;
    lastFailedRequestRef.current = null;
    show(IDLE);
  }, [isCurrent, show]);

  return {
    projects,
    selectedProjectId,
    showTargetPicker,
    setSelectedProjectId,
    selectedMaterial,
    setSelectedMaterial,
    materialBlocked,
    refreshingMaterial,
    refreshMaterial,
    unlinkMaterial,
    state: authLocked ? IDLE : state,
    isBusy: state.phase === "sending" || confirmingBindingId !== null,
    isLocked,
    checkIntercept,
    reportBlocked,
    sendTargeted,
    confirmCandidate,
    dismiss,
  };
}
