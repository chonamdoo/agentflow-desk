import { isFactoryMode } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import {
  AlertTriangle,
  CalendarClock,
  CircleDot,
  FileText,
  FolderX,
  GitPullRequest,
  ListChecks,
  MessageSquarePlus,
  PanelRightClose,
  PanelRightOpen,
  RotateCcw,
  WifiOff,
  X,
} from "lucide-react";
import {
  type CSSProperties,
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { toast } from "sonner";
import { AfCardList } from "@/components/af/af-card-list";
import { AfCancelHoldDialog, AfHoldBanner, useAfProjectHold } from "@/components/af/af-hold-banner";
import { AfKitInstallButton } from "@/components/af/af-kit-install-button";
import { AfRunPanel } from "@/components/af/af-run-panel";
import {
  classifyAfScopeStatus,
  resolveAfScopeHeader,
  useAfScopeDiagnostics,
} from "@/components/af/af-scope-badge";
import {
  getProjectWorkNavState,
  isImeComposingEvent,
  resolveRestoreFocusTarget,
  type TaskDetailControl,
  type TaskDetailTrigger,
  useAfTaskNavStore,
} from "@/components/af/af-task-navigation";
import { AutomationsPanel } from "@/components/automations/automations-panel";
import { EmptyState, SectionLabel } from "@/components/common/bits";
import { QueryErrorAlert } from "@/components/common/query-error-alert";
import { FactoryPanel } from "@/components/factory/factory-panel";
import { ProjectGithub } from "@/components/github/project-github";
import { usePmWorkspace, useRoleSession } from "@/components/orchestration/role-chat";
import { ArchivedSessionsList, SessionsList } from "@/components/project/lists";
import { NowNext } from "@/components/project/now-next";
import { ProjectExecution } from "@/components/project/project-execution";
import { ProjectHeader, ProjectShellFallbackHeader } from "@/components/project/project-header";
import {
  collectProjectDecisions,
  ProjectAssetsSection,
  ProjectDecideSection,
  ProjectMoreDialog,
  ProjectMoreSection,
  ProjectPmRow,
  ProjectSectionLabel,
  ProjectWorkSummaryRows,
} from "@/components/project/project-nara-sections";
import { ProjectSettings } from "@/components/project/project-settings";
import { SelfImprovementSection } from "@/components/project/self-improvement";
import { useHostControlLocks } from "@/components/shell/host-mode-banner";
import { Button } from "@/components/ui/button";
import { RowSkeleton } from "@/components/ui/design-system";
import { ProjectSpendCard } from "@/components/usage/project-spend-card";
import { useClient } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useProjectStatus } from "@/lib/orchestration";
import { isGeneralProject } from "@/lib/project-mode";
import {
  getGithubActiveSubTab,
  getGithubTabState,
  getProjectWorkSection,
  type ProjectNavigationTab,
  setGithubTabState,
  setProjectWorkSection,
} from "@/lib/project-navigation-state";
import { snapshotKey, useSnapshot } from "@/lib/queries";
import { activeSessions, type SessionView, sessionCounts } from "@/lib/session-filter";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useConnectionStore } from "@/stores/connection";
import { PmPage } from "./pm";

export type ProjectTab = "chat" | "work" | "overview" | "github" | "settings";

type PrimaryProjectTab = "chat" | "work";

const PRIMARY_TAB_LABEL_KEYS: Record<PrimaryProjectTab, MessageKey> = {
  chat: "project.tab.chat",
  work: "project.tab.work",
};

type ProjectSearch = { tab?: ProjectTab; archived?: boolean };

function normalizePrimaryTab(tab: ProjectTab): PrimaryProjectTab {
  if (tab === "chat") return "chat";
  return "work";
}

function GeneralGithubRedirect({
  projectId,
  message,
  onRedirect,
}: {
  projectId: string;
  message: string;
  onRedirect: () => void;
}) {
  const redirectedRef = useRef<string | null>(null);
  const onRedirectRef = useRef(onRedirect);
  onRedirectRef.current = onRedirect;
  const handleRef = useCallback(
    (node: HTMLSpanElement | null) => {
      if (!node || redirectedRef.current === projectId) return;
      let cancelled = false;
      queueMicrotask(() => {
        if (cancelled || redirectedRef.current === projectId) return;
        redirectedRef.current = projectId;
        toast.info(message, { id: `general-github-${projectId}` });
        onRedirectRef.current();
      });
      return () => {
        cancelled = true;
      };
    },
    [message, projectId],
  );
  return <span ref={handleRef} hidden />;
}

const NARROW_VIEWPORT_QUERY = "(max-width: 767px)";

function subscribeNarrowViewport(onStoreChange: () => void): () => void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return () => {};
  }
  const mql = window.matchMedia(NARROW_VIEWPORT_QUERY);
  mql.addEventListener("change", onStoreChange);
  return () => mql.removeEventListener("change", onStoreChange);
}

function getNarrowViewportSnapshot(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return false;
  }
  return window.matchMedia(NARROW_VIEWPORT_QUERY).matches;
}

export function ProjectPage({
  projectId,
  tab,
  sessionView = "active",
  focusPm = false,
}: {
  projectId: string;
  tab: ProjectTab;
  sessionView?: SessionView;
  focusPm?: boolean;
}) {
  const { starterProject } = usePmWorkspace(focusPm ? projectId : undefined);
  const pmSession = useRoleSession("pm", projectId);
  const { data, isError, error, isFetching, errorUpdateCount, refetch } = useSnapshot();
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const { t, lang } = useI18n();
  const { phone } = useViewport();
  const isKo = lang === "ko";
  const normPath = (p?: string | null) => (p || "").replace(/\\/g, "/").replace(/\/+$/, "");
  const project =
    data?.projects.find((p) => p.id === projectId) ??
    data?.projects.find((p) => {
      const afProj = data.af?.projects?.find((af) => af.id === projectId);
      return Boolean(afProj && normPath(p.path) === normPath(afProj.path));
    });
  const generalProject = isGeneralProject(project, data?.capabilities);
  const { work } = useProjectStatus(projectId, Boolean(data) && !generalProject);
  const { disconnected, mutationsLocked } = useHostControlLocks();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  const readOnly = mutationsLocked && !disconnected;
  const sessionsRef = useRef<HTMLElement>(null);
  const workPaneRef = useRef<HTMLDivElement>(null);
  const workScrollRef = useRef<HTMLDivElement>(null);
  const drawerRef = useRef<HTMLElement>(null);
  const drawerCloseBtnRef = useRef<HTMLButtonElement>(null);
  const originTriggerRef = useRef<{
    projectId: string;
    cardKey: string | null;
    runId: string | null;
    control: TaskDetailControl;
    element: HTMLElement | null;
  } | null>(null);
  const pendingRestoreRef = useRef<{
    projectId: string;
    origin: {
      projectId: string;
      cardKey: string | null;
      runId: string | null;
      control: TaskDetailControl;
      element: HTMLElement | null;
    } | null;
    scrollTop: number;
  } | null>(null);
  const activeCloseRestoreRef = useRef<{
    seq: number;
    scrollEl: HTMLDivElement | null;
    prevOverflowAnchor: string;
    raf1: number | null;
    raf2: number | null;
  } | null>(null);
  const restoreSeqRef = useRef(0);
  const savedScrollTopRef = useRef(0);
  const drawerOpenScrollTopRef = useRef<number | null>(null);
  const retrySeqRef = useRef(0);
  const activeScopeRef = useRef<{ projectId: string; runId: string | null }>({
    projectId: "",
    runId: null,
  });
  const setWorkScrollTop = useAfTaskNavStore((s) => s.setScrollTop);
  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [moreOpen, setMoreOpen] = useState(false);
  const [cancelHoldOpen, setCancelHoldOpen] = useState(false);
  const [detailRetrying, setDetailRetrying] = useState(false);
  const [detailRetryError, setDetailRetryError] = useState<string | null>(null);
  const showArchived = sessionView === "archived";
  const [trackedScope, setTrackedScope] = useState({ projectId, tab });
  const [workSection, setWorkSection] = useState<ProjectNavigationTab>(() => {
    if (showArchived) return "tasks";
    if (tab === "github") return getGithubActiveSubTab(projectId);
    return getProjectWorkSection(projectId);
  });
  const isSettingsView = tab === "settings";
  const primaryTab = normalizePrimaryTab(tab);

  const afProject = data?.af?.projects?.find(
    (p) =>
      p.id === projectId || Boolean(project?.path && normPath(p.path) === normPath(project.path)),
  );
  const effectiveAfProjId = afProject?.id ?? projectId;
  const diagnostics = useAfScopeDiagnostics(data?.af, afProject, disconnected);
  const projectHoldState = useAfProjectHold(effectiveAfProjId);

  if (trackedScope.projectId !== projectId || trackedScope.tab !== tab) {
    setTrackedScope({ projectId, tab });
    setSelectedRunId(null);
    setDrawerOpen(false);
    setMoreOpen(false);
    setCancelHoldOpen(false);
    setDetailRetrying(false);
    setDetailRetryError(null);
    originTriggerRef.current = null;
    drawerOpenScrollTopRef.current = null;
    pendingRestoreRef.current = null;
    retrySeqRef.current += 1;
    const nextSection = showArchived
      ? "tasks"
      : tab === "github"
        ? getGithubActiveSubTab(projectId)
        : getProjectWorkSection(projectId);
    setWorkSection(nextSection);
  }

  const isGithubProject = project?.kind === "github";
  const redirectFromGithub = generalProject && tab === "github";
  const effectivePrimaryTab: PrimaryProjectTab =
    generalProject && !showArchived ? "chat" : primaryTab;
  const effectiveWorkSection: ProjectNavigationTab =
    showArchived || !isGithubProject ? "tasks" : workSection;
  const issuesState = getGithubTabState(projectId, "issues").stateFilter;
  const prsState = getGithubTabState(projectId, "prs").stateFilter;
  const githubCountsEnabled = Boolean(
    isGithubProject &&
      !generalProject &&
      effectivePrimaryTab === "work" &&
      !isSettingsView &&
      project,
  );
  const issuesCountQuery = useQuery({
    queryKey: ["github", "issues", projectId, issuesState],
    queryFn: () => client.github.issues(projectId, issuesState),
    enabled: githubCountsEnabled,
  });
  const prsCountQuery = useQuery({
    queryKey: ["github", "prs", projectId, prsState],
    queryFn: () => client.github.prs(projectId, prsState),
    enabled: githubCountsEnabled,
  });
  const openIssuesCountQuery = useQuery({
    queryKey: ["github", "issues", projectId, "open"],
    queryFn: () => client.github.issues(projectId, "open"),
    enabled: githubCountsEnabled,
  });
  const openPrsCountQuery = useQuery({
    queryKey: ["github", "prs", projectId, "open"],
    queryFn: () => client.github.prs(projectId, "open"),
    enabled: githubCountsEnabled,
  });
  const syncedIssuesCount = (issuesCountQuery.data?.issues ?? []).filter(
    (item) => item.projectId === projectId,
  ).length;
  const syncedPrsCount = (prsCountQuery.data?.prs ?? []).filter(
    (item) => item.projectId === projectId,
  ).length;
  const openIssuesCount = (openIssuesCountQuery.data?.issues ?? []).filter(
    (item) => item.projectId === projectId,
  ).length;
  const openPrsCount = (openPrsCountQuery.data?.prs ?? []).filter(
    (item) => item.projectId === projectId,
  ).length;

  activeScopeRef.current = { projectId: effectiveAfProjId, runId: selectedRunId };

  const cancelCloseRestore = useCallback(() => {
    restoreSeqRef.current += 1;
    const active = activeCloseRestoreRef.current;
    if (!active) return;
    activeCloseRestoreRef.current = null;
    if (active.raf1 !== null) cancelAnimationFrame(active.raf1);
    if (active.raf2 !== null) cancelAnimationFrame(active.raf2);
    if (active.scrollEl) {
      active.scrollEl.style.overflowAnchor = active.prevOverflowAnchor;
    }
  }, []);

  const closeDrawer = useCallback(
    (_source: "top" | "x" | "esc" | "filter" | "switch", restoreFocus = true) => {
      const origin = originTriggerRef.current;
      const savedTop = drawerOpenScrollTopRef.current ?? savedScrollTopRef.current;
      const scopeProjectId = activeScopeRef.current.projectId;
      originTriggerRef.current = null;
      drawerOpenScrollTopRef.current = null;
      retrySeqRef.current += 1;
      setSelectedRunId(null);
      setDrawerOpen(false);
      setDetailRetrying(false);
      setDetailRetryError(null);
      if (restoreFocus) {
        savedScrollTopRef.current = savedTop;
        if (scopeProjectId) {
          setWorkScrollTop(scopeProjectId, savedTop);
        }
        pendingRestoreRef.current = {
          projectId: scopeProjectId,
          origin,
          scrollTop: savedTop,
        };
      } else {
        pendingRestoreRef.current = null;
      }
    },
    [setWorkScrollTop],
  );

  const handleRetryDetail = useCallback(async () => {
    const targetProjectId = activeScopeRef.current.projectId;
    const targetRunId = activeScopeRef.current.runId;
    if (!targetRunId) return;
    const seq = retrySeqRef.current + 1;
    retrySeqRef.current = seq;
    setDetailRetrying(true);
    setDetailRetryError(null);
    try {
      await queryClient.refetchQueries({ queryKey: snapshotKey }, { throwOnError: true });
    } catch (err) {
      if (
        retrySeqRef.current !== seq ||
        activeScopeRef.current.projectId !== targetProjectId ||
        activeScopeRef.current.runId !== targetRunId
      ) {
        return;
      }
      setDetailRetryError(err instanceof Error ? err.message : String(err));
    } finally {
      if (
        retrySeqRef.current === seq &&
        activeScopeRef.current.projectId === targetProjectId &&
        activeScopeRef.current.runId === targetRunId
      ) {
        setDetailRetrying(false);
      }
    }
  }, [queryClient]);

  const workScrollRefCallback = useCallback(
    (node: HTMLDivElement | null) => {
      workScrollRef.current = node;
      if (!node || showArchived || effectiveWorkSection !== "tasks") return;
      const targetTop = getProjectWorkNavState(effectiveAfProjId).scrollTop;
      node.scrollTop = targetTop;
      savedScrollTopRef.current = targetTop;
      const rafId = requestAnimationFrame(() => {
        if (workScrollRef.current === node) {
          node.scrollTop = targetTop;
        }
      });
      return () => {
        cancelAnimationFrame(rafId);
        cancelCloseRestore();
        if (workScrollRef.current === node) {
          workScrollRef.current = null;
        }
      };
    },
    [cancelCloseRestore, effectiveAfProjId, effectiveWorkSection, showArchived],
  );

  const go = useCallback(
    (search: ProjectSearch) =>
      void navigate({ to: "/projects/$projectId", params: { projectId }, search, replace: true }),
    [navigate, projectId],
  );

  const redirectGeneralGithub = useCallback(
    () =>
      void navigate({
        to: "/projects/$projectId",
        params: { projectId },
        search: (prev: Record<string, unknown>) => {
          const { tab: _tab, ...rest } = prev;
          return rest as ProjectSearch;
        },
        replace: true,
      }),
    [navigate, projectId],
  );

  const handleWorkSectionChange = useCallback(
    (nextSection: ProjectNavigationTab) => {
      cancelCloseRestore();
      if (workScrollRef.current) {
        const currentTop = workScrollRef.current.scrollTop;
        if (effectiveWorkSection === "tasks") {
          const taskTop =
            drawerOpen && drawerOpenScrollTopRef.current !== null
              ? drawerOpenScrollTopRef.current
              : currentTop;
          savedScrollTopRef.current = taskTop;
          setWorkScrollTop(effectiveAfProjId, taskTop);
        } else {
          setGithubTabState(projectId, effectiveWorkSection, { scrollTop: currentTop });
        }
      }
      if (nextSection !== "tasks" && drawerOpen) {
        closeDrawer("switch", false);
      }
      setProjectWorkSection(projectId, nextSection);
      setWorkSection(nextSection);
      if (showArchived && nextSection !== "tasks") {
        go({ tab: tab === "github" ? "github" : "work" });
      }
      if (nextSection === "tasks") {
        const savedTaskTop = getProjectWorkNavState(effectiveAfProjId).scrollTop;
        savedScrollTopRef.current = savedTaskTop;
        requestAnimationFrame(() => {
          if (workScrollRef.current) {
            workScrollRef.current.scrollTop = savedTaskTop;
          }
        });
      }
    },
    [
      cancelCloseRestore,
      closeDrawer,
      drawerOpen,
      effectiveAfProjId,
      effectiveWorkSection,
      go,
      projectId,
      setWorkScrollTop,
      showArchived,
      tab,
    ],
  );

  const isNarrowViewport = useSyncExternalStore(
    subscribeNarrowViewport,
    getNarrowViewportSnapshot,
    () => false,
  );

  const drawerRefCallback = useCallback(
    (node: HTMLElement | null) => {
      drawerRef.current = node;
      if (!node) return;
      const inertTargetOnMount = workPaneRef.current ?? workScrollRef.current;
      if (isNarrowViewport && inertTargetOnMount) {
        inertTargetOnMount.setAttribute("inert", "");
        inertTargetOnMount.setAttribute("aria-hidden", "true");
      }
      const initialFocus = drawerCloseBtnRef.current ?? node;
      initialFocus.focus({ preventScroll: true });

      const handleKeyDown = (event: KeyboardEvent) => {
        if (event.key === "Tab" && isNarrowViewport) {
          const focusables = Array.from(
            node.querySelectorAll<HTMLElement>(
              'button:not([disabled]), a[href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), summary, [tabindex]:not([tabindex="-1"])',
            ),
          ).filter((el) => el.offsetParent !== null || el === document.activeElement);
          if (focusables.length === 0) {
            event.preventDefault();
            node.focus({ preventScroll: true });
            return;
          }
          const first = focusables[0];
          const last = focusables[focusables.length - 1];
          const active = document.activeElement as HTMLElement | null;
          if (!active || !node.contains(active)) {
            event.preventDefault();
            (event.shiftKey ? last : first)?.focus({ preventScroll: true });
            return;
          }
          if (event.shiftKey && active === first) {
            event.preventDefault();
            last?.focus({ preventScroll: true });
            return;
          }
          if (!event.shiftKey && active === last) {
            event.preventDefault();
            first?.focus({ preventScroll: true });
            return;
          }
          return;
        }
        if (
          event.key !== "Escape" ||
          isImeComposingEvent(event) ||
          event.altKey ||
          event.ctrlKey ||
          event.metaKey
        ) {
          return;
        }
        const openDialogs = document.querySelectorAll(
          '[role="dialog"][data-state="open"], dialog[open]',
        );
        for (const dialog of openDialogs) {
          if (dialog !== node) return;
        }
        event.preventDefault();
        closeDrawer("esc", true);
      };
      document.addEventListener("keydown", handleKeyDown);
      return () => {
        document.removeEventListener("keydown", handleKeyDown);
        if (inertTargetOnMount) {
          inertTargetOnMount.removeAttribute("inert");
          inertTargetOnMount.removeAttribute("aria-hidden");
        }
        if (drawerRef.current === node) {
          drawerRef.current = null;
        }
        const pending = pendingRestoreRef.current;
        if (!pending) return;
        pendingRestoreRef.current = null;
        cancelCloseRestore();
        const seq = restoreSeqRef.current;
        const scrollEl = workScrollRef.current;
        const prevOverflowAnchor = scrollEl ? scrollEl.style.overflowAnchor : "";
        if (scrollEl) {
          scrollEl.style.overflowAnchor = "none";
        }
        const restoreState: {
          seq: number;
          scrollEl: HTMLDivElement | null;
          prevOverflowAnchor: string;
          raf1: number | null;
          raf2: number | null;
        } = {
          seq,
          scrollEl,
          prevOverflowAnchor,
          raf1: null,
          raf2: null,
        };
        activeCloseRestoreRef.current = restoreState;

        const applyRestore = () => {
          const currentScrollEl = workScrollRef.current;
          if (
            !currentScrollEl ||
            drawerRef.current ||
            restoreSeqRef.current !== seq ||
            (pending.projectId && activeScopeRef.current.projectId !== pending.projectId)
          ) {
            return false;
          }
          currentScrollEl.scrollTop = pending.scrollTop;
          const target = resolveRestoreFocusTarget(currentScrollEl, pending.origin);
          if (target && document.activeElement !== target) {
            target.focus({ preventScroll: true });
          }
          currentScrollEl.scrollTop = pending.scrollTop;
          savedScrollTopRef.current = pending.scrollTop;
          return true;
        };

        applyRestore();

        queueMicrotask(() => {
          applyRestore();
        });

        restoreState.raf1 = requestAnimationFrame(() => {
          restoreState.raf1 = null;
          if (!applyRestore()) {
            if (activeCloseRestoreRef.current === restoreState) {
              cancelCloseRestore();
            }
            return;
          }
          restoreState.raf2 = requestAnimationFrame(() => {
            restoreState.raf2 = null;
            applyRestore();
            if (activeCloseRestoreRef.current === restoreState) {
              activeCloseRestoreRef.current = null;
              if (restoreState.scrollEl) {
                restoreState.scrollEl.style.overflowAnchor = restoreState.prevOverflowAnchor;
              }
            }
          });
        });
      };
    },
    [cancelCloseRestore, closeDrawer, isNarrowViewport],
  );

  useEffect(() => {
    if (showArchived) sessionsRef.current?.scrollIntoView({ block: "start" });
  }, [showArchived]);

  const canCancelHold =
    !projectHoldState.isGlobalOnly &&
    (!projectHoldState.projectHold || projectHoldState.projectHold.mode === "pause");
  if (cancelHoldOpen && !canCancelHold) {
    setCancelHoldOpen(false);
  }

  if (!data && (isError || errorUpdateCount > 0)) {
    return (
      <div className="flex min-h-0 flex-1 flex-col" data-testid="project-load-error-view">
        <ProjectShellFallbackHeader title={t("project.loadErrorTitle")} />
        <div className="mx-auto flex w-full max-w-6xl flex-1 flex-col justify-center gap-[var(--s4u)] px-[var(--s4u)] py-[var(--s6u)] md:px-[var(--s6u)]">
          <QueryErrorAlert
            testId="project-load-error"
            title={t("project.loadErrorTitle")}
            hint={error instanceof Error ? error.message : t("project.loadErrorHint")}
            retryLabel={t("project.loadErrorRetry")}
            retrying={isFetching}
            onRetry={() => void refetch()}
          />
          <div>
            <Button
              size="sm"
              variant="outline"
              className="max-md:min-h-[var(--sz-control-lg)]"
              asChild
            >
              <Link to="/">{t("nav.lastConversation")}</Link>
            </Button>
          </div>
        </div>
      </div>
    );
  }
  if (!data) {
    return (
      <div
        className="flex min-h-0 flex-1 flex-col"
        data-testid="project-loading"
        role="status"
        aria-busy="true"
        aria-label={t("project.loading")}
      >
        <ProjectShellFallbackHeader loading />
        <div className="mx-auto w-full max-w-6xl flex-1 space-y-[var(--s4u)] px-[var(--s4u)] py-[var(--s6u)] md:px-[var(--s6u)]">
          <RowSkeleton count={4} />
        </div>
      </div>
    );
  }
  if (!project) {
    return (
      <div className="flex min-h-0 flex-1 flex-col" data-testid="project-not-found">
        <ProjectShellFallbackHeader title={t("nav.projects")} />
        <EmptyState
          icon={<FolderX />}
          title={t("newSession.notFoundTitle")}
          className="flex-1"
          action={
            <Button size="sm" variant="outline" asChild>
              <Link to="/">{t("nav.lastConversation")}</Link>
            </Button>
          }
        >
          {t("newSession.notFoundBody")}
        </EmptyState>
      </div>
    );
  }

  const counts = sessionCounts(data, projectId);
  const active = activeSessions(data.sessions, projectId);
  const factory = isFactoryMode(project.autonomyMode);
  const titleOf = (id: string | null) => data.sessions.find((s) => s.id === id)?.title ?? null;
  const tabSearch: ProjectSearch = {
    ...(primaryTab === "chat" ? {} : { tab: "work" }),
    ...(showArchived ? { archived: true } : {}),
  };

  const kit = afProject?.kit;
  const cards =
    afProject?.cards ??
    data.af?.cards?.filter((c) => c.project === effectiveAfProjId || c.project === projectId) ??
    [];
  const runs =
    afProject?.runs ??
    data.af?.runs?.filter((r) => r.project === effectiveAfProjId || r.project === projectId) ??
    [];
  const selectedRun = selectedRunId ? runs.find((r) => r.run === selectedRunId) : null;
  const selectedCard = selectedRunId ? cards.find((c) => c.run === selectedRunId) : null;
  const scopeHeaderInfo = resolveAfScopeHeader(data.af, afProject, runs, selectedRun);
  const needsDiagnostics =
    !scopeHeaderInfo.grade || !scopeHeaderInfo.containment || scopeHeaderInfo.timer === null;
  scopeHeaderInfo.grade ??= diagnostics.report?.scope?.grade ?? null;
  scopeHeaderInfo.containment ??= diagnostics.report?.scope?.containment ?? null;
  scopeHeaderInfo.timer ??= diagnostics.report?.recovery?.timer ?? null;
  const stateRootMismatch = Boolean(data.af?.state_root_mismatch || afProject?.state_root_mismatch);
  const scopeStatus = classifyAfScopeStatus(scopeHeaderInfo, {
    hasAfState: Boolean(data.af),
    disconnected,
    diagnosticsFailed: diagnostics.failed,
    stateRootMismatch,
  });
  const decisionItems = collectProjectDecisions({
    projectId,
    inbox: data.inbox,
    activeSessions: active,
    cards,
  });
  const pmProviderLabel = pmSession?.provider
    ? (data.providers?.find((p) => p.id === pmSession.provider)?.displayName ?? pmSession.provider)
    : null;
  const projectAutomations = data.automations.filter(
    (item) => item.target.type === "project" && item.target.projectId === projectId,
  );

  const handleSelectRun = (runId: string | null, trigger?: TaskDetailTrigger) => {
    if (!runId) {
      closeDrawer("x", true);
      return;
    }
    cancelCloseRestore();
    const scrollEl = workScrollRef.current;
    const currentTop = scrollEl?.scrollTop ?? 0;
    if (!drawerOpen) {
      drawerOpenScrollTopRef.current = currentTop;
      savedScrollTopRef.current = currentTop;
      setWorkScrollTop(effectiveAfProjId, currentTop);
    }
    const activeEl =
      trigger?.element ??
      (document.activeElement instanceof HTMLElement ? document.activeElement : null);
    originTriggerRef.current = {
      projectId: effectiveAfProjId,
      cardKey: trigger?.cardKey ?? null,
      runId,
      control: trigger?.control ?? "run",
      element: activeEl,
    };
    pendingRestoreRef.current = null;
    retrySeqRef.current += 1;
    setDetailRetrying(false);
    setDetailRetryError(null);
    setSelectedRunId(runId);
    setDrawerOpen(true);
    if (drawerOpen) {
      queueMicrotask(() => {
        (drawerCloseBtnRef.current ?? drawerRef.current)?.focus({ preventScroll: true });
      });
    }
  };

  const githubRedirectNode = redirectFromGithub ? (
    <GeneralGithubRedirect
      projectId={projectId}
      message={t("project.generalNoGithubToast")}
      onRedirect={redirectGeneralGithub}
    />
  ) : null;

  if (starterProject) {
    return (
      <div className="pm-workspace flex min-h-0 flex-1 flex-col" data-testid="project-chat-view">
        {githubRedirectNode}
        <AfHoldBanner projectId={effectiveAfProjId} />
        <PmPage projectId={projectId} embedded focused />
      </div>
    );
  }

  return (
    <>
      {githubRedirectNode}
      <ProjectHeader
        project={project}
        isPhone={phone}
        isSettingsView={isSettingsView}
        factory={factory}
        scopeHeaderInfo={scopeHeaderInfo}
        scopeStatus={scopeStatus}
        needsDiagnostics={needsDiagnostics}
        diagnostics={diagnostics}
        stateRootMismatch={stateRootMismatch}
        onOpenWork={() => {
          setProjectWorkSection(projectId, "issues");
          setWorkSection("issues");
          go({ tab: "work" });
        }}
        onToggleSettings={() => go(isSettingsView ? {} : { tab: "settings" })}
        onOpenMore={() => setMoreOpen(true)}
        onOpenScopeDetails={() => setMoreOpen(true)}
      />

      <div className="flex shrink-0 flex-wrap items-center justify-between gap-[var(--s2u)] border-b border-[var(--line)] bg-[var(--s1)]/60 px-[var(--s3u)] py-[var(--s1_5u)] sm:py-[var(--s2u)] md:px-[var(--s6u)]">
        <div
          className="seg"
          role="tablist"
          aria-label={t("project.sectionsAria")}
          data-testid="project-tabs"
        >
          {(generalProject ? (["chat"] as const) : (["chat", "work"] as const)).map((tabId) => {
            const selected = !isSettingsView && effectivePrimaryTab === tabId;
            return (
              <button
                key={tabId}
                type="button"
                role="tab"
                data-testid={`project-tab-${tabId}`}
                aria-selected={selected}
                className={
                  selected
                    ? "ds-press bg-[var(--sel)] font-semibold text-[var(--fg)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] max-md:min-h-[var(--sz-control-lg)]"
                    : "ds-press hover:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] max-md:min-h-[var(--sz-control-lg)]"
                }
                onClick={() => go(tabId === "chat" ? {} : { tab: "work" })}
              >
                {t(PRIMARY_TAB_LABEL_KEYS[tabId])}
              </button>
            );
          })}
        </div>

        {!isSettingsView && effectivePrimaryTab === "work" && effectiveWorkSection === "tasks" && (
          <Button
            size="xs"
            variant="outline"
            aria-controls="project-work-drawer"
            aria-expanded={drawerOpen}
            data-testid="project-work-drawer-toggle"
            className="focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] max-md:min-h-[var(--sz-control-lg)]"
            onClick={(event) => {
              if (drawerOpen) {
                closeDrawer("top", true);
              } else {
                cancelCloseRestore();
                const currentTop = workScrollRef.current?.scrollTop ?? 0;
                drawerOpenScrollTopRef.current = currentTop;
                savedScrollTopRef.current = currentTop;
                setWorkScrollTop(effectiveAfProjId, currentTop);
                originTriggerRef.current = {
                  projectId: effectiveAfProjId,
                  cardKey: null,
                  runId: null,
                  control: "run",
                  element: event.currentTarget,
                };
                setDrawerOpen(true);
              }
            }}
          >
            {drawerOpen ? (
              <PanelRightClose className="size-3.5" />
            ) : (
              <PanelRightOpen className="size-3.5" />
            )}
            <span>{drawerOpen ? "상세 닫기" : "상세 서랍"}</span>
          </Button>
        )}
      </div>

      {isSettingsView ? (
        <div
          className="min-h-0 flex-1 overflow-y-auto scroll-pb-14 scroll-thin"
          data-testid="project-settings-view"
        >
          <div className="mx-auto w-full max-w-3xl space-y-6 px-6 pt-6 pb-14">
            <AfHoldBanner projectId={effectiveAfProjId} />
            <div className="flex flex-wrap items-center gap-2">
              <Button size="sm" variant="outline" asChild>
                <Link to="/projects/$projectId/automations" params={{ projectId }}>
                  <CalendarClock className="size-3.5" /> {t("project.schedules")}
                </Link>
              </Button>
              <Button size="sm" variant="outline" asChild>
                <Link to="/projects/$projectId/review" params={{ projectId }}>
                  <GitPullRequest className="size-3.5" /> 코드 리뷰 평가
                </Link>
              </Button>
              <Button size="sm" variant="outline" asChild>
                <Link to="/projects/$projectId/vision" params={{ projectId }}>
                  <FileText className="size-3.5" /> {t("project.vision")}
                </Link>
              </Button>
              {kit && (
                <span className="ml-auto flex items-center gap-1.5">
                  <span
                    data-testid="af-kit-version"
                    className="chip t-3xs py-0.5 font-mono text-[var(--fg3)]"
                  >
                    {kit.version === null ? "엔진 없음" : `v${kit.version}`}
                  </span>
                  {kit.differs_from_machine && (
                    <span
                      data-testid="af-kit-differs"
                      data-tone=""
                      style={{ "--tone": "var(--needs)" } as CSSProperties}
                      className="chip t-3xs py-0.5 font-medium"
                    >
                      업데이트 필요
                    </span>
                  )}
                  <AfKitInstallButton projectId={effectiveAfProjId} testId="af-kit-install" />
                </span>
              )}
            </div>
            <ProjectSettings project={project} />
            <ProjectExecution project={project} />
            <SelfImprovementSection
              key={`${hostInstanceId}:${project.id}`}
              projectId={project.id}
              readOnly={readOnly}
              archived={Boolean(project.archivedAt)}
            />
            <section id="automations">
              <div className="mb-2 flex items-center gap-2">
                <SectionLabel>{t("project.schedules")}</SectionLabel>
                <Link
                  to="/projects/$projectId/automations"
                  params={{ projectId }}
                  className="ml-auto text-2xs text-[var(--ember)] hover:underline"
                >
                  {t("project.manageAutomations")}
                </Link>
              </div>
              <AutomationsPanel projectId={projectId} compact />
            </section>
            <ProjectSpendCard projectId={projectId} />
          </div>
        </div>
      ) : effectivePrimaryTab === "chat" ? (
        <div className="flex min-h-0 flex-1 flex-col" data-testid="project-chat-view">
          <div className="px-6 pt-3">
            <AfHoldBanner projectId={effectiveAfProjId} />
          </div>
          <PmPage projectId={projectId} embedded />
        </div>
      ) : (
        <div
          className="relative flex min-h-0 flex-1 overflow-hidden"
          data-testid="project-work-view"
        >
          <div ref={workPaneRef} className="flex min-h-0 flex-1 flex-col overflow-hidden">
            {project.kind === "github" && (
              <div className="shrink-0 border-b border-[var(--line)] bg-[var(--bg)]">
                <div className="mx-auto flex w-full max-w-6xl flex-wrap items-center justify-between gap-[var(--s2u)] px-[var(--s4u)] py-[var(--s2_5u)] md:px-[var(--s6u)]">
                  <div
                    className="seg"
                    role="tablist"
                    aria-label={isKo ? "작업 · 이슈 · PR 목록" : "Tasks, issues, and PR lists"}
                    data-testid="project-work-section-tabs"
                  >
                    <button
                      type="button"
                      role="tab"
                      data-testid="work-section-tab-tasks"
                      aria-selected={effectiveWorkSection === "tasks"}
                      onClick={() => handleWorkSectionChange("tasks")}
                      className={cn(
                        "inline-flex items-center gap-[var(--s1_5u)] hover:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] max-md:min-h-[var(--sz-control-lg)]",
                        effectiveWorkSection === "tasks" &&
                          "bg-[var(--sel)] font-semibold text-[var(--fg)]",
                      )}
                    >
                      <ListChecks className="size-3.5 shrink-0" />
                      <span>{isKo ? "작업" : "Tasks"}</span>
                      <span
                        data-testid="work-section-count-tasks"
                        className="rounded-[var(--r-xs)] bg-[var(--s1)] px-[var(--s1_5u)] py-[var(--s0_5u)] font-sans text-[length:var(--t-2xs)] tabular-nums"
                      >
                        {cards.length.toLocaleString("en-US")}
                      </span>
                    </button>
                    <button
                      type="button"
                      role="tab"
                      data-testid="github-tab-issues"
                      data-work-section="issues"
                      aria-selected={effectiveWorkSection === "issues"}
                      onClick={() => handleWorkSectionChange("issues")}
                      className={cn(
                        "inline-flex items-center gap-[var(--s1_5u)] hover:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] max-md:min-h-[var(--sz-control-lg)]",
                        effectiveWorkSection === "issues" &&
                          "bg-[var(--sel)] font-semibold text-[var(--fg)]",
                      )}
                    >
                      <CircleDot className="size-3.5 shrink-0" />
                      <span>{isKo ? "이슈" : "Issues"}</span>
                      <span
                        data-testid="github-tab-issues-count"
                        className="rounded-[var(--r-xs)] bg-[var(--s1)] px-[var(--s1_5u)] py-[var(--s0_5u)] font-sans text-[length:var(--t-2xs)] tabular-nums"
                      >
                        {syncedIssuesCount.toLocaleString("en-US")}
                      </span>
                    </button>
                    <button
                      type="button"
                      role="tab"
                      data-testid="github-tab-prs"
                      data-work-section="prs"
                      aria-selected={effectiveWorkSection === "prs"}
                      onClick={() => handleWorkSectionChange("prs")}
                      className={cn(
                        "inline-flex items-center gap-[var(--s1_5u)] hover:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] max-md:min-h-[var(--sz-control-lg)]",
                        effectiveWorkSection === "prs" &&
                          "bg-[var(--sel)] font-semibold text-[var(--fg)]",
                      )}
                    >
                      <GitPullRequest className="size-3.5 shrink-0" />
                      <span>PR</span>
                      <span
                        data-testid="github-tab-prs-count"
                        className="rounded-[var(--r-xs)] bg-[var(--s1)] px-[var(--s1_5u)] py-[var(--s0_5u)] font-sans text-[length:var(--t-2xs)] tabular-nums"
                      >
                        {syncedPrsCount.toLocaleString("en-US")}
                      </span>
                    </button>
                  </div>
                </div>
              </div>
            )}
            <div
              ref={workScrollRefCallback}
              data-testid="project-work-scroll"
              onWheel={cancelCloseRestore}
              onTouchMove={cancelCloseRestore}
              onScroll={(event) => {
                const top = event.currentTarget.scrollTop;
                if (effectiveWorkSection === "tasks") {
                  if (drawerRef.current || activeCloseRestoreRef.current) return;
                  savedScrollTopRef.current = top;
                  setWorkScrollTop(effectiveAfProjId, top);
                } else {
                  setGithubTabState(projectId, effectiveWorkSection, { scrollTop: top });
                }
              }}
              className="min-h-0 flex-1 overflow-x-hidden overflow-y-auto scroll-pb-[calc(var(--s8u)+var(--s2u))] scroll-thin"
            >
              <div className="mx-auto w-full max-w-280 space-y-6 px-4 pt-3 pb-[calc(var(--s8u)+var(--s2u))] md:px-6 md:pt-4">
                <AfHoldBanner projectId={effectiveAfProjId} />

                {effectiveWorkSection === "tasks" ? (
                  <>
                    <ProjectDecideSection items={decisionItems} onSelectRun={handleSelectRun} />

                    <ProjectPmRow providerLabel={pmProviderLabel} onOpenChat={() => go({})} />

                    <section
                      ref={sessionsRef}
                      data-testid="project-section-conversations"
                      className="scroll-mt-6 space-y-[var(--s3u)]"
                      aria-label={t("project.sessions")}
                    >
                      <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                        <ProjectSectionLabel>{t("project.sectionChats")}</ProjectSectionLabel>
                        <div className="seg" role="tablist" aria-label={t("project.showAria")}>
                          {(["active", "archived"] as const).map((view) => (
                            <button
                              key={view}
                              type="button"
                              role="tab"
                              aria-selected={sessionView === view}
                              className={
                                sessionView === view
                                  ? "bg-[var(--sel)] font-semibold text-[var(--fg)] max-md:min-h-[var(--sz-control-lg)]"
                                  : "max-md:min-h-[var(--sz-control-lg)]"
                              }
                              onClick={() => {
                                setProjectWorkSection(projectId, "tasks");
                                setWorkSection("tasks");
                                const { archived: _archived, ...rest } = tabSearch;
                                go(
                                  view === "archived"
                                    ? { ...rest, tab: "work", archived: true }
                                    : { ...rest, tab: "work" },
                                );
                              }}
                            >
                              {view === "active"
                                ? t("project.activeCount", { count: counts[view] })
                                : t("project.archivedCount", { count: counts[view] })}
                            </button>
                          ))}
                        </div>
                        <Button
                          size="sm"
                          variant="ghost"
                          data-testid="project-new-chat-link"
                          className="ml-auto max-md:min-h-[var(--sz-control-lg)] px-[var(--s3u)]"
                          asChild
                        >
                          <Link to="/projects/$projectId/new" params={{ projectId }}>
                            <MessageSquarePlus aria-hidden="true" /> {t("project.newChat")}
                          </Link>
                        </Button>
                      </div>
                      {showArchived ? (
                        <ArchivedSessionsList projectId={projectId} />
                      ) : active.length > 0 ? (
                        <SessionsList sessions={active} />
                      ) : (
                        <div
                          className="flex flex-col items-center gap-[var(--s3u)] rounded-[var(--r-lg)] border border-dashed border-[var(--line-2)] bg-[var(--sunk)] px-[var(--s4u)] py-[var(--s6u)] text-center text-[length:var(--t-2xs)] text-[var(--fg3)]"
                          data-testid="sessions-empty"
                        >
                          <p>{t("project.noActiveSessions")}</p>
                          <Button
                            size="sm"
                            className="max-md:min-h-[var(--sz-control-lg)] bg-[var(--action)] px-[var(--s3u)] text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))]"
                            asChild
                          >
                            <Link to="/projects/$projectId/new" params={{ projectId }}>
                              <MessageSquarePlus aria-hidden="true" /> {t("project.startSession")}
                            </Link>
                          </Button>
                        </div>
                      )}
                    </section>

                    <section
                      data-testid="project-section-work"
                      className="space-y-[var(--s4u)]"
                      aria-label={t("project.tab.work")}
                    >
                      <ProjectSectionLabel>{t("project.sectionWork")}</ProjectSectionLabel>
                      <ProjectWorkSummaryRows
                        project={project}
                        factory={factory}
                        hideGithubEntry={generalProject}
                        issuesCount={openIssuesCount}
                        prsCount={openPrsCount}
                        githubLoading={
                          openIssuesCountQuery.isPending || openPrsCountQuery.isPending
                        }
                        githubError={openIssuesCountQuery.isError || openPrsCountQuery.isError}
                        automations={projectAutomations}
                        onOpenGithub={() => handleWorkSectionChange("issues")}
                      />
                      <NowNext work={work} projectId={projectId} titleOf={titleOf} />
                      <AfCardList
                        key={effectiveAfProjId}
                        projectId={effectiveAfProjId}
                        diagnosedScope={diagnostics.report?.scope}
                        selectedRunId={selectedRunId}
                        onSelectRun={handleSelectRun}
                        onFilterChange={() => {
                          if (drawerOpen) {
                            closeDrawer("filter", false);
                          }
                        }}
                      />
                      {factory && <FactoryPanel project={project} />}
                    </section>

                    <ProjectAssetsSection
                      project={project}
                      onOpenSettings={() => go({ tab: "settings" })}
                      onOpenIssues={() => handleWorkSectionChange("issues")}
                    />

                    <ProjectMoreSection
                      project={project}
                      effectiveAfProjId={effectiveAfProjId}
                      archivedCount={counts.archived}
                      scopeHeaderInfo={scopeHeaderInfo}
                      scopeStatus={scopeStatus}
                      stateRootMismatch={stateRootMismatch}
                      needsDiagnostics={needsDiagnostics}
                      diagnostics={diagnostics}
                      disconnected={disconnected}
                      readOnly={readOnly}
                      onOpenArchived={() => {
                        setProjectWorkSection(projectId, "tasks");
                        setWorkSection("tasks");
                        go({ tab: "work", archived: true });
                      }}
                      onRequestCancelHold={() => setCancelHoldOpen(true)}
                    />
                  </>
                ) : (
                  project.kind === "github" && (
                    <ProjectGithub
                      project={project}
                      controlledSubTab={effectiveWorkSection}
                      onSubTabChange={(next) => handleWorkSectionChange(next)}
                      hideSubTabs
                    />
                  )
                )}
              </div>
            </div>
          </div>

          {drawerOpen &&
            (() => {
              const drawerClassName =
                "flex min-h-0 w-90 shrink-0 flex-col gap-3 overflow-y-auto border-l border-[var(--line)] bg-[var(--s1)] p-4 pb-12 shadow-[var(--lift-2)] scroll-pb-12 scroll-thin focus:outline-none md:ds-drawer-enter max-md:fixed max-md:inset-0 max-md:z-50 max-md:h-[100dvh] max-md:w-full max-md:max-w-none max-md:border-l-0 max-md:bg-[var(--bg)] max-md:shadow-none max-md:[animation:none]";
              const drawerContent = selectedRun ? (
                <AfRunPanel
                  run={selectedRun}
                  projectId={effectiveAfProjId}
                  title={selectedCard?.title ?? null}
                  prs={afProject?.prs}
                  disconnected={disconnected}
                  readOnly={readOnly}
                  sessionScope={disconnected || readOnly ? "unauthorized" : "local_owner"}
                  retrying={detailRetrying}
                  retryError={detailRetryError}
                  onRetry={() => void handleRetryDetail()}
                  closeButtonRef={drawerCloseBtnRef}
                  onClose={() => closeDrawer("x", true)}
                />
              ) : selectedRunId ? (
                <div data-testid="af-run-detail-missing" className="authority space-y-4 p-4">
                  <div className="flex items-center justify-between gap-2 border-b border-[var(--line)] pb-3">
                    <span className="font-mono text-sm font-semibold text-[var(--fg)]">
                      Run {selectedRunId}
                    </span>
                    <Button
                      ref={drawerCloseBtnRef}
                      size="icon"
                      variant="ghost"
                      aria-label="상세 닫기"
                      data-testid="af-run-panel-close"
                      className="min-h-[var(--sz-control-lg)] min-w-[var(--sz-control-lg)] shrink-0 focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] md:size-8 md:min-h-8 md:min-w-8"
                      onClick={() => closeDrawer("x", true)}
                    >
                      <X className="size-4" />
                    </Button>
                  </div>
                  {disconnected ? (
                    <div
                      role="status"
                      data-testid="af-run-detail-offline"
                      className="flex items-start gap-2 rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--needs)_36%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-[var(--s3u)] py-2 text-xs text-[var(--needs)]"
                    >
                      <WifiOff className="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
                      <span>
                        오프라인 상태입니다. 연결이 복구되면 상세 정보만 다시 조회할 수 있습니다.
                      </span>
                    </div>
                  ) : readOnly ? (
                    <div
                      role="status"
                      data-testid="af-run-detail-readonly"
                      className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] px-[var(--s3u)] py-2 text-xs text-[var(--fg2)]"
                    >
                      읽기 전용 모드입니다. 상세 조회만 가능하며 상태 변경은 잠겨 있습니다.
                    </div>
                  ) : null}
                  <div
                    role="alert"
                    className="space-y-2.5 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_36%,transparent)] bg-[var(--sunk)] p-4 text-xs"
                  >
                    <div className="flex items-center gap-1.5 font-semibold text-[var(--fg)]">
                      <AlertTriangle className="size-4 shrink-0 text-[var(--needs)]" />
                      <span>상세를 불러오지 못했습니다</span>
                    </div>
                    <p className="text-[var(--fg3)]">
                      {project.name} · 실행 {selectedRunId}
                    </p>
                    <p className="text-[var(--fg3)]">
                      상세 정보만 다시 조회합니다. 작업은 다시 실행하지 않습니다.
                    </p>
                    {detailRetryError && (
                      <p
                        data-testid="af-run-detail-error"
                        className="rounded-[var(--r-sm)] border border-[color-mix(in_oklch,var(--failed)_36%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,var(--s1))] px-2.5 py-1.5 text-[var(--failed)] [overflow-wrap:anywhere]"
                      >
                        {detailRetryError}
                      </p>
                    )}
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={detailRetrying}
                      data-testid="af-run-detail-retry"
                      onClick={() => void handleRetryDetail()}
                    >
                      <RotateCcw className={cn("mr-1 size-3", detailRetrying && "animate-spin")} />
                      다시 조회
                    </Button>
                  </div>
                </div>
              ) : (
                <div className="space-y-3">
                  <div className="flex items-center justify-between border-b border-[var(--line)] pb-2">
                    <span className="text-xs font-semibold text-[var(--fg)]">작업 상세</span>
                    <Button
                      ref={drawerCloseBtnRef}
                      size="icon"
                      variant="ghost"
                      aria-label="상세 닫기"
                      data-testid="af-run-panel-close"
                      className="min-h-[var(--sz-control-lg)] min-w-[var(--sz-control-lg)] shrink-0 focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] md:size-8 md:min-h-8 md:min-w-8"
                      onClick={() => closeDrawer("x", true)}
                    >
                      <X className="size-4" />
                    </Button>
                  </div>
                  <div className="flex flex-col gap-2 rounded-[var(--r-lg)] border border-dashed border-[var(--line-2)] bg-[var(--sunk)] p-4 text-xs text-[var(--fg3)]">
                    <p className="font-medium text-[var(--fg)]">작업을 선택하세요</p>
                    <p>
                      목록에서 작업을 선택하면 워크트리, 변경 내용(Diff), 검증 상태와 머지·중단
                      제어가 여기에 표시됩니다.
                    </p>
                  </div>
                </div>
              );

              return isNarrowViewport ? (
                <div
                  ref={drawerRefCallback}
                  id="project-work-drawer"
                  tabIndex={-1}
                  role="dialog"
                  aria-modal="true"
                  aria-label="작업 상세 서랍"
                  data-testid="project-work-drawer"
                  data-selected-run={selectedRunId ?? ""}
                  className={drawerClassName}
                >
                  <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--line)] pb-3">
                    <span className="text-xs font-semibold text-[var(--fg)]">
                      {isKo ? "작업 상세" : "Task details"}
                    </span>
                    <Button
                      size="xs"
                      variant="outline"
                      data-testid="project-work-drawer-topbar-close"
                      className="min-h-[var(--sz-control-lg)] px-[var(--s3u)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:-outline-offset-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)]"
                      onClick={() => closeDrawer("top", true)}
                    >
                      <PanelRightClose className="size-3.5" />
                      <span>{isKo ? "상세 닫기" : "Close details"}</span>
                    </Button>
                  </div>
                  {drawerContent}
                </div>
              ) : (
                <section
                  ref={drawerRefCallback}
                  id="project-work-drawer"
                  tabIndex={-1}
                  aria-label="작업 상세 서랍"
                  data-testid="project-work-drawer"
                  data-selected-run={selectedRunId ?? ""}
                  className={drawerClassName}
                >
                  {drawerContent}
                </section>
              );
            })()}
        </div>
      )}

      <ProjectMoreDialog
        open={moreOpen}
        onOpenChange={setMoreOpen}
        project={project}
        effectiveAfProjId={effectiveAfProjId}
        scopeHeaderInfo={scopeHeaderInfo}
        scopeStatus={scopeStatus}
        stateRootMismatch={stateRootMismatch}
        needsDiagnostics={needsDiagnostics}
        diagnostics={diagnostics}
        disconnected={disconnected}
        readOnly={readOnly}
        onOpenGithub={() => {
          setProjectWorkSection(projectId, "issues");
          setWorkSection("issues");
          go({ tab: "work" });
        }}
        hideGithubEntry={generalProject}
        onOpenArchived={() => {
          setProjectWorkSection(projectId, "tasks");
          setWorkSection("tasks");
          go({ tab: "work", archived: true });
        }}
        onOpenSettings={() => go({ tab: "settings" })}
        onRequestCancelHold={() => setCancelHoldOpen(true)}
      />

      {canCancelHold && (
        <AfCancelHoldDialog
          open={cancelHoldOpen}
          onOpenChange={setCancelHoldOpen}
          busy={projectHoldState.busy}
          onConfirm={() => projectHoldState.applyHold("cancel")}
        />
      )}
    </>
  );
}
