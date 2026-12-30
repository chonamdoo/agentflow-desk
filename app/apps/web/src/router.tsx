import { TranscriptSearchRole } from "@codeden/contracts";
import {
  type AsyncRouteComponent,
  createRootRoute,
  createRoute,
  createRouter,
  ErrorComponent,
  type ErrorComponentProps,
  lazyRouteComponent,
  Outlet,
  type RouterHistory,
  redirect,
} from "@tanstack/react-router";
import type { ReactNode } from "react";
import { PanelLoading, ReloadPrompt } from "@/components/common/lazy-component";
import { type ConnectionsTab, isConnectionsTab } from "@/components/connections/connections-model";
import { FactoryGuideHost } from "@/components/factory/factory-guide-host";
import { AppShell } from "@/components/shell/app-shell";
import { AppToaster } from "@/components/shell/app-toaster";
import { UnauthorizedScreen } from "@/components/shell/unauthorized";
import type { StudioHubTab } from "@/components/studios/studio-hub";
import { isChunkLoadError } from "@/lib/chunk-error";
import { AGENT_TABS, type AgentTab } from "@/routes/agent-tabs";
import type { AutomationsTab } from "@/routes/automations";
import type { HealthStudioTab } from "@/routes/health-studio";
import type { ProjectTab } from "@/routes/project";
import { expirePendingComposerFocusForPath } from "@/stores/composer";
import { expireReloadFocus } from "@/stores/composer-reload-focus";
import { useConnectionStore } from "@/stores/connection";

/*
 * Every page loads from its own chunk, so the first load downloads only the shell and the page
 * it opens; heavy libraries go further, behind `@/components/on-demand` (see apps/web/README.md).
 * A chunk that fails to load after an update reloads the app once, then shows a reload prompt.
 */
const AgentsPage = lazyRouteComponent(() => import("@/routes/agents"), "AgentsPage");
const AutomationPage = lazyRouteComponent(() => import("@/routes/automation"), "AutomationPage");
const NewAutomationPage = lazyRouteComponent(
  () => import("@/routes/automation-new"),
  "NewAutomationPage",
);
const AutomationsPage = lazyRouteComponent(() => import("@/routes/automations"), "AutomationsPage");
const BotsPage = lazyRouteComponent(() => import("@/routes/bots"), "BotsPage");
const FactoryItemPage = lazyRouteComponent(
  () => import("@/routes/factory-item"),
  "FactoryItemPage",
);
const FactoryViewPage = lazyRouteComponent(
  () => import("@/routes/factory-view"),
  "FactoryViewPage",
);
const HealthStudioPage = lazyRouteComponent(
  () => import("@/routes/health-studio"),
  "HealthStudioPage",
);
const InboxPage = lazyRouteComponent(() => import("@/routes/inbox"), "InboxPage");
const IncidentsPage = lazyRouteComponent(() => import("@/routes/incidents"), "IncidentsPage");
const LastConversationPage = lazyRouteComponent(
  () => import("@/routes/last-conversation"),
  "LastConversationPage",
);
const NewSessionPage = lazyRouteComponent(() => import("@/routes/new-session"), "NewSessionPage");
const ProjectlessNewSessionPage = lazyRouteComponent(
  () => import("@/routes/new-session"),
  "ProjectlessNewSessionPage",
);
const ProjectPage = lazyRouteComponent(() => import("@/routes/project"), "ProjectPage");
const ProjectsListPage = lazyRouteComponent(() => import("@/routes/projects"), "ProjectsListPage");
const ReportsPage = lazyRouteComponent(() => import("@/routes/reports"), "ReportsPage");
const SchedulesPage = lazyRouteComponent(() => import("@/routes/schedules"), "SchedulesPage");
const SearchPage = lazyRouteComponent(() => import("@/routes/search"), "SearchPage");
const SessionPage = lazyRouteComponent(() => import("@/routes/session"), "SessionPage");
const SettingsPage = lazyRouteComponent(() => import("@/routes/settings"), "SettingsPage");
const SetupPage = lazyRouteComponent(() => import("@/routes/setup"), "SetupPage");
const StudiosPage = lazyRouteComponent(() => import("@/routes/studios"), "StudiosPage");
const ThinkPage = lazyRouteComponent(() => import("@/routes/think"), "ThinkPage");
const ProjectReviewPage = lazyRouteComponent(
  () => import("@/routes/project-review"),
  "ProjectReviewPage",
);
const VisionPage = lazyRouteComponent(() => import("@/routes/vision"), "VisionPage");

/**
 * A route component that renders the lazy `page` with the route's params. Passing on the page's
 * `preload` lets the router fetch its chunk before it shows the route (the current page stays up
 * meanwhile) and when a link to it is hovered or focused (`defaultPreload: "intent"`).
 */
function withPage(
  page: Pick<AsyncRouteComponent<never>, "preload">,
  component: () => ReactNode,
): AsyncRouteComponent<object> {
  return Object.assign(component, { preload: async () => page.preload?.() });
}

/** A page that failed to render; a chunk that couldn't be fetched offers a reload. */
function RouteError({ error }: ErrorComponentProps) {
  return isChunkLoadError(error) ? <ReloadPrompt /> : <ErrorComponent error={error} />;
}

function Root() {
  const auth = useConnectionStore((s) => s.auth);
  if (auth === "unauthorized") return <UnauthorizedScreen />;
  return (
    <>
      <Outlet />
      <AppToaster />
      <FactoryGuideHost />
    </>
  );
}

const rootRoute = createRootRoute({ component: Root });

const shell = createRoute({ getParentRoute: () => rootRoute, id: "shell", component: AppShell });

const text = (v: unknown): string | undefined => (typeof v === "string" && v ? v : undefined);

const sessionRoute = createRoute({
  getParentRoute: () => shell,
  path: "/sessions/$sessionId",
  // A transcript search hit: `?item=` opens the transcript at this item; `thread` and
  // `threadItem` also open a subagent's thread beside it at that item.
  validateSearch: (
    s: Record<string, unknown>,
  ): { item?: string; thread?: string; threadItem?: string } => {
    const [item, thread, threadItem] = [text(s.item), text(s.thread), text(s.threadItem)];
    return {
      ...(item ? { item } : {}),
      ...(thread && threadItem ? { thread, threadItem } : {}),
    };
  },
  component: withPage(SessionPage, function Session() {
    const { sessionId } = sessionRoute.useParams();
    const { item, thread, threadItem } = sessionRoute.useSearch();
    return (
      <SessionPage
        sessionId={sessionId}
        focusItemId={item}
        focusThread={thread && threadItem ? { threadId: thread, itemId: threadItem } : undefined}
      />
    );
  }),
});

const searchRoute = createRoute({
  getParentRoute: () => shell,
  path: "/search",
  // `archived=false` leaves out archived sessions (they are included by default).
  validateSearch: (
    s: Record<string, unknown>,
  ): {
    q?: string;
    project?: string;
    role?: TranscriptSearchRole;
    archived?: false;
    speaker?: "owner";
    status?: "running" | "waiting" | "unread";
    provider?: string;
  } => {
    const role = TranscriptSearchRole.safeParse(s.role);
    const status =
      s.status === "running" || s.status === "waiting" || s.status === "unread"
        ? s.status
        : undefined;
    return {
      ...(text(s.q) ? { q: text(s.q) } : {}),
      ...(text(s.project) ? { project: text(s.project) } : {}),
      ...(role.success ? { role: role.data } : {}),
      ...(s.archived === false || s.archived === "false" ? { archived: false as const } : {}),
      ...(s.speaker === "owner" ? { speaker: "owner" as const } : {}),
      ...(status ? { status } : {}),
      ...(text(s.provider) ? { provider: text(s.provider) } : {}),
    };
  },
  component: withPage(SearchPage, function Search() {
    const { q, project, role, archived, speaker, status, provider } = searchRoute.useSearch();
    return (
      <SearchPage
        q={q ?? ""}
        filters={{
          projectId: project,
          role,
          includeArchived: archived !== false,
          speaker,
          status,
          provider,
        }}
      />
    );
  }),
});

const projectRoute = createRoute({
  getParentRoute: () => shell,
  path: "/projects/$projectId",
  validateSearch: (
    s: Record<string, unknown>,
  ): { newSession?: boolean; tab?: ProjectTab; archived?: boolean } => ({
    ...(s.newSession ? { newSession: true } : {}),
    ...(s.tab === "chat" ||
    s.tab === "work" ||
    s.tab === "github" ||
    s.tab === "settings" ||
    s.tab === "overview"
      ? { tab: s.tab }
      : {}),
    ...(s.archived ? { archived: true } : {}),
  }),
  beforeLoad: ({ search, params }) => {
    if (search.newSession) {
      throw redirect({ to: "/projects/$projectId/new", params, replace: true });
    }
  },
  component: withPage(ProjectPage, function Project() {
    const { projectId } = projectRoute.useParams();
    const { tab, archived } = projectRoute.useSearch();
    const resolvedTab: ProjectTab = tab ?? (archived ? "work" : "chat");
    return (
      <ProjectPage
        key={projectId}
        projectId={projectId}
        tab={resolvedTab}
        sessionView={archived ? "archived" : "active"}
      />
    );
  }),
});

const newSessionRoute = createRoute({
  getParentRoute: () => shell,
  path: "/projects/$projectId/new",
  component: withPage(NewSessionPage, function NewSession() {
    const { projectId } = newSessionRoute.useParams();
    return <NewSessionPage key={projectId} projectId={projectId} />;
  }),
});

const pmRoute = createRoute({
  getParentRoute: () => shell,
  path: "/projects/$projectId/pm",
  component: withPage(ProjectPage, function Pm() {
    const { projectId } = pmRoute.useParams();
    return (
      <ProjectPage key={projectId} projectId={projectId} tab="chat" sessionView="active" focusPm />
    );
  }),
});

const AUTOMATION_TABS: AutomationsTab[] = ["automations", "runs", "templates"];
const automationsRoute = createRoute({
  getParentRoute: () => shell,
  path: "/projects/$projectId/automations",
  validateSearch: (s: Record<string, unknown>): { tab?: AutomationsTab } =>
    AUTOMATION_TABS.includes(s.tab as AutomationsTab) && s.tab !== "automations"
      ? { tab: s.tab as AutomationsTab }
      : {},
  component: withPage(AutomationsPage, function Automations() {
    const { projectId } = automationsRoute.useParams();
    const { tab } = automationsRoute.useSearch();
    return <AutomationsPage key={projectId} projectId={projectId} tab={tab ?? "automations"} />;
  }),
});

const newAutomationRoute = createRoute({
  getParentRoute: () => shell,
  path: "/projects/$projectId/automations/new",
  // Prefilled from a template (`?template=`) or from a session (`?session=`, "Make an automation…").
  validateSearch: (s: Record<string, unknown>): { template?: string; session?: string } => ({
    ...(typeof s.template === "string" && s.template ? { template: s.template } : {}),
    ...(typeof s.session === "string" && s.session ? { session: s.session } : {}),
  }),
  component: withPage(NewAutomationPage, function NewAutomation() {
    const { projectId } = newAutomationRoute.useParams();
    const { template, session } = newAutomationRoute.useSearch();
    return (
      <NewAutomationPage
        key={`${projectId}:${template ?? ""}:${session ?? ""}`}
        projectId={projectId}
        templateId={session ? undefined : template}
        sessionId={session}
      />
    );
  }),
});

const automationRoute = createRoute({
  getParentRoute: () => shell,
  path: "/projects/$projectId/automations/$automationId",
  component: withPage(AutomationPage, function AutomationDetail() {
    const { projectId, automationId } = automationRoute.useParams();
    return <AutomationPage key={automationId} projectId={projectId} automationId={automationId} />;
  }),
});

const factoryItemRoute = createRoute({
  getParentRoute: () => shell,
  path: "/projects/$projectId/factory/$itemId",
  component: withPage(FactoryItemPage, function FactoryItemDetail() {
    const { projectId, itemId } = factoryItemRoute.useParams();
    return <FactoryItemPage key={itemId} projectId={projectId} itemId={itemId} />;
  }),
});

/**
 * The Factory view: full screen, outside the app shell (no sidebar or side panels), so it can be
 * kept open on a second screen. Its static `view` segment ranks above `factory/$itemId`.
 */
const factoryViewRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/projects/$projectId/factory/view",
  component: withPage(FactoryViewPage, function FactoryView() {
    const { projectId } = factoryViewRoute.useParams();
    return <FactoryViewPage key={projectId} projectId={projectId} />;
  }),
});

const projectReviewRoute = createRoute({
  getParentRoute: () => shell,
  path: "/projects/$projectId/review",
  component: withPage(ProjectReviewPage, function ProjectReview() {
    const { projectId } = projectReviewRoute.useParams();
    return <ProjectReviewPage key={projectId} projectId={projectId} />;
  }),
});

const visionRoute = createRoute({
  getParentRoute: () => shell,
  path: "/projects/$projectId/vision",
  component: withPage(VisionPage, function Vision() {
    const { projectId } = visionRoute.useParams();
    return <VisionPage key={projectId} projectId={projectId} />;
  }),
});

const settingsSectionRoute = createRoute({
  getParentRoute: () => shell,
  path: "/settings/$section",
  validateSearch: (
    s: Record<string, unknown>,
  ): {
    tab?: "accounts" | "cli-updates" | ConnectionsTab;
    bot?: string;
    routine?: string;
  } => {
    const out: {
      tab?: "accounts" | "cli-updates" | ConnectionsTab;
      bot?: string;
      routine?: string;
    } = {};
    if (s.tab === "cli-updates" || s.tab === "accounts" || isConnectionsTab(s.tab)) {
      out.tab = s.tab;
    }
    const bot = text(s.bot);
    const routine = text(s.routine);
    if (bot) out.bot = bot;
    if (routine) out.routine = routine;
    return out;
  },
  component: withPage(SettingsPage, function Settings() {
    const { section } = settingsSectionRoute.useParams();
    const { tab, bot, routine } = settingsSectionRoute.useSearch();
    return (
      <SettingsPage
        section={section}
        providerTab={tab === "accounts" || tab === "cli-updates" ? tab : undefined}
        connectionsTab={isConnectionsTab(tab) ? tab : undefined}
        scheduleBotId={bot}
        scheduleRoutineId={routine}
      />
    );
  }),
});

const agentsRoute = createRoute({
  getParentRoute: () => shell,
  path: "/agents",
  validateSearch: (s: Record<string, unknown>): { tab?: AgentTab; project?: string } => ({
    tab: AGENT_TABS.some((t) => t.id === s.tab) ? (s.tab as AgentTab) : undefined,
    project: typeof s.project === "string" ? s.project : undefined,
  }),
  component: withPage(AgentsPage, function Agents() {
    const { tab, project } = agentsRoute.useSearch();
    return <AgentsPage tab={tab ?? "memory"} projectId={project ?? null} />;
  }),
});

const inboxRoute = createRoute({
  getParentRoute: () => shell,
  path: "/inbox",
  // `?item=` scrolls that item into view (a toast's Open).
  validateSearch: (s: Record<string, unknown>): { item?: string } =>
    typeof s.item === "string" && s.item ? { item: s.item } : {},
  component: withPage(InboxPage, function Inbox() {
    const { item } = inboxRoute.useSearch();
    return <InboxPage focusItemId={item} />;
  }),
});

const reportsRoute = createRoute({
  getParentRoute: () => shell,
  path: "/reports",
  validateSearch: (s: Record<string, unknown>): { project?: string } =>
    typeof s.project === "string" ? { project: s.project } : {},
  component: withPage(ReportsPage, function Reports() {
    const { project } = reportsRoute.useSearch();
    return <ReportsPage key={project ?? "all"} projectId={project} />;
  }),
});

const usageRoute = createRoute({
  getParentRoute: () => shell,
  path: "/usage",
  component: function UsageOverlayRoute() {
    return null;
  },
});

const botsRoute = createRoute({
  getParentRoute: () => shell,
  path: "/bots",
  validateSearch: (s: Record<string, unknown>): { create?: boolean; room?: string } => ({
    ...(s.create === true || s.create === "1" || s.create === "true" ? { create: true } : {}),
    ...(text(s.room) ? { room: text(s.room) } : {}),
  }),
  component: withPage(BotsPage, function Bots() {
    const { create, room } = botsRoute.useSearch();
    return <BotsPage initialOpenCreate={create} routeRoomId={room} />;
  }),
});

const botDetailRoute = createRoute({
  getParentRoute: () => shell,
  path: "/bots/$botId",
  validateSearch: (s: Record<string, unknown>): { settings?: boolean } => ({
    ...(s.settings === true || s.settings === "1" || s.settings === "true"
      ? { settings: true }
      : {}),
  }),
  component: withPage(BotsPage, function BotDetail() {
    const { botId } = botDetailRoute.useParams();
    const { settings } = botDetailRoute.useSearch();
    return <BotsPage routeBotId={botId} initialOpenSettings={settings} />;
  }),
});

const STUDIO_TABS: readonly StudioHubTab[] = ["studios", "recipes", "sessions", "vault", "hq"];
const studiosRoute = createRoute({
  getParentRoute: () => shell,
  path: "/studios",
  validateSearch: (s: Record<string, unknown>): { tab?: StudioHubTab } =>
    STUDIO_TABS.includes(s.tab as StudioHubTab) ? { tab: s.tab as StudioHubTab } : {},
  component: withPage(StudiosPage, function Studios() {
    const { tab } = studiosRoute.useSearch();
    return <StudiosPage initialTab={tab ?? "studios"} />;
  }),
});

const HEALTH_STUDIO_TABS: readonly HealthStudioTab[] = ["health", "repro", "hill-climb"];
const healthStudioRoute = createRoute({
  getParentRoute: () => shell,
  path: "/health-studio",
  validateSearch: (s: Record<string, unknown>): { tab?: HealthStudioTab } =>
    HEALTH_STUDIO_TABS.includes(s.tab as HealthStudioTab) ? { tab: s.tab as HealthStudioTab } : {},
  component: withPage(HealthStudioPage, function HealthStudio() {
    const { tab } = healthStudioRoute.useSearch();
    return <HealthStudioPage initialTab={tab ?? "health"} />;
  }),
});

const routeTree = rootRoute.addChildren([
  shell.addChildren([
    createRoute({ getParentRoute: () => shell, path: "/", component: LastConversationPage }),
    createRoute({
      getParentRoute: () => shell,
      path: "/new",
      component: ProjectlessNewSessionPage,
    }),
    createRoute({
      getParentRoute: () => shell,
      path: "/home",
      beforeLoad: () => {
        throw redirect({ to: "/", replace: true });
      },
    }),
    inboxRoute,
    createRoute({ getParentRoute: () => shell, path: "/think", component: ThinkPage }),
    createRoute({ getParentRoute: () => shell, path: "/incidents", component: IncidentsPage }),
    reportsRoute,
    usageRoute,
    searchRoute,
    sessionRoute,
    createRoute({
      getParentRoute: () => shell,
      path: "/projects",
      component: withPage(ProjectsListPage, function Projects() {
        return <ProjectsListPage />;
      }),
    }),
    projectRoute,
    newSessionRoute,
    pmRoute,
    automationsRoute,
    newAutomationRoute,
    automationRoute,
    factoryItemRoute,
    projectReviewRoute,
    visionRoute,
    createRoute({
      getParentRoute: () => shell,
      path: "/settings",
      component: withPage(SettingsPage, function SettingsIndex() {
        return <SettingsPage section="" isIndexRoute />;
      }),
    }),
    settingsSectionRoute,
    agentsRoute,
    botsRoute,
    botDetailRoute,
    studiosRoute,
    healthStudioRoute,
    createRoute({
      getParentRoute: () => shell,
      path: "/channels",
      beforeLoad: () => {
        throw redirect({
          to: "/settings/$section",
          params: { section: "connections" },
          search: { tab: "channels" },
          replace: true,
        });
      },
    }),
    createRoute({ getParentRoute: () => shell, path: "/schedules", component: SchedulesPage }),
  ]),
  createRoute({ getParentRoute: () => rootRoute, path: "/setup", component: SetupPage }),
  factoryViewRoute,
]);

export const createAppRouter = (history?: RouterHistory) => {
  const created = createRouter({
    routeTree,
    history,
    defaultPreload: "intent",
    // A page whose chunk takes longer than a second (a slow link) shows a spinner meanwhile.
    defaultPendingComponent: PanelLoading,
    defaultErrorComponent: RouteError,
  });
  created.subscribe("onBeforeNavigate", (event) => {
    if (event.fromLocation && event.pathChanged) {
      expireReloadFocus();
      expirePendingComposerFocusForPath(event.toLocation.pathname);
    }
  });
  return created;
};

export const router = createAppRouter();

declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}
