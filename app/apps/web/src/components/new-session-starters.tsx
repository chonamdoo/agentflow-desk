import type { Project, Session, UiLanguage } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import {
  AlertCircle,
  BookOpen,
  ChevronDown,
  ChevronUp,
  ClipboardCheck,
  EyeOff,
  FileDiff,
  Folder,
  Lock,
  RotateCcw,
  Sparkles,
  WifiOff,
} from "lucide-react";
import { useCallback, useMemo, useRef, useState, useSyncExternalStore } from "react";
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
import { Button } from "@/components/ui/button";
import {
  applyStarterDraftText,
  attachmentIdsOf,
  canApplyUndoDraft,
  getStarterCopy,
  hasExistingDraftContent,
  isSameStarterPrompt,
  resolveStarterIssueNoticeKind,
  type StarterBlockKind,
  type StarterUndoSnapshot,
  shouldAutoCollapseStarters,
} from "@/lib/new-session-starters";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";

interface PendingDraftChoice {
  readonly projectId: string;
  readonly prompt: string;
  readonly hasText: boolean;
  readonly hasAttachments: boolean;
  readonly generation: number;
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
  permissionGeneration,
}: {
  project: Project;
  lang: UiLanguage;
  supportsSlashCommands: boolean;
  isComposing: boolean;
  hasConflict: boolean;
  sending: boolean;
  blockKind: StarterBlockKind | null;
  permissionGeneration: number;
}) {
  const copy = useMemo(() => getStarterCopy(lang), [lang]);
  const draftKey = newSessionDraftKey(project.id);
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const disconnected = useConnectionStore((s) => s.disconnected);
  const browserOnline = useBrowserOnline();
  const offline = !browserOnline || disconnected;

  const [hidden, setHidden] = useState(false);
  const [expandedSignature, setExpandedSignature] = useState<string | null>(null);
  const [guideOpen, setGuideOpen] = useState(false);
  const [mobileExpanded, setMobileExpanded] = useState(false);
  const [pendingChoice, setPendingChoice] = useState<PendingDraftChoice | null>(null);
  const [undoDraft, setUndoDraft] = useState<StarterUndoSnapshot | null>(null);

  const mountedRef = useRef(false);
  const focusFrameRef = useRef<number | null>(null);
  const activeProjectIdRef = useRef(project.id);
  const isComposingRef = useRef(isComposing);
  const blockKindRef = useRef(blockKind);
  const sendingRef = useRef(sending);
  const hasConflictRef = useRef(hasConflict);
  const permissionGenerationRef = useRef(permissionGeneration);
  const guideTriggerRef = useRef<HTMLButtonElement>(null);

  activeProjectIdRef.current = project.id;
  isComposingRef.current = isComposing;
  blockKindRef.current = blockKind;
  sendingRef.current = sending;
  hasConflictRef.current = hasConflict;
  permissionGenerationRef.current = permissionGeneration;

  if (
    pendingChoice !== null &&
    (sending ||
      hasConflict ||
      blockKind !== null ||
      isComposing ||
      pendingChoice.projectId !== project.id ||
      pendingChoice.generation !== permissionGeneration)
  ) {
    setPendingChoice(null);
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

  const isActionAllowedNow = (expectedProjectId: string, expectedGeneration: number): boolean => {
    if (!mountedRef.current) return false;
    if (activeProjectIdRef.current !== expectedProjectId) return false;
    if (permissionGenerationRef.current !== expectedGeneration) return false;
    if (isComposingRef.current) return false;
    if (blockKindRef.current !== null) return false;
    if (sendingRef.current || hasConflictRef.current) return false;
    const connection = useConnectionStore.getState();
    if (connection.auth === "unauthorized" || connection.hostMode === "boot-hold") return false;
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
      isComposing,
      projectId: project.id,
      currentGeneration: permissionGeneration,
    });

  const applyDraftNow = (
    prompt: string,
    mode: "fill" | "append" | "replace",
    expectedProjectId: string,
    expectedGeneration: number,
  ) => {
    if (!isActionAllowedNow(expectedProjectId, expectedGeneration)) return;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    const nextText = applyStarterDraftText(liveDraft.text, prompt, mode);
    const nextAttachmentIds = attachmentIdsOf(liveDraft);
    if (mode === "replace" || mode === "append") {
      setUndoDraft({
        projectId: expectedProjectId,
        previousText: liveDraft.text,
        appliedText: nextText,
        appliedAttachmentIds: nextAttachmentIds,
        generation: expectedGeneration,
      });
    } else {
      setUndoDraft(null);
    }
    store.setText(draftKey, nextText);
    store.focus();
    setExpandedSignature(null);
  };

  const requestStarterFill = (prompt: string) => {
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGenerationRef.current;
    if (!isActionAllowedNow(capturedProjectId, capturedGeneration)) return;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (isSameStarterPrompt(liveDraft.text, prompt)) {
      store.focus();
      return;
    }
    if (hasExistingDraftContent(liveDraft)) {
      setPendingChoice({
        projectId: capturedProjectId,
        prompt,
        hasText: liveDraft.text.length > 0,
        hasAttachments: liveDraft.attachments.length > 0,
        generation: capturedGeneration,
      });
      return;
    }
    applyDraftNow(prompt, "fill", capturedProjectId, capturedGeneration);
  };

  const handleConfirmPending = (mode: "append" | "replace") => {
    const choice = visiblePendingChoice;
    setPendingChoice(null);
    if (!choice) return;
    applyDraftNow(choice.prompt, mode, choice.projectId, choice.generation);
  };

  const handleCancelPending = () => {
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGenerationRef.current;
    setPendingChoice(null);
    if (isActionAllowedNow(capturedProjectId, capturedGeneration)) {
      useComposerStore.getState().focus();
    }
  };

  const handleUndoReplace = () => {
    const snapshot = undoDraft;
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGenerationRef.current;
    if (!snapshot) return;
    if (!isActionAllowedNow(capturedProjectId, capturedGeneration)) {
      setUndoDraft(null);
      return;
    }
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (
      !canApplyUndoDraft({
        undo: snapshot,
        liveDraft,
        isComposing: isComposingRef.current,
        projectId: capturedProjectId,
        currentGeneration: capturedGeneration,
      })
    ) {
      setUndoDraft(null);
      return;
    }
    store.setText(draftKey, snapshot.previousText);
    store.focus();
    setUndoDraft(null);
  };

  const handleCloseGuide = () => {
    const capturedProjectId = project.id;
    const capturedGeneration = permissionGenerationRef.current;
    setGuideOpen(false);
    if (focusFrameRef.current !== null) {
      cancelAnimationFrame(focusFrameRef.current);
    }
    focusFrameRef.current = requestAnimationFrame(() => {
      focusFrameRef.current = null;
      if (!mountedRef.current) return;
      if (activeProjectIdRef.current !== capturedProjectId) return;
      if (permissionGenerationRef.current !== capturedGeneration) return;
      guideTriggerRef.current?.focus();
    });
  };

  const issueNoticeKind = resolveStarterIssueNoticeKind(project, offline, blockKind);
  const issueNoticeText =
    issueNoticeKind === "offline"
      ? copy.statusOffline
      : issueNoticeKind === "sc1_pending"
        ? copy.statusSc1Pending
        : null;

  const remainingMobileCount = Math.max(0, copy.examples.length - 2);

  return (
    <section
      ref={mountRef}
      data-testid="new-session-starters"
      aria-label={copy.heading}
      className="w-full text-left"
    >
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
        <div data-testid="new-session-starters-panel">
          <RequestHeading title={copy.heading} />
          {lastFailure && (
            <Link
              to="/sessions/$sessionId"
              params={{ sessionId: lastFailure.id }}
              className="mt-4 flex min-h-11 items-center gap-3 rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s1)] px-4 py-3"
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
                    onClick={() => requestStarterFill(example.prompt)}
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
          <div className="flex flex-wrap items-center justify-center text-[var(--fg3)]">
            <Button
              ref={guideTriggerRef}
              variant="ghost"
              type="button"
              data-testid="starter-card-guide"
              title={copy.guideCardSummary}
              aria-expanded={guideOpen}
              onClick={() => setGuideOpen((open) => !open)}
              className="h-11 min-h-11 text-xs"
            >
              <BookOpen className="size-3.5" />
              {guideOpen ? copy.guideClose : copy.guideCardTitle}
            </Button>
            <Button
              type="button"
              variant="ghost"
              data-testid="starter-hide"
              className="h-11 min-h-11 text-xs"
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

      <AlertDialog
        open={visiblePendingChoice !== null}
        onOpenChange={(open) => {
          if (!open) setPendingChoice(null);
        }}
      >
        <AlertDialogContent data-testid="starter-overwrite-dialog">
          <AlertDialogHeader>
            <AlertDialogTitle>{copy.overwriteTitle}</AlertDialogTitle>
            <AlertDialogDescription>
              {visiblePendingChoice?.hasText
                ? copy.overwriteDescriptionText
                : copy.overwriteDescriptionAttachments}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter className="flex-col gap-[var(--s2u)] sm:flex-col">
            {visiblePendingChoice?.hasText && (
              <AlertDialogAction
                type="button"
                variant="outline"
                data-testid="starter-overwrite-append"
                className="h-11 min-h-11 w-full"
                onClick={() => handleConfirmPending("append")}
              >
                {copy.overwriteAppend}
              </AlertDialogAction>
            )}
            <AlertDialogAction
              type="button"
              data-testid="starter-overwrite-replace"
              className="h-11 min-h-11 w-full"
              onClick={() => handleConfirmPending("replace")}
            >
              {copy.overwriteReplace}
            </AlertDialogAction>
            <AlertDialogCancel
              type="button"
              data-testid="starter-overwrite-keep"
              className="h-11 min-h-11 w-full"
              onClick={handleCancelPending}
            >
              {copy.overwriteKeep}
            </AlertDialogCancel>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  );
}
