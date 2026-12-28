import type { Project, StarterIssueItem, UiLanguage } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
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
import { useCallback, useMemo, useRef, useState } from "react";
import {
  type ComposerSegment,
  rebuildSegmentsWithChips,
  serializeSegments,
  syncSegmentsWithAttachments,
} from "@/components/composer/composer-document";
import { PreviousSessionFailure } from "@/components/previous-session-failure";
import { StarterOverwriteDialog } from "@/components/starter-overwrite-dialog";
import { Button } from "@/components/ui/button";
import { ApiRequestError, useClient } from "@/lib/api";
import { useBrowserOnline } from "@/lib/browser-online";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { hasOpenModalDialog, isFocusLostToDocument, isSafelyFocusable } from "@/lib/focus-safety";
import { ago } from "@/lib/format";
import {
  applyStarterDraftText,
  attachmentIdsOf,
  buildStarterIssueDraftPrompt,
  canApplyUndoDraft,
  getStarterCopy,
  hasExistingDraftContent,
  isSameStarterPrompt,
  isStarterIssuesAllowedForMaterial,
  resolveStarterIssueNoticeKind,
  type StarterBlockKind,
  type StarterIssueSendBlockReason,
  type StarterUndoSnapshot,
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

type PendingDialogClose =
  | {
      readonly kind: "confirm";
      readonly projectId: string;
      readonly generation: number;
    }
  | {
      readonly kind: "cancel";
      readonly projectId: string;
      readonly generation: number;
      readonly triggerEl: HTMLButtonElement | null;
    };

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
  const pendingDialogCloseRef = useRef<PendingDialogClose | null>(null);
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
  const hideToggleRef = useRef<HTMLButtonElement>(null);
  const reopenToggleRef = useRef<HTMLButtonElement>(null);
  const issueTriggerRefs = useRef<Record<number, HTMLButtonElement | null>>({});

  const revealSection = useCallback((node: HTMLElement | null) => {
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
      const capturedMaterialKey = selectedMaterialKey;
      const capturedHostInstanceId = hostInstanceId;
      const capturedAccountScope = accountScope;
      try {
        const res = await client.starterIssues.list(capturedProjectId, { limit: 3 });
        const conn = useConnectionStore.getState();
        if (
          !mountedRef.current ||
          activeProjectIdRef.current !== capturedProjectId ||
          !materialAllowsIssuesRef.current ||
          selectedMaterialKeyRef.current !== capturedMaterialKey ||
          (conn.hostInstanceId ?? "") !== capturedHostInstanceId ||
          (conn.accountScope ?? "") !== capturedAccountScope ||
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
      pendingDialogCloseRef.current = null;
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

  const cancelPendingFocus = () => {
    if (focusFrameRef.current !== null) {
      cancelAnimationFrame(focusFrameRef.current);
      focusFrameRef.current = null;
    }
  };

  const restoreTriggerFocus = (
    resolveTarget: () => HTMLButtonElement | null,
    expectedProjectId: string,
    expectedGeneration: number,
    options?: {
      readonly fallback?: () => HTMLButtonElement | null;
      readonly onlyIfLost?: boolean;
    },
  ) => {
    cancelPendingFocus();
    focusFrameRef.current = requestAnimationFrame(() => {
      focusFrameRef.current = null;
      if (!mountedRef.current) return;
      if (activeProjectIdRef.current !== expectedProjectId) return;
      if (permissionGenerationRef.current !== expectedGeneration) return;
      if (isComposingRef.current || hasOpenModalDialog()) return;
      if (options?.onlyIfLost && !isFocusLostToDocument()) return;
      const primary = resolveTarget();
      if (isSafelyFocusable(primary)) {
        primary.focus();
        return;
      }
      const fallback = options?.fallback?.() ?? null;
      if (isSafelyFocusable(fallback)) {
        fallback.focus();
      }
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
    cancelPendingFocus();
    const store = useComposerStore.getState();
    const newSessionStore = useNewSessionStore.getState();
    const liveDraft = getDraft(store, draftKey);
    const previousStarterIssue =
      getNewSessionDraft(newSessionStore, expectedProjectId).starterIssue ?? null;
    const resolvedStarterIssue =
      mode === "append" ? (nextStarterIssue ?? previousStarterIssue) : nextStarterIssue;
    const nextText = applyStarterDraftText(liveDraft.text, prompt, mode);
    const nextAttachmentIds = attachmentIdsOf(liveDraft);
    const existingSegments = liveDraft.segments
      ? syncSegmentsWithAttachments(liveDraft.segments, liveDraft.attachments)
      : rebuildSegmentsWithChips(liveDraft.text, liveDraft.attachments);
    const hasChipSegments =
      existingSegments !== undefined && existingSegments.some((seg) => seg.kind === "chip");
    const nextSegments: ComposerSegment[] | undefined = hasChipSegments
      ? mode === "append"
        ? [
            ...existingSegments,
            { kind: "text", text: liveDraft.text.length === 0 ? prompt : `\n${prompt}` },
          ]
        : [
            ...existingSegments.filter((seg) => seg.kind === "chip"),
            ...(prompt.length > 0 ? [{ kind: "text" as const, text: prompt }] : []),
          ]
      : undefined;
    const appliedText =
      nextSegments !== undefined ? serializeSegments(nextSegments, liveDraft.attachments) : nextText;
    if (mode === "replace" || mode === "append") {
      setUndoDraft({
        projectId: expectedProjectId,
        previousText: liveDraft.text,
        ...(liveDraft.segments !== undefined ? { previousSegments: liveDraft.segments } : {}),
        appliedText,
        appliedAttachmentIds: nextAttachmentIds,
        previousStarterIssue,
        appliedStarterIssue: resolvedStarterIssue,
        generation: expectedGeneration,
      });
    } else {
      setUndoDraft(null);
    }
    if (nextSegments !== undefined) {
      store.setDocument(draftKey, nextSegments, liveDraft.attachments);
    } else {
      store.setText(draftKey, nextText);
    }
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
      cancelPendingFocus();
      if (starterIssue !== null) {
        useNewSessionStore.getState().setStarterIssue(capturedProjectId, starterIssue);
        onDraftIssueChanged?.();
      }
      store.focus();
      return;
    }
    if (hasExistingDraftContent(liveDraft)) {
      cancelPendingFocus();
      pendingDialogCloseRef.current = null;
      const hasText = liveDraft.segments
        ? liveDraft.segments.some((seg) => seg.kind === "text" && seg.text.length > 0)
        : liveDraft.text.length > 0;
      setPendingChoice({
        projectId: capturedProjectId,
        prompt,
        starterIssue,
        hasText,
        existingText: hasText ? liveDraft.text : "",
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
    const choice = visiblePendingChoice;
    pendingDialogCloseRef.current = choice
      ? { kind: "confirm", projectId: choice.projectId, generation: choice.generation }
      : { kind: "confirm", projectId: project.id, generation: permissionGeneration };
    setPendingChoice(null);
    if (!choice) return;
    applyDraftNow(choice.prompt, mode, choice.projectId, choice.generation, choice.starterIssue);
  };

  const handleCancelPending = () => {
    if (pendingDialogCloseRef.current !== null) return;
    const choice = visiblePendingChoice;
    pendingDialogCloseRef.current = {
      kind: "cancel",
      projectId: choice?.projectId ?? project.id,
      generation: choice?.generation ?? permissionGeneration,
      triggerEl: choice?.triggerEl ?? null,
    };
    setPendingChoice(null);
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
    cancelPendingFocus();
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
    if (snapshot.previousSegments !== undefined) {
      const synced = syncSegmentsWithAttachments(snapshot.previousSegments, liveDraft.attachments);
      store.setDocument(draftKey, synced, liveDraft.attachments);
    } else {
      store.setText(draftKey, snapshot.previousText);
    }
    newSessionStore.setStarterIssue(capturedProjectId, snapshot.previousStarterIssue ?? null);
    onDraftIssueChanged?.();
    store.focus();
    setUndoDraft(null);
  };

  const handleHideStarters = () => {
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGeneration;
    detailRequestSeqRef.current += 1;
    setHidden(true);
    setExpandedSignature(null);
    setGuideOpen(false);
    setSelectedIssueNumber(null);
    setValidatedDetail(null);
    setValidatingDetail(null);
    restoreTriggerFocus(() => reopenToggleRef.current, capturedProjectId, capturedGeneration);
  };

  const handleReopenStarters = () => {
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGeneration;
    setHidden(false);
    setExpandedSignature(collapseSignature);
    restoreTriggerFocus(() => hideToggleRef.current, capturedProjectId, capturedGeneration);
  };

  const handleCloseGuide = () => {
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGeneration;
    setGuideOpen(false);
    restoreTriggerFocus(() => guideTriggerRef.current, capturedProjectId, capturedGeneration, {
      fallback: () => hideToggleRef.current ?? reopenToggleRef.current,
    });
  };

  const handleCloseIssueDetail = (issueNumber: number) => {
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGeneration;
    detailRequestSeqRef.current += 1;
    setSelectedIssueNumber(null);
    setValidatedDetail(null);
    setValidatingDetail(null);
    restoreTriggerFocus(
      () => issueTriggerRefs.current[issueNumber] ?? null,
      capturedProjectId,
      capturedGeneration,
      { fallback: () => hideToggleRef.current ?? reopenToggleRef.current },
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
        restoreTriggerFocus(
          () => issueTriggerRefs.current[item.number] ?? null,
          capturedProjectId,
          capturedGeneration,
          { onlyIfLost: true },
        );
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
      restoreTriggerFocus(
        () => issueTriggerRefs.current[item.number] ?? null,
        capturedProjectId,
        capturedGeneration,
        { onlyIfLost: true },
      );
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
      restoreTriggerFocus(
        () => issueTriggerRefs.current[item.number] ?? null,
        capturedProjectId,
        capturedGeneration,
        { onlyIfLost: true },
      );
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
  return (
    <section
      ref={mountRef}
      data-testid="new-session-starters"
      tabIndex={-1}
      aria-label={copy.heading}
      className="mt-[var(--s2u)] w-full text-left sm:mt-[var(--s6u)]"
    >
      <PreviousSessionFailure
        project={project}
        lang={lang}
        blockKind={blockKind}
        draftEpoch={draftEpoch}
      />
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
              ref={reopenToggleRef}
              type="button"
              variant="ghost"
              size="sm"
              data-testid="starter-reopen"
              className="h-11 min-h-11 text-[var(--fg2)]"
              onClick={handleReopenStarters}
            >
              <Sparkles className="size-3.5" />
              {copy.showStarters}
            </Button>
          </div>
        </div>
      ) : (
        <div
          data-testid="new-session-starters-panel"
          className="rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)] sm:p-[var(--s4u)] shadow-[var(--lift-1)]"
        >
          <div className="flex flex-wrap items-start justify-between gap-[var(--s3u)]">
            <div className="flex min-w-0 flex-1 flex-col gap-[var(--s1u)]">
              <h3 className="t-title text-[var(--fg)]">{copy.heading}</h3>
              <p className="text-xs text-[var(--fg3)]">{copy.subheading}</p>
            </div>
            <Button
              ref={hideToggleRef}
              type="button"
              variant="ghost"
              size="sm"
              data-testid="starter-hide"
              className="h-11 min-h-11 shrink-0 text-xs text-[var(--fg3)] hover:text-[var(--fg)]"
              onClick={handleHideStarters}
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
                          {copy.issueDetailLastCheckedLabel} {ago(checkedTimestamp, lang)}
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
                  ref={revealSection}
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
                      {ago(starterIssuesData?.syncedAt ?? selectedIssue.lastActivityAt, lang)}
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

          <div
            className="mt-[var(--s2u)] sm:mt-[var(--s4u)]"
            data-testid="starter-examples-section"
          >
            <p className="mb-[var(--s1_5u)] sm:mb-[var(--s3u)] text-2xs font-medium tracking-wide text-[var(--fg3)]">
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
                  "flex min-h-11 w-full flex-col justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border bg-[var(--s2)] px-[var(--s4u)] py-[var(--s2u)] sm:py-[var(--s4u)] text-left text-[var(--fg)] shadow-[var(--lift-1)] transition-colors duration-[var(--dur-1)] hover:border-[var(--line-2)] hover:bg-[var(--s3)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]",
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
                      "flex min-h-11 w-full flex-col justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s2u)] sm:py-[var(--s4u)] text-left text-[var(--fg)] shadow-[var(--lift-1)] transition-colors duration-[var(--dur-1)] hover:border-[var(--line-2)] hover:bg-[var(--s3)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)] disabled:cursor-not-allowed disabled:opacity-50",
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
          ref={revealSection}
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
          if (!open && pendingDialogCloseRef.current === null) {
            handleCancelPending();
          }
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          const pending = pendingDialogCloseRef.current;
          pendingDialogCloseRef.current = null;
          if (!pending || !mountedRef.current) return;
          if (isComposingRef.current || hasOpenModalDialog()) return;
          if (pending.kind === "confirm") {
            if (isActionAllowedNow(pending.projectId, pending.generation)) {
              useComposerStore.getState().focus();
            }
            return;
          }
          if (
            activeProjectIdRef.current !== pending.projectId ||
            permissionGenerationRef.current !== pending.generation ||
            !hasDraftAccessNow()
          ) {
            return;
          }
          if (isSafelyFocusable(pending.triggerEl)) {
            pending.triggerEl.focus();
            return;
          }
          const fallback = hideToggleRef.current ?? reopenToggleRef.current;
          if (isSafelyFocusable(fallback)) {
            fallback.focus();
          }
        }}
        onAppend={() => handleConfirmPending("append")}
        onReplace={() => handleConfirmPending("replace")}
        onKeep={handleCancelPending}
      />
    </section>
  );
}
