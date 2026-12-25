import type { Project } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Link, useRouter } from "@tanstack/react-router";
import {
  ArrowRight,
  FilePenLine,
  Folder,
  FolderPlus,
  ListChecks,
  type LucideIcon,
  RotateCcw,
  Search,
  ShieldAlert,
} from "lucide-react";
import { type CSSProperties, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  prioritizeActionableItems,
  resolveSafeApprovalTarget,
  shouldDeferSuggestionsForDraft,
} from "@/components/inbox/approval-review-model";
import {
  type HomeProjectRequestController,
  useHomeProjectRequestController,
} from "@/components/orchestration/home-project-request-controller";
import { RoleChat, roleDraftKey, useRoleSession } from "@/components/orchestration/role-chat";
import { MaterialDraftBanner, ProjectMaterialsPanel } from "@/components/project-materials-panel";
import { RequestExample, RequestHeading, type RequestKind } from "@/components/request-example";
import { ProjectTile } from "@/components/shell/sidebar/project-group";
import { StarterOverwriteDialog } from "@/components/starter-overwrite-dialog";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { isMockMode } from "@/lib/api";
import { hasOpenModalDialog, isSafelyFocusable } from "@/lib/focus-safety";
import { useI18n } from "@/lib/i18n";
import {
  applySuggestionDraftText,
  attachmentIdsOf,
  getStarterCopy,
  hasExistingDraftContent,
  sameAttachmentIds,
} from "@/lib/new-session-starters";
import { useSnapshot } from "@/lib/queries";
import { homePalette } from "@/lib/shell-metrics";
import {
  fetchPendingToolApprovals,
  pendingToolApprovalsKey,
  sessionToolApprovalToInboxItem,
} from "@/lib/tool-approvals";
import { type Draft, draftActionAllowed, getDraft, useComposerStore } from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useUiStore } from "@/stores/ui";

export interface SuggestionItem {
  readonly kind?: RequestKind;
  readonly icon: LucideIcon | string;
  readonly text: string;
  readonly draft?: string;
  readonly summary?: string;
  readonly testId?: string;
  readonly onAction?: (triggerEl: HTMLButtonElement | null) => void;
}

interface PendingSuggestionChoice {
  readonly draftKey: string;
  readonly prompt: string;
  readonly hasText: boolean;
  readonly existingText: string;
  readonly attachmentCount: number;
  readonly triggerEl: HTMLButtonElement | null;
}

type PendingSuggestionDialogClose =
  | {
      readonly kind: "confirm";
      readonly draftKey: string;
    }
  | {
      readonly kind: "cancel";
      readonly draftKey: string;
      readonly triggerEl: HTMLButtonElement | null;
    };

interface SuggestionUndoSnapshot {
  readonly draftKey: string;
  readonly previousText: string;
  readonly appliedText: string;
  readonly appliedAttachmentIds: readonly string[];
  readonly appliedIssue: Draft["pmIssue"];
  readonly restore?: () => void;
}

export function SuggestionGrid({
  draftKey,
  items,
  isComposing = false,
  onAfterApply,
}: {
  draftKey: string;
  items: readonly SuggestionItem[];
  isComposing?: boolean;
  onAfterApply?: (mode: "fill" | "append" | "replace") => (() => void) | undefined;
}) {
  const { lang } = useI18n();
  const copy = getStarterCopy(lang);
  const epoch = useComposerDraftAuthEpoch();
  const [pendingChoice, setPendingChoice] = useState<PendingSuggestionChoice | null>(null);
  const [undoSnapshot, setUndoSnapshot] = useState<SuggestionUndoSnapshot | null>(null);
  const pendingDialogCloseRef = useRef<PendingSuggestionDialogClose | null>(null);
  const mountedRef = useRef(true);
  const draftKeyRef = useRef(draftKey);
  draftKeyRef.current = draftKey;
  const isComposingRef = useRef(isComposing);
  isComposingRef.current = isComposing;
  useLayoutEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      pendingDialogCloseRef.current = null;
    };
  }, []);
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const visiblePendingChoice =
    !isComposing && pendingChoice !== null && pendingChoice.draftKey === draftKey
      ? pendingChoice
      : null;

  if (undoSnapshot && draft.pmIssue !== undoSnapshot.appliedIssue) {
    setUndoSnapshot(null);
  }
  const canUndo =
    !isComposing &&
    undoSnapshot !== null &&
    undoSnapshot.draftKey === draftKey &&
    draft.text === undoSnapshot.appliedText &&
    sameAttachmentIds(draft.attachments, undoSnapshot.appliedAttachmentIds);

  const applyDraftNow = (
    prompt: string,
    mode: "fill" | "append" | "replace",
    expectedDraftKey: string,
  ) => {
    if (isComposing || expectedDraftKey !== draftKey || !draftActionAllowed(epoch)) return;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    const nextText = applySuggestionDraftText(liveDraft.text, prompt, mode);
    store.setText(draftKey, nextText);
    const restoreAfterApply = onAfterApply?.(mode);
    if (mode === "append" || mode === "replace") {
      setUndoSnapshot({
        draftKey,
        previousText: liveDraft.text,
        appliedText: nextText,
        appliedAttachmentIds: attachmentIdsOf(liveDraft),
        appliedIssue: getDraft(useComposerStore.getState(), draftKey).pmIssue,
        restore: typeof restoreAfterApply === "function" ? restoreAfterApply : undefined,
      });
    } else {
      setUndoSnapshot(null);
    }
    store.focus();
  };

  const handleSelect = (item: SuggestionItem, triggerEl: HTMLButtonElement | null) => {
    if (isComposing || !draftActionAllowed(epoch)) return;
    if (item.onAction) {
      item.onAction(triggerEl);
      return;
    }
    const prompt = item.draft ?? item.text;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (hasExistingDraftContent(liveDraft)) {
      pendingDialogCloseRef.current = null;
      setPendingChoice({
        draftKey,
        prompt,
        hasText: liveDraft.text.length > 0,
        existingText: liveDraft.text,
        attachmentCount: liveDraft.attachments.length,
        triggerEl,
      });
      return;
    }
    applyDraftNow(prompt, "fill", draftKey);
  };

  const handleConfirmPending = (mode: "append" | "replace") => {
    const choice = visiblePendingChoice;
    pendingDialogCloseRef.current = {
      kind: "confirm",
      draftKey: choice?.draftKey ?? draftKey,
    };
    setPendingChoice(null);
    if (!choice || choice.draftKey !== draftKey || isComposing) return;
    applyDraftNow(choice.prompt, mode, choice.draftKey);
  };

  const handleCancelPending = () => {
    if (pendingDialogCloseRef.current !== null) return;
    const choice = visiblePendingChoice;
    pendingDialogCloseRef.current = {
      kind: "cancel",
      draftKey: choice?.draftKey ?? draftKey,
      triggerEl: choice?.triggerEl ?? null,
    };
    setPendingChoice(null);
  };

  const handleUndo = () => {
    if (!undoSnapshot || isComposing || !draftActionAllowed(epoch)) return;
    const store = useComposerStore.getState();
    const liveDraft = getDraft(store, draftKey);
    if (
      undoSnapshot.draftKey !== draftKey ||
      liveDraft.pmIssue !== undoSnapshot.appliedIssue ||
      liveDraft.text !== undoSnapshot.appliedText ||
      !sameAttachmentIds(liveDraft.attachments, undoSnapshot.appliedAttachmentIds)
    ) {
      setUndoSnapshot(null);
      return;
    }
    store.setText(draftKey, undoSnapshot.previousText);
    undoSnapshot.restore?.();
    store.focus();
    setUndoSnapshot(null);
  };

  return (
    <>
      {canUndo && (
        <div
          role="status"
          data-testid="starter-undo-banner"
          className="mt-[var(--s4u)] flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s4u)] py-[var(--s3u)] text-left text-xs text-[var(--fg2)]"
        >
          <span>{copy.undoAppliedNotice}</span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            data-testid="starter-undo-replace"
            className="h-11 min-h-11"
            onClick={handleUndo}
          >
            <RotateCcw className="size-3.5" />
            {copy.undoReplace}
          </Button>
        </div>
      )}
      <div className="request-grid" data-testid="starter-grid">
        {items.map((item) => (
          <RequestExample
            key={item.testId ?? item.text}
            icon={item.icon}
            kind={item.kind}
            summary={item.summary}
            data-testid={item.testId}
            onClick={(event) => handleSelect(item, event.currentTarget)}
          >
            {item.text}
          </RequestExample>
        ))}
      </div>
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
          if (draftKeyRef.current !== pending.draftKey) return;
          if (isComposingRef.current || hasOpenModalDialog() || !draftActionAllowed(epoch)) return;
          if (pending.kind === "confirm") {
            useComposerStore.getState().focus();
            return;
          }
          if (isSafelyFocusable(pending.triggerEl)) {
            pending.triggerEl.focus();
          }
        }}
        onAppend={() => handleConfirmPending("append")}
        onReplace={() => handleConfirmPending("replace")}
        onKeep={handleCancelPending}
      />
    </>
  );
}

function ProjectResumePickerDialog({
  open,
  projects,
  onOpenChange,
  onAddProject,
  onSelectProject,
  triggerRef,
}: {
  readonly open: boolean;
  readonly projects: readonly Project[];
  readonly onOpenChange: (open: boolean) => void;
  readonly onAddProject: () => void;
  readonly onSelectProject: (projectId: string) => void;
  readonly triggerRef: React.RefObject<HTMLButtonElement | null>;
}) {
  const { t } = useI18n();
  const [query, setQuery] = useState("");
  const skipReturnFocusRef = useRef(false);
  const activeProjects = useMemo(() => projects.filter((p) => !p.archivedAt), [projects]);
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return activeProjects;
    return activeProjects.filter(
      (p) => p.name.toLowerCase().includes(q) || p.path.toLowerCase().includes(q),
    );
  }, [activeProjects, query]);

  const handleOpenChange = (nextOpen: boolean) => {
    if (nextOpen) {
      skipReturnFocusRef.current = false;
    } else {
      setQuery("");
    }
    onOpenChange(nextOpen);
  };

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent
        data-testid="home-project-picker-dialog"
        className="sm:max-w-lg"
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          if (skipReturnFocusRef.current) {
            skipReturnFocusRef.current = false;
            return;
          }
          const trigger = triggerRef.current;
          if (isSafelyFocusable(trigger)) {
            trigger.focus();
          }
        }}
      >
        <DialogHeader>
          <DialogTitle>{t("home.projectPickerTitle")}</DialogTitle>
          <DialogDescription>{t("home.projectPickerSubtitle")}</DialogDescription>
        </DialogHeader>
        {activeProjects.length > 0 ? (
          <>
            <div className="relative">
              <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-[var(--fg3)]" />
              <Input
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder={t("home.projectPickerSearchPlaceholder")}
                aria-label={t("home.projectPickerSearchPlaceholder")}
                data-testid="home-project-picker-search"
                className="min-h-11 pl-[calc(var(--s7u)+var(--s1u))]"
              />
            </div>
            <div className="flex items-center justify-between text-xs text-[var(--fg3)]">
              <span data-testid="home-project-picker-count">
                {t("home.projectPickerCount", { count: filtered.length })}
              </span>
            </div>
            <div
              data-testid="home-project-picker-list"
              className="flex max-h-72 flex-col gap-1 overflow-y-auto pr-1 scroll-thin"
            >
              {filtered.length > 0 ? (
                filtered.map((project) => (
                  <button
                    key={project.id}
                    type="button"
                    data-testid={`home-project-picker-item-${project.id}`}
                    data-touch-target="true"
                    onClick={() => {
                      handleOpenChange(false);
                      onSelectProject(project.id);
                    }}
                    className="flex min-h-11 w-full shrink-0 items-center gap-3 rounded-[var(--r-lg)] border border-transparent px-3 py-2 text-left transition-colors hover:border-[var(--line)] hover:bg-[var(--s2)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-[var(--ring)]"
                  >
                    <ProjectTile project={project} />
                    <span className="flex min-w-0 flex-1 flex-col">
                      <span className="truncate text-sm font-medium text-[var(--fg)]">
                        {project.name}
                      </span>
                      <span className="truncate font-mono text-3xs text-[var(--fg3)]">
                        {project.path}
                      </span>
                    </span>
                    <ArrowRight className="size-4 shrink-0 text-[var(--fg3)]" />
                  </button>
                ))
              ) : (
                <p
                  data-testid="home-project-picker-no-match"
                  className="py-6 text-center text-xs text-[var(--fg3)]"
                >
                  {t("home.projectPickerNoMatch")}
                </p>
              )}
            </div>
          </>
        ) : (
          <div
            data-testid="home-project-picker-empty"
            className="flex flex-col items-center gap-3 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s2)] px-4 py-6 text-center"
          >
            <p className="text-xs text-[var(--fg3)]">{t("home.projectPickerEmpty")}</p>
            <Button
              type="button"
              variant="secondary"
              className="min-h-11"
              onClick={() => {
                skipReturnFocusRef.current = true;
                handleOpenChange(false);
                onAddProject();
              }}
            >
              <FolderPlus className="size-4" />
              {t("home.addProject")}
            </Button>
          </div>
        )}
        <DialogFooter>
          {activeProjects.length > 0 && (
            <Button
              type="button"
              variant="outline"
              className="min-h-11"
              onClick={() => {
                skipReturnFocusRef.current = true;
                handleOpenChange(false);
                onAddProject();
              }}
            >
              <FolderPlus className="size-4" />
              {t("home.addProject")}
            </Button>
          )}
          <Button
            type="button"
            variant="ghost"
            className="min-h-11"
            onClick={() => handleOpenChange(false)}
          >
            {t("home.projectPickerClose")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function OrchestratorEmpty({
  draftKey,
  isComposing,
  homeController,
}: {
  draftKey: string;
  isComposing: boolean;
  homeController: HomeProjectRequestController;
}) {
  const setAddProject = useUiStore((s) => s.setAddProjectOpen);
  const router = useRouter({ warn: false });
  const { lang, t } = useI18n();
  const { data: snapshot } = useSnapshot();
  const [pickerOpen, setPickerOpen] = useState(false);
  const pickerTriggerRef = useRef<HTMLButtonElement | null>(null);
  const isLoading = snapshot === undefined;
  const projects = snapshot?.projects ?? [];
  const sessions = snapshot?.sessions ?? [];
  const { data: pendingToolApprovals = [] } = useQuery({
    queryKey: pendingToolApprovalsKey(),
    queryFn: fetchPendingToolApprovals,
    enabled: !isMockMode,
    retry: false,
    refetchOnWindowFocus: true,
  });
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const draftProtected = shouldDeferSuggestionsForDraft(draft.text, draft.attachments.length);
  const pendingApprovals = useMemo(() => {
    const sessionProjectById = new Map(sessions.map((s) => [s.id, s.projectId]));
    return prioritizeActionableItems([
      ...(snapshot?.inbox ?? []),
      ...pendingToolApprovals.map((rec) =>
        sessionToolApprovalToInboxItem(rec, sessionProjectById.get(rec.sessionId) ?? null),
      ),
    ]).filter(
      (item) =>
        item.status === "open" && (item.kind === "approval" || item.kind === "spec_approval"),
    );
  }, [pendingToolApprovals, sessions, snapshot?.inbox]);
  const projectById = useMemo(() => new Map(projects.map((p) => [p.id, p])), [projects]);
  const selectedProject = useMemo(
    () =>
      homeController.selectedProjectId
        ? (projects.find((p) => p.id === homeController.selectedProjectId && !p.archivedAt) ?? null)
        : null,
    [homeController.selectedProjectId, projects],
  );

  const suggestions: readonly SuggestionItem[] = [
    {
      kind: "writing",
      icon: FilePenLine,
      text: t("home.starterWriting"),
      draft: t("home.starterWritingDraft"),
      testId: "home-starter-writing",
    },
    {
      kind: "todo",
      icon: ListChecks,
      text: t("home.starterTodo"),
      draft: t("home.starterTodoDraft"),
      testId: "home-starter-todo",
    },
    {
      kind: "project",
      icon: Folder,
      text: t("home.starterResumeProject"),
      testId: "home-starter-resume-project",
      onAction: (triggerEl) => {
        pickerTriggerRef.current = triggerEl;
        setPickerOpen(true);
      },
    },
  ];

  const handleSelectProject = (projectId: string) => {
    if (router) {
      void router.navigate({ to: "/projects/$projectId", params: { projectId } });
    }
  };

  return (
    <div className="my-auto w-full shrink-0 px-4 py-2 sm:p-6">
      <div
        className="request-guide home-request-guide"
        data-testid="home-d-guide"
        style={homePalette as CSSProperties}
      >
        <RequestHeading title={t("home.heading")} subtitle={t("home.subtitle")} />
        {isLoading ? (
          <div
            role="status"
            aria-busy="true"
            data-testid="home-starters-loading"
            className="request-grid"
          >
            <div className="min-h-[112px] animate-pulse rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s1)]" />
            <div className="min-h-[112px] animate-pulse rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s1)]" />
            <div className="min-h-[112px] animate-pulse rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s1)]" />
          </div>
        ) : (
          <>
            {pendingApprovals.length > 0 && (
              <section
                data-testid="home-pending-approvals"
                aria-label="확인이 필요한 요청"
                className="mb-4 rounded-[var(--r-xl)] border border-[var(--needs,var(--border))]/40 bg-[var(--s1,var(--card))] p-[var(--s4u)]"
              >
                <div className="mb-[var(--s2u)] flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2 text-xs font-semibold text-[var(--fg,var(--foreground))]">
                    <ShieldAlert className="size-4 shrink-0 text-[var(--needs,var(--status-waiting))]" />
                    <span>확인이 필요한 요청 · {pendingApprovals.length}</span>
                  </div>
                  <Link
                    to="/inbox"
                    data-testid="home-pending-approvals-all-link"
                    className="inline-flex min-h-11 items-center gap-1 rounded-[var(--r-md)] px-2 text-xs font-medium text-[var(--fg2,var(--muted-foreground))] underline-offset-4 hover:text-[var(--fg,var(--foreground))] hover:underline focus-visible:outline-2 focus-visible:outline-[var(--ring)]"
                  >
                    <span>전체 확인 목록</span>
                    <ArrowRight className="size-3.5" />
                  </Link>
                </div>
                <div className="flex flex-col gap-[var(--s2u)]">
                  {pendingApprovals.slice(0, 5).map((item) => {
                    const target = resolveSafeApprovalTarget(item, sessions);
                    const targetProject =
                      target.kind === "detail" && target.projectId
                        ? projectById.get(target.projectId)
                        : item.projectId
                          ? projectById.get(item.projectId)
                          : undefined;
                    return (
                      <Link
                        key={item.id}
                        to="/inbox"
                        search={target.kind === "detail" ? { item: item.id } : undefined}
                        data-testid={`home-pending-approval-row-${item.id}`}
                        className="flex min-h-11 flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--bg,var(--background))] px-3 py-2 text-left text-xs text-[var(--fg,var(--foreground))] transition-colors hover:bg-[var(--s2,var(--accent))] focus-visible:outline-2 focus-visible:outline-[var(--ring)]"
                      >
                        <span className="min-w-0 flex-1 truncate font-medium">{item.title}</span>
                        <span className="shrink-0 font-mono text-3xs text-[var(--fg3,var(--muted-foreground))]">
                          {target.kind === "detail"
                            ? `${targetProject?.name ?? target.projectId ?? "전역"} · ${target.requestId}`
                            : "목록에서 확인"}
                        </span>
                      </Link>
                    );
                  })}
                </div>
              </section>
            )}
            {draftProtected && (
              <p
                data-testid="home-draft-protected-notice"
                className="mb-3 text-2xs text-[var(--fg3,var(--muted-foreground))]"
              >
                작성 중인 초안이 보호되고 있습니다. 새 제안은 확인 없이 초안을 덮어쓰지 않습니다.
              </p>
            )}
            {selectedProject && (
              <ProjectMaterialsPanel
                project={selectedProject}
                draftKey={draftKey}
                lang={lang}
                isComposing={isComposing}
                selectedMaterial={homeController.selectedMaterial}
                onSelectMaterial={homeController.setSelectedMaterial}
                testIdPrefix="home-materials"
              />
            )}
            <SuggestionGrid draftKey={draftKey} items={suggestions} isComposing={isComposing} />
            <p className="request-hint" data-testid="home-edit-before-send-hint">
              {t("home.hint")}
            </p>
          </>
        )}
        <span data-testid="orchestrator-readonly-badge" className="sr-only">
          {t("home.readonlyBadge")}
        </span>
      </div>
      <ProjectResumePickerDialog
        open={pickerOpen}
        projects={projects}
        onOpenChange={setPickerOpen}
        onAddProject={() => setAddProject(true)}
        onSelectProject={handleSelectProject}
        triggerRef={pickerTriggerRef}
      />
    </div>
  );
}

export function HomePage() {
  const { lang } = useI18n();
  const session = useRoleSession("orchestrator", null);
  const activeDraftKey = session ? session.id : roleDraftKey("orchestrator", null);
  const homeController = useHomeProjectRequestController(activeDraftKey);
  const pinnedBanner =
    homeController.selectedMaterial || homeController.materialBlocked ? (
      <MaterialDraftBanner
        lang={lang}
        material={homeController.selectedMaterial}
        blocked={homeController.materialBlocked}
        busy={homeController.isBusy}
        refreshing={homeController.refreshingMaterial}
        onUnlink={homeController.unlinkMaterial}
        onRefresh={() => void homeController.refreshMaterial()}
        testIdPrefix="home-material"
      />
    ) : undefined;
  return (
    <RoleChat
      kind="orchestrator"
      projectId={null}
      hideDesktopHeader
      homeController={homeController}
      pinnedBanner={pinnedBanner}
      empty={(draftKey, isComposing) => (
        <OrchestratorEmpty
          draftKey={draftKey}
          isComposing={isComposing}
          homeController={homeController}
        />
      )}
    />
  );
}
