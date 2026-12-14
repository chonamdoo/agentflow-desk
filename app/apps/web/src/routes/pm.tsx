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
  useCallback,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { ReadOnlyBadge } from "@/components/orchestration/role-badge";
import { RoleChat, roleDraftKey, useRoleSession } from "@/components/orchestration/role-chat";
import { MaterialDraftBanner, ProjectMaterialsPanel } from "@/components/project-materials-panel";
import { RequestHeading } from "@/components/request-example";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { StarterOverwriteDialog } from "@/components/starter-overwrite-dialog";
import { Button } from "@/components/ui/button";
import { ApiRequestError, useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import {
  applySuggestionDraftText,
  attachmentIdsOf,
  buildStarterIssueDraftPrompt,
  getStarterCopy,
  hasExistingDraftContent,
  resolveStarterIssueNoticeKind,
  type StarterIssueSendBlockReason,
  sameAttachmentIds,
  starterIssueFailure,
} from "@/lib/new-session-starters";
import { isClientDisconnected } from "@/lib/offline-guard";
import {
  type BlockedMaterialSend,
  classifyMaterialApiError,
  type MaterialDraftRef,
  toMaterialDraftRef,
} from "@/lib/project-materials";
import { useProject, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import {
  clearDeliveredIssue,
  draftActionAllowed,
  getDraft,
  useComposerStore,
} from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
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

function PmGitHubStarterIssues({
  project,
  draftKey,
  lang,
  isComposing,
  selectedIssueRef,
  onSelectIssueRef,
}: {
  readonly project: Project;
  readonly draftKey: string;
  readonly lang: UiLanguage;
  readonly isComposing: boolean;
  readonly selectedIssueRef: StarterIssueDraftRef | null;
  readonly onSelectIssueRef: (issue: StarterIssueDraftRef | null) => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const router = useRouter({ warn: false });
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const locked = useConnectionStore(draftsLocked);
  const browserOnline = useBrowserOnline();
  const offline = !browserOnline || disconnected;
  const starterIssuesSupported =
    Boolean(client.starterIssues) && isCapabilityAvailable(capabilities, "sessions.starter_issues");
  const copy = useMemo(() => getStarterCopy(lang), [lang]);
  const draft = useComposerStore((s) => getDraft(s, draftKey));

  const [detailIssue, setDetailIssue] = useState<{
    readonly projectId: string;
    readonly item: StarterIssueItem;
  } | null>(null);
  const [detailBlocked, setDetailBlocked] = useState<{
    readonly projectId: string;
    readonly number: number;
    readonly reason: StarterIssueSendBlockReason;
  } | null>(null);
  const [validatingState, setValidatingState] = useState<{
    readonly projectId: string;
    readonly number: number;
    readonly seq: number;
  } | null>(null);
  const [pendingChoice, setPendingChoice] = useState<PmPendingIssueChoice | null>(null);
  const [undoSnapshot, setUndoSnapshot] = useState<PmIssueUndoSnapshot | null>(null);

  const reqSeqRef = useRef(0);
  const closeReasonRef = useRef<"confirm" | "cancel" | null>(null);
  const activeProjectIdRef = useRef(project.id);
  activeProjectIdRef.current = project.id;
  const mountedRef = useRef(false);
  const attachMountRef = useCallback((node: HTMLDivElement | null) => {
    mountedRef.current = node !== null;
  }, []);
  const validatingNumber =
    validatingState?.projectId === project.id ? validatingState.number : null;

  const hostMode = useConnectionStore((s) => s.hostMode);
  const shouldQuery =
    project.kind === "github" &&
    hostMode === "normal" &&
    !project.archivedAt &&
    !project.killSwitch &&
    starterIssuesSupported &&
    !offline &&
    !locked &&
    Boolean(client.starterIssues);

  const epoch = useComposerDraftAuthEpoch();
  const starterIssuesQuery = useQuery({
    queryKey: ["pm-starter-issues", project.id, epoch],
    enabled: shouldQuery,
    staleTime: 0,
    gcTime: 0,
    retry: false,
    networkMode: "always",
    queryFn: async () => {
      if (!client.starterIssues) throw new Error("Starter issues API unavailable");
      return client.starterIssues.list(project.id, { limit: 3 });
    },
  });

  const data =
    shouldQuery && !starterIssuesQuery.isError ? (starterIssuesQuery.data ?? null) : null;
  const items = data?.status === "ok" ? data.items : [];
  const matchesIssue = (issue: Pick<StarterIssueItem, "repo" | "number">) =>
    items.some((item) => item.number === issue.number && item.repo === issue.repo);
  const visiblePendingChoice =
    !isComposing &&
    pendingChoice !== null &&
    pendingChoice.projectId === project.id &&
    pendingChoice.draftKey === draftKey &&
    matchesIssue(pendingChoice.issue)
      ? pendingChoice
      : null;
  const queryScopeRef = useRef("");
  useLayoutEffect(() => {
    queryScopeRef.current = `${project.id}:${String(shouldQuery)}`;
    return () => {
      reqSeqRef.current += 1;
    };
  }, [project.id, shouldQuery]);
  const activeDetail =
    detailIssue && detailIssue.projectId === project.id && matchesIssue(detailIssue.item)
      ? detailIssue.item
      : null;
  const visibleDetailBlocked =
    detailBlocked && detailBlocked.projectId === project.id ? detailBlocked : null;

  const queryUnsupported =
    shouldQuery &&
    starterIssuesQuery.isError &&
    isUnsupportedStarterIssuesError(starterIssuesQuery.error);

  const noticeKind = resolveStarterIssueNoticeKind({
    project,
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

  const applyIssueDraft = (
    prompt: string,
    issue: StarterIssueDraftRef,
    mode: "fill" | "append" | "replace",
    expectedProjectId: string,
    expectedDraftKey: string,
  ) => {
    if (
      isComposing ||
      !draftActionAllowed(epoch) ||
      expectedProjectId !== project.id ||
      expectedDraftKey !== draftKey ||
      !matchesIssue(issue)
    )
      return;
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
    if (isComposing || !draftActionAllowed(epoch)) return;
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
      closeReasonRef.current = null;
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
    if (activeDetail?.number === item.number) {
      setDetailIssue(null);
      return;
    }
    const capturedProjectId = project.id;
    const seq = ++reqSeqRef.current;
    setDetailBlocked(null);
    if (offline || isClientDisconnected()) {
      setDetailIssue(null);
      setValidatingState((prev) => (prev?.projectId === capturedProjectId ? null : prev));
      setDetailBlocked({ projectId: capturedProjectId, number: item.number, reason: "offline" });
      return;
    }
    if (!starterIssuesSupported || !client.starterIssues) {
      setDetailIssue(null);
      setValidatingState((prev) => (prev?.projectId === capturedProjectId ? null : prev));
      setDetailBlocked({
        projectId: capturedProjectId,
        number: item.number,
        reason: "unsupported",
      });
      return;
    }
    if (!draftActionAllowed(epoch)) {
      setDetailIssue(null);
      setValidatingState((prev) => (prev?.projectId === capturedProjectId ? null : prev));
      return;
    }
    setValidatingState({ projectId: capturedProjectId, number: item.number, seq });
    try {
      const reval = await client.starterIssues.revalidate(capturedProjectId, item.number, {
        repo: item.repo,
        forSend: false,
      });
      if (
        !mountedRef.current ||
        reqSeqRef.current !== seq ||
        activeProjectIdRef.current !== capturedProjectId ||
        !draftActionAllowed(epoch)
      ) {
        return;
      }
      const reason = starterIssueFailure(item, reval);
      if (reason) {
        setDetailIssue(null);
        setDetailBlocked({
          projectId: capturedProjectId,
          number: item.number,
          reason,
        });
        void queryClient.invalidateQueries({ queryKey: ["pm-starter-issues", capturedProjectId] });
        return;
      }
      setDetailIssue({ projectId: capturedProjectId, item: reval.item ?? item });
    } catch (error) {
      if (
        !mountedRef.current ||
        reqSeqRef.current !== seq ||
        activeProjectIdRef.current !== capturedProjectId ||
        !draftActionAllowed(epoch)
      ) {
        return;
      }
      setDetailIssue(null);
      let reason: StarterIssueSendBlockReason = "request_failed";
      if (error instanceof ApiRequestError) {
        if (error.status === 403) reason = "permission_denied";
        else if (isUnsupportedStarterIssuesError(error)) reason = "unsupported";
        else if (error.status === 0) reason = "offline";
      }
      setDetailBlocked({ projectId: capturedProjectId, number: item.number, reason });
    } finally {
      setValidatingState((prev) => (prev?.seq === seq ? null : prev));
    }
  };

  if (project.kind !== "github") return null;
  if (items.length === 0 && noticeKind === "none" && !visibleDetailBlocked && !canUndo) return null;

  return (
    <div
      ref={attachMountRef}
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
                      {copy.issueDetailLastCheckedLabel} {ago(checkedAt)}
                    </p>
                  </div>
                  <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                    <Button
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
                  onClick={() => setDetailIssue(null)}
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
          if (!open && closeReasonRef.current === null) {
            closeReasonRef.current = "cancel";
            const triggerEl = visiblePendingChoice?.triggerEl ?? null;
            setPendingChoice(null);
            if (triggerEl?.isConnected) {
              requestAnimationFrame(() => triggerEl.focus());
            }
          }
        }}
        onCloseAutoFocus={(event) => {
          if (closeReasonRef.current === "confirm") {
            event.preventDefault();
            useComposerStore.getState().focus();
          }
          closeReasonRef.current = null;
        }}
        onAppend={() => {
          closeReasonRef.current = "confirm";
          const choice = visiblePendingChoice;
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
          closeReasonRef.current = "confirm";
          const choice = visiblePendingChoice;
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
        onKeep={() => {
          closeReasonRef.current = "cancel";
          const triggerEl = visiblePendingChoice?.triggerEl ?? null;
          setPendingChoice(null);
          if (triggerEl?.isConnected) {
            requestAnimationFrame(() => triggerEl.focus());
          }
        }}
      />
    </div>
  );
}

export function PmPage({ projectId, embedded = false }: { projectId: string; embedded?: boolean }) {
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
  const [refreshingMaterial, setRefreshingMaterial] = useState(false);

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
  const materialsSupported =
    Boolean(client.projectMaterials) && isCapabilityAvailable(capabilities, "projects.materials");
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
      materialsSupported,
      epoch,
    ];
    visit.current += 1;
    return () => {
      visit.current += 1;
    };
  }, [
    projectId,
    key,
    selectedIssue,
    selectedMaterial,
    blocked,
    starterIssuesSupported,
    materialsSupported,
    epoch,
  ]);
  const activeProjectIdRef = useRef(projectId);
  activeProjectIdRef.current = projectId;
  const activeMaterialRef = useRef(selectedMaterial);
  activeMaterialRef.current = selectedMaterial;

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

  const refreshProjectMaterial = useCallback(async () => {
    const linked = activeMaterialRef.current;
    if (!linked || !client.projectMaterials) return;
    setRefreshingMaterial(true);
    try {
      const fresh = await client.projectMaterials.preview(projectId, linked.id, { forSend: false });
      if (activeProjectIdRef.current !== projectId) return;
      setSelectedMaterialsByProject((prev) => ({
        ...prev,
        [projectId]: toMaterialDraftRef(fresh),
      }));
      setBlockedMaterialSend((prev) => (prev?.projectId === projectId ? null : prev));
    } catch (error) {
      if (activeProjectIdRef.current !== projectId) return;
      setBlockedMaterialSend({
        projectId,
        reason: classifyMaterialApiError(error) ?? "request_failed",
        material: linked,
        serverMessage: error instanceof Error ? error.message : undefined,
      });
    } finally {
      if (activeProjectIdRef.current === projectId) {
        setRefreshingMaterial(false);
      }
    }
  }, [client.projectMaterials, projectId]);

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
      if (capturedMaterial.projectId !== capturedProjectId) {
        setBlockedMaterialSend({
          projectId: capturedProjectId,
          reason: "material_recipient_mismatch",
          material: capturedMaterial,
        });
        return false;
      }
      if (
        isClientDisconnected() ||
        (typeof navigator !== "undefined" && navigator.onLine === false)
      ) {
        setBlockedMaterialSend({
          projectId: capturedProjectId,
          reason: "offline",
          material: capturedMaterial,
        });
        return false;
      }
      if (!materialsSupported || !client.projectMaterials) {
        setBlockedMaterialSend({
          projectId: capturedProjectId,
          reason: "unsupported",
          material: capturedMaterial,
        });
        return false;
      }
      try {
        const live = await client.projectMaterials.preview(capturedProjectId, capturedMaterial.id, {
          forSend: true,
        });
        if (generation !== visit.current || !draftActionAllowed(epoch)) {
          return false;
        }
        const liveMaterial = activeMaterialRef.current;
        if (!liveMaterial || liveMaterial.id !== capturedMaterial.id) {
          return false;
        }
        if (live.sha256 !== capturedMaterial.sha256 || live.kind !== capturedMaterial.kind) {
          setBlockedMaterialSend({
            projectId: capturedProjectId,
            reason: "material_version_mismatch",
            material: capturedMaterial,
          });
          return false;
        }
        setBlockedMaterialSend((prev) => (prev?.projectId === capturedProjectId ? null : prev));
      } catch (error) {
        if (generation !== visit.current || !draftActionAllowed(epoch)) {
          return false;
        }
        setBlockedMaterialSend({
          projectId: capturedProjectId,
          reason: classifyMaterialApiError(error) ?? "request_failed",
          material: capturedMaterial,
          serverMessage: error instanceof Error ? error.message : undefined,
        });
        return false;
      }
    }
    return true;
  }, [
    blocked,
    client.projectMaterials,
    client.starterIssues,
    epoch,
    materialsSupported,
    projectId,
    selectedIssue,
    selectedMaterial,
    starterIssuesSupported,
  ]);

  if (!project) return null;

  const suggestions: readonly SuggestionItem[] = [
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
          refreshing={refreshingMaterial}
          onUnlink={() => setProjectMaterial(null)}
          onRefresh={() => void refreshProjectMaterial()}
          testIdPrefix="pm-material"
        />
      </div>
    ) : null;

  return (
    <RoleChat
      kind="pm"
      projectId={projectId}
      hideHeader={embedded}
      pinnedBanner={pinnedBanner}
      beforeSend={selectedIssue || selectedMaterial ? beforeSend : undefined}
      onSendSuccess={handleSendSuccess}
      empty={(draftKey, isComposing) => (
        <div className="my-auto w-full shrink-0 px-4 py-2 sm:p-6">
          <div
            className="request-guide project-request-guide"
            data-testid="pm-d-guide"
            data-project-id={project.id}
          >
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
              badge={<ReadOnlyBadge />}
              subtitle={t("pm.subtitle")}
            />
            <PmGitHubStarterIssues
              project={project}
              draftKey={draftKey || roleDraftKey("pm", projectId)}
              lang={lang}
              isComposing={isComposing}
              selectedIssueRef={selectedIssue}
              onSelectIssueRef={setProjectIssue}
            />
            <ProjectMaterialsPanel
              project={project}
              draftKey={draftKey || roleDraftKey("pm", projectId)}
              lang={lang}
              isComposing={isComposing}
              selectedMaterial={selectedMaterial}
              onSelectMaterial={setProjectMaterial}
              testIdPrefix="pm-materials"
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
              {t("pm.hint")}
            </p>
          </div>
        </div>
      )}
    />
  );
}
