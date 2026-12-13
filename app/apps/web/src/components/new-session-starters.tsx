import type { Project, UiLanguage } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import {
  AlertCircle,
  BookOpen,
  ChevronDown,
  ChevronUp,
  Compass,
  EyeOff,
  FileText,
  History,
  RotateCcw,
  Sparkles,
  WifiOff,
  X,
} from "lucide-react";
import { useMemo, useRef, useState, useSyncExternalStore } from "react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Badge, type DsStatusTone } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useClient } from "@/lib/api";
import {
  applyStarterDraftText,
  collectExplicitLinkedSessions,
  formatShortCheckedTime,
  getStarterCopy,
  hasExistingDraftContent,
  type IssueStarterReason,
  isSameStarterPrompt,
  type LinkedIssueStarter,
  matchesProjectRepoIssueUrl,
  type SeededIssueRef,
  selectLinkedIssueStarters,
  shouldAutoCollapseStarters,
} from "@/lib/new-session-starters";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";

interface PendingDraftChoice {
  readonly prompt: string;
  readonly hasText: boolean;
  readonly hasAttachments: boolean;
  readonly seededIssue: SeededIssueRef | null;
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

function reasonTone(reason: IssueStarterReason): DsStatusTone {
  if (reason === "needs_confirmation") return "needs";
  if (reason === "confirmed_failure") return "failed";
  return "idle";
}

export function NewSessionStarters({
  project,
  lang,
  supportsSlashCommands,
  isComposing,
  hasConflict,
  sending,
  draftActionBlockedReason,
  issueSendBlockedMessage,
  onDismissIssueSendBlocked,
  onSeededIssueChange,
}: {
  project: Project;
  lang: UiLanguage;
  supportsSlashCommands: boolean;
  isComposing: boolean;
  hasConflict: boolean;
  sending: boolean;
  draftActionBlockedReason: string | null;
  issueSendBlockedMessage: string | null;
  onDismissIssueSendBlocked: () => void;
  onSeededIssueChange: (ref: SeededIssueRef | null) => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const copy = useMemo(() => getStarterCopy(lang), [lang]);
  const draftKey = newSessionDraftKey(project.id);
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const sessions = useSnapshotData((s) => s.sessions, []);
  const inbox = useSnapshotData((s) => s.inbox, []);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const auth = useConnectionStore((s) => s.auth);
  const browserOnline = useBrowserOnline();
  const offline = !browserOnline || disconnected;
  const lockedOut = auth === "unauthorized";

  const [hidden, setHidden] = useState(false);
  const [expandedSignature, setExpandedSignature] = useState<string | null>(null);
  const [guideOpen, setGuideOpen] = useState(false);
  const [mobileExpanded, setMobileExpanded] = useState(false);
  const [selectedIssue, setSelectedIssue] = useState<LinkedIssueStarter | null>(null);
  const [checkingIssue, setCheckingIssue] = useState(false);
  const [issueDetailError, setIssueDetailError] = useState<string | null>(null);
  const [pendingChoice, setPendingChoice] = useState<PendingDraftChoice | null>(null);
  const [undoDraft, setUndoDraft] = useState<{ projectId: string; previousText: string } | null>(
    null,
  );

  const activeProjectIdRef = useRef(project.id);
  const isComposingRef = useRef(isComposing);
  const verifySeqRef = useRef(0);
  const guideTriggerRef = useRef<HTMLButtonElement>(null);

  activeProjectIdRef.current = project.id;
  isComposingRef.current = isComposing;

  const issueSurfaceRestricted =
    offline || lockedOut || Boolean(project.archivedAt) || project.killSwitch;
  const visibleSelectedIssue = issueSurfaceRestricted ? null : selectedIssue;
  const visibleIssueDetailError = issueSurfaceRestricted ? null : issueDetailError;

  const explicitLinkedSessions = useMemo(
    () => collectExplicitLinkedSessions(project, sessions),
    [project, sessions],
  );

  const shouldQueryGithub =
    project.kind === "github" &&
    !project.archivedAt &&
    !project.remoteWarning &&
    !offline &&
    !lockedOut &&
    explicitLinkedSessions.length > 0;

  const githubIssuesQuery = useQuery({
    queryKey: ["github", "issues", project.id, "open"],
    queryFn: () => client.github.issues(project.id, "open"),
    enabled: shouldQueryGithub,
    retry: false,
    staleTime: 60_000,
  });

  const issueSelection = useMemo(() => {
    const queryFailed = githubIssuesQuery.isError;
    const response =
      shouldQueryGithub && !githubIssuesQuery.isPending && !queryFailed
        ? githubIssuesQuery.data
        : undefined;
    const checkedAtMs = Math.max(Date.now(), githubIssuesQuery.dataUpdatedAt);
    return selectLinkedIssueStarters({
      project,
      sessions,
      inbox,
      githubResponse: response,
      githubError: queryFailed,
      offline,
      nowMs: checkedAtMs,
    });
  }, [
    project,
    sessions,
    inbox,
    shouldQueryGithub,
    githubIssuesQuery.isError,
    githubIssuesQuery.isPending,
    githubIssuesQuery.data,
    githubIssuesQuery.dataUpdatedAt,
    offline,
  ]);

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
  const canFillDraft = !draftActionBlockedReason && !sending && !hasConflict && !lockedOut;

  const applyDraftNow = (
    prompt: string,
    mode: "fill" | "append" | "replace",
    seededIssue: SeededIssueRef | null,
  ) => {
    if (activeProjectIdRef.current !== project.id) return;
    if (isComposingRef.current) return;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (mode === "replace" || mode === "append") {
      setUndoDraft({ projectId: project.id, previousText: liveDraft.text });
    } else {
      setUndoDraft(null);
    }
    const nextText = applyStarterDraftText(liveDraft.text, prompt, mode);
    store.setText(draftKey, nextText);
    store.focus();
    setExpandedSignature(null);
    onSeededIssueChange(seededIssue);
    onDismissIssueSendBlocked();
  };

  const requestStarterFill = (prompt: string, seededIssue: SeededIssueRef | null) => {
    if (!canFillDraft) return;
    if (activeProjectIdRef.current !== project.id) return;
    if (isComposingRef.current) return;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (isSameStarterPrompt(liveDraft.text, prompt)) {
      store.focus();
      return;
    }
    if (hasExistingDraftContent(liveDraft)) {
      setPendingChoice({
        prompt,
        hasText: liveDraft.text.length > 0,
        hasAttachments: liveDraft.attachments.length > 0,
        seededIssue,
      });
      return;
    }
    applyDraftNow(prompt, "fill", seededIssue);
  };

  const handleDraftIssueQuestion = async (issue: LinkedIssueStarter) => {
    if (!canFillDraft || checkingIssue) return;
    if (offline) {
      setIssueDetailError(copy.issueDetailVerifyFailed);
      return;
    }
    const seq = ++verifySeqRef.current;
    const targetProjectId = project.id;
    const liveAtClick = getDraft(useComposerStore.getState(), draftKey);
    const hadTextAtClick = liveAtClick.text;
    const hadAttachmentsAtClick = liveAtClick.attachments.length;
    setCheckingIssue(true);
    setIssueDetailError(null);
    try {
      const fresh = await client.github.issue(targetProjectId, issue.number);
      if (verifySeqRef.current !== seq || activeProjectIdRef.current !== targetProjectId) {
        return;
      }
      if (
        fresh.projectId !== targetProjectId ||
        fresh.state !== "open" ||
        fresh.closedAt !== null ||
        project.kind !== "github" ||
        !matchesProjectRepoIssueUrl(
          fresh.url,
          project.github.owner,
          project.github.repo,
          issue.number,
        )
      ) {
        setIssueDetailError(copy.issueDetailClosedError);
        void queryClient.invalidateQueries({
          queryKey: ["github", "issues", targetProjectId, "open"],
        });
        return;
      }
      const liveNow = getDraft(useComposerStore.getState(), draftKey);
      const userEditedDuringCheck =
        isComposingRef.current ||
        liveNow.text !== hadTextAtClick ||
        liveNow.attachments.length !== hadAttachmentsAtClick;
      if (userEditedDuringCheck) {
        setSelectedIssue(null);
        return;
      }
      setSelectedIssue(null);
      requestStarterFill(copy.issueDraftPrompt(issue.number), {
        projectId: targetProjectId,
        number: issue.number,
        repoFullName: issue.repoFullName,
      });
    } catch {
      if (verifySeqRef.current !== seq || activeProjectIdRef.current !== targetProjectId) {
        return;
      }
      setIssueDetailError(copy.issueDetailVerifyFailed);
    } finally {
      if (verifySeqRef.current === seq) {
        setCheckingIssue(false);
      }
    }
  };

  const handleUndoReplace = () => {
    if (!undoDraft || undoDraft.projectId !== project.id) return;
    const store = useComposerStore.getState();
    store.setText(draftKey, undoDraft.previousText);
    store.focus();
    setUndoDraft(null);
    onSeededIssueChange(null);
  };

  const handleCloseGuide = () => {
    setGuideOpen(false);
    requestAnimationFrame(() => {
      guideTriggerRef.current?.focus();
    });
  };

  const issueStatusNote =
    issueSelection.status === "offline"
      ? copy.statusOffline
      : issueSelection.status === "disconnected"
        ? copy.statusDisconnected
        : issueSelection.status === "unverified" &&
            !(shouldQueryGithub && githubIssuesQuery.isPending)
          ? copy.statusUnverified
          : issueSelection.status === "error"
            ? copy.statusError
            : null;

  const hasIssues = issueSelection.items.length > 0;
  const remainingMobileCount = hasIssues
    ? Math.max(0, issueSelection.items.length - 1) + copy.examples.length
    : Math.max(0, copy.examples.length - 1);

  return (
    <section
      data-testid="new-session-starters"
      aria-label={copy.heading}
      className="mt-6 w-full text-left"
    >
      {issueSendBlockedMessage && (
        <div
          role="alert"
          data-testid="starter-issue-send-blocked"
          className="mb-3 flex items-start justify-between gap-3 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_35%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] p-4 text-sm text-[var(--fg)]"
        >
          <div className="flex min-w-0 items-start gap-2.5">
            <AlertCircle className="mt-0.5 size-4 shrink-0 text-[var(--needs)]" />
            <p className="min-w-0 break-words leading-relaxed">{issueSendBlockedMessage}</p>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="h-11 min-h-11 shrink-0 px-2.5 text-xs text-[var(--fg2)]"
            onClick={onDismissIssueSendBlocked}
            aria-label={copy.dismissAlert}
          >
            <X className="size-4" />
          </Button>
        </div>
      )}

      {undoDraft && undoDraft.projectId === project.id && (
        <div
          role="status"
          data-testid="starter-undo-banner"
          className="mb-3 flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] px-4 py-3 text-xs text-[var(--fg2)]"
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
          className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-4 shadow-[var(--lift-1)]"
        >
          <p className="min-w-0 flex-1 text-xs text-[var(--fg3)]">
            {hidden ? copy.subheading : copy.collapsedHint}
          </p>
          <div className="flex flex-wrap items-center gap-2">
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
          className="rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s1)] p-4 shadow-[var(--lift-1)]"
        >
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="min-w-0 flex-1">
              <h3 className="t-title text-[var(--fg)]">{copy.heading}</h3>
              <p className="mt-1 text-xs text-[var(--fg3)]">{copy.subheading}</p>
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
              }}
            >
              <EyeOff className="size-3.5" />
              {copy.hideStarters}
            </Button>
          </div>

          {draftActionBlockedReason && (
            <div
              role="status"
              data-testid="starter-blocked-note"
              className="mt-3 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-3.5 py-2.5 text-xs text-[var(--fg2)]"
            >
              {copy.blockedNotice}
            </div>
          )}

          {hasIssues && (
            <div className="mt-4" data-testid="starter-issues-section">
              <p className="mb-2.5 text-2xs font-medium tracking-wide text-[var(--fg3)]">
                {copy.continueSectionTitle}
              </p>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
                {issueSelection.items.map((issue, index) => {
                  const hiddenOnCompactMobile = !mobileExpanded && index > 0;
                  const checkedLabel = formatShortCheckedTime(issue.lastCheckedAt, lang);
                  return (
                    <button
                      key={issue.key}
                      type="button"
                      data-testid={`starter-issue-card-${issue.number}`}
                      onClick={() => {
                        setIssueDetailError(null);
                        setSelectedIssue(issue);
                      }}
                      className={cn(
                        "flex min-h-[44px] w-full flex-col justify-between gap-2.5 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] p-4 text-left text-[var(--fg)] shadow-[var(--lift-1)] transition-colors duration-[var(--dur-1)] hover:border-[var(--line-2)] hover:bg-[var(--s3)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]",
                        hiddenOnCompactMobile && "hidden sm:flex",
                      )}
                    >
                      <div className="min-w-0 space-y-2">
                        <div className="flex flex-wrap items-center justify-between gap-1.5">
                          <span className="font-mono text-xs font-medium text-[var(--fg2)]">
                            #{issue.number}
                          </span>
                          <span className="inline-flex items-center gap-1 rounded-full border border-[var(--line)] bg-[var(--s1)] px-2 py-0.5 text-3xs text-[var(--fg3)]">
                            {copy.actionKindReadonly}
                          </span>
                        </div>
                        <p className="line-clamp-2 break-words text-sm font-medium leading-snug text-[var(--fg)]">
                          {issue.title}
                        </p>
                        <Badge tone={reasonTone(issue.reason)} className="max-w-full truncate">
                          {copy.issueReasonLabels[issue.reason]}
                        </Badge>
                      </div>
                      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--line)] pt-2.5 text-2xs text-[var(--fg3)]">
                        <span className="truncate">
                          {checkedLabel ? `${copy.lastCheckedPrefix} · ${checkedLabel}` : ""}
                        </span>
                        <span className="font-medium text-[var(--fg)]">
                          {copy.issueCardActionLabel}
                        </span>
                      </div>
                    </button>
                  );
                })}
              </div>
            </div>
          )}

          {issueStatusNote && (
            <div
              role="status"
              data-testid="starter-issue-status"
              data-issue-status={issueSelection.status}
              className="mt-3 flex items-start gap-2 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-3.5 py-2.5 text-xs text-[var(--fg3)]"
            >
              {issueSelection.status === "offline" ? (
                <WifiOff className="mt-0.5 size-3.5 shrink-0 text-[var(--fg3)]" />
              ) : (
                <AlertCircle className="mt-0.5 size-3.5 shrink-0 text-[var(--fg3)]" />
              )}
              <span className="min-w-0 break-words leading-relaxed">{issueStatusNote}</span>
            </div>
          )}

          <div className="mt-4" data-testid="starter-examples-section">
            <p className="mb-2.5 text-2xs font-medium tracking-wide text-[var(--fg3)]">
              {copy.examplesSectionTitle}
            </p>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
              <button
                ref={guideTriggerRef}
                type="button"
                data-testid="starter-card-guide"
                aria-expanded={guideOpen}
                onClick={() => setGuideOpen((open) => !open)}
                className={cn(
                  "flex min-h-[44px] w-full flex-col justify-between gap-2.5 rounded-[var(--r-lg)] border bg-[var(--s2)] p-4 text-left text-[var(--fg)] shadow-[var(--lift-1)] transition-colors duration-[var(--dur-1)] hover:border-[var(--line-2)] hover:bg-[var(--s3)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]",
                  guideOpen ? "border-[var(--line-2)] bg-[var(--s3)]" : "border-[var(--line)]",
                )}
              >
                <div className="min-w-0 space-y-1.5">
                  <div className="flex items-center justify-between gap-2">
                    <BookOpen className="size-4 shrink-0 text-[var(--ember)]" />
                    <span className="rounded-full border border-[var(--line)] bg-[var(--s1)] px-2 py-0.5 text-3xs text-[var(--fg3)]">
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
                const hiddenOnCompactMobile = !mobileExpanded && (hasIssues || index > 0);
                return (
                  <button
                    key={example.id}
                    type="button"
                    data-testid={`starter-card-${example.id}`}
                    disabled={!canFillDraft}
                    onClick={() => requestStarterFill(example.prompt, null)}
                    className={cn(
                      "flex min-h-[44px] w-full flex-col justify-between gap-2.5 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] p-4 text-left text-[var(--fg)] shadow-[var(--lift-1)] transition-colors duration-[var(--dur-1)] hover:border-[var(--line-2)] hover:bg-[var(--s3)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)] disabled:cursor-not-allowed disabled:opacity-50",
                      hiddenOnCompactMobile && "hidden sm:flex",
                    )}
                  >
                    <div className="min-w-0 space-y-1.5">
                      <div className="flex items-center justify-between gap-2">
                        {example.id === "run_project" ? (
                          <Compass className="size-4 shrink-0 text-[var(--ember)]" />
                        ) : (
                          <FileText className="size-4 shrink-0 text-[var(--ember)]" />
                        )}
                        <span className="rounded-full border border-[var(--line)] bg-[var(--s1)] px-2 py-0.5 text-3xs text-[var(--fg3)]">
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
              <div className="mt-3 sm:hidden">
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
          className="mt-3 rounded-[var(--r-xl)] border border-[var(--line-2)] bg-[var(--s2)] p-4 text-left shadow-[var(--lift-1)]"
        >
          <div className="flex items-center justify-between gap-2">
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
          <ol className="mt-3 space-y-2 text-xs leading-relaxed text-[var(--fg2)]">
            {copy.guideSteps.map((step) => (
              <li key={step}>{step}</li>
            ))}
          </ol>
          <div className="mt-3 flex flex-col gap-1.5 border-t border-[var(--line)] pt-3 text-xs text-[var(--fg3)]">
            <p data-testid="starter-guide-at">{copy.guideAtHint}</p>
            <p data-testid="starter-guide-slash">
              {supportsSlashCommands ? copy.guideSlashHint : copy.guideSlashUnavailable}
            </p>
          </div>
        </section>
      )}

      <Dialog
        open={visibleSelectedIssue !== null}
        onOpenChange={(open) => {
          if (!open) {
            verifySeqRef.current += 1;
            setCheckingIssue(false);
            setIssueDetailError(null);
            setSelectedIssue(null);
          }
        }}
      >
        <DialogContent data-testid="starter-issue-detail" className="sm:max-w-lg">
          {visibleSelectedIssue && (
            <>
              <DialogHeader>
                <div className="flex flex-wrap items-center gap-2">
                  <Badge tone="idle" plain className="font-mono">
                    {visibleSelectedIssue.repoFullName} #{visibleSelectedIssue.number}
                  </Badge>
                  <Badge tone={reasonTone(visibleSelectedIssue.reason)}>
                    {copy.issueReasonLabels[visibleSelectedIssue.reason]}
                  </Badge>
                </div>
                <DialogTitle className="break-words pt-1">{visibleSelectedIssue.title}</DialogTitle>
                <DialogDescription>{copy.issueDetailReadonlyHint}</DialogDescription>
              </DialogHeader>

              <div className="space-y-3">
                <p className="text-xs text-[var(--fg3)]">
                  {copy.lastCheckedPrefix}:{" "}
                  {formatShortCheckedTime(visibleSelectedIssue.lastCheckedAt, lang)}
                </p>

                <div className="space-y-2">
                  <p className="text-xs font-medium text-[var(--fg2)]">
                    {copy.issueDetailLinkedSessions}
                  </p>
                  <div className="space-y-2">
                    {visibleSelectedIssue.sessions.map((session) => (
                      <div
                        key={session.sessionId}
                        className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] p-3"
                      >
                        <div className="min-w-0 flex-1">
                          <p className="truncate text-xs font-medium text-[var(--fg)]">
                            {session.label || copy.sessionFallbackTitle}
                          </p>
                          <p className="mt-0.5 text-2xs text-[var(--fg3)]">
                            {session.status} · {formatShortCheckedTime(session.updatedAt, lang)}
                          </p>
                        </div>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          data-testid={`starter-open-session-${session.sessionId}`}
                          className="h-11 min-h-11 shrink-0"
                          onClick={() => {
                            setSelectedIssue(null);
                            void navigate({
                              to: "/sessions/$sessionId",
                              params: { sessionId: session.sessionId },
                            });
                          }}
                        >
                          <History className="size-3.5" />
                          {copy.issueDetailOpenSession}
                        </Button>
                      </div>
                    ))}
                  </div>
                </div>

                {visibleIssueDetailError && (
                  <p
                    role="alert"
                    data-testid="starter-issue-detail-error"
                    className="rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--failed)_35%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,var(--s1))] p-3 text-xs text-[var(--fg)]"
                  >
                    {visibleIssueDetailError}
                  </p>
                )}
              </div>

              <DialogFooter showCloseButton>
                <Button
                  type="button"
                  data-testid="starter-draft-issue-question"
                  className="h-11 min-h-11"
                  disabled={!canFillDraft || checkingIssue}
                  onClick={() => void handleDraftIssueQuestion(visibleSelectedIssue)}
                >
                  {checkingIssue ? copy.issueDetailChecking : copy.issueDetailDraftQuestion}
                </Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>

      <AlertDialog
        open={pendingChoice !== null}
        onOpenChange={(open) => {
          if (!open) setPendingChoice(null);
        }}
      >
        <AlertDialogContent data-testid="starter-overwrite-dialog">
          <AlertDialogHeader>
            <AlertDialogTitle>{copy.overwriteTitle}</AlertDialogTitle>
            <AlertDialogDescription>
              {pendingChoice?.hasText
                ? copy.overwriteDescriptionText
                : copy.overwriteDescriptionAttachments}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter className="flex-col gap-2 sm:flex-col">
            {pendingChoice?.hasText && (
              <AlertDialogAction
                type="button"
                variant="outline"
                data-testid="starter-overwrite-append"
                className="h-11 min-h-11 w-full"
                onClick={() => {
                  if (!pendingChoice) return;
                  applyDraftNow(pendingChoice.prompt, "append", pendingChoice.seededIssue);
                  setPendingChoice(null);
                }}
              >
                {copy.overwriteAppend}
              </AlertDialogAction>
            )}
            <AlertDialogAction
              type="button"
              data-testid="starter-overwrite-replace"
              className="h-11 min-h-11 w-full"
              onClick={() => {
                if (!pendingChoice) return;
                applyDraftNow(pendingChoice.prompt, "replace", pendingChoice.seededIssue);
                setPendingChoice(null);
              }}
            >
              {copy.overwriteReplace}
            </AlertDialogAction>
            <AlertDialogCancel
              type="button"
              data-testid="starter-overwrite-keep"
              className="h-11 min-h-11 w-full"
              onClick={() => {
                setPendingChoice(null);
                useComposerStore.getState().focus();
              }}
            >
              {copy.overwriteKeep}
            </AlertDialogCancel>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  );
}
