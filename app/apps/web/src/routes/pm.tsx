import type { Project, StarterIssueItem, UiLanguage } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useRouter } from "@tanstack/react-router";
import {
  AlertCircle,
  ArrowUpRight,
  Compass,
  Eye,
  GitPullRequestDraft,
  ListChecks,
  PenLine,
  RotateCcw,
} from "lucide-react";
import {
  type CSSProperties,
  useCallback,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { RoleChat, roleDraftKey, useRoleSession } from "@/components/orchestration/role-chat";
import { PreviousSessionFailure } from "@/components/previous-session-failure";
import { MaterialDraftBanner, ProjectMaterialsPanel } from "@/components/project-materials-panel";
import { RequestHeading } from "@/components/request-example";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { StarterOverwriteDialog } from "@/components/starter-overwrite-dialog";
import { Button } from "@/components/ui/button";
import { ApiRequestError, useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { hasOpenModalDialog, isFocusLostToDocument, isSafelyFocusable } from "@/lib/focus-safety";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import {
  applySuggestionDraftText,
  attachmentIdsOf,
  buildStarterIssueDraftPrompt,
  getStarterCopy,
  hasExistingDraftContent,
  isStarterIssuesAllowedForMaterial,
  resolveStarterIssueNoticeKind,
  type StarterIssueSendBlockReason,
  sameAttachmentIds,
  starterIssueFailure,
} from "@/lib/new-session-starters";
import { isClientDisconnected } from "@/lib/offline-guard";
import type { BlockedMaterialSend, MaterialDraftRef } from "@/lib/project-materials";
import { useProject, useSnapshotData } from "@/lib/queries";
import { homePalette } from "@/lib/shell-metrics";
import { cn } from "@/lib/utils";
import {
  clearDeliveredIssue,
  draftActionAllowed,
  getDraft,
  useComposerStore,
} from "@/stores/composer";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import type { StarterIssueDraftRef } from "@/stores/new-session";
import { SuggestionGrid, type SuggestionItem } from "./home";

interface PmBlockedIssueSend {
  readonly projectId: string;
  readonly reason: StarterIssueSendBlockReason;
  readonly issue: StarterIssueDraftRef;
}

interface PmPendingIssueChoice {
  readonly projectId: string;
  readonly draftKey: string;
  readonly prompt: string;
  readonly issue: StarterIssueDraftRef;
  readonly hasText: boolean;
  readonly existingText: string;
  readonly attachmentCount: number;
  readonly triggerEl: HTMLButtonElement | null;
}

type PendingPmDialogClose =
  | {
      readonly kind: "confirm";
      readonly projectId: string;
      readonly draftKey: string;
    }
  | {
      readonly kind: "cancel";
      readonly projectId: string;
      readonly materialKey: string;
      readonly issueNumber: number | null;
      readonly triggerEl: HTMLButtonElement | null;
    };

interface PmIssueUndoSnapshot {
  readonly projectId: string;
  readonly draftKey: string;
  readonly previousText: string;
  readonly appliedText: string;
  readonly appliedAttachmentIds: readonly string[];
  readonly previousIssue: StarterIssueDraftRef | null;
  readonly appliedIssue: StarterIssueDraftRef;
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

function findFirstUsableButton(
  candidates: readonly (HTMLButtonElement | null | undefined)[],
  containers: readonly (ParentNode | null | undefined)[],
): HTMLButtonElement | null {
  for (const candidate of candidates) {
    const element = candidate ?? null;
    if (isSafelyFocusable(element)) {
      return element;
    }
  }
  for (const container of containers) {
    if (!container) continue;
    for (const button of container.querySelectorAll<HTMLButtonElement>(
      'button:not([tabindex="-1"])',
    )) {
      if (isSafelyFocusable(button)) {
        return button;
      }
    }
  }
  return null;
}

function PmGitHubStarterIssues({
  project,
  draftKey,
  lang,
  isComposing,
  selectedIssueRef,
  selectedMaterial = null,
  onSelectIssueRef,
}: {
  readonly project: Project;
  readonly draftKey: string;
  readonly lang: UiLanguage;
  readonly isComposing: boolean;
  readonly selectedIssueRef: StarterIssueDraftRef | null;
  readonly selectedMaterial?: MaterialDraftRef | null;
  readonly onSelectIssueRef: (issue: StarterIssueDraftRef | null) => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const router = useRouter({ warn: false });
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const locked = useConnectionStore(draftsLocked);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  const accountScope = useConnectionStore((s) => s.accountScope ?? "");
  const browserOnline = useBrowserOnline();
  const offline = !browserOnline || disconnected;
  const starterIssuesSupported =
    Boolean(client.starterIssues) && isCapabilityAvailable(capabilities, "sessions.starter_issues");
  const copy = useMemo(() => getStarterCopy(lang), [lang]);
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const materialAllowsIssues = isStarterIssuesAllowedForMaterial(selectedMaterial);
  const selectedMaterialKey = selectedMaterial
    ? `${selectedMaterial.id}:${selectedMaterial.kind}:${selectedMaterial.sha256}`
    : "";

  const [detailIssue, setDetailIssue] = useState<{
    readonly projectId: string;
    readonly materialKey: string;
    readonly item: StarterIssueItem;
  } | null>(null);
  const [detailBlocked, setDetailBlocked] = useState<{
    readonly projectId: string;
    readonly materialKey: string;
    readonly number: number;
    readonly reason: StarterIssueSendBlockReason;
  } | null>(null);
  const [validatingState, setValidatingState] = useState<{
    readonly projectId: string;
    readonly materialKey: string;
    readonly number: number;
    readonly seq: number;
  } | null>(null);
  const [pendingChoice, setPendingChoice] = useState<PmPendingIssueChoice | null>(null);
  const [undoSnapshot, setUndoSnapshot] = useState<PmIssueUndoSnapshot | null>(null);

  const reqSeqRef = useRef(0);
  const focusFrameRef = useRef<number | null>(null);
  const issuesContainerRef = useRef<HTMLDivElement | null>(null);
  const issueTriggerRefs = useRef<Record<number, HTMLButtonElement | null>>({});
  const issueDraftTriggerRefs = useRef<Record<number, HTMLButtonElement | null>>({});
  const pendingDialogCloseRef = useRef<PendingPmDialogClose | null>(null);
  const activeProjectIdRef = useRef(project.id);
  activeProjectIdRef.current = project.id;
  const draftKeyRef = useRef(draftKey);
  draftKeyRef.current = draftKey;
  const isComposingRef = useRef(isComposing);
  isComposingRef.current = isComposing;
  const materialAllowsIssuesRef = useRef(materialAllowsIssues);
  materialAllowsIssuesRef.current = materialAllowsIssues;
  const selectedMaterialKeyRef = useRef(selectedMaterialKey);
  selectedMaterialKeyRef.current = selectedMaterialKey;
  const mountedRef = useRef(true);
  useLayoutEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      pendingDialogCloseRef.current = null;
      if (focusFrameRef.current !== null) {
        cancelAnimationFrame(focusFrameRef.current);
        focusFrameRef.current = null;
      }
    };
  }, []);
  const validatingNumber =
    materialAllowsIssues &&
    validatingState?.projectId === project.id &&
    validatingState?.materialKey === selectedMaterialKey
      ? validatingState.number
      : null;

  const hostMode = useConnectionStore((s) => s.hostMode);
  const shouldQuery =
    project.kind === "github" &&
    materialAllowsIssues &&
    hostMode === "normal" &&
    !project.archivedAt &&
    !project.killSwitch &&
    starterIssuesSupported &&
    !offline &&
    !locked &&
    Boolean(client.starterIssues);

  const epoch = useComposerDraftAuthEpoch();
  const starterIssuesQueryKey = [
    "pm-starter-issues",
    project.id,
    selectedMaterialKey,
    epoch,
    hostInstanceId,
    accountScope,
  ];
  const starterIssuesQuery = useQuery({
    queryKey: starterIssuesQueryKey,
    enabled: shouldQuery,
    staleTime: 0,
    gcTime: 0,
    retry: false,
    networkMode: "always",
    queryFn: async () => {
      if (!client.starterIssues) throw new Error("Starter issues API unavailable");
      const capturedProjectId = project.id;
      const capturedMaterialKey = selectedMaterialKey;
      const capturedEpoch = epoch;
      try {
        const res = await client.starterIssues.list(capturedProjectId, { limit: 3 });
        if (
          !mountedRef.current ||
          activeProjectIdRef.current !== capturedProjectId ||
          !materialAllowsIssuesRef.current ||
          selectedMaterialKeyRef.current !== capturedMaterialKey ||
          !draftActionAllowed(capturedEpoch)
        ) {
          return null;
        }
        return res;
      } catch (error) {
        if (
          error instanceof ApiRequestError &&
          error.status === 401 &&
          capturedEpoch === getComposerDraftAuthEpoch()
        ) {
          useConnectionStore.getState().setAuth("unauthorized");
        }
        throw error;
      }
    },
  });

  const data =
    shouldQuery && !starterIssuesQuery.isError ? (starterIssuesQuery.data ?? null) : null;
  const items = data?.status === "ok" ? data.items : [];
  const matchesIssue = (issue: Pick<StarterIssueItem, "repo" | "number">) =>
    items.some((item) => item.number === issue.number && item.repo === issue.repo);
  const visiblePendingChoice =
    materialAllowsIssues &&
    !isComposing &&
    pendingChoice !== null &&
    pendingChoice.projectId === project.id &&
    pendingChoice.draftKey === draftKey &&
    matchesIssue(pendingChoice.issue)
      ? pendingChoice
      : null;
  const queryScopeRef = useRef("");
  useLayoutEffect(() => {
    queryScopeRef.current = `${project.id}:${selectedMaterialKey}:${String(shouldQuery)}`;
    return () => {
      reqSeqRef.current += 1;
    };
  }, [project.id, selectedMaterialKey, shouldQuery]);

  if (
    (detailIssue !== null || validatingState !== null) &&
    (!shouldQuery ||
      !materialAllowsIssues ||
      starterIssuesQuery.isError ||
      (detailIssue !== null &&
        (detailIssue.projectId !== project.id ||
          detailIssue.materialKey !== selectedMaterialKey)) ||
      (validatingState !== null &&
        (validatingState.projectId !== project.id ||
          validatingState.materialKey !== selectedMaterialKey)))
  ) {
    reqSeqRef.current += 1;
    if (detailIssue !== null) setDetailIssue(null);
    if (validatingState !== null) setValidatingState(null);
  }

  if (
    detailBlocked !== null &&
    (!materialAllowsIssues ||
      detailBlocked.projectId !== project.id ||
      detailBlocked.materialKey !== selectedMaterialKey ||
      locked)
  ) {
    setDetailBlocked(null);
  }

  if (pendingChoice !== null && (!materialAllowsIssues || locked || isComposing)) {
    setPendingChoice(null);
  }

  const activeDetail =
    materialAllowsIssues &&
    detailIssue &&
    detailIssue.projectId === project.id &&
    detailIssue.materialKey === selectedMaterialKey &&
    matchesIssue(detailIssue.item)
      ? detailIssue.item
      : null;
  const visibleDetailBlocked =
    materialAllowsIssues &&
    !locked &&
    detailBlocked &&
    detailBlocked.projectId === project.id &&
    detailBlocked.materialKey === selectedMaterialKey
      ? detailBlocked
      : null;

  const queryUnsupported =
    shouldQuery &&
    starterIssuesQuery.isError &&
    isUnsupportedStarterIssuesError(starterIssuesQuery.error);

  const noticeKind = resolveStarterIssueNoticeKind({
    project,
    materialAllowsIssues,
    offline,
    blockKind: locked ? "auth_locked" : null,
    capabilityAvailable: starterIssuesSupported,
    loading: shouldQuery && starterIssuesQuery.isPending,
    queryError: shouldQuery && starterIssuesQuery.isError,
    queryUnsupported,
    responseStatus: data?.status ?? null,
    itemCount: items.length,
  });

  if (undoSnapshot && draft.pmIssue !== undoSnapshot.appliedIssue) {
    setUndoSnapshot(null);
  }
  const canUndo =
    !isComposing &&
    undoSnapshot !== null &&
    undoSnapshot.projectId === project.id &&
    undoSnapshot.draftKey === draftKey &&
    draft.text === undoSnapshot.appliedText &&
    sameAttachmentIds(draft.attachments, undoSnapshot.appliedAttachmentIds);

  const cancelPendingFocus = () => {
    if (focusFrameRef.current !== null) {
      cancelAnimationFrame(focusFrameRef.current);
      focusFrameRef.current = null;
    }
  };

  const restoreTriggerFocus = (
    resolveTarget: () => HTMLButtonElement | null,
    expectedProjectId: string,
    expectedMaterialKey: string,
    onlyIfLost = false,
  ) => {
    cancelPendingFocus();
    focusFrameRef.current = requestAnimationFrame(() => {
      focusFrameRef.current = null;
      if (!mountedRef.current) return;
      if (activeProjectIdRef.current !== expectedProjectId) return;
      if (selectedMaterialKeyRef.current !== expectedMaterialKey) return;
      if (!materialAllowsIssuesRef.current) return;
      if (isComposingRef.current || hasOpenModalDialog()) return;
      if (onlyIfLost && !isFocusLostToDocument()) return;
      const target = resolveTarget();
      if (isSafelyFocusable(target)) {
        target.focus();
      }
    });
  };

  const resolveUsableButton = (
    candidates: readonly (HTMLButtonElement | null | undefined)[],
  ): HTMLButtonElement | null =>
    findFirstUsableButton(candidates, [
      issuesContainerRef.current,
      issuesContainerRef.current?.closest('[data-testid="pm-d-guide"]'),
    ]);

  const handleCloseDetail = (issueNumber: number) => {
    const capturedProjectId = project.id;
    const capturedMaterialKey = selectedMaterialKey;
    reqSeqRef.current += 1;
    setDetailIssue(null);
    setValidatingState(null);
    restoreTriggerFocus(
      () =>
        resolveUsableButton([
          issueTriggerRefs.current[issueNumber],
          issueDraftTriggerRefs.current[issueNumber],
        ]),
      capturedProjectId,
      capturedMaterialKey,
    );
  };

  const handleCancelPending = () => {
    if (pendingDialogCloseRef.current !== null) return;
    const choice = visiblePendingChoice;
    pendingDialogCloseRef.current = {
      kind: "cancel",
      projectId: choice?.projectId ?? project.id,
      materialKey: selectedMaterialKey,
      issueNumber: choice?.issue.number ?? null,
      triggerEl: choice?.triggerEl ?? null,
    };
    setPendingChoice(null);
  };

  const applyIssueDraft = (
    prompt: string,
    issue: StarterIssueDraftRef,
    mode: "fill" | "append" | "replace",
    expectedProjectId: string,
    expectedDraftKey: string,
  ) => {
    if (
      !materialAllowsIssuesRef.current ||
      isComposing ||
      !draftActionAllowed(epoch) ||
      expectedProjectId !== project.id ||
      expectedDraftKey !== draftKey ||
      !matchesIssue(issue)
    )
      return;
    cancelPendingFocus();
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    const nextText = applySuggestionDraftText(liveDraft.text, prompt, mode);
    if (mode === "append" || mode === "replace") {
      setUndoSnapshot({
        projectId: project.id,
        draftKey,
        previousText: liveDraft.text,
        appliedText: nextText,
        appliedAttachmentIds: attachmentIdsOf(liveDraft),
        previousIssue: selectedIssueRef,
        appliedIssue: issue,
      });
    } else {
      setUndoSnapshot(null);
    }
    store.setText(draftKey, nextText);
    onSelectIssueRef(issue);
    store.focus();
  };

  const requestIssueDraft = (item: StarterIssueItem, triggerEl: HTMLButtonElement | null) => {
    if (!materialAllowsIssuesRef.current || isComposing || !draftActionAllowed(epoch)) return;
    const prompt = buildStarterIssueDraftPrompt(lang, item.number);
    const issue: StarterIssueDraftRef = {
      repo: item.repo,
      number: item.number,
      title: item.title,
      syncedAt: data?.syncedAt ?? null,
    };
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (hasExistingDraftContent(liveDraft)) {
      cancelPendingFocus();
      pendingDialogCloseRef.current = null;
      setPendingChoice({
        projectId: project.id,
        draftKey,
        prompt,
        issue,
        hasText: liveDraft.text.length > 0,
        existingText: liveDraft.text,
        attachmentCount: liveDraft.attachments.length,
        triggerEl,
      });
      return;
    }
    applyIssueDraft(prompt, issue, "fill", project.id, draftKey);
  };

  const handleToggleDetail = async (item: StarterIssueItem) => {
    if (!materialAllowsIssuesRef.current) return;
    if (activeDetail?.number === item.number) {
      handleCloseDetail(item.number);
      return;
    }
    const capturedProjectId = project.id;
    const capturedMaterialKey = selectedMaterialKey;
    const capturedEpoch = epoch;
    const seq = ++reqSeqRef.current;
    setDetailBlocked(null);
    if (offline || isClientDisconnected()) {
      setDetailIssue(null);
      setValidatingState((prev) => (prev?.projectId === capturedProjectId ? null : prev));
      setDetailBlocked({
        projectId: capturedProjectId,
        materialKey: capturedMaterialKey,
        number: item.number,
        reason: "offline",
      });
      return;
    }
    if (!starterIssuesSupported || !client.starterIssues) {
      setDetailIssue(null);
      setValidatingState((prev) => (prev?.projectId === capturedProjectId ? null : prev));
      setDetailBlocked({
        projectId: capturedProjectId,
        materialKey: capturedMaterialKey,
        number: item.number,
        reason: "unsupported",
      });
      return;
    }
    if (!draftActionAllowed(capturedEpoch)) {
      setDetailIssue(null);
      setValidatingState((prev) => (prev?.projectId === capturedProjectId ? null : prev));
      return;
    }
    setValidatingState({
      projectId: capturedProjectId,
      materialKey: capturedMaterialKey,
      number: item.number,
      seq,
    });
    try {
      const reval = await client.starterIssues.revalidate(capturedProjectId, item.number, {
        repo: item.repo,
        forSend: false,
      });
      if (
        !mountedRef.current ||
        reqSeqRef.current !== seq ||
        activeProjectIdRef.current !== capturedProjectId ||
        !materialAllowsIssuesRef.current ||
        selectedMaterialKeyRef.current !== capturedMaterialKey ||
        !draftActionAllowed(capturedEpoch)
      ) {
        return;
      }
      const reason = starterIssueFailure(item, reval);
      if (reason) {
        setDetailIssue(null);
        setDetailBlocked({
          projectId: capturedProjectId,
          materialKey: capturedMaterialKey,
          number: item.number,
          reason,
        });
        void queryClient.invalidateQueries({ queryKey: ["pm-starter-issues", capturedProjectId] });
        restoreTriggerFocus(
          () =>
            resolveUsableButton([
              issueTriggerRefs.current[item.number],
              issueDraftTriggerRefs.current[item.number],
            ]),
          capturedProjectId,
          capturedMaterialKey,
          true,
        );
        return;
      }
      setDetailIssue({
        projectId: capturedProjectId,
        materialKey: capturedMaterialKey,
        item: reval.item ?? item,
      });
      restoreTriggerFocus(
        () =>
          resolveUsableButton([
            issueTriggerRefs.current[item.number],
            issueDraftTriggerRefs.current[item.number],
          ]),
        capturedProjectId,
        capturedMaterialKey,
        true,
      );
    } catch (error) {
      if (
        error instanceof ApiRequestError &&
        error.status === 401 &&
        capturedEpoch === getComposerDraftAuthEpoch()
      ) {
        useConnectionStore.getState().setAuth("unauthorized");
      }
      if (
        !mountedRef.current ||
        reqSeqRef.current !== seq ||
        activeProjectIdRef.current !== capturedProjectId ||
        !materialAllowsIssuesRef.current ||
        selectedMaterialKeyRef.current !== capturedMaterialKey ||
        !draftActionAllowed(capturedEpoch)
      ) {
        return;
      }
      setDetailIssue(null);
      let reason: StarterIssueSendBlockReason = "request_failed";
      if (error instanceof ApiRequestError) {
        if (error.status === 401 || error.status === 403) reason = "permission_denied";
        else if (isUnsupportedStarterIssuesError(error)) reason = "unsupported";
        else if (error.status === 0) reason = "offline";
      }
      setDetailBlocked({
        projectId: capturedProjectId,
        materialKey: capturedMaterialKey,
        number: item.number,
        reason,
      });
      restoreTriggerFocus(
        () =>
          resolveUsableButton([
            issueTriggerRefs.current[item.number],
            issueDraftTriggerRefs.current[item.number],
          ]),
        capturedProjectId,
        capturedMaterialKey,
        true,
      );
    } finally {
      setValidatingState((prev) => (prev?.seq === seq ? null : prev));
    }
  };

  if (project.kind !== "github") return null;
  if (items.length === 0 && noticeKind === "none" && !visibleDetailBlocked && !canUndo) return null;

  return (
    <div
      ref={issuesContainerRef}
      className="mt-[var(--s4u)] w-full text-left"
      data-testid="pm-starter-issues"
    >
      {canUndo && (
        <div
          role="status"
          data-testid="pm-starter-undo-banner"
          className="mb-[var(--s3u)] flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s3u)] text-xs text-[var(--fg2)]"
        >
          <span>{copy.undoAppliedNotice}</span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            data-testid="pm-starter-undo-replace"
            className="h-11 min-h-11"
            onClick={() => {
              if (!undoSnapshot || isComposing || !draftActionAllowed(epoch)) return;
              cancelPendingFocus();
              const store = useComposerStore.getState();
              const liveDraft = getDraft(store, draftKey);
              if (
                undoSnapshot.projectId === project.id &&
                undoSnapshot.draftKey === draftKey &&
                liveDraft.pmIssue === undoSnapshot.appliedIssue &&
                liveDraft.text === undoSnapshot.appliedText &&
                sameAttachmentIds(liveDraft.attachments, undoSnapshot.appliedAttachmentIds)
              ) {
                store.setText(draftKey, undoSnapshot.previousText);
                onSelectIssueRef(undoSnapshot.previousIssue);
                store.focus();
              }
              setUndoSnapshot(null);
            }}
          >
            <RotateCcw className="size-3.5" />
            {copy.undoReplace}
          </Button>
        </div>
      )}

      {items.length > 0 && (
        <div className="rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s4u)]">
          <p className="mb-[var(--s3u)] text-2xs font-medium text-[var(--fg3)]">
            {copy.issuesSectionTitle}
          </p>
          <div className="grid grid-cols-1 gap-[var(--s3u)] sm:grid-cols-2 lg:grid-cols-3">
            {items.map((item) => {
              const isSelected = activeDetail?.number === item.number;
              const checkedAt = data?.syncedAt ?? item.lastActivityAt;
              return (
                <article
                  key={`${item.repo}#${item.number}`}
                  data-testid={`pm-starter-issue-card-${item.number}`}
                  className={cn(
                    "flex min-w-0 flex-col justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] border bg-[var(--s2)] p-[var(--s3u)]",
                    isSelected ? "border-[var(--line-2)] bg-[var(--s3)]" : "border-[var(--line)]",
                  )}
                >
                  <div className="flex min-w-0 flex-col gap-[var(--s1u)]">
                    <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                      <span className="inline-flex items-center gap-1 font-mono text-xs font-medium text-[var(--ember)]">
                        <GitPullRequestDraft className="size-3.5 shrink-0" />#{item.number}
                      </span>
                      <span className="rounded-full border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] py-0.5 text-3xs text-[var(--fg3)]">
                        {copy.issueReasonLabels[item.reasonKind]}
                      </span>
                    </div>
                    <p className="break-words text-sm font-medium leading-snug text-[var(--fg)]">
                      {item.title}
                    </p>
                    <p className="text-3xs text-[var(--fg3)]">
                      {copy.issueDetailLastCheckedLabel} {ago(checkedAt, lang)}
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
                      data-testid={`pm-starter-issue-view-${item.number}`}
                      aria-expanded={isSelected}
                      disabled={validatingNumber === item.number}
                      className="h-11 min-h-11 flex-1 text-xs"
                      onClick={() => void handleToggleDetail(item)}
                    >
                      <Eye className="size-3.5 shrink-0" />
                      {copy.issueActionView}
                    </Button>
                    <Button
                      ref={(node) => {
                        issueDraftTriggerRefs.current[item.number] = node;
                      }}
                      type="button"
                      variant="secondary"
                      size="sm"
                      data-testid={`pm-starter-issue-draft-${item.number}`}
                      className="h-11 min-h-11 flex-1 text-xs"
                      onClick={(event) => requestIssueDraft(item, event.currentTarget)}
                    >
                      {copy.issueActionDraft}
                    </Button>
                  </div>
                </article>
              );
            })}
          </div>
          {activeDetail && (
            <section
              data-testid="pm-starter-issue-detail"
              aria-label={copy.issueDetailTitle}
              className="mt-[var(--s3u)] rounded-[var(--r-lg)] border border-[var(--line-2)] bg-[var(--s2)] p-[var(--s3u)]"
            >
              <div className="flex flex-wrap items-start justify-between gap-[var(--s2u)]">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                    <span className="rounded-full border border-[var(--line)] bg-[var(--s1)] px-[var(--s2u)] py-0.5 text-3xs text-[var(--fg3)]">
                      {copy.actionKindReadOnly}
                    </span>
                    <span className="font-mono text-xs font-medium text-[var(--ember)]">
                      #{activeDetail.number}
                    </span>
                  </div>
                  <h4 className="mt-1 break-words text-sm font-medium text-[var(--fg)]">
                    {activeDetail.title}
                  </h4>
                  <p className="mt-1 text-xs text-[var(--fg3)]">
                    {copy.issueDetailRepoLabel}:{" "}
                    <span className="font-mono">{activeDetail.repo}</span>
                  </p>
                </div>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="h-11 min-h-11 shrink-0"
                  onClick={() => handleCloseDetail(activeDetail.number)}
                >
                  {copy.issueDetailClose}
                </Button>
              </div>
              <div className="mt-[var(--s3u)] flex flex-wrap items-center gap-[var(--s2u)] border-t border-[var(--line)] pt-[var(--s3u)]">
                {activeDetail.latestSessionId ? (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="h-11 min-h-11"
                    onClick={() => {
                      if (!router) return;
                      void router.navigate({
                        to: "/sessions/$sessionId",
                        params: { sessionId: activeDetail.latestSessionId as string },
                      });
                    }}
                  >
                    <ArrowUpRight className="size-3.5" />
                    {copy.issueDetailOpenSession}
                  </Button>
                ) : null}
                <Button
                  type="button"
                  size="sm"
                  className="h-11 min-h-11"
                  onClick={(event) => requestIssueDraft(activeDetail, event.currentTarget)}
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
          data-testid="pm-starter-issue-detail-blocked"
          data-revalidation-status={visibleDetailBlocked.reason}
          className="mt-[var(--s3u)] flex items-start gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line-2)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s3u)] text-xs text-[var(--fg2)]"
        >
          <AlertCircle className="mt-0.5 size-4 shrink-0 text-[var(--ember)]" />
          <span>{copy.issueSendBlockedNotices[visibleDetailBlocked.reason]}</span>
        </div>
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
            if (
              activeProjectIdRef.current === pending.projectId &&
              draftKeyRef.current === pending.draftKey &&
              materialAllowsIssuesRef.current &&
              draftActionAllowed(epoch)
            ) {
              useComposerStore.getState().focus();
            }
            return;
          }
          if (
            activeProjectIdRef.current !== pending.projectId ||
            selectedMaterialKeyRef.current !== pending.materialKey ||
            !materialAllowsIssuesRef.current ||
            !draftActionAllowed(epoch)
          ) {
            return;
          }
          const fallbackTarget = resolveUsableButton(
            pending.issueNumber !== null
              ? [
                  pending.triggerEl,
                  issueDraftTriggerRefs.current[pending.issueNumber],
                  issueTriggerRefs.current[pending.issueNumber],
                ]
              : [pending.triggerEl],
          );
          if (fallbackTarget) {
            fallbackTarget.focus();
          }
        }}
        onAppend={() => {
          const choice = visiblePendingChoice;
          pendingDialogCloseRef.current = {
            kind: "confirm",
            projectId: choice?.projectId ?? project.id,
            draftKey: choice?.draftKey ?? draftKey,
          };
          setPendingChoice(null);
          if (
            choice &&
            choice.projectId === project.id &&
            choice.draftKey === draftKey &&
            !isComposing
          ) {
            applyIssueDraft(
              choice.prompt,
              choice.issue,
              "append",
              choice.projectId,
              choice.draftKey,
            );
          }
        }}
        onReplace={() => {
          const choice = visiblePendingChoice;
          pendingDialogCloseRef.current = {
            kind: "confirm",
            projectId: choice?.projectId ?? project.id,
            draftKey: choice?.draftKey ?? draftKey,
          };
          setPendingChoice(null);
          if (
            choice &&
            choice.projectId === project.id &&
            choice.draftKey === draftKey &&
            !isComposing
          ) {
            applyIssueDraft(
              choice.prompt,
              choice.issue,
              "replace",
              choice.projectId,
              choice.draftKey,
            );
          }
        }}
        onKeep={handleCancelPending}
      />
    </div>
  );
}

function PmWelcome({ project }: { project: Project }) {
  const { t, lang } = useI18n();
  const [openedAt] = useState(() => new Date());
  return (
    <section className="pm-intro">
      <h2 data-testid="pm-project-context-pill" data-project-id={project.id} title={project.name}>
        {t("pm.start.welcome", { name: project.name })}
      </h2>
      <p>{t("pm.start.guide")}</p>
      <ul>
        <li>{t("pm.start.status")}</li>
        <li>{t("pm.start.plan")}</li>
        <li>{t("pm.start.review")}</li>
      </ul>
      <time dateTime={openedAt.toISOString()}>
        {openedAt.toLocaleTimeString(lang, {
          hour: "2-digit",
          minute: "2-digit",
          hourCycle: "h23",
        })}
      </time>
    </section>
  );
}

export function PmPage({
  projectId,
  embedded = false,
  focused = false,
}: {
  projectId: string;
  embedded?: boolean;
  focused?: boolean;
}) {
  const project = useProject(projectId);
  const client = useClient();
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const { lang, t } = useI18n();
  const starterCopy = useMemo(() => getStarterCopy(lang), [lang]);
  const session = useRoleSession("pm", projectId);
  const key = session?.id ?? roleDraftKey("pm", projectId);
  const epoch = useComposerDraftAuthEpoch();
  const [selectedMaterialsByProject, setSelectedMaterialsByProject] = useState<
    Record<string, MaterialDraftRef | null>
  >({});
  const [blockedSend, setBlockedSend] = useState<PmBlockedIssueSend | null>(null);
  const [blockedMaterialSend, setBlockedMaterialSend] = useState<BlockedMaterialSend | null>(null);

  const selectedIssue = useComposerStore((s) => getDraft(s, key).pmIssue ?? null);
  const selectedMaterial = selectedMaterialsByProject[projectId] ?? null;
  const activeBlocked =
    blockedSend?.projectId === projectId && blockedSend.issue === selectedIssue
      ? blockedSend
      : null;
  const activeMaterialBlocked =
    blockedMaterialSend?.projectId === projectId ? blockedMaterialSend : null;
  const starterIssuesSupported =
    Boolean(client.starterIssues) && isCapabilityAvailable(capabilities, "sessions.starter_issues");
  const locked = useConnectionStore((s) => draftsLocked(s) || s.hostMode !== "normal");
  const blocked = locked || !project || Boolean(project.archivedAt || project.killSwitch);
  const visit = useRef(0);
  const visitScopeRef = useRef<readonly unknown[] | null>(null);
  useLayoutEffect(() => {
    visitScopeRef.current = [
      projectId,
      key,
      selectedIssue,
      selectedMaterial,
      blocked,
      starterIssuesSupported,
      epoch,
    ];
    visit.current += 1;
    return () => {
      visit.current += 1;
    };
  }, [projectId, key, selectedIssue, selectedMaterial, blocked, starterIssuesSupported, epoch]);

  const setProjectIssue = useCallback(
    (issue: StarterIssueDraftRef | null) => {
      useComposerStore.getState().setPmIssue(key, issue ?? undefined);
      setBlockedSend((prev) => (prev?.projectId === projectId ? null : prev));
    },
    [key, projectId],
  );

  const setProjectMaterial = useCallback(
    (material: MaterialDraftRef | null) => {
      setSelectedMaterialsByProject((prev) => ({ ...prev, [projectId]: material }));
      setBlockedMaterialSend((prev) => (prev?.projectId === projectId ? null : prev));
    },
    [projectId],
  );

  const handleSendSuccess = useCallback(
    (sentProjectId: string | null) => {
      if (!sentProjectId) return;
      if (selectedIssue) clearDeliveredIssue(key, selectedIssue);
      setSelectedMaterialsByProject((prev) =>
        prev[sentProjectId] == null ? prev : { ...prev, [sentProjectId]: null },
      );
      setBlockedSend((prev) =>
        prev?.projectId === sentProjectId && prev.issue === selectedIssue ? null : prev,
      );
      setBlockedMaterialSend((prev) => (prev?.projectId === sentProjectId ? null : prev));
    },
    [key, selectedIssue],
  );

  const beforeSend = useCallback(async (): Promise<boolean> => {
    const capturedProjectId = projectId;
    const capturedIssue = selectedIssue;
    const capturedMaterial = selectedMaterial;
    const generation = visit.current;
    if (blocked || !draftActionAllowed(epoch)) return false;
    if (!capturedIssue && !capturedMaterial) return true;
    if (capturedIssue) {
      if (
        isClientDisconnected() ||
        (typeof navigator !== "undefined" && navigator.onLine === false)
      ) {
        setBlockedSend({ projectId: capturedProjectId, reason: "offline", issue: capturedIssue });
        return false;
      }
      if (!starterIssuesSupported || !client.starterIssues) {
        setBlockedSend({
          projectId: capturedProjectId,
          reason: "unsupported",
          issue: capturedIssue,
        });
        return false;
      }
      try {
        const reval = await client.starterIssues.revalidate(
          capturedProjectId,
          capturedIssue.number,
          {
            repo: capturedIssue.repo,
            forSend: true,
          },
        );
        if (generation !== visit.current || !draftActionAllowed(epoch)) {
          return false;
        }
        const reason = starterIssueFailure(capturedIssue, reval);
        if (reason) {
          setBlockedSend({
            projectId: capturedProjectId,
            reason,
            issue: capturedIssue,
          });
          return false;
        }
        setBlockedSend((prev) => (prev?.projectId === capturedProjectId ? null : prev));
      } catch (error) {
        if (generation !== visit.current || !draftActionAllowed(epoch)) {
          return false;
        }
        let reason: StarterIssueSendBlockReason = "request_failed";
        if (error instanceof ApiRequestError) {
          if (error.status === 403) reason = "permission_denied";
          else if (isUnsupportedStarterIssuesError(error)) reason = "unsupported";
          else if (error.status === 0) reason = "offline";
        }
        setBlockedSend({ projectId: capturedProjectId, reason, issue: capturedIssue });
        return false;
      }
    }
    if (capturedMaterial) {
      setBlockedMaterialSend({
        projectId: capturedProjectId,
        reason: "route_unsupported",
        material: capturedMaterial,
      });
      return false;
    }
    return true;
  }, [
    blocked,
    client.starterIssues,
    epoch,
    projectId,
    selectedIssue,
    selectedMaterial,
    starterIssuesSupported,
  ]);

  if (!project) return null;

  const suggestions: readonly SuggestionItem[] = focused
    ? [
        {
          icon: "M4 5h16v14H4zM4 10h16M9 10v9",
          text: t("pm.start.structure"),
          draft: t("pm.start.structureDraft"),
          testId: "pm-starter-structure",
        },
        {
          icon: "M6 4v12m0 0a3 3 0 1 0 .1 0M6 8a3 3 0 1 0 -.1 0M13 5h2a4 4 0 0 1 4 4v7m0 0a3 3 0 1 0 .1 0M15 2l-3 3 3 3",
          text: t("pm.start.changes"),
          draft: t("pm.start.changesDraft"),
          testId: "pm-starter-changes",
        },
        {
          icon: "M9 6h11M9 12h11M9 18h11M3 5l1 1 2-2M3 11l1 1 2-2M3 17l1 1 2-2",
          text: t("pm.start.release"),
          draft: t("pm.start.releaseDraft"),
          testId: "pm-starter-release",
        },
      ]
    : [
        {
          icon: PenLine,
          text: t("pm.suggestion1"),
          draft: t("pm.suggestion1Draft"),
          testId: "pm-starter-writing",
        },
        {
          icon: ListChecks,
          text: t("pm.suggestion2"),
          draft: t("pm.suggestion2Draft"),
          testId: "pm-starter-todo",
        },
        {
          icon: Compass,
          text: t("pm.suggestion3"),
          draft: t("pm.suggestion3Draft"),
          testId: "pm-starter-status",
        },
      ];

  const pinnedBanner =
    activeBlocked || selectedIssue || activeMaterialBlocked || selectedMaterial ? (
      <div className="flex flex-col divide-y divide-[var(--line)]">
        {activeBlocked ? (
          <div
            role="status"
            data-testid="pm-starter-issue-send-blocked"
            data-revalidation-status={activeBlocked.reason}
            className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-xs text-[var(--fg)]"
          >
            <div className="min-w-0 flex-1">
              <p className="font-medium text-[var(--needs)]">
                {starterCopy.issueSendBlockedTitle} (#{activeBlocked.issue.number})
              </p>
              <p className="mt-0.5 text-[var(--fg2)]">
                {starterCopy.issueSendBlockedNotices[activeBlocked.reason]}
              </p>
            </div>
            <button
              type="button"
              data-testid="pm-starter-issue-blocked-unlink"
              className="chip min-h-11 px-3 text-xs"
              onClick={() => setProjectIssue(null)}
            >
              {starterCopy.issueDraftUnlink}
            </button>
          </div>
        ) : selectedIssue ? (
          <div
            role="status"
            data-testid="pm-starter-issue-draft-pill"
            data-issue-number={selectedIssue.number}
            className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-xs text-[var(--fg2)]"
          >
            <span className="min-w-0 flex-1">
              {starterCopy.issueDraftBanner(selectedIssue.number)}
            </span>
            <button
              type="button"
              data-testid="pm-starter-issue-unlink"
              className="chip min-h-11 px-3 text-xs"
              onClick={() => setProjectIssue(null)}
            >
              {starterCopy.issueDraftUnlink}
            </button>
          </div>
        ) : null}
        <MaterialDraftBanner
          lang={lang}
          material={selectedMaterial}
          blocked={activeMaterialBlocked}
          onUnlink={() => setProjectMaterial(null)}
          testIdPrefix="pm-material"
        />
      </div>
    ) : null;

  return (
    <RoleChat
      kind="pm"
      projectId={projectId}
      hideHeader={embedded}
      focusedStart={focused}
      pinnedBanner={pinnedBanner}
      beforeSend={selectedIssue || selectedMaterial ? beforeSend : undefined}
      onSendSuccess={handleSendSuccess}
      empty={(draftKey, isComposing) => (
        <div className="my-auto w-full shrink-0 px-4 py-2 sm:p-6">
          <div
            className="request-guide project-request-guide"
            data-testid="pm-d-guide"
            tabIndex={-1}
            style={focused ? (homePalette as CSSProperties) : undefined}
            data-project-id={project.id}
          >
            {focused ? (
              <PmWelcome key={project.id} project={project} />
            ) : (
              <RequestHeading
                icon={
                  <span className="hidden size-12 items-center justify-center border border-[var(--line)] bg-[var(--s2)] sm:flex">
                    <ProjectTile project={project} />
                  </span>
                }
                title={
                  <span
                    className="block truncate"
                    title={project.name}
                    data-testid="pm-project-context-pill"
                    data-project-id={project.id}
                  >
                    {t("pm.title", { name: project.name })}
                  </span>
                }
                subtitle={t("pm.subtitle")}
              />
            )}
            <PreviousSessionFailure
              project={project}
              lang={lang}
              blockKind={locked ? "auth_locked" : null}
              draftEpoch={epoch}
            />
            <SuggestionGrid
              draftKey={draftKey}
              items={suggestions}
              isComposing={isComposing}
              onAfterApply={(mode) => {
                if (mode !== "append") setProjectIssue(null);
                return () => setProjectIssue(selectedIssue);
              }}
            />
            <p className="request-hint" data-testid="pm-edit-before-send-hint">
              {t(focused ? "pm.start.hint" : "pm.hint")}
            </p>
            <PmGitHubStarterIssues
              project={project}
              draftKey={draftKey || roleDraftKey("pm", projectId)}
              lang={lang}
              isComposing={isComposing}
              selectedIssueRef={selectedIssue}
              selectedMaterial={selectedMaterial}
              onSelectIssueRef={setProjectIssue}
            />
            <ProjectMaterialsPanel
              hideWhenEmpty={focused}
              project={project}
              draftKey={draftKey || roleDraftKey("pm", projectId)}
              lang={lang}
              isComposing={isComposing}
              selectedMaterial={selectedMaterial}
              onSelectMaterial={setProjectMaterial}
              testIdPrefix="pm-materials"
            />
          </div>
        </div>
      )}
    />
  );
}
