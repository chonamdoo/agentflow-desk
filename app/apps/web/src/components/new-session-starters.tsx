import type { Project, StarterIssueItem, UiLanguage } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import {
  AlertCircle,
  ArrowUpRight,
  BookOpen,
  ChevronDown,
  ChevronUp,
  Compass,
  Eye,
  EyeOff,
  FileText,
  GitPullRequestDraft,
  Lock,
  RotateCcw,
  Sparkles,
  WifiOff,
} from "lucide-react";
import { useCallback, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { StarterOverwriteDialog } from "@/components/starter-overwrite-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ApiRequestError, useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { ago } from "@/lib/format";
import {
  applyStarterDraftText,
  attachmentIdsOf,
  buildStarterIssueDraftPrompt,
  canApplyUndoDraft,
  getStarterCopy,
  hasExistingDraftContent,
  hasLatestTurnFailed,
  isSameStarterPrompt,
  isSessionDirectlyFailed,
  isStarterIssuesAllowedForMaterial,
  resolveStarterIssueNoticeKind,
  type StarterBlockKind,
  type StarterIssueSendBlockReason,
  type StarterUndoSnapshot,
  selectLatestProjectAgentSession,
  shouldAutoCollapseStarters,
  starterIssueFailure,
} from "@/lib/new-session-starters";
import { isClientDisconnected } from "@/lib/offline-guard";
import type { MaterialDraftRef } from "@/lib/project-materials";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import {
  draftActionAllowed,
  getDraft,
  newSessionDraftKey,
  useComposerStore,
} from "@/stores/composer";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import {
  getNewSessionDraft,
  type StarterIssueDraftRef,
  useNewSessionStore,
} from "@/stores/new-session";

interface PendingDraftChoice {
  readonly projectId: string;
  readonly prompt: string;
  readonly starterIssue: StarterIssueDraftRef | null;
  readonly hasText: boolean;
  readonly existingText: string;
  readonly attachmentCount: number;
  readonly triggerEl: HTMLButtonElement | null;
  readonly generation: number;
}

interface ValidatedIssueDetail {
  readonly projectId: string;
  readonly generation: number;
  readonly materialKey: string;
  readonly item: StarterIssueItem;
}

interface DetailBlockedState {
  readonly projectId: string;
  readonly generation: number;
  readonly materialKey: string;
  readonly number: number;
  readonly reason: StarterIssueSendBlockReason;
}

function isUnsupportedStarterIssuesError(error: unknown): boolean {
  if (!(error instanceof ApiRequestError)) return false;
  return error.status === 404 || error.status === 501 || error.code === "capability_unavailable";
}

function subscribeOnline(onStoreChange: () => void): () => void {
  window.addEventListener("online", onStoreChange);
  window.addEventListener("offline", onStoreChange);
  return () => {
    window.removeEventListener("online", onStoreChange);
    window.removeEventListener("offline", onStoreChange);
  };
}

function getOnlineSnapshot(): boolean {
  return typeof navigator === "undefined" ? true : navigator.onLine !== false;
}

function useBrowserOnline(): boolean {
  return useSyncExternalStore(subscribeOnline, getOnlineSnapshot, () => true);
}

export function NewSessionStarters({
  project,
  lang,
  supportsSlashCommands,
  isComposing,
  hasConflict,
  sending,
  blockKind,
  draftEpoch,
  liveStarterIssue,
  selectedMaterial = null,
  permissionGeneration,
  onDraftIssueChanged,
}: {
  project: Project;
  lang: UiLanguage;
  supportsSlashCommands: boolean;
  isComposing: boolean;
  hasConflict: boolean;
  sending: boolean;
  blockKind: StarterBlockKind | null;
  draftEpoch: number;
  liveStarterIssue: StarterIssueDraftRef | null;
  selectedMaterial?: MaterialDraftRef | null;
  permissionGeneration: number;
  onDraftIssueChanged?: () => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const starterIssuesSupported =
    Boolean(client.starterIssues) && isCapabilityAvailable(capabilities, "sessions.starter_issues");

  const copy = useMemo(() => getStarterCopy(lang), [lang]);
  const draftKey = newSessionDraftKey(project.id);
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const disconnected = useConnectionStore((s) => s.disconnected);
  const hostHeld = useConnectionStore((s) => s.hostMode !== "normal");
  const authLocked = useConnectionStore((s) => draftsLocked(s) || s.auth !== "ok");
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  const accountScope = useConnectionStore((s) => s.accountScope ?? "");
  const sessions = useSnapshotData((s) => s.sessions, []);
  const inbox = useSnapshotData((s) => s.inbox, []);
  const browserOnline = useBrowserOnline();
  const offline = !browserOnline || disconnected;

  const [hidden, setHidden] = useState(false);
  const [expandedSignature, setExpandedSignature] = useState<string | null>(null);
  const [guideOpen, setGuideOpen] = useState(false);
  const [selectedIssueNumber, setSelectedIssueNumber] = useState<number | null>(null);
  const [validatedDetail, setValidatedDetail] = useState<ValidatedIssueDetail | null>(null);
  const [detailBlocked, setDetailBlocked] = useState<DetailBlockedState | null>(null);
  const [validatingDetail, setValidatingDetail] = useState<{
    number: number;
    generation: number;
    materialKey: string;
  } | null>(null);
  const [mobileExpanded, setMobileExpanded] = useState(false);
  const [pendingChoice, setPendingChoice] = useState<PendingDraftChoice | null>(null);
  const [undoDraft, setUndoDraft] = useState<StarterUndoSnapshot | null>(null);

  const materialAllowsIssues = isStarterIssuesAllowedForMaterial(selectedMaterial);
  const selectedMaterialKey = selectedMaterial
    ? `${selectedMaterial.id}:${selectedMaterial.kind}:${selectedMaterial.sha256}`
    : "";

  const mountedRef = useRef(false);
  const focusFrameRef = useRef<number | null>(null);
  const closeReasonRef = useRef<"confirm" | "cancel" | null>(null);
  const detailRequestSeqRef = useRef(0);
  const activeProjectIdRef = useRef(project.id);
  const isComposingRef = useRef(isComposing);
  const blockKindRef = useRef(blockKind);
  const sendingRef = useRef(sending);
  const hasConflictRef = useRef(hasConflict);
  const permissionGenerationRef = useRef(permissionGeneration);
  const materialAllowsIssuesRef = useRef(materialAllowsIssues);
  const selectedMaterialKeyRef = useRef(selectedMaterialKey);
  const guideTriggerRef = useRef<HTMLButtonElement>(null);
  const issueTriggerRefs = useRef<Record<number, HTMLButtonElement | null>>({});

  const detailSectionRef = useCallback((node: HTMLElement | null) => {
    node?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, []);

  activeProjectIdRef.current = project.id;
  isComposingRef.current = isComposing;
  blockKindRef.current = blockKind;
  sendingRef.current = sending;
  hasConflictRef.current = hasConflict;
  permissionGenerationRef.current = permissionGeneration;
  materialAllowsIssuesRef.current = materialAllowsIssues;
  selectedMaterialKeyRef.current = selectedMaterialKey;

  const hasDraftAccessNow = () => draftActionAllowed(draftEpoch);
  const shouldQueryStarterIssues =
    project.kind === "github" &&
    materialAllowsIssues &&
    starterIssuesSupported &&
    !offline &&
    !hostHeld &&
    !authLocked &&
    blockKind !== "auth_locked";

  const starterIssuesKey = [
    "starter-issues",
    project.id,
    selectedMaterialKey,
    draftEpoch,
    permissionGeneration,
    hostInstanceId,
    accountScope,
  ];
  const starterIssuesQuery = useQuery({
    queryKey: starterIssuesKey,
    enabled: () => shouldQueryStarterIssues && hasDraftAccessNow(),
    staleTime: 0,
    gcTime: 0,
    retry: false,
    networkMode: "always",
    queryFn: async () => {
      if (!client.starterIssues) {
        throw new Error("Starter issues API unavailable");
      }
      const capturedProjectId = project.id;
      const capturedGeneration = permissionGeneration;
      const capturedMaterialKey = selectedMaterialKey;
      try {
        const res = await client.starterIssues.list(capturedProjectId, { limit: 3 });
        if (
          !mountedRef.current ||
          activeProjectIdRef.current !== capturedProjectId ||
          permissionGenerationRef.current !== capturedGeneration ||
          !materialAllowsIssuesRef.current ||
          selectedMaterialKeyRef.current !== capturedMaterialKey ||
          !hasDraftAccessNow()
        ) {
          return null;
        }
        return res;
      } catch (error) {
        if (
          error instanceof ApiRequestError &&
          error.status === 401 &&
          draftEpoch === getComposerDraftAuthEpoch()
        ) {
          useConnectionStore.getState().setAuth("unauthorized");
        }
        throw error;
      }
    },
  });

  const starterIssuesData =
    shouldQueryStarterIssues && !starterIssuesQuery.isError
      ? (starterIssuesQuery.data ?? null)
      : null;
  const starterIssuesItems = starterIssuesData?.status === "ok" ? starterIssuesData.items : [];
  const selectedIssue: StarterIssueItem | null =
    selectedIssueNumber === null ||
    !materialAllowsIssues ||
    starterIssuesData === null ||
    starterIssuesQuery.isError ||
    validatedDetail === null ||
    validatedDetail.projectId !== project.id ||
    validatedDetail.generation !== permissionGeneration ||
    validatedDetail.materialKey !== selectedMaterialKey ||
    validatedDetail.item.number !== selectedIssueNumber ||
    !starterIssuesItems.some(
      (item) => item.number === selectedIssueNumber && item.repo === validatedDetail.item.repo,
    )
      ? null
      : validatedDetail.item;

  if (
    (selectedIssueNumber !== null || validatedDetail !== null || validatingDetail !== null) &&
    (starterIssuesQuery.isError ||
      !shouldQueryStarterIssues ||
      !materialAllowsIssues ||
      (validatingDetail !== null &&
        (validatingDetail.generation !== permissionGeneration ||
          validatingDetail.materialKey !== selectedMaterialKey)) ||
      (validatedDetail !== null &&
        (validatedDetail.projectId !== project.id ||
          validatedDetail.generation !== permissionGeneration ||
          validatedDetail.materialKey !== selectedMaterialKey)))
  ) {
    detailRequestSeqRef.current += 1;
    setSelectedIssueNumber(null);
    setValidatedDetail(null);
    setValidatingDetail(null);
  }

  if (
    detailBlocked !== null &&
    (!materialAllowsIssues ||
      detailBlocked.projectId !== project.id ||
      detailBlocked.generation !== permissionGeneration ||
      detailBlocked.materialKey !== selectedMaterialKey ||
      authLocked ||
      blockKind === "auth_locked")
  ) {
    setDetailBlocked(null);
  }

  const visibleDetailBlocked =
    detailBlocked !== null &&
    materialAllowsIssues &&
    detailBlocked.projectId === project.id &&
    detailBlocked.generation === permissionGeneration &&
    detailBlocked.materialKey === selectedMaterialKey &&
    !authLocked &&
    blockKind !== "auth_locked"
      ? detailBlocked
      : null;

  if (
    pendingChoice !== null &&
    (sending ||
      hasConflict ||
      blockKind !== null ||
      isComposing ||
      pendingChoice.projectId !== project.id ||
      pendingChoice.generation !== permissionGeneration ||
      (pendingChoice.starterIssue !== null && !materialAllowsIssues))
  ) {
    setPendingChoice(null);
  }

  if (
    undoDraft !== null &&
    (undoDraft.generation !== permissionGeneration ||
      undoDraft.appliedStarterIssue !== liveStarterIssue)
  ) {
    setUndoDraft(null);
  }

  const mountRef = useCallback((node: HTMLElement | null) => {
    mountedRef.current = node !== null;
    return () => {
      mountedRef.current = false;
      if (focusFrameRef.current !== null) {
        cancelAnimationFrame(focusFrameRef.current);
        focusFrameRef.current = null;
      }
    };
  }, []);

  const canFillDraft = blockKind === null && !sending && !hasConflict;

  const isCurrentPermission = (
    expectedProjectId: string,
    expectedGeneration: number,
    detailRequest?: number,
  ) =>
    mountedRef.current &&
    activeProjectIdRef.current === expectedProjectId &&
    permissionGenerationRef.current === expectedGeneration &&
    (detailRequest === undefined || detailRequestSeqRef.current === detailRequest) &&
    hasDraftAccessNow();

  const isActionAllowedNow = (expectedProjectId: string, expectedGeneration: number): boolean => {
    if (!isCurrentPermission(expectedProjectId, expectedGeneration)) return false;
    if (isComposingRef.current) return false;
    if (blockKindRef.current !== null) return false;
    if (sendingRef.current || hasConflictRef.current) return false;
    if (project.killSwitch || project.archivedAt !== null) return false;
    return true;
  };

  const autoCollapsed = shouldAutoCollapseStarters({
    draft,
    isComposing,
    hasConflict,
    sending,
  });

  const collapseSignature = `${draft.text.length}:${draft.attachments.length}:${isComposing ? 1 : 0}:${hasConflict ? 1 : 0}:${sending ? 1 : 0}`;
  const forceExpanded =
    expandedSignature !== null && expandedSignature === collapseSignature && !isComposing;

  const showExpandedSurface = !hidden && (!autoCollapsed || forceExpanded);

  const visiblePendingChoice =
    pendingChoice !== null &&
    canFillDraft &&
    !isComposing &&
    pendingChoice.projectId === project.id &&
    pendingChoice.generation === permissionGeneration
      ? pendingChoice
      : null;

  const canUndo =
    canFillDraft &&
    canApplyUndoDraft({
      undo: undoDraft,
      liveDraft: draft,
      liveStarterIssue,
      isComposing,
      projectId: project.id,
      currentGeneration: permissionGeneration,
    });

  const restoreTriggerFocus = (
    triggerEl: HTMLButtonElement | null,
    expectedProjectId: string,
    expectedGeneration: number,
  ) => {
    if (!triggerEl) return;
    if (focusFrameRef.current !== null) {
      cancelAnimationFrame(focusFrameRef.current);
    }
    focusFrameRef.current = requestAnimationFrame(() => {
      focusFrameRef.current = null;
      if (!mountedRef.current) return;
      if (activeProjectIdRef.current !== expectedProjectId) return;
      if (permissionGenerationRef.current !== expectedGeneration) return;
      if (triggerEl.isConnected) triggerEl.focus();
    });
  };

  const applyDraftNow = (
    prompt: string,
    mode: "fill" | "append" | "replace",
    expectedProjectId: string,
    expectedGeneration: number,
    nextStarterIssue: StarterIssueDraftRef | null,
  ) => {
    if (!isActionAllowedNow(expectedProjectId, expectedGeneration)) return;
    const store = useComposerStore.getState();
    const newSessionStore = useNewSessionStore.getState();
    const liveDraft = getDraft(store, draftKey);
    const previousStarterIssue =
      getNewSessionDraft(newSessionStore, expectedProjectId).starterIssue ?? null;
    const resolvedStarterIssue =
      mode === "append" ? (nextStarterIssue ?? previousStarterIssue) : nextStarterIssue;
    const nextText = applyStarterDraftText(liveDraft.text, prompt, mode);
    const nextAttachmentIds = attachmentIdsOf(liveDraft);
    if (mode === "replace" || mode === "append") {
      setUndoDraft({
        projectId: expectedProjectId,
        previousText: liveDraft.text,
        appliedText: nextText,
        appliedAttachmentIds: nextAttachmentIds,
        previousStarterIssue,
        appliedStarterIssue: resolvedStarterIssue,
        generation: expectedGeneration,
      });
    } else {
      setUndoDraft(null);
    }
    store.setText(draftKey, nextText);
    newSessionStore.setStarterIssue(expectedProjectId, resolvedStarterIssue);
    onDraftIssueChanged?.();
    store.focus();
    setExpandedSignature(null);
    setSelectedIssueNumber(null);
    setValidatedDetail(null);
    setDetailBlocked(null);
  };

  const requestStarterFill = (
    prompt: string,
    starterIssue: StarterIssueDraftRef | null = null,
    triggerEl: HTMLButtonElement | null = null,
  ) => {
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGeneration;
    if (!isActionAllowedNow(capturedProjectId, capturedGeneration)) return;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (liveDraft.attachments.length === 0 && isSameStarterPrompt(liveDraft.text, prompt)) {
      if (starterIssue !== null) {
        useNewSessionStore.getState().setStarterIssue(capturedProjectId, starterIssue);
        onDraftIssueChanged?.();
      }
      store.focus();
      return;
    }
    if (hasExistingDraftContent(liveDraft)) {
      closeReasonRef.current = null;
      setPendingChoice({
        projectId: capturedProjectId,
        prompt,
        starterIssue,
        hasText: liveDraft.text.length > 0,
        existingText: liveDraft.text,
        attachmentCount: liveDraft.attachments.length,
        triggerEl,
        generation: capturedGeneration,
      });
      return;
    }
    applyDraftNow(prompt, "fill", capturedProjectId, capturedGeneration, starterIssue);
  };

  const requestIssueQuestionDraft = (
    item: StarterIssueItem,
    triggerEl: HTMLButtonElement | null = null,
  ) => {
    if (!materialAllowsIssuesRef.current) return;
    const prompt = buildStarterIssueDraftPrompt(lang, item.number);
    const issueRef: StarterIssueDraftRef = {
      repo: item.repo,
      number: item.number,
      title: item.title,
      syncedAt: starterIssuesData?.syncedAt ?? null,
    };
    requestStarterFill(prompt, issueRef, triggerEl);
  };

  const handleConfirmPending = (mode: "append" | "replace") => {
    closeReasonRef.current = "confirm";
    const choice = visiblePendingChoice;
    setPendingChoice(null);
    if (!choice) return;
    applyDraftNow(choice.prompt, mode, choice.projectId, choice.generation, choice.starterIssue);
  };

  const handleCancelPending = () => {
    if (closeReasonRef.current !== null) return;
    closeReasonRef.current = "cancel";
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGeneration;
    const triggerEl = visiblePendingChoice?.triggerEl ?? null;
    setPendingChoice(null);
    if (triggerEl) {
      restoreTriggerFocus(triggerEl, capturedProjectId, capturedGeneration);
    } else if (isActionAllowedNow(capturedProjectId, capturedGeneration)) {
      useComposerStore.getState().focus();
    }
  };

  const handleUndoReplace = () => {
    const snapshot = undoDraft;
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGeneration;
    if (!snapshot) return;
    if (!isActionAllowedNow(capturedProjectId, capturedGeneration)) {
      setUndoDraft(null);
      return;
    }
    const store = useComposerStore.getState();
    const newSessionStore = useNewSessionStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (
      !canApplyUndoDraft({
        undo: snapshot,
        liveDraft,
        liveStarterIssue:
          getNewSessionDraft(newSessionStore, capturedProjectId).starterIssue ?? null,
        isComposing: isComposingRef.current,
        projectId: capturedProjectId,
        currentGeneration: capturedGeneration,
      })
    ) {
      setUndoDraft(null);
      return;
    }
    store.setText(draftKey, snapshot.previousText);
    newSessionStore.setStarterIssue(capturedProjectId, snapshot.previousStarterIssue ?? null);
    onDraftIssueChanged?.();
    store.focus();
    setUndoDraft(null);
  };

  const handleCloseGuide = () => {
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGeneration;
    setGuideOpen(false);
    restoreTriggerFocus(guideTriggerRef.current, capturedProjectId, capturedGeneration);
  };

  const handleCloseIssueDetail = (issueNumber: number) => {
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGeneration;
    detailRequestSeqRef.current += 1;
    setSelectedIssueNumber(null);
    setValidatedDetail(null);
    setValidatingDetail(null);
    restoreTriggerFocus(
      issueTriggerRefs.current[issueNumber] ?? null,
      capturedProjectId,
      capturedGeneration,
    );
  };

  const handleToggleIssueDetail = async (item: StarterIssueItem) => {
    if (!materialAllowsIssuesRef.current) return;
    if (!isCurrentPermission(project.id, permissionGeneration)) return;
    if (selectedIssue?.number === item.number) {
      handleCloseIssueDetail(item.number);
      return;
    }
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGeneration;
    const capturedMaterialKey = selectedMaterialKey;
    const reqSeq = ++detailRequestSeqRef.current;
    setDetailBlocked(null);

    if (offline || isClientDisconnected()) {
      setSelectedIssueNumber(null);
      setValidatedDetail(null);
      setValidatingDetail(null);
      setDetailBlocked({
        projectId: capturedProjectId,
        generation: capturedGeneration,
        materialKey: capturedMaterialKey,
        number: item.number,
        reason: "offline",
      });
      return;
    }
    if (!starterIssuesSupported || !client.starterIssues) {
      setSelectedIssueNumber(null);
      setValidatedDetail(null);
      setValidatingDetail(null);
      setDetailBlocked({
        projectId: capturedProjectId,
        generation: capturedGeneration,
        materialKey: capturedMaterialKey,
        number: item.number,
        reason: "unsupported",
      });
      return;
    }

    setValidatingDetail({
      number: item.number,
      generation: capturedGeneration,
      materialKey: capturedMaterialKey,
    });
    try {
      const reval = await client.starterIssues.revalidate(capturedProjectId, item.number, {
        repo: item.repo,
        forSend: false,
      });
      if (
        !isCurrentPermission(capturedProjectId, capturedGeneration, reqSeq) ||
        !materialAllowsIssuesRef.current ||
        selectedMaterialKeyRef.current !== capturedMaterialKey
      ) {
        return;
      }
      setValidatingDetail(null);
      const reason = starterIssueFailure(item, reval);
      if (reason) {
        setSelectedIssueNumber(null);
        setValidatedDetail(null);
        setDetailBlocked({
          projectId: capturedProjectId,
          generation: capturedGeneration,
          materialKey: capturedMaterialKey,
          number: item.number,
          reason,
        });
        void queryClient.invalidateQueries({ queryKey: starterIssuesKey });
        return;
      }
      setDetailBlocked(null);
      setValidatedDetail({
        projectId: capturedProjectId,
        generation: capturedGeneration,
        materialKey: capturedMaterialKey,
        item: reval.item ?? item,
      });
      setSelectedIssueNumber(item.number);
    } catch (error) {
      if (
        error instanceof ApiRequestError &&
        error.status === 401 &&
        draftEpoch === getComposerDraftAuthEpoch()
      ) {
        useConnectionStore.getState().setAuth("unauthorized");
      }
      if (
        !isCurrentPermission(capturedProjectId, capturedGeneration, reqSeq) ||
        !materialAllowsIssuesRef.current ||
        selectedMaterialKeyRef.current !== capturedMaterialKey
      ) {
        return;
      }
      setValidatingDetail(null);
      setSelectedIssueNumber(null);
      setValidatedDetail(null);
      let reason: StarterIssueSendBlockReason = "request_failed";
      if (error instanceof ApiRequestError) {
        if (error.status === 401 || error.status === 403) reason = "permission_denied";
        else if (isUnsupportedStarterIssuesError(error)) reason = "unsupported";
        else if (error.status === 0) reason = "offline";
      }
      setDetailBlocked({
        projectId: capturedProjectId,
        generation: capturedGeneration,
        materialKey: capturedMaterialKey,
        number: item.number,
        reason,
      });
      void queryClient.invalidateQueries({ queryKey: starterIssuesKey });
    }
  };

  const handleOpenLinkedSession = (sessionId: string) => {
    if (!isCurrentPermission(project.id, permissionGeneration)) return;
    void navigate({ to: "/sessions/$sessionId", params: { sessionId } });
  };

  const queryUnsupported =
    shouldQueryStarterIssues &&
    starterIssuesQuery.isError &&
    isUnsupportedStarterIssuesError(starterIssuesQuery.error);

  const issueNoticeKind = resolveStarterIssueNoticeKind({
    project,
    materialAllowsIssues,
    offline,
    blockKind,
    capabilityAvailable: starterIssuesSupported,
    loading: shouldQueryStarterIssues && starterIssuesQuery.isPending,
    queryError: shouldQueryStarterIssues && starterIssuesQuery.isError,
    queryUnsupported,
    responseStatus: starterIssuesData?.status ?? null,
    itemCount: starterIssuesItems.length,
  });
  const issueNoticeText =
    issueNoticeKind === "none" ? null : copy.issueStatusNotices[issueNoticeKind];

  const remainingMobileCount = Math.max(0, copy.examples.length - 1);
  const latestAgentSession = useMemo(
    () =>
      selectLatestProjectAgentSession(sessions, project, {
        draftsLocked: authLocked,
        hostHeld,
        draftAccessAllowed: draftActionAllowed(draftEpoch),
        blockKind,
      }),
    [sessions, project, authLocked, hostHeld, draftEpoch, blockKind],
  );
  const directlyFailed = useMemo(
    () => (latestAgentSession ? isSessionDirectlyFailed(latestAgentSession, inbox) : false),
    [latestAgentSession, inbox],
  );
  const shouldProbeLatestTurn =
    latestAgentSession !== null &&
    !directlyFailed &&
    latestAgentSession.status === "idle" &&
    !offline;
  const latestTurnQuery = useQuery({
    queryKey: [
      "starter-failed-session",
      project.id,
      latestAgentSession?.id ?? "",
      latestAgentSession?.updatedAt ?? "",
      draftEpoch,
      hostInstanceId,
      accountScope,
    ],
    queryFn: () =>
      client.getSessionSnapshot(latestAgentSession?.id ?? "", { turns: 1, countEarlier: false }),
    enabled: shouldProbeLatestTurn,
    staleTime: 30_000,
    retry: false,
  });
  const latestRootThreadId =
    latestTurnQuery.data?.session.rootThreadId ??
    latestTurnQuery.data?.threads.find((thread) => thread.parentThreadId === null)?.id ??
    null;
  const probedTurnFailed =
    shouldProbeLatestTurn &&
    latestTurnQuery.data !== undefined &&
    latestTurnQuery.data.session.id === latestAgentSession.id &&
    latestTurnQuery.data.session.projectId === project.id &&
    latestTurnQuery.data.session.updatedAt === latestAgentSession.updatedAt &&
    hasLatestTurnFailed(latestTurnQuery.data.turns, latestRootThreadId);
  const lastFailure =
    latestAgentSession && (directlyFailed || probedTurnFailed) ? latestAgentSession : null;

  return (
    <section
      ref={mountRef}
      data-testid="new-session-starters"
      aria-label={copy.heading}
      className="mt-[var(--s4u)] w-full text-left sm:mt-[var(--s6u)]"
    >
      {lastFailure && (
        <div
          data-testid="starter-failed-session-section"
          data-project-id={project.id}
          data-session-id={lastFailure.id}
          className="mb-[var(--s3u)]"
        >
          <Link
            to="/sessions/$sessionId"
            params={{ sessionId: lastFailure.id }}
            data-testid="starter-last-failure-link"
            data-project-id={project.id}
            data-session-id={lastFailure.id}
            className="flex min-h-[var(--sz-control-lg)] w-full flex-wrap items-center justify-between gap-x-[var(--s3u)] gap-y-[var(--s1_5u)] rounded-[var(--r-xl)] border border-[color-mix(in_oklch,var(--failed)_34%,var(--line))] bg-[var(--s1)] px-[var(--s4u)] py-[var(--s3u)] text-left text-[var(--fg)] shadow-[var(--lift-1)] transition-colors hover:border-[var(--line-2)] hover:bg-[var(--s2)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)]"
          >
            <span className="flex min-w-0 flex-1 flex-wrap items-center gap-[var(--s2u)]">
              <Badge tone="failed" icon="blocked">
                {copy.previousFailureBadge}
              </Badge>
              <span
                data-testid="starter-last-failure-title"
                className="min-w-0 flex-1 truncate text-[length:var(--t-ui)] font-medium leading-[var(--lh-ui)] text-[var(--fg)]"
              >
                {lastFailure.title || lastFailure.purpose}
              </span>
            </span>
            <span className="inline-flex shrink-0 items-center gap-[var(--s1u)] text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] font-medium text-[var(--fg2)]">
              <span>{copy.previousFailureAction}</span>
              <ArrowUpRight
                className="size-[var(--sz-icon-sm)] shrink-0 text-[var(--fg3)]"
                aria-hidden="true"
              />
            </span>
          </Link>
        </div>
      )}
      {canUndo && (
        <div
          role="status"
          data-testid="starter-undo-banner"
          className="mb-[var(--s3u)] flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s3u)] text-xs text-[var(--fg2)]"
        >
          <span>{copy.undoAppliedNotice}</span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            data-testid="starter-undo-replace"
            className="h-11 min-h-11"
            onClick={handleUndoReplace}
          >
            <RotateCcw className="size-3.5" />
            {copy.undoReplace}
          </Button>
        </div>
      )}

      {!showExpandedSurface ? (
        <div
          data-testid="new-session-starters-collapsed"
          className="flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s4u)] shadow-[var(--lift-1)]"
        >
          <p className="min-w-0 flex-1 text-xs text-[var(--fg3)]">
            {hidden ? copy.subheading : copy.collapsedHint}
          </p>
          <div className="flex flex-wrap items-center gap-[var(--s2u)]">
            <Button
              ref={guideTriggerRef}
              type="button"
              variant="outline"
              size="sm"
              data-testid="starter-collapsed-guide"
              aria-expanded={guideOpen}
              className="h-11 min-h-11"
              onClick={() => setGuideOpen((open) => !open)}
            >
              <BookOpen className="size-3.5" />
              {guideOpen ? copy.guideClose : copy.guideCardTitle}
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              data-testid="starter-reopen"
              className="h-11 min-h-11 text-[var(--fg2)]"
              onClick={() => {
                setHidden(false);
                setExpandedSignature(collapseSignature);
              }}
            >
              <Sparkles className="size-3.5" />
              {copy.showStarters}
            </Button>
          </div>
        </div>
      ) : (
        <div
          data-testid="new-session-starters-panel"
          className="rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s4u)] shadow-[var(--lift-1)]"
        >
          <div className="flex flex-wrap items-start justify-between gap-[var(--s3u)]">
            <div className="flex min-w-0 flex-1 flex-col gap-[var(--s1u)]">
              <h3 className="t-title text-[var(--fg)]">{copy.heading}</h3>
              <p className="text-xs text-[var(--fg3)]">{copy.subheading}</p>
            </div>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              data-testid="starter-hide"
              className="h-11 min-h-11 shrink-0 text-xs text-[var(--fg3)] hover:text-[var(--fg)]"
              onClick={() => {
                setHidden(true);
                setExpandedSignature(null);
                setGuideOpen(false);
                setSelectedIssueNumber(null);
              }}
            >
              <EyeOff className="size-3.5" />
              {copy.hideStarters}
            </Button>
          </div>

          {blockKind && (
            <div
              role="status"
              data-testid="starter-blocked-note"
              data-block-kind={blockKind}
              className="mt-[var(--s3u)] flex items-start gap-[var(--s2u)] rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--needs)_35%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s2))] px-[var(--s4u)] py-[var(--s3u)] text-xs text-[var(--fg)]"
            >
              <Lock className="size-4 shrink-0 text-[var(--needs)]" />
              <span className="min-w-0 break-words leading-relaxed">
                {copy.blockNotices[blockKind]}
              </span>
            </div>
          )}

          {issueNoticeText && (
            <div
              role="status"
              data-testid="starter-issue-status"
              data-issue-status={issueNoticeKind}
              className="mt-[var(--s3u)] flex items-start gap-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s3u)] text-xs text-[var(--fg3)]"
            >
              {issueNoticeKind === "offline" ? (
                <WifiOff className="size-4 shrink-0 text-[var(--fg3)]" />
              ) : (
                <AlertCircle className="size-4 shrink-0 text-[var(--fg3)]" />
              )}
              <span className="min-w-0 break-words leading-relaxed">{issueNoticeText}</span>
            </div>
          )}

          {starterIssuesItems.length > 0 && (
            <div className="mt-[var(--s4u)]" data-testid="starter-issues-section">
              <p className="mb-[var(--s3u)] text-2xs font-medium tracking-wide text-[var(--fg3)]">
                {copy.issuesSectionTitle}
              </p>
              <div
                data-testid="starter-issues-grid"
                className="grid grid-cols-1 gap-[var(--s3u)] sm:grid-cols-2 lg:grid-cols-3"
              >
                {starterIssuesItems.map((item) => {
                  const isSelected = selectedIssue?.number === item.number;
                  const checkedTimestamp = starterIssuesData?.syncedAt ?? item.lastActivityAt;
                  return (
                    <article
                      key={`${item.repo}#${item.number}`}
                      data-testid={`starter-issue-card-${item.number}`}
                      data-reason-kind={item.reasonKind}
                      className={cn(
                        "flex min-w-0 flex-col justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border bg-[var(--s2)] p-[var(--s4u)] text-left text-[var(--fg)] shadow-[var(--lift-1)]",
                        isSelected
                          ? "border-[var(--line-2)] bg-[var(--s3)]"
                          : "border-[var(--line)]",
                      )}
                    >
                      <div className="flex min-w-0 flex-col gap-[var(--s2u)]">
                        <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                          <span className="inline-flex items-center gap-1 font-mono text-xs font-medium text-[var(--ember)]">
                            <GitPullRequestDraft className="size-3.5 shrink-0" />#{item.number}
                          </span>
                          <span className="rounded-full border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] py-[var(--s1u)] text-3xs text-[var(--fg3)]">
                            {copy.issueReasonLabels[item.reasonKind]}
                          </span>
                        </div>
                        <p className="break-words text-sm font-medium leading-snug text-[var(--fg)]">
                          {item.title}
                        </p>
                        <p className="text-3xs text-[var(--fg3)]">
                          {copy.issueDetailLastCheckedLabel} {ago(checkedTimestamp)}
                          {item.linkedSessionCount > 0
                            ? ` · ${copy.issueDetailLinkedSessions(item.linkedSessionCount)}`
                            : ""}
                        </p>
                      </div>
                      <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                        <Button
                          ref={(node) => {
                            issueTriggerRefs.current[item.number] = node;
                          }}
                          type="button"
                          variant="outline"
                          size="sm"
                          data-testid={`starter-issue-view-${item.number}`}
                          aria-expanded={isSelected}
                          disabled={validatingDetail?.number === item.number}
                          className="h-11 min-h-11 flex-1 justify-center text-xs"
                          onClick={() => void handleToggleIssueDetail(item)}
                        >
                          <Eye className="size-3.5 shrink-0" />
                          {copy.issueActionView}
                        </Button>
                        <Button
                          type="button"
                          variant="secondary"
                          size="sm"
                          data-testid={`starter-issue-draft-${item.number}`}
                          disabled={!canFillDraft}
                          className="h-11 min-h-11 flex-1 justify-center text-xs"
                          onClick={(event) => requestIssueQuestionDraft(item, event.currentTarget)}
                        >
                          {copy.issueActionDraft}
                        </Button>
                      </div>
                    </article>
                  );
                })}
              </div>
              {selectedIssue && (
                <section
                  ref={detailSectionRef}
                  data-testid="starter-issue-detail"
                  data-issue-number={selectedIssue.number}
                  aria-label={copy.issueDetailTitle}
                  className="mt-[var(--s3u)] rounded-[var(--r-xl)] border border-[var(--line-2)] bg-[var(--s2)] p-[var(--s4u)] text-left shadow-[var(--lift-1)]"
                >
                  <div className="flex flex-wrap items-start justify-between gap-[var(--s2u)]">
                    <div className="flex min-w-0 flex-1 flex-col gap-[var(--s1u)]">
                      <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                        <span className="rounded-full border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] py-[var(--s1u)] text-3xs text-[var(--fg3)]">
                          {copy.actionKindReadOnly}
                        </span>
                        <span className="font-mono text-xs font-medium text-[var(--ember)]">
                          #{selectedIssue.number}
                        </span>
                        <span className="text-3xs text-[var(--fg3)]">
                          {copy.issueReasonLabels[selectedIssue.reasonKind]}
                        </span>
                      </div>
                      <h4 className="break-words text-sm font-medium text-[var(--fg)]">
                        {selectedIssue.title}
                      </h4>
                    </div>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      data-testid="starter-issue-detail-close"
                      className="h-11 min-h-11 shrink-0"
                      onClick={() => handleCloseIssueDetail(selectedIssue.number)}
                    >
                      {copy.issueDetailClose}
                    </Button>
                  </div>
                  <div className="mt-[var(--s3u)] flex flex-wrap gap-x-[var(--s4u)] gap-y-[var(--s1u)] text-xs text-[var(--fg3)]">
                    <span>
                      {copy.issueDetailRepoLabel}:{" "}
                      <span className="font-mono">{selectedIssue.repo}</span>
                    </span>
                    <span>
                      {copy.issueDetailLastCheckedLabel}:{" "}
                      {ago(starterIssuesData?.syncedAt ?? selectedIssue.lastActivityAt)}
                    </span>
                    {selectedIssue.latestSessionTitle && (
                      <span className="truncate">{selectedIssue.latestSessionTitle}</span>
                    )}
                  </div>
                  <div className="mt-[var(--s4u)] flex flex-wrap items-center gap-[var(--s2u)] border-t border-[var(--line)] pt-[var(--s3u)]">
                    {selectedIssue.latestSessionId ? (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        data-testid="starter-issue-open-session"
                        className="h-11 min-h-11"
                        onClick={() =>
                          handleOpenLinkedSession(selectedIssue.latestSessionId as string)
                        }
                      >
                        <ArrowUpRight className="size-3.5" />
                        {copy.issueDetailOpenSession}
                      </Button>
                    ) : (
                      <span className="text-xs text-[var(--fg3)]">{copy.issueDetailNoSession}</span>
                    )}
                    <Button
                      type="button"
                      variant="default"
                      size="sm"
                      data-testid="starter-issue-draft-from-detail"
                      disabled={!canFillDraft}
                      className="h-11 min-h-11"
                      onClick={(event) =>
                        requestIssueQuestionDraft(selectedIssue, event.currentTarget)
                      }
                    >
                      {copy.issueActionDraft}
                    </Button>
                  </div>
                </section>
              )}
            </div>
          )}

          {visibleDetailBlocked && (
            <div
              role="status"
              data-testid="starter-issue-detail-blocked"
              data-issue-number={visibleDetailBlocked.number}
              data-revalidation-status={visibleDetailBlocked.reason}
              className="mt-[var(--s3u)] flex items-start gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line-2)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s3u)] text-xs text-[var(--fg2)]"
            >
              <AlertCircle className="mt-0.5 size-4 shrink-0 text-[var(--ember)]" />
              <span>{copy.issueSendBlockedNotices[visibleDetailBlocked.reason]}</span>
            </div>
          )}

          <div className="mt-[var(--s4u)]" data-testid="starter-examples-section">
            <p className="mb-[var(--s3u)] text-2xs font-medium tracking-wide text-[var(--fg3)]">
              {copy.examplesSectionTitle}
            </p>
            <div
              data-testid="starter-examples-grid"
              className="grid grid-cols-1 gap-[var(--s3u)] sm:grid-cols-2 lg:grid-cols-3"
            >
              <button
                ref={guideTriggerRef}
                type="button"
                data-testid="starter-card-guide"
                aria-expanded={guideOpen}
                onClick={() => setGuideOpen((open) => !open)}
                className={cn(
                  "flex min-h-11 w-full flex-col justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border bg-[var(--s2)] p-[var(--s4u)] text-left text-[var(--fg)] shadow-[var(--lift-1)] transition-colors duration-[var(--dur-1)] hover:border-[var(--line-2)] hover:bg-[var(--s3)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]",
                  guideOpen ? "border-[var(--line-2)] bg-[var(--s3)]" : "border-[var(--line)]",
                )}
              >
                <div className="flex min-w-0 flex-col gap-[var(--s2u)]">
                  <div className="flex items-center justify-between gap-[var(--s2u)]">
                    <BookOpen className="size-4 shrink-0 text-[var(--ember)]" />
                    <span className="rounded-full border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] py-[var(--s1u)] text-3xs text-[var(--fg3)]">
                      {copy.actionKindGuide}
                    </span>
                  </div>
                  <p className="break-words text-sm font-medium leading-snug text-[var(--fg)]">
                    {copy.guideCardTitle}
                  </p>
                  <p className="break-words text-xs leading-relaxed text-[var(--fg3)]">
                    {copy.guideCardSummary}
                  </p>
                </div>
              </button>

              {copy.examples.map((example, index) => {
                const hiddenOnCompactMobile = !mobileExpanded && index > 0;
                return (
                  <button
                    key={example.id}
                    type="button"
                    data-testid={`starter-card-${example.id}`}
                    disabled={!canFillDraft}
                    onClick={(event) =>
                      requestStarterFill(example.prompt, null, event.currentTarget)
                    }
                    className={cn(
                      "flex min-h-11 w-full flex-col justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] p-[var(--s4u)] text-left text-[var(--fg)] shadow-[var(--lift-1)] transition-colors duration-[var(--dur-1)] hover:border-[var(--line-2)] hover:bg-[var(--s3)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)] disabled:cursor-not-allowed disabled:opacity-50",
                      hiddenOnCompactMobile && "hidden sm:flex",
                    )}
                  >
                    <div className="flex min-w-0 flex-col gap-[var(--s2u)]">
                      <div className="flex items-center justify-between gap-[var(--s2u)]">
                        {example.id === "run_project" ? (
                          <Compass className="size-4 shrink-0 text-[var(--ember)]" />
                        ) : (
                          <FileText className="size-4 shrink-0 text-[var(--ember)]" />
                        )}
                        <span className="rounded-full border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] py-[var(--s1u)] text-3xs text-[var(--fg3)]">
                          {copy.actionKindDraft}
                        </span>
                      </div>
                      <p className="break-words text-sm font-medium leading-snug text-[var(--fg)]">
                        {example.title}
                      </p>
                      <p className="break-words text-xs leading-relaxed text-[var(--fg3)]">
                        {example.summary}
                      </p>
                    </div>
                  </button>
                );
              })}
            </div>

            {remainingMobileCount > 0 && (
              <div className="mt-[var(--s3u)] sm:hidden">
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  data-testid="starter-expand-mobile"
                  aria-expanded={mobileExpanded}
                  className="h-11 min-h-11 w-full justify-center"
                  onClick={() => setMobileExpanded((prev) => !prev)}
                >
                  {mobileExpanded ? (
                    <>
                      <ChevronUp className="size-4" />
                      {copy.showLessCards}
                    </>
                  ) : (
                    <>
                      <ChevronDown className="size-4" />
                      {copy.showMoreCards(remainingMobileCount)}
                    </>
                  )}
                </Button>
              </div>
            )}
          </div>
        </div>
      )}

      {guideOpen && (
        <section
          data-testid="new-session-guide"
          aria-label={copy.guideTitle}
          className="mt-[var(--s3u)] rounded-[var(--r-xl)] border border-[var(--line-2)] bg-[var(--s2)] p-[var(--s4u)] text-left shadow-[var(--lift-1)]"
        >
          <div className="flex items-center justify-between gap-[var(--s2u)]">
            <h4 className="t-title text-[var(--fg)]">{copy.guideTitle}</h4>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              data-testid="starter-guide-close"
              className="h-11 min-h-11"
              onClick={handleCloseGuide}
            >
              {copy.guideClose}
            </Button>
          </div>
          <ol className="mt-[var(--s3u)] flex flex-col gap-[var(--s2u)] text-xs leading-relaxed text-[var(--fg2)]">
            {copy.guideSteps.map((step) => (
              <li key={step}>{step}</li>
            ))}
          </ol>
          <div className="mt-[var(--s3u)] flex flex-col gap-[var(--s2u)] border-t border-[var(--line)] pt-[var(--s3u)] text-xs text-[var(--fg3)]">
            <p data-testid="starter-guide-at">{copy.guideAtHint}</p>
            <p data-testid="starter-guide-slash">
              {supportsSlashCommands ? copy.guideSlashHint : copy.guideSlashUnavailable}
            </p>
          </div>
        </section>
      )}

      <StarterOverwriteDialog
        open={visiblePendingChoice !== null}
        copy={copy}
        lang={lang}
        hasText={Boolean(visiblePendingChoice?.hasText)}
        existingText={visiblePendingChoice?.existingText ?? ""}
        attachmentCount={visiblePendingChoice?.attachmentCount ?? 0}
        onOpenChange={(open) => {
          if (!open && closeReasonRef.current === null) {
            handleCancelPending();
          }
        }}
        onCloseAutoFocus={(event) => {
          if (closeReasonRef.current === "confirm") {
            event.preventDefault();
            if (hasDraftAccessNow()) useComposerStore.getState().focus();
          }
          closeReasonRef.current = null;
        }}
        onAppend={() => handleConfirmPending("append")}
        onReplace={() => handleConfirmPending("replace")}
        onKeep={handleCancelPending}
      />
    </section>
  );
}
