import type { DiffScope, ItemOf } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import {
  Bot,
  CalendarClock,
  FileDiff,
  FileOutput,
  Files,
  GitPullRequest,
  Globe,
  Info,
  ListChecks,
  type LucideIcon,
  MessageSquareText,
  PictureInPicture2,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { useLiveSurfaceSession } from "@/components/live-surface/live-surface-mirror";
import {
  NaraDock,
  NaraFlow,
  NaraOverviewCard,
  type NaraOverviewRow,
  type NaraOverviewSection,
  NaraPip,
  NaraPipStrip,
  NaraProviderMark,
  NaraRightStack,
  useNaraPipStore,
} from "@/components/nara";
import { DiffPanel, FilesPanel } from "@/components/on-demand";
import { PmWorkTasksPanel } from "@/components/orchestration/pm-work-tasks-panel";
import { HostLocationRow } from "@/components/shell/host-location-row";
import { HostResourceNote, HostServersSection } from "@/components/shell/host-resources";
import { useClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { isActive } from "@/lib/format";
import { resolveHostPressureKind } from "@/lib/host-resources";
import { useI18n } from "@/lib/i18n";
import { useLivePollInterval } from "@/lib/live-poll";
import { useClientDisconnected } from "@/lib/offline-guard";
import {
  fetchPmWorkTasks,
  hasVisibleTeamState,
  isWorkTaskSession,
  pmWorkTasksKeys,
  resolvePmWorkTasksParentId,
} from "@/lib/pm-work-tasks";
import { useProject, useSession, useSessionLookup } from "@/lib/queries";
import { NARA_TIER_BREAKPOINTS } from "@/lib/responsive-tier";
import { hasRightPanel, hasSessionPanel, isNotGitRepo } from "@/lib/session-workspace";
import { useSideChatClosedNote, useToggleRightPanel } from "@/lib/side-chat";
import { cn } from "@/lib/utils";
import { useWindowWidth } from "@/lib/viewport";
import { useConnectionStore } from "@/stores/connection";
import { useShownHostResources } from "@/stores/host-alert-mute";
import { type RightTab, useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
import { ArtifactsPanel } from "./artifacts-panel";
import { BrowserPanel } from "./browser-panel";
import { ChildThreadPanel } from "./child-thread-panel";
import { DetailsPanel } from "./details-panel";
import { FlowDetailDialog } from "./flow-detail-dialog";
import { GitHubPanel } from "./github-panel";
import {
  getSessionFlow,
  isDefaultHumanFlowName,
  listSessionArtifacts,
  mapFlowStatusToState,
  sessionArtifactsKey,
  sessionFlowKey,
} from "./overview-api";
import {
  captureSessionAgentsGeneration,
  fetchSessionAgents,
  isSessionAgentsUnobserved,
  reconcileSessionAgentsRevision,
  sessionAgentsKey,
} from "./session-agents-api";
import {
  agentStatusMeta,
  canNavigateAgentTarget,
  navigateAgentTarget,
  SessionAgentsPanel,
} from "./session-agents-panel";
import { listSessionSchedules, sessionSchedulesKey } from "./session-schedules-api";
import { SessionSchedulesPanel } from "./session-schedules-panel";
import { SideChatPanel } from "./side-chat-panel";
import { listSessionWorkItems, sessionWorkItemsKey } from "./work-items-api";
import { WorkItemsPanel } from "./work-items-panel";

const SESSION_DIFF_SCOPE: DiffScope = { kind: "session" };
const RIGHT_PANEL_SCROLL_CACHE_LIMIT = 64;
const rightPanelScrollPositions = new Map<string, number>();

function isLoopbackHostname(hostname: string): boolean {
  const host = hostname
    .trim()
    .toLowerCase()
    .replace(/\.$/, "")
    .replace(/^\[|\]$/g, "");
  return (
    host === "localhost" ||
    host.endsWith(".localhost") ||
    host === "0.0.0.0" ||
    host === "::1" ||
    host === "::" ||
    host.startsWith("127.") ||
    host.startsWith("::ffff:127.") ||
    /^::ffff:7f[0-9a-f]{2}:[0-9a-f]{1,4}$/.test(host)
  );
}

function saveRightPanelScroll(key: string, scrollTop: number) {
  if (rightPanelScrollPositions.has(key)) rightPanelScrollPositions.delete(key);
  rightPanelScrollPositions.set(key, scrollTop);
  if (rightPanelScrollPositions.size > RIGHT_PANEL_SCROLL_CACHE_LIMIT) {
    const oldest = rightPanelScrollPositions.keys().next().value;
    if (oldest !== undefined) rightPanelScrollPositions.delete(oldest);
  }
}

function findPanelScrollContainers(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>("[data-panel-scroll]"));
}

function formatTabCount(count: number): string {
  return count > 99 ? "99+" : String(count);
}

export function useRightPanelAutoOpen(
  sessionId: string | undefined,
  hasWorkbench: boolean,
): number {
  const client = useClient();
  const session = useSession(sessionId);
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const gitPollMs = useLivePollInterval(15_000, Boolean(session && isActive(session.status)));
  const autoOpenRightForSession = useLayoutStore((s) => s.autoOpenRightForSession);
  const dismissedForSession = useLayoutStore((s) =>
    sessionId ? Boolean(s.dismissedRightForSession[sessionId]) : false,
  );
  const enabled = Boolean(sessionId && hasWorkbench && !hostOriginExpired);
  const git = useQuery({
    queryKey: ["git-status", sessionId ?? ""],
    queryFn: () => client.gitStatus(sessionId ?? ""),
    enabled,
    staleTime: 10_000,
    retry: false,
    refetchInterval: (query) => (isNotGitRepo(query.state.error) ? false : gitPollMs),
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: () =>
      useConnectionStore.getState().hostOriginExpired ? false : "always",
  });
  const diffEnabled = enabled && Boolean(session?.rootThreadId);
  const diff = useQuery({
    queryKey: ["diff", sessionId ?? "", "auto-open"],
    queryFn: async () => {
      try {
        return await client.getDiff(sessionId ?? "", SESSION_DIFF_SCOPE);
      } catch (error) {
        if (
          error instanceof ApiRequestError &&
          (error.code === "session_file_evidence_unavailable" ||
            error.code === "turn_file_evidence_unavailable" ||
            error.code === "no_checkpoints")
        ) {
          return null;
        }
        throw error;
      }
    },
    enabled: diffEnabled,
    staleTime: 10_000,
    retry: false,
  });

  const modifiedCount = useMemo(() => {
    const paths = new Set<string>();
    for (const f of git.data?.files ?? []) paths.add(f.path);
    for (const f of diff.data?.files ?? []) paths.add(f.path);
    return paths.size;
  }, [git.data?.files, diff.data?.files]);

  const windowWidth = useWindowWidth();
  useEffect(() => {
    if (
      !sessionId ||
      !hasWorkbench ||
      dismissedForSession ||
      modifiedCount === 0 ||
      windowWidth < NARA_TIER_BREAKPOINTS[2]
    ) {
      return;
    }
    autoOpenRightForSession(sessionId);
  }, [
    hasWorkbench,
    dismissedForSession,
    modifiedCount,
    sessionId,
    autoOpenRightForSession,
    windowWidth,
  ]);

  return modifiedCount;
}

const GIT_STATUS_LABELS: Record<string, { ko: string; en: string }> = {
  "??": { ko: "새 파일", en: "Untracked" },
  M: { ko: "수정", en: "Modified" },
  A: { ko: "추가", en: "Added" },
  D: { ko: "삭제", en: "Deleted" },
  R: { ko: "이름 바뀜", en: "Renamed" },
};

function formatOverviewGitStatus(status: string, lang: "ko" | "en"): string {
  const mapped = GIT_STATUS_LABELS[status.trim()];
  return mapped ? mapped[lang] : status;
}

function splitFileLabel(path: string): { label: string; meta?: string } {
  const parts = path.split(/[\\/]/);
  const label = parts.at(-1) ?? path;
  const dir = parts.length > 1 ? parts.slice(0, -1).join("/") : "";
  return dir ? { label, meta: dir } : { label };
}

export function SessionRightStack({
  sessionId,
  showOverview = true,
  className,
}: {
  sessionId: string;
  showOverview?: boolean;
  className?: string;
}) {
  const { t, lang } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const navigate = useNavigate();
  const client = useClient();
  const queryClient = useQueryClient();
  const session = useSession(sessionId);
  const project = useProject(session?.projectId);
  const capabilities = useCapabilities();
  const pmWorkTasksAvailable = isCapabilityAvailable(capabilities, "sessions.pm_work_tasks");
  const schedulesCapable = isCapabilityAvailable(capabilities, "sessions.schedules");
  const agentsCapable = isCapabilityAvailable(capabilities, "sessions.agents");
  const pmWorkParentId = pmWorkTasksAvailable ? resolvePmWorkTasksParentId(session) : null;
  const hasWorkbench = hasRightPanel(session);
  const openRightTab = useLayoutStore((s) => s.openRightTab);
  const openChildThread = useLayoutStore((s) => s.openChildThread);
  const openWorkTaskDetail = useLayoutStore((s) => s.openWorkTaskDetail);
  const transcript = useTranscriptsStore((s) => s.byId[sessionId]);
  const offline = useClientDisconnected();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const hostResources = useShownHostResources();
  const hostServers = useConnectionStore((s) => s.hostServers);
  const hostServersLoaded = useConnectionStore((s) => s.hostServersLoaded);
  const pip = useNaraPipStore((s) => s.item);
  const pipCollapsed = useNaraPipStore((s) => s.collapsed);
  const pipWide = useNaraPipStore((s) => s.wide);
  const togglePipCollapsed = useNaraPipStore((s) => s.toggleCollapsed);
  const togglePipWide = useNaraPipStore((s) => s.toggleWide);
  const clearPip = useNaraPipStore((s) => s.clearPip);
  const [flowDialogOpen, setFlowDialogOpen] = useState(false);
  const [prevSessionId, setPrevSessionId] = useState(sessionId);
  if (prevSessionId !== sessionId) {
    setPrevSessionId(sessionId);
    if (flowDialogOpen) setFlowDialogOpen(false);
  }
  const liveSurfaces = useLiveSurfaceSession(sessionId, { enabled: showOverview });
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);

  const enabled = Boolean(showOverview && sessionId && hasWorkbench && !hostOriginExpired);
  const git = useQuery({
    queryKey: ["git-status", sessionId],
    queryFn: () => client.gitStatus(sessionId),
    enabled,
    staleTime: 10_000,
    retry: false,
  });
  const diff = useQuery({
    queryKey: ["diff", sessionId, "auto-open"],
    queryFn: async () => {
      try {
        return await client.getDiff(sessionId, SESSION_DIFF_SCOPE);
      } catch (error) {
        if (
          error instanceof ApiRequestError &&
          (error.code === "session_file_evidence_unavailable" ||
            error.code === "turn_file_evidence_unavailable" ||
            error.code === "no_checkpoints")
        ) {
          return null;
        }
        throw error;
      }
    },
    enabled: Boolean(enabled && session?.rootThreadId),
    staleTime: 10_000,
    retry: false,
  });
  const workItemsQuery = useQuery({
    queryKey: sessionWorkItemsKey(sessionId),
    queryFn: () => listSessionWorkItems(sessionId),
    enabled: Boolean(enabled && client.kind === "http"),
    staleTime: 10_000,
    retry: false,
  });
  const flowQuery = useQuery({
    queryKey: sessionFlowKey(sessionId),
    queryFn: () => getSessionFlow(sessionId),
    enabled: Boolean(enabled && client.kind === "http"),
    staleTime: 10_000,
    retry: false,
  });
  const artifactsQuery = useQuery({
    queryKey: sessionArtifactsKey(sessionId),
    queryFn: () => listSessionArtifacts(sessionId),
    enabled: Boolean(enabled && client.kind === "http"),
    staleTime: 10_000,
    retry: false,
  });
  const githubEnabled = Boolean(
    enabled &&
      session?.role === "agent" &&
      (project?.kind === "github" || session.issue || session.pr),
  );
  const githubQuery = useQuery({
    queryKey: ["github", "session", sessionId],
    queryFn: () => client.github.session(sessionId),
    enabled: githubEnabled,
    staleTime: 30_000,
    retry: false,
  });
  const schedulesEnabled = Boolean(
    showOverview && sessionId && schedulesCapable && client.kind === "http" && !hostOriginExpired,
  );
  const schedulesQuery = useQuery({
    queryKey: sessionSchedulesKey(sessionId),
    queryFn: ({ signal }) => listSessionSchedules(sessionId, undefined, signal),
    enabled: schedulesEnabled,
    staleTime: 10_000,
    retry: false,
  });
  const agentsEnabled = Boolean(
    showOverview && sessionId && agentsCapable && client.kind === "http" && !hostOriginExpired,
  );
  const agentsQuery = useQuery({
    queryKey: sessionAgentsKey(sessionId, "active"),
    queryFn: async ({ signal }) => {
      const startGen = captureSessionAgentsGeneration(sessionId);
      const result = await fetchSessionAgents(
        sessionId,
        { scope: "active", limit: 50 },
        undefined,
        signal,
      );
      reconcileSessionAgentsRevision(queryClient, sessionId, startGen, result?.revision);
      return result;
    },
    enabled: agentsEnabled,
    staleTime: 10_000,
    retry: false,
  });
  const serverAgents = agentsQuery.data ?? null;

  const subagentItems = useMemo(() => {
    const rootThreadId = transcript?.rootThreadId ?? session?.rootThreadId ?? null;
    if (!transcript || !rootThreadId) return [] as ItemOf<"subagent">[];
    const ids = transcript.threads[rootThreadId]?.itemIds ?? [];
    const running: ItemOf<"subagent">[] = [];
    const finished: ItemOf<"subagent">[] = [];
    for (const id of ids) {
      const item = transcript.items[id]?.item;
      if (item?.kind !== "subagent") continue;
      if (item.status === "in_progress") running.push(item);
      else finished.push(item);
    }
    return [...running, ...finished.reverse()];
  }, [transcript, session?.rootThreadId]);
  const runningSubagents = useMemo(
    () => subagentItems.filter((item) => item.status === "in_progress"),
    [subagentItems],
  );
  const runningSubagentsCount = runningSubagents.length;
  const scheduleDrafts = schedulesQuery.data?.drafts ?? [];
  const sessionSchedules = schedulesQuery.data?.schedules ?? [];
  const activeSchedulesCount = useMemo(
    () => sessionSchedules.filter((item) => item.state === "active").length,
    [sessionSchedules],
  );
  const activeBackgroundRunsCount = useMemo(
    () =>
      runningSubagentsCount +
      sessionSchedules.filter((item) => item.activeRun?.status === "running").length,
    [runningSubagentsCount, sessionSchedules],
  );

  const flowSteps = flowQuery.data?.steps ?? [];
  const artifactsCount = artifactsQuery.data?.length ?? 0;
  const activeWorkItems = useMemo(
    () =>
      (workItemsQuery.data?.workItems ?? []).filter((item) => item.status !== "dropped_by_user"),
    [workItemsQuery.data?.workItems],
  );
  const workItemsDone = useMemo(
    () => activeWorkItems.filter((item) => item.status === "verified_done").length,
    [activeWorkItems],
  );
  const workItemsTotal = activeWorkItems.length;
  const hasMeasuredDiff = diff.data != null && !diff.isError;
  const diffFiles = diff.data?.files ?? [];
  const totalAdditions = useMemo(
    () => diffFiles.reduce((sum, file) => sum + file.additions, 0),
    [diffFiles],
  );
  const totalDeletions = useMemo(
    () => diffFiles.reduce((sum, file) => sum + file.deletions, 0),
    [diffFiles],
  );
  const githubIssue = githubQuery.data?.issue ?? session?.issue ?? null;
  const githubPr = githubQuery.data?.pr ?? session?.pr ?? null;
  const githubCount = (githubIssue ? 1 : 0) + (githubPr ? 1 : 0);
  const activeLiveSurface =
    liveSurfaces.enabled && liveSurfaces.surfaces.length > 0 ? liveSurfaces.chipSurface : null;

  const sections = useMemo<NaraOverviewSection[]>(() => {
    const out: NaraOverviewSection[] = [];
    if (flowSteps.length >= 2) {
      out.push({
        id: "flow",
        title: locale === "ko" ? "진행" : "Progress",
        hideCount: true,
        items: [],
        headerAction: (
          <button
            type="button"
            data-testid="overview-flow-details"
            onClick={() => setFlowDialogOpen(true)}
            className="nara-focus-inset rounded-[var(--r-sm)] px-1.5 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            {locale === "ko" ? "자세히" : "Details"}
          </button>
        ),
        body: (
          <NaraFlow
            steps={flowSteps.map((step) => {
              const isHuman = step.ownerKind === "human";
              const ownerLabel =
                isHuman && isDefaultHumanFlowName(step.ownerName)
                  ? locale === "ko"
                    ? "나"
                    : "Me"
                  : step.ownerName;
              return {
                id: step.id,
                label: step.label,
                owner: ownerLabel,
                state: mapFlowStatusToState(step.status),
                statusLabel:
                  step.status === "waiting_human"
                    ? locale === "ko"
                      ? "사람 확인 대기"
                      : "Waiting for you"
                    : undefined,
                ownerBadge: isHuman ? (
                  <span className="inline-flex h-4 items-center rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 text-[length:var(--t-3xs)] font-medium text-[var(--fg2)]">
                    {ownerLabel}
                  </span>
                ) : (
                  <>
                    <NaraProviderMark
                      name={step.providerId || step.ownerName}
                      className="size-4 text-[length:var(--t-3xs)]"
                    />
                    <span>{ownerLabel}</span>
                  </>
                ),
              };
            })}
          />
        ),
      });
    }

    const summaryItems: NaraOverviewRow[] = [];
    if (schedulesCapable && schedulesQuery.data) {
      const totalSchedules = sessionSchedules.length + scheduleDrafts.length;
      const statusText =
        scheduleDrafts.length > 0
          ? locale === "ko"
            ? `확인 대기 ${scheduleDrafts.length}`
            : `${scheduleDrafts.length} pending`
          : activeSchedulesCount > 0
            ? locale === "ko"
              ? `켜짐 ${activeSchedulesCount}`
              : `${activeSchedulesCount} active`
            : totalSchedules > 0
              ? locale === "ko"
                ? `일시정지 ${totalSchedules}`
                : `${totalSchedules} paused`
              : locale === "ko"
                ? "추가"
                : "Add";
      summaryItems.push({
        id: "schedules",
        testId: "overview-row-schedules",
        label: locale === "ko" ? "스레드 자동화" : "Thread schedules",
        statusLabel: statusText,
        statusTone:
          scheduleDrafts.length > 0 ? "warn" : activeSchedulesCount > 0 ? "go" : "default",
        onSelect: () => openRightTab("schedules", sessionId),
      });
    }
    if (agentsCapable && serverAgents) {
      const agentsUnobserved = isSessionAgentsUnobserved(serverAgents);
      const agentsCounts = serverAgents.counts;
      const agentsTaskCounts = serverAgents.taskCounts;
      const agentProjectId = serverAgents.projectId ?? session?.projectId ?? null;
      const headerStatus = agentsUnobserved
        ? locale === "ko"
          ? "확인할 수 없음"
          : "Unconfirmed"
        : agentsCounts !== null && agentsCounts.past > 0
          ? locale === "ko"
            ? `이전 ${agentsCounts.past}`
            : `Past ${agentsCounts.past}`
          : locale === "ko"
            ? "전체 보기"
            : "View all";
      if (serverAgents.items.length > 0 || agentsUnobserved) {
        const overviewCountLabel = serverAgents.nextCursor
          ? `${serverAgents.items.length}+`
          : agentsCounts !== null
            ? String(agentsCounts.active)
            : undefined;
        out.push({
          id: "agents",
          title: locale === "ko" ? "작업 중인 에이전트" : "Active agents",
          hideCount: agentsUnobserved,
          countLabel: overviewCountLabel,
          initialCount: 3,
          headerAction: (
            <button
              type="button"
              data-testid="overview-agents-open-tab"
              onClick={() => openRightTab("agents", sessionId)}
              className="nara-focus-inset rounded-[var(--r-sm)] px-1.5 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
            >
              {headerStatus}
            </button>
          ),
          body: agentsUnobserved ? (
            <p
              data-testid="overview-agents-unobserved"
              className="px-2 py-1 text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              {locale === "ko" ? "확인할 수 없음" : "Unconfirmed"}
              {agentsTaskCounts !== null
                ? locale === "ko"
                  ? ` · 작업 진행 ${agentsTaskCounts.active} · 이전 ${agentsTaskCounts.past}`
                  : ` · Tasks ${agentsTaskCounts.active} active · ${agentsTaskCounts.past} past`
                : ""}
            </p>
          ) : undefined,
          items: serverAgents.items.map((agent) => {
            const clickable = canNavigateAgentTarget(agent.target, agentProjectId);
            const metaParts = [agent.role, agent.model, agent.accountLabel?.trim() || null].filter(
              Boolean,
            );
            const status = agentStatusMeta(agent.status, locale);
            return {
              id: agent.key,
              testId: `overview-agent-${agent.key}`,
              label: agent.title || agent.role || agent.key,
              meta: metaParts.length > 0 ? metaParts.join(" · ") : undefined,
              statusLabel: status.label,
              statusTone:
                agent.status === "running"
                  ? "go"
                  : agent.status === "done"
                    ? "done"
                    : agent.status === "cancelled"
                      ? "default"
                      : "warn",
              onSelect: clickable
                ? () =>
                    navigateAgentTarget(agent.target, {
                      currentSessionId: sessionId,
                      openChildThread,
                      openWorkTaskDetail,
                      navigateToSession: (targetSessionId) => {
                        void navigate({
                          to: "/sessions/$sessionId",
                          params: { sessionId: targetSessionId },
                        });
                      },
                      navigateToTeammate: (targetSessionId, threadId, itemId) => {
                        void navigate({
                          to: "/sessions/$sessionId",
                          params: { sessionId: targetSessionId },
                          search: itemId
                            ? { item: itemId, thread: threadId, threadItem: itemId }
                            : {},
                        });
                      },
                    })
                : undefined,
            };
          }),
        });
      } else if (agentsCounts !== null && agentsCounts.past > 0) {
        summaryItems.push({
          id: "agents",
          testId: "overview-agents-open-tab",
          label: locale === "ko" ? "에이전트" : "Agents",
          statusLabel:
            agentsCounts.failed > 0
              ? locale === "ko"
                ? `이전 ${agentsCounts.past} · 실패 ${agentsCounts.failed}`
                : `Past ${agentsCounts.past} · Failed ${agentsCounts.failed}`
              : locale === "ko"
                ? `이전 ${agentsCounts.past}`
                : `Past ${agentsCounts.past}`,
          statusTone: agentsCounts.failed > 0 ? "warn" : "default",
          onSelect: () => openRightTab("agents", sessionId),
        });
      }
    } else if (runningSubagents.length > 0) {
      out.push({
        id: "agents",
        title: locale === "ko" ? "작업 중인 에이전트" : "Active agents",
        initialCount: 3,
        items: runningSubagents.map((sub) => ({
          id: sub.id,
          testId: `overview-agent-${sub.id}`,
          label: sub.prompt || sub.agentType || (locale === "ko" ? "서브에이전트" : "Subagent"),
          meta: sub.agentType || undefined,
          statusLabel: locale === "ko" ? "진행 중" : "Running",
          statusTone: "go",
          onSelect: () => openChildThread(sessionId, sub.childThreadId),
        })),
      });
    }
    if (artifactsCount > 0) {
      summaryItems.push({
        id: "results",
        testId: "overview-row-results",
        label: locale === "ko" ? "결과" : "Results",
        statusLabel: String(artifactsCount),
        onSelect: () => openRightTab("artifacts"),
      });
    }
    if (workItemsTotal > 0) {
      summaryItems.push({
        id: "work-items",
        testId: "overview-row-work-items",
        label: locale === "ko" ? "할 일" : "To-do",
        statusLabel: `${workItemsDone}/${workItemsTotal}`,
        onSelect: () => openRightTab("work-items"),
      });
    }
    const files = git.data?.files ?? [];
    if (
      hasMeasuredDiff &&
      (diffFiles.length > 0 || files.length > 0 || totalAdditions > 0 || totalDeletions > 0)
    ) {
      summaryItems.push({
        id: "diff",
        testId: "overview-row-diff",
        label: locale === "ko" ? "변경 파일" : "Changed files",
        statusContent: (
          <span className="inline-flex items-center gap-1 font-mono text-[length:var(--t-2xs)] tabular-nums">
            <span className="text-[var(--diff-add)]">+{totalAdditions}</span>
            <span className="text-[var(--diff-del)]">−{totalDeletions}</span>
          </span>
        ),
        onSelect: () => openRightTab("diff"),
      });
    } else if (files.length > 0) {
      summaryItems.push({
        id: "diff",
        testId: "overview-row-diff",
        label: locale === "ko" ? "변경 파일" : "Changed files",
        statusLabel:
          locale === "ko"
            ? `${files.length}개 파일`
            : `${files.length} ${files.length === 1 ? "file" : "files"}`,
        onSelect: () => openRightTab("diff"),
      });
    }
    if (githubCount > 0) {
      summaryItems.push({
        id: "github",
        testId: "overview-row-github",
        label: locale === "ko" ? "이슈 · PR" : "Issue / PR",
        statusLabel: String(githubCount),
        onSelect: () => openRightTab("github"),
      });
    }
    if (activeLiveSurface) {
      summaryItems.push({
        id: "live-surface",
        testId: "overview-row-live-surface",
        label: locale === "ko" ? "실행 화면" : "Live screen",
        statusLabel: activeLiveSurface.displayName,
        onSelect: liveSurfaces.openDefault,
      });
    }
    if (activeBackgroundRunsCount > 0) {
      summaryItems.push({
        id: "background-jobs",
        testId: "overview-row-background-jobs",
        label: locale === "ko" ? "백그라운드 작업" : "Background jobs",
        statusLabel:
          locale === "ko"
            ? `${activeBackgroundRunsCount}개 진행 중`
            : `${activeBackgroundRunsCount} running`,
        statusTone: "go",
        onSelect: () => {
          const runningSub = subagentItems.find((item) => item.status === "in_progress");
          if (runningSub) openChildThread(sessionId, runningSub.childThreadId);
          else if (schedulesCapable) openRightTab("schedules", sessionId);
          else openRightTab("details", sessionId);
        },
      });
    }
    if (session) {
      summaryItems.push({
        id: "continue-other-device",
        testId: "overview-row-continue-device",
        label: locale === "ko" ? "다른 기기에서 이어보기" : "Continue on another device",
        onSelect: () => {
          const copyUrl = (baseOrigin: string) => {
            const normalized = baseOrigin.replace(/\/+$/, "");
            const shareUrl = `${normalized}/sessions/${encodeURIComponent(sessionId)}`;
            if (!navigator.clipboard?.writeText) {
              openRightTab("details", sessionId);
              return;
            }
            void navigator.clipboard
              .writeText(shareUrl)
              .then(() =>
                toast.success(
                  locale === "ko"
                    ? "다른 기기에서 열 수 있는 대화 주소를 복사했어요"
                    : "Copied conversation link for another device",
                ),
              )
              .catch(() => openRightTab("details", sessionId));
          };
          if (!isLoopbackHostname(window.location.hostname)) {
            copyUrl(window.location.origin);
            return;
          }
          void client.network.tailscale
            .status()
            .then((ts) => {
              const base = ts.enabled ? ts.baseUrl?.trim() : "";
              if (base) {
                copyUrl(base);
                return;
              }
              toast.info(
                locale === "ko"
                  ? "다른 기기에서 열려면 연결 설정에서 원격 연결(Tailscale)을 먼저 켜 주세요"
                  : "Enable remote access (Tailscale) in Connections settings to open on another device",
              );
              void navigate({ to: "/settings/connections" });
            })
            .catch(() => {
              toast.info(
                locale === "ko"
                  ? "다른 기기에서 열려면 연결 설정에서 원격 연결(Tailscale)을 먼저 켜 주세요"
                  : "Enable remote access (Tailscale) in Connections settings to open on another device",
              );
              void navigate({ to: "/settings/connections" });
            });
        },
      });
    }
    if (summaryItems.length > 0) {
      out.push({
        id: "summary",
        hideCount: true,
        initialCount: summaryItems.length,
        items: summaryItems,
      });
    }

    if (files.length > 0) {
      out.push({
        id: "changes",
        title: locale === "ko" ? "변경 파일" : "Changed files",
        initialCount: 3,
        items: files.map((file) => {
          const { label, meta } = splitFileLabel(file.path);
          return {
            id: file.path,
            label,
            meta,
            statusLabel: formatOverviewGitStatus(file.status, locale),
            statusTone: "go",
            onSelect: () => openRightTab("diff"),
          };
        }),
      });
    }
    return out;
  }, [
    flowSteps,
    schedulesCapable,
    schedulesQuery.data,
    sessionSchedules.length,
    scheduleDrafts.length,
    activeSchedulesCount,
    agentsCapable,
    serverAgents,
    runningSubagents,
    openChildThread,
    openWorkTaskDetail,
    sessionId,
    artifactsCount,
    workItemsDone,
    workItemsTotal,
    hasMeasuredDiff,
    diffFiles.length,
    totalAdditions,
    totalDeletions,
    githubCount,
    activeLiveSurface,
    liveSurfaces.openDefault,
    activeBackgroundRunsCount,
    session,
    client.network.tailscale,
    navigate,
    git.data?.files,
    openRightTab,
    locale,
    subagentItems,
  ]);

  const pressureKind = offline ? null : resolveHostPressureKind(hostResources);
  const showHostSection = showOverview && !offline && (pressureKind !== null || hostServersLoaded);
  const activePip = pip && pip.sessionId === sessionId ? pip : null;
  const showStack = showOverview || Boolean(activePip);
  if (!showStack) return null;

  const sessionStatusLabel = session
    ? `${t(`details.status.${session.status}`)}${session.archivedAt ? t("thread.archivedSuffix") : ""}`
    : null;
  const hostHeaderContent = (
    <>
      {pmWorkParentId ? (
        <section data-overview-section="pm-work-tasks">
          <PmWorkTasksPanel
            sessionId={pmWorkParentId}
            activeTaskSessionId={isWorkTaskSession(session) ? sessionId : undefined}
            variant="rail"
          />
        </section>
      ) : null}
      <section data-overview-section="host-resources" className="flex flex-col gap-[var(--s2u)]">
        {sessionStatusLabel && (
          <div
            data-testid="overview-session-status"
            className="flex min-h-8 items-center justify-between gap-2 rounded-[var(--r-md)] bg-[var(--hov)] px-2 py-1 text-[length:var(--t-2xs)]"
          >
            <span className="text-[var(--fg3)]">{locale === "ko" ? "상태" : "Status"}</span>
            <span className="truncate font-medium text-[var(--fg)]">{sessionStatusLabel}</span>
          </div>
        )}
        <HostLocationRow projectId={session?.projectId ?? undefined} sessionId={sessionId} />
        {pressureKind !== null && <HostResourceNote resources={hostResources} variant="stack" />}
        {showHostSection && (
          <HostServersSection
            servers={hostServers}
            sessionId={sessionId}
            currentProjectId={session?.projectId ?? undefined}
            hasWorkbench={hasWorkbench}
          />
        )}
      </section>
    </>
  );

  return (
    <>
      {showStack && (
        <NaraRightStack className={className}>
          {showOverview && (
            <NaraOverviewCard
              headerContent={hostHeaderContent}
              sections={sections}
              expandLabel={(count) =>
                locale === "ko" ? `더 보기 (${count})` : `Show more (${count})`
              }
              collapseLabel={locale === "ko" ? "접기" : "Collapse"}
            />
          )}
          {activePip && (
            <NaraPip
              item={activePip}
              lang={locale}
              collapsed={pipCollapsed}
              wide={pipWide}
              onToggleCollapse={togglePipCollapsed}
              onToggleWide={togglePipWide}
              onExpand={() => {
                clearPip();
                openRightTab("browser");
              }}
              onClose={clearPip}
            />
          )}
        </NaraRightStack>
      )}
      {showOverview && flowDialogOpen && flowSteps.length >= 2 && (
        <FlowDetailDialog
          key={sessionId}
          open
          sessionId={sessionId}
          steps={flowSteps}
          editable={!viewOnly && !offline && flowQuery.data?.editable !== false}
          onOpenChange={setFlowDialogOpen}
        />
      )}
    </>
  );
}

export function SessionPipStrip({ sessionId }: { sessionId: string }) {
  const { lang } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const pip = useNaraPipStore((s) => s.item);
  const clearPip = useNaraPipStore((s) => s.clearPip);
  const openRightTab = useLayoutStore((s) => s.openRightTab);
  if (!pip || pip.sessionId !== sessionId) return null;
  return (
    <div className="nara-pst-wrap">
      <NaraPipStrip
        item={pip}
        lang={locale}
        onOpen={() => {
          clearPip();
          openRightTab("browser");
        }}
      />
    </div>
  );
}

export function RightPanel({
  sessionId,
  width,
  wide,
  fill = false,
  mobileFullScreen = false,
  fullScreenResults = false,
  allowCloseButton = false,
  canPinPip = false,
  allowSessionTabs = false,
  onToggleWide,
}: {
  sessionId: string;
  width: number | string;
  wide?: boolean;
  fill?: boolean;
  mobileFullScreen?: boolean;
  fullScreenResults?: boolean;
  allowCloseButton?: boolean;
  canPinPip?: boolean;
  allowSessionTabs?: boolean;
  onToggleWide?: () => void;
}) {
  const { t, lang } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const tab = useLayoutStore((s) => s.rightTab);
  const openTab = useLayoutStore((s) => s.openRightTab);
  const activeRightSessionId = useLayoutStore((s) => s.activeRightSessionId);
  const rightTabSelectedForSessionId = useLayoutStore((s) => s.rightTabSelectedForSessionId);
  const pendingExternalRightTab = useLayoutStore((s) => s.pendingExternalRightTab);
  const child = useLayoutStore((s) => s.childThread);
  const fileFullScreenHere = useLayoutStore(
    (s) => s.fileFullScreen && s.selectedFile?.sessionId === sessionId,
  );
  const sideChat = useLayoutStore((s) => s.sideChat);
  const closeSideChat = useLayoutStore((s) => s.closeSideChat);
  const noteClosed = useSideChatClosedNote();
  const togglePanel = useToggleRightPanel();
  const setPip = useNaraPipStore((s) => s.setPip);
  const { session: openedSideChat } = useSessionLookup(sideChat?.sessionId);
  const session = useSession(sessionId);
  const capabilities = useCapabilities();
  const pmWorkTasksAvailable = isCapabilityAvailable(capabilities, "sessions.pm_work_tasks");
  const schedulesCapable = isCapabilityAvailable(capabilities, "sessions.schedules");
  const agentsCapable = isCapabilityAvailable(capabilities, "sessions.agents");
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const pmWorkParentId = pmWorkTasksAvailable ? resolvePmWorkTasksParentId(session) : null;
  const hasWorkbench = hasRightPanel(session);
  const hasDiffAndDetails = hasWorkbench || (allowSessionTabs && hasSessionPanel(session));
  const showChild = Boolean(child && child.sessionId === sessionId);
  const showSideChat = Boolean(sideChat && sideChat.parentSessionId === sessionId);
  const client = useClient();
  const queryClient = useQueryClient();
  const pmWorkTasksQuery = useQuery({
    queryKey: pmWorkTasksKeys.list(pmWorkParentId ?? ""),
    queryFn: ({ signal }) => fetchPmWorkTasks(pmWorkParentId ?? "", signal),
    enabled: Boolean(pmWorkParentId),
    retry: false,
  });
  const pmWorkTaskData =
    pmWorkParentId && pmWorkTasksQuery.data?.sessionId === pmWorkParentId
      ? pmWorkTasksQuery.data
      : undefined;
  const pmWorkTaskCount = pmWorkTaskData ? pmWorkTaskData.tasks.length : 0;
  const hasPmTeamState = Boolean(pmWorkTaskData && hasVisibleTeamState(pmWorkTaskData.pm));
  const hasPmWorkTasksTab = Boolean(
    pmWorkParentId &&
      (pmWorkTaskCount > 0 ||
        hasPmTeamState ||
        (pmWorkTasksQuery.isError && (hasWorkbench || !showSideChat || tab !== "side-chat"))),
  );
  const selectTab = (nextTab: RightTab) => {
    openTab(nextTab, sessionId);
  };
  const modifiedCount = useRightPanelAutoOpen(sessionId, hasWorkbench);
  const [browserOpen, setBrowserOpen] = useState(false);
  const bodyRef = useRef<HTMLDivElement | null>(null);
  const workItemsQuery = useQuery({
    queryKey: sessionWorkItemsKey(sessionId),
    queryFn: () => listSessionWorkItems(sessionId),
    enabled: Boolean(sessionId && hasWorkbench && client.kind === "http"),
    staleTime: 10_000,
    retry: false,
  });
  const artifactsQuery = useQuery({
    queryKey: sessionArtifactsKey(sessionId),
    queryFn: () => listSessionArtifacts(sessionId),
    enabled: Boolean(sessionId && hasWorkbench && client.kind === "http"),
    staleTime: 10_000,
    retry: false,
  });
  const schedulesQuery = useQuery({
    queryKey: sessionSchedulesKey(sessionId),
    queryFn: ({ signal }) => listSessionSchedules(sessionId, undefined, signal),
    enabled: Boolean(sessionId && schedulesCapable && client.kind === "http"),
    staleTime: 10_000,
    retry: false,
  });
  const agentsQuery = useQuery({
    queryKey: sessionAgentsKey(sessionId, "active"),
    queryFn: async ({ signal }) => {
      const startGen = captureSessionAgentsGeneration(sessionId);
      const result = await fetchSessionAgents(
        sessionId,
        { scope: "active", limit: 50 },
        undefined,
        signal,
      );
      reconcileSessionAgentsRevision(queryClient, sessionId, startGen, result?.revision);
      return result;
    },
    enabled: Boolean(sessionId && agentsCapable && client.kind === "http" && !hostOriginExpired),
    staleTime: 10_000,
    retry: false,
  });
  const agentsTabBadge =
    agentsQuery.data &&
    !isSessionAgentsUnobserved(agentsQuery.data) &&
    agentsQuery.data.counts !== null &&
    agentsQuery.data.counts.active > 0
      ? formatTabCount(agentsQuery.data.counts.active)
      : undefined;
  const schedulesBadgeCount =
    (schedulesQuery.data?.schedules.length ?? 0) + (schedulesQuery.data?.drafts.length ?? 0);
  const artifactsCount = artifactsQuery.data?.length ?? 0;
  const openWorkItemsCount = useMemo(
    () =>
      (workItemsQuery.data?.workItems ?? []).filter(
        (item) => item.status !== "verified_done" && item.status !== "dropped_by_user",
      ).length,
    [workItemsQuery.data?.workItems],
  );

  const tabs: { id: RightTab; label: string; icon: LucideIcon; count?: string }[] = [
    ...(hasPmWorkTasksTab
      ? [
          {
            id: "work-tasks" as const,
            label:
              pmWorkTaskCount > 0
                ? locale === "ko"
                  ? "작업 목록"
                  : "Work tasks"
                : locale === "ko"
                  ? "팀 현황"
                  : "Team",
            icon: ListChecks,
            ...(pmWorkTaskCount > 0 ? { count: formatTabCount(pmWorkTaskCount) } : {}),
          },
        ]
      : []),
    ...(agentsCapable && client.kind === "http"
      ? [
          {
            id: "agents" as const,
            label: locale === "ko" ? "에이전트" : "Agents",
            icon: Bot,
            ...(agentsTabBadge ? { count: agentsTabBadge } : {}),
          },
        ]
      : []),
    ...(schedulesCapable && client.kind === "http"
      ? [
          {
            id: "schedules" as const,
            label: locale === "ko" ? "스레드 자동화" : "Schedules",
            icon: CalendarClock,
            ...(schedulesBadgeCount > 0 ? { count: formatTabCount(schedulesBadgeCount) } : {}),
          },
        ]
      : []),
    {
      id: "diff",
      label: locale === "ko" ? "변경 파일" : "Changed files",
      icon: FileDiff,
      ...(modifiedCount > 0 ? { count: formatTabCount(modifiedCount) } : {}),
    },
    { id: "files", label: locale === "ko" ? "폴더" : "Files", icon: Files },
    {
      id: "artifacts",
      label: locale === "ko" ? "결과" : "Results",
      icon: FileOutput,
      ...(artifactsCount > 0 ? { count: formatTabCount(artifactsCount) } : {}),
    },
    {
      id: "work-items",
      label: locale === "ko" ? "할 일" : "To-do",
      icon: ListChecks,
      ...(openWorkItemsCount > 0 ? { count: formatTabCount(openWorkItemsCount) } : {}),
    },
    { id: "browser", label: locale === "ko" ? "브라우저" : "Browser", icon: Globe },
    { id: "github", label: locale === "ko" ? "이슈 · PR" : "Issue / PR", icon: GitPullRequest },
    { id: "details", label: locale === "ko" ? "세부 정보" : "Details", icon: Info },
  ];

  const showSessionTabs =
    hasWorkbench || (hasDiffAndDetails && (!showSideChat || tab !== "side-chat"));
  const visibleTabs = hasWorkbench
    ? tabs
    : showSessionTabs
      ? tabs.filter(
          (item) =>
            item.id === "work-tasks" ||
            item.id === "agents" ||
            item.id === "schedules" ||
            item.id === "diff" ||
            item.id === "details",
        )
      : hasPmWorkTasksTab
        ? tabs.filter(
            (item) =>
              item.id === "work-tasks" ||
              item.id === "agents" ||
              item.id === "schedules" ||
              (item.id === "details" &&
                session?.role === "pm" &&
                Boolean(session.branch || session.scope.paths?.length)),
          )
        : (agentsCapable || schedulesCapable) && client.kind === "http"
          ? tabs.filter((item) => item.id === "agents" || item.id === "schedules")
          : [];
  const explicitTabSelected =
    rightTabSelectedForSessionId === sessionId ||
    (pendingExternalRightTab && activeRightSessionId === null);
  const preferWorkTasks =
    hasPmWorkTasksTab &&
    !explicitTabSelected &&
    (session?.role === "pm" || isWorkTaskSession(session));
  const validTab = preferWorkTasks
    ? "work-tasks"
    : visibleTabs.some((item) => item.id === tab)
      ? tab
      : hasPmWorkTasksTab
        ? "work-tasks"
        : hasDiffAndDetails
          ? "diff"
          : (visibleTabs[0]?.id ?? "details");
  const hasOtherTabs = hasDiffAndDetails || hasPmWorkTasksTab || visibleTabs.length > 0;
  const active =
    tab === "thread" && showChild
      ? "thread"
      : showSideChat && (!hasOtherTabs || tab === "side-chat")
        ? "side-chat"
        : !hasOtherTabs && showChild
          ? "thread"
          : validTab;

  const pinBrowserToPip = () => {
    const canvas = bodyRef.current?.querySelector<HTMLCanvasElement>(
      '[data-testid="browser-panel"] canvas',
    );
    let previewUrl: string | undefined;
    try {
      const captured = canvas?.toDataURL("image/png");
      if (captured && captured.length > 32) previewUrl = captured;
    } catch {
      previewUrl = undefined;
    }
    const activeTabTitle =
      bodyRef.current
        ?.querySelector('[data-testid="browser-panel"] [role="tab"][aria-selected="true"]')
        ?.textContent?.trim() || undefined;
    setPip({
      id: `browser:${sessionId}`,
      sessionId,
      name: activeTabTitle || (locale === "ko" ? "브라우저" : "Browser"),
      kind: "browser",
      previewUrl,
    });
    togglePanel(false, sessionId);
  };

  const activeTitle =
    active === "side-chat"
      ? t("sideChat.title")
      : active === "thread"
        ? locale === "ko"
          ? "서브에이전트"
          : "Subagent"
        : (tabs.find((item) => item.id === active)?.label ??
          (locale === "ko" ? "세부 정보" : "Details"));

  const scrollKey = `${sessionId}:${active}`;
  const skipScrollRestore = active === "thread" || active === "side-chat" || active === "browser";
  const observeBrowser = useCallback(
    (node: HTMLDivElement | null) => {
      bodyRef.current = node;
      if (!node) return;
      const sync = () =>
        setBrowserOpen(Boolean(node.querySelector('[data-testid="browser-panel"]')));
      sync();
      if (skipScrollRestore) {
        const observer =
          typeof MutationObserver !== "undefined" ? new MutationObserver(() => sync()) : null;
        observer?.observe(node, { childList: true, subtree: true });
        return () => observer?.disconnect();
      }
      const initialized = new WeakSet<HTMLElement>();
      const pending = new Map<HTMLElement, { target: number; maxScroll: number }>();
      const programmaticTop = new Map<HTMLElement, number>();
      const keyFor = (el: HTMLElement) => {
        const marker = el.getAttribute("data-panel-scroll");
        return marker ? `${scrollKey}:${marker}` : null;
      };
      const applyToElement = (el: HTMLElement) => {
        const key = keyFor(el);
        if (!key) return;
        const target = rightPanelScrollPositions.get(key) ?? 0;
        if (!initialized.has(el)) {
          initialized.add(el);
          el.scrollTop = target;
          programmaticTop.set(el, el.scrollTop);
          if (target > 0 && Math.abs(el.scrollTop - target) > 1) {
            pending.set(el, {
              target,
              maxScroll: Math.max(0, el.scrollHeight - el.clientHeight),
            });
          } else {
            pending.delete(el);
          }
          return;
        }
        const entry = pending.get(el);
        if (!entry) return;
        const nextMax = Math.max(0, el.scrollHeight - el.clientHeight);
        if (nextMax <= entry.maxScroll && nextMax < entry.target) return;
        el.scrollTop = entry.target;
        programmaticTop.set(el, el.scrollTop);
        if (Math.abs(el.scrollTop - entry.target) <= 1) {
          pending.delete(el);
        } else {
          pending.set(el, { target: entry.target, maxScroll: nextMax });
        }
      };
      const applyAll = () => {
        for (const el of findPanelScrollContainers(node)) {
          applyToElement(el);
        }
      };
      const cancelPending = (event: Event) => {
        const raw = event.target;
        if (!(raw instanceof Element) || !node.contains(raw)) return;
        const container = raw.closest<HTMLElement>("[data-panel-scroll]");
        if (!container || !node.contains(container)) return;
        if (event.type === "keydown") {
          const key = (event as KeyboardEvent).key;
          if (
            key !== "ArrowDown" &&
            key !== "ArrowUp" &&
            key !== "PageDown" &&
            key !== "PageUp" &&
            key !== "Home" &&
            key !== "End" &&
            key !== " "
          ) {
            return;
          }
        }
        pending.delete(container);
      };
      const onScroll = (event: Event) => {
        const target = event.target;
        if (!(target instanceof HTMLElement) || !node.contains(target)) return;
        const key = keyFor(target);
        if (!key) return;
        const pendingEntry = pending.get(target);
        const expected = programmaticTop.get(target);
        if (pendingEntry) {
          if (expected !== undefined && Math.abs(target.scrollTop - expected) <= 1) return;
          pending.delete(target);
          programmaticTop.delete(target);
          saveRightPanelScroll(key, target.scrollTop);
          return;
        }
        if (expected !== undefined && Math.abs(target.scrollTop - expected) <= 1) {
          programmaticTop.delete(target);
          return;
        }
        programmaticTop.delete(target);
        saveRightPanelScroll(key, target.scrollTop);
      };
      node.addEventListener("scroll", onScroll, { capture: true, passive: true });
      node.addEventListener("wheel", cancelPending, { capture: true, passive: true });
      node.addEventListener("pointerdown", cancelPending, { capture: true, passive: true });
      node.addEventListener("touchstart", cancelPending, { capture: true, passive: true });
      node.addEventListener("keydown", cancelPending, { capture: true });
      applyAll();
      let raf: number | null = null;
      if (typeof requestAnimationFrame === "function") {
        raf = requestAnimationFrame(applyAll);
      }
      const observer =
        typeof MutationObserver !== "undefined"
          ? new MutationObserver(() => {
              sync();
              applyAll();
            })
          : null;
      observer?.observe(node, { childList: true, subtree: true });
      return () => {
        node.removeEventListener("scroll", onScroll, true);
        node.removeEventListener("wheel", cancelPending, true);
        node.removeEventListener("pointerdown", cancelPending, true);
        node.removeEventListener("touchstart", cancelPending, true);
        node.removeEventListener("keydown", cancelPending, true);
        if (raf !== null && typeof cancelAnimationFrame === "function") {
          cancelAnimationFrame(raf);
        }
        observer?.disconnect();
      };
    },
    [scrollKey, skipScrollRestore],
  );

  const resultScreen =
    fullScreenResults && (active === "artifacts" || (active === "files" && fileFullScreenHere));
  const fullScreen = mobileFullScreen || resultScreen;
  const hasHeaderTabs = showSideChat || showChild || visibleTabs.length > 0;
  const dockStatusLabel = session
    ? `${t(`details.status.${session.status}`)}${session.archivedAt ? t("thread.archivedSuffix") : ""}`
    : null;
  return (
    <NaraDock
      title={activeTitle}
      wide={wide}
      fill={fill}
      mobileFullScreen={fullScreen}
      onToggleWide={onToggleWide}
      onClose={fullScreen || allowCloseButton ? () => togglePanel(false, sessionId) : undefined}
      closeLabel={
        resultScreen
          ? t("executionComputer.back")
          : mobileFullScreen
            ? t("search.back")
            : locale === "ko"
              ? "패널 닫기"
              : "Close panel"
      }
      wideLabel={locale === "ko" ? "옆 칸 넓게 보기" : "Widen side panel"}
      narrowLabel={locale === "ko" ? "옆 칸 좁게 보기" : "Narrow side panel"}
      className="bg-[var(--s1)]"
      headerContent={
        hasHeaderTabs ? (
          <div
            className="flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto scroll-thin"
            role="tablist"
          >
            {showSideChat && (
              <TabButton
                active={active === "side-chat"}
                onClick={() => selectTab("side-chat")}
                icon={MessageSquareText}
                label={t("sideChat.title")}
              />
            )}
            {showChild && (
              <TabButton
                active={active === "thread"}
                onClick={() => selectTab("thread")}
                icon={Bot}
                label={locale === "ko" ? "서브에이전트" : "Subagent"}
              />
            )}
            {visibleTabs.map((item) => (
              <TabButton
                key={item.id}
                active={active === item.id}
                onClick={() => selectTab(item.id)}
                icon={item.icon}
                label={item.label}
                count={item.count}
                compact={typeof width === "number" && width < 470}
              />
            ))}
          </div>
        ) : undefined
      }
      headerActions={
        active === "browser" && hasWorkbench && canPinPip && browserOpen ? (
          <button
            type="button"
            onClick={pinBrowserToPip}
            aria-label={locale === "ko" ? "작은 화면으로 보기" : "Pin to mini view"}
            data-testid="nara-pin-pip"
            className="nara-focus-inset grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            <PictureInPicture2 className="size-3.5" aria-hidden="true" />
          </button>
        ) : undefined
      }
    >
      <div className="flex h-full min-h-0 flex-col">
        {dockStatusLabel && (
          <div
            data-testid="overview-session-status"
            className="mx-[var(--s3u)] mt-[var(--s2u)] flex min-h-8 items-center justify-between gap-2 rounded-[var(--r-md)] bg-[var(--hov)] px-2 py-1 text-[length:var(--t-2xs)]"
          >
            <span className="text-[var(--fg3)]">{locale === "ko" ? "상태" : "Status"}</span>
            <span className="truncate font-medium text-[var(--fg)]">{dockStatusLabel}</span>
          </div>
        )}
        <HostLocationRow
          projectId={session?.projectId ?? undefined}
          sessionId={sessionId}
          className="px-[var(--s3u)] pt-[var(--s2u)]"
        />
        <div ref={observeBrowser} className="relative flex min-h-0 flex-1 flex-col">
          {active === "work-tasks" && pmWorkParentId && (
            <div
              data-panel-scroll="work-tasks"
              className="min-h-0 flex-1 overflow-y-auto p-3 scroll-thin"
            >
              <PmWorkTasksPanel
                sessionId={pmWorkParentId}
                activeTaskSessionId={isWorkTaskSession(session) ? sessionId : undefined}
                variant="rail"
                hideHeading
              />
            </div>
          )}
          {active === "agents" && agentsCapable && (
            <SessionAgentsPanel
              key={sessionId}
              sessionId={sessionId}
              onClosePanel={() => togglePanel(false, sessionId)}
            />
          )}
          {active === "schedules" && schedulesCapable && (
            <SessionSchedulesPanel key={sessionId} sessionId={sessionId} />
          )}
          {active === "diff" && hasDiffAndDetails && <DiffPanel sessionId={sessionId} />}
          {active === "files" && hasWorkbench && <FilesPanel sessionId={sessionId} />}
          {active === "artifacts" && hasWorkbench && (
            <ArtifactsPanel key={sessionId} sessionId={sessionId} />
          )}
          {active === "work-items" && hasWorkbench && (
            <WorkItemsPanel key={sessionId} sessionId={sessionId} />
          )}
          {active === "browser" && hasWorkbench && <BrowserPanel sessionId={sessionId} />}
          {active === "github" && hasWorkbench && <GitHubPanel sessionId={sessionId} />}
          {active === "details" && session && <DetailsPanel session={session} />}
          {active === "thread" && showChild && child && (
            <ChildThreadPanel
              key={`${child.threadId}:${child.focusItemId ?? ""}`}
              sessionId={sessionId}
              threadId={child.threadId}
              focusItemId={child.focusItemId}
            />
          )}
          {active === "side-chat" && showSideChat && sideChat && (
            <SideChatPanel
              key={sideChat.sessionId}
              sessionId={sideChat.sessionId}
              onClose={() => {
                closeSideChat();
                noteClosed(sessionId, openedSideChat);
              }}
            />
          )}
        </div>
      </div>
    </NaraDock>
  );
}

function keepTabVisible(button: HTMLButtonElement | null) {
  const list = button?.parentElement;
  if (!button || !list) return;

  const observer = new ResizeObserver(() => {
    if (list.scrollWidth <= list.clientWidth) return;
    const bounds = list.getBoundingClientRect();
    const tab = button.getBoundingClientRect();
    if (tab.left < bounds.left) list.scrollLeft += Math.floor(tab.left - bounds.left);
    else if (tab.right > bounds.right) list.scrollLeft += Math.ceil(tab.right - bounds.right);
  });
  observer.observe(list);
  for (const tab of list.children) observer.observe(tab);
  return () => observer.disconnect();
}

function TabButton({
  active,
  onClick,
  icon: Icon,
  label,
  count,
  compact,
}: {
  active: boolean;
  onClick: () => void;
  icon: LucideIcon;
  label: string;
  count?: string;
  compact?: boolean;
}) {
  return (
    <button
      type="button"
      role="tab"
      ref={active ? keepTabVisible : undefined}
      aria-selected={active}
      aria-label={label}
      title={label}
      onClick={onClick}
      className={cn(
        "nara-focus-inset flex h-7 shrink-0 items-center gap-1 rounded-[var(--r-md)] px-1.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] pointer-coarse:min-h-11",
        active && "bg-[var(--sel)] text-[var(--fg)]",
      )}
    >
      <Icon className="size-3.5" />
      {(!compact || active) && <span>{label}</span>}
      {count && (
        <span
          aria-hidden="true"
          className="rounded-[var(--r-pill)] bg-[var(--s3)] px-1.5 font-mono text-[length:var(--t-2xs)] leading-4 text-[var(--fg2)] tabular-nums"
        >
          {count}
        </span>
      )}
    </button>
  );
}
