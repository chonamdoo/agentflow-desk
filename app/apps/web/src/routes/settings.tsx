import { CODEDEN_VERSION } from "@codeden/contracts";
import { Link, useNavigate, useRouter } from "@tanstack/react-router";
import {
  ArrowLeft,
  Bell,
  BookmarkCheck,
  Bot,
  Calendar,
  ChartColumnBig,
  ChevronRight,
  Cpu,
  DatabaseBackup,
  GitBranch,
  GitPullRequest,
  ImageIcon,
  Info,
  Keyboard,
  Link2,
  type LucideIcon,
  RefreshCw,
  Search,
  Settings2,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  X,
} from "lucide-react";
import {
  type CSSProperties,
  type MouseEvent,
  type ReactNode,
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { isImeComposingEvent } from "@/components/af/af-task-navigation";
import { AfWorkflowDialog } from "@/components/af/af-workflow-dialog";
import { ConnectionsHub } from "@/components/connections/connections-hub";
import { type ConnectionsTab, isConnectionsTab } from "@/components/connections/connections-model";
import type { BotOptionItem } from "@/components/mcp-marketplace/McpInstallDrawer";
import { useNaraSheetGuard } from "@/components/nara";
import { RecallMemorySettings } from "@/components/recall/recall-panels";
import { AutonomySettings } from "@/components/settings/autonomy-settings";
import { BotBackupsSettings } from "@/components/settings/bot-backups";
import { CodeReviewSettings } from "@/components/settings/code-review-settings";
import { McpRemoteRegistryHostsSettings } from "@/components/settings/mcp-remote-registry-hosts-settings";
import { PrivacySettings } from "@/components/settings/privacy-settings";
import { RealtimeDiagnosticsSection } from "@/components/settings/realtime-diagnostics";
import { RunnerDiagnosticsSection } from "@/components/settings/runner-diagnostics";
import { SchedulesSettings } from "@/components/settings/schedules-settings";
import {
  GeneralSettings,
  ProviderSettings,
  UtilitySettings,
} from "@/components/settings/sections-core";
import { GithubSettings } from "@/components/settings/sections-github";
import { ImageSettings } from "@/components/settings/sections-images";
import { NotificationSettings } from "@/components/settings/sections-media";
import { NetworkSettings } from "@/components/settings/sections-network";
import { VoiceSettings } from "@/components/settings/sections-voice";
import { ServerDeploymentSection } from "@/components/settings/server-deployment-card";
import { SettingRow, SettingsSection } from "@/components/settings/settings-ui";
import { SettingsShortcuts } from "@/components/settings/shortcuts-section";
import { SkillEvaluationSettings } from "@/components/settings/skill-evaluation";
import { UpdateCheck } from "@/components/settings/update-check";
import { UpdateModeSummaryRow } from "@/components/settings/update-mode";
import { UsageSettings } from "@/components/settings/usage-settings";
import { WebUpdateSection } from "@/components/settings/web-update-card";
import { ProviderCliUpdatePanel } from "@/components/setup/provider-cli-update-panel";
import { HostDisconnectBanner } from "@/components/shell/host-mode-banner";
import { Logo } from "@/components/shell/logo";
import { LIVE_BOTS, useSidebarBots } from "@/components/shell/sidebar/sidebar-bots";
import { useConfirmedUpdateNotice } from "@/components/shell/sidebar/sidebar-update-notice";
import { Button } from "@/components/ui/button";
import { UpdateNoticeDot } from "@/components/ui/design-system";
import { isMockMode } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData, useSnapshotData } from "@/lib/queries";
import { sidebarPalette } from "@/lib/shell-metrics";
import { useVisibleSelection } from "@/lib/use-visible-selection";
import { cn } from "@/lib/utils";

function CodingWorkflowSettingsCard() {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const projects = useSnapshotData((s) => s.projects, []);
  const afProjects = useSnapshotData((s) => s.af?.projects, []);
  const activeProjects = projects.filter((p) => !p.archivedAt);
  const projectOptions =
    afProjects && afProjects.length > 0
      ? afProjects.map((p) => ({
          id: p.id,
          name: activeProjects.find((ap) => ap.id === p.id)?.name ?? p.id,
        }))
      : activeProjects.map((p) => ({ id: p.id, name: p.name }));
  const [selectedProjectId, setSelectedProjectId] = useState<string>("");
  const [workflowOpen, setWorkflowOpen] = useState(false);
  const targetProjectId = selectedProjectId || projectOptions[0]?.id || "";

  return (
    <SettingsSection
      title={isKo ? "코딩 작업 흐름" : "Coding workflows"}
      description={
        isKo
          ? "저장소별 코딩 작업 단계와 분기 조건을 확인하고 사용자 정의 작업 흐름을 편집합니다."
          : "Inspect coding steps and branch conditions per repository and edit custom workflows."
      }
      testId="settings-coding-workflow-card"
    >
      <SettingRow
        label={isKo ? "작업 흐름 편집" : "Edit workflows"}
        help={
          isKo
            ? "변경한 작업 흐름은 다음 작업부터 적용되며 실행 중인 작업에는 영향을 주지 않습니다."
            : "Changes apply to the next run and do not affect tasks already in progress."
        }
      >
        <div className="flex flex-wrap items-center gap-2">
          {projectOptions.length > 1 && (
            <select
              aria-label={isKo ? "작업 흐름 대상 프로젝트" : "Workflow target project"}
              data-testid="settings-workflow-project-select"
              value={targetProjectId}
              onChange={(e) => setSelectedProjectId(e.target.value)}
              className="in nara-focus-inset h-8 px-2.5 text-xs outline-none"
            >
              {projectOptions.map((project) => (
                <option key={project.id} value={project.id}>
                  {project.name}
                </option>
              ))}
            </select>
          )}
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={!targetProjectId}
            data-testid="settings-edit-workflows-btn"
            onClick={() => setWorkflowOpen(true)}
          >
            <GitBranch className="mr-1.5 size-3.5" />
            {isKo ? "작업 흐름 편집" : "Edit workflows"}
          </Button>
        </div>
      </SettingRow>
      {workflowOpen && targetProjectId && (
        <AfWorkflowDialog
          open={workflowOpen}
          projectId={targetProjectId}
          onOpenChange={setWorkflowOpen}
        />
      )}
    </SettingsSection>
  );
}

function About() {
  // The server's version (the web bundle's constant may be older after a relabelled build).
  const version = useSnapshotData((s) => s.serverVersion ?? CODEDEN_VERSION, CODEDEN_VERSION);
  const { t } = useI18n();
  return (
    <SettingsSection title={t("settings.about.title")}>
      {/* A narrow card (a phone, a squeezed column): the logo above the text, which keeps the width. */}
      <div className="@container">
        <div className="flex flex-col items-start gap-3 p-5 @[30rem]:flex-row @[30rem]:items-center @[30rem]:gap-4">
          <Logo className="size-10 @[30rem]:size-12" />
          <div className="min-w-0">
            <div className="text-[length:var(--t-title)] font-semibold">
              Nara{" "}
              <span className="font-mono text-[length:var(--t-ui)] font-normal text-muted-foreground">
                v{version}
              </span>
            </div>
            <p className="mt-[var(--s0_5u)] text-[length:var(--t-ui)] text-muted-foreground">
              {t("settings.about.tagline")}
            </p>
            <p className="mt-1 text-2xs text-muted-foreground">
              {t("settings.about.noticesBefore")}{" "}
              <code className="font-mono">THIRD_PARTY_NOTICES.txt</code>{" "}
              {t("settings.about.noticesAfter")}
            </p>
            <UpdateCheck />
            {isMockMode && (
              <p className="mt-1 text-2xs text-status-waiting">{t("settings.about.mockBanner")}</p>
            )}
          </div>
        </div>
      </div>
      <UpdateModeSummaryRow />
    </SettingsSection>
  );
}

type SettingsGroupId = "personal" | "workspace" | "system" | "more";

type ProviderSettingsTab = "accounts" | "cli-updates";

interface SettingsSectionDef {
  id: string;
  group: SettingsGroupId;
  labelKey: MessageKey;
  headingKey?: MessageKey;
  descKey: MessageKey;
  keywords: string;
  icon: LucideIcon;
  render: (
    section: string,
    providerTab?: ProviderSettingsTab,
    connectionsTab?: ConnectionsTab,
    onConnectionsTabChange?: (tab: ConnectionsTab) => void,
    bots?: readonly BotOptionItem[],
    onOpenExternalBotRoom?: (roomId: string) => void,
    scheduleSelection?: { readonly botId?: string; readonly routineId?: string },
    onClearScheduleSelection?: () => void,
  ) => ReactNode;
}

interface SettingsCrossLink {
  to: "/bots" | "/agents" | "/incidents" | "/setup";
  group: SettingsGroupId;
  labelKey: MessageKey;
  keywords: string;
  icon: LucideIcon;
}

const GROUP_ORDER: { id: SettingsGroupId; labelKey: MessageKey }[] = [
  { id: "personal", labelKey: "settings.group.personal" },
  { id: "workspace", labelKey: "settings.group.workspace" },
  { id: "more", labelKey: "settings.group.more" },
  { id: "system", labelKey: "settings.group.system" },
];

const SECTIONS: SettingsSectionDef[] = [
  {
    id: "general",
    group: "personal",
    labelKey: "settings.nav.general",
    descKey: "settings.desc.general",
    keywords:
      "일반 테마 언어 다크 라이트 후속 재시도 워크트리 정지 작업 흐름 스킬 general theme language skill",
    icon: Settings2,
    render: () => (
      <>
        <div id="af-workflow">
          <CodingWorkflowSettingsCard />
        </div>
        <GeneralSettings />
      </>
    ),
  },
  {
    id: "notifications",
    group: "personal",
    labelKey: "settings.nav.notifications",
    descKey: "settings.desc.notifications",
    keywords:
      "알림 소리 조용한 시간 음성 받아쓰기 마이크 notifications sound quiet whisper voice dictation microphone",
    icon: Bell,
    render: (section) =>
      section === "voice" ? (
        <>
          <VoiceSettings />
          <NotificationSettings />
        </>
      ) : (
        <>
          <NotificationSettings />
          <VoiceSettings />
        </>
      ),
  },
  {
    id: "shortcuts",
    group: "personal",
    labelKey: "settings.nav.shortcuts",
    descKey: "settings.desc.shortcuts",
    keywords: "단축키 키보드 핫키 shortcuts keyboard hotkeys",
    icon: Keyboard,
    render: () => <SettingsShortcuts />,
  },
  {
    id: "privacy",
    group: "personal",
    labelKey: "settings.nav.privacy",
    descKey: "settings.desc.privacy",
    keywords:
      "개인정보 기기 권한 브라우저 권한 진단 미리보기 사용 통계 검색 범위 privacy permissions diagnostics telemetry search scope",
    icon: ShieldCheck,
    render: () => <PrivacySettings />,
  },
  {
    id: "connections",
    group: "more",
    labelKey: "settings.nav.connections",
    descKey: "settings.desc.connections",
    keywords:
      "연결 mcp 도구 메신저 이메일 채널 외부 봇 gmail imap telegram slack discord whatsapp threads x linkedin webhook connections",
    icon: Link2,
    render: (
      _section,
      _providerTab,
      connectionsTab,
      onConnectionsTabChange,
      bots,
      onOpenExternalBotRoom,
    ) => (
      <ConnectionsHub
        activeTab={connectionsTab ?? "mcp"}
        bots={bots ?? []}
        onTabChange={onConnectionsTabChange}
        onOpenExternalBotRoom={onOpenExternalBotRoom}
      />
    ),
  },
  {
    id: "memory",
    group: "more",
    labelKey: "settings.nav.memory",
    descKey: "settings.desc.memory",
    keywords: "기억 회상 인용 이전 지시 철회 memory recall quote revoke instructions",
    icon: BookmarkCheck,
    render: () => <RecallMemorySettings />,
  },
  {
    id: "providers",
    group: "workspace",
    labelKey: "settings.nav.providers",
    descKey: "settings.desc.providers",
    keywords:
      "프로바이더 모델 계정 CLI 업데이트 자동 업데이트 claude codex antigravity providers models accounts cli updates",
    icon: Bot,
    render: (_section, providerTab) => <ProviderSettings initialTab={providerTab} />,
  },
  {
    id: "schedules",
    group: "workspace",
    labelKey: "settings.nav.schedules",
    descKey: "settings.desc.schedules",
    keywords: "예약 일정 스케줄 루틴 반복 자동화 schedule routine cron",
    icon: Calendar,
    render: (
      _section,
      _providerTab,
      _connectionsTab,
      _onConnectionsTabChange,
      _bots,
      _onOpenExternalBotRoom,
      scheduleSelection,
      onClearScheduleSelection,
    ) => (
      <SchedulesSettings
        key={`${scheduleSelection?.botId ?? ""}:${scheduleSelection?.routineId ?? ""}`}
        initialBotId={scheduleSelection?.botId}
        initialRoutineId={scheduleSelection?.routineId}
        onClearSelection={onClearScheduleSelection}
      />
    ),
  },
  {
    id: "autonomy",
    group: "workspace",
    labelKey: "settings.nav.autonomy",
    descKey: "settings.desc.autonomy",
    keywords:
      "자율 권한 프로젝트 승인 정책 스킬 자동 평가 힐클라이밍 autonomy permissions approvals skill evaluation",
    icon: ShieldCheck,
    render: () => (
      <>
        <AutonomySettings />
        <SkillEvaluationSettings />
      </>
    ),
  },
  {
    id: "code-review",
    group: "more",
    labelKey: "settings.nav.codeReview",
    descKey: "settings.desc.codeReview",
    keywords: "코드 리뷰 병렬 리뷰어 슬롯 라운드 대체 정책 code review parallel slots rounds",
    icon: GitPullRequest,
    render: () => <CodeReviewSettings />,
  },
  {
    id: "github",
    group: "more",
    labelKey: "settings.nav.github",
    descKey: "settings.desc.github",
    keywords: "github pr 저장소 풀리퀘스트 repository",
    icon: GitPullRequest,
    render: () => <GithubSettings />,
  },
  {
    id: "images",
    group: "more",
    labelKey: "settings.nav.images",
    descKey: "settings.desc.images",
    keywords: "이미지 생성 모델 images generation",
    icon: ImageIcon,
    render: () => <ImageSettings />,
  },
  {
    id: "utility",
    group: "more",
    labelKey: "settings.nav.utility",
    descKey: "settings.desc.utility",
    keywords: "유틸리티 보조 모델 요약 utility auxiliary",
    icon: Cpu,
    render: () => <UtilitySettings />,
  },
  {
    id: "updates",
    group: "system",
    labelKey: "settings.nav.updates",
    descKey: "settings.desc.updates",
    keywords:
      "기기 업데이트 네트워크 페어링 모바일 원격 tailscale 버전 릴리스 노트 새로고침 진단 실행기 실시간 티켓 cli devices updates network pairing remote version release notes refresh diagnostics runner ws ticket",
    icon: RefreshCw,
    render: () => (
      <>
        <WebUpdateSection />
        <ProviderCliUpdatePanel />
        <ServerDeploymentSection />
        <NetworkSettings />
        <McpRemoteRegistryHostsSettings />
        <RunnerDiagnosticsSection />
        <RealtimeDiagnosticsSection />
      </>
    ),
  },
  {
    id: "backup",
    group: "system",
    labelKey: "settings.nav.backup",
    descKey: "settings.desc.backup",
    keywords: "백업 복원 봇 데이터베이스 backup restore bots database",
    icon: DatabaseBackup,
    render: () => <BotBackupsSettings />,
  },
  {
    id: "about",
    group: "system",
    labelKey: "settings.nav.about",
    headingKey: "settings.heading.about",
    descKey: "settings.desc.about",
    keywords: "정보 버전 업데이트 기기 about version updates release",
    icon: Info,
    render: () => <About />,
  },
  {
    id: "usage",
    descKey: "settings.desc.usage",
    group: "system",
    labelKey: "settings.nav.usage",
    keywords: "사용량 리포트 비용 예산 잔여 한도 usage reports cost budget limits",
    icon: ChartColumnBig,
    render: () => <UsageSettings />,
  },
];

const CROSS_LINKS: SettingsCrossLink[] = [
  {
    to: "/bots",
    group: "more",
    labelKey: "settings.nav.bots",
    keywords: "봇 관리 그룹 대화 bots groups",
    icon: Bot,
  },
  {
    to: "/agents",
    group: "more",
    labelKey: "settings.nav.devConfig",
    keywords: "개발 설정 에이전트 구성 mcp 훅 스킬 agents config",
    icon: SlidersHorizontal,
  },
  {
    to: "/incidents",
    group: "system",
    labelKey: "settings.nav.safety",
    keywords: "안전 진단 장애 문제 해결 safety diagnostics incidents",
    icon: ShieldAlert,
  },
  {
    to: "/setup",
    group: "system",
    labelKey: "settings.nav.firstRunSetup",
    keywords: "초기 설정 온보딩 first run setup",
    icon: Sparkles,
  },
];

function SettingsCrossNavLink({ link, label }: { link: SettingsCrossLink; label: string }) {
  const cls =
    "set-row transition-colors hover:bg-[var(--s1)] hover:text-foreground pointer-coarse:min-h-[var(--sz-control-lg)]";
  const body = (
    <>
      <link.icon className="size-[var(--sz-icon-md)] shrink-0 text-[var(--fg3)]" />
      <span>{label}</span>
    </>
  );
  switch (link.to) {
    case "/bots":
      return (
        <Link to="/bots" className={cls}>
          {body}
        </Link>
      );
    case "/agents":
      return (
        <Link to="/agents" data-testid="settings-nav-dev-config" className={cls}>
          {body}
        </Link>
      );
    case "/incidents":
      return (
        <Link to="/incidents" data-testid="settings-nav-safety" className={cls}>
          {body}
        </Link>
      );
    case "/setup":
      return (
        <Link to="/setup" className={cls}>
          {body}
        </Link>
      );
  }
}

const COMPACT_NAV_QUERY = "(max-width: 720px), (max-height: 540px)";

function readCompactNav(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  return window.matchMedia(COMPACT_NAV_QUERY).matches;
}

function subscribeCompactNav(onChange: () => void): () => void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return () => {};
  const list = window.matchMedia(COMPACT_NAV_QUERY);
  list.addEventListener?.("change", onChange);
  return () => list.removeEventListener?.("change", onChange);
}

function useCompactNav(): boolean {
  return useSyncExternalStore(subscribeCompactNav, readCompactNav, () => false);
}

const SETTINGS_TAKEOVER_SOURCES = ["shell-mobile-nav"] as const;

export function SettingsPage({
  section,
  providerTab,
  connectionsTab,
  scheduleBotId,
  scheduleRoutineId,
  isIndexRoute = false,
}: {
  section: string;
  providerTab?: ProviderSettingsTab;
  connectionsTab?: ConnectionsTab;
  scheduleBotId?: string;
  scheduleRoutineId?: string;
  isIndexRoute?: boolean;
}) {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const utilityModelAvailable = isCapabilityAvailable(capabilities, "settings.utility_model");
  const parallelReviewAvailable = isCapabilityAvailable(capabilities, "af.parallel_review");
  const backupAvailable = isCapabilityAvailable(capabilities, "bots.backup_restore");
  const visibleSections = SECTIONS.filter((s) => {
    if (s.id === "backup" && !backupAvailable) return false;
    if (s.id === "utility" && !utilityModelAvailable) return false;
    if (s.id === "code-review" && !parallelReviewAvailable) return false;
    return true;
  });
  const resolvedSectionId =
    section === "network"
      ? "updates"
      : section === "voice"
        ? "notifications"
        : section || "general";
  const active = visibleSections.find((s) => s.id === resolvedSectionId) ?? visibleSections[0];
  const updateNotice = useConfirmedUpdateNotice();
  const [searchQuery, setSearchQuery] = useState("");
  const navigate = useNavigate();
  const router = useRouter({ warn: false });
  const sidebarBots = useSidebarBots(LIVE_BOTS && active?.id === "connections");
  const botOptions: readonly BotOptionItem[] = (sidebarBots.data?.bots ?? []).map((bot) => ({
    botId: bot.botId,
    name: bot.displayName,
  }));
  const handleConnectionsTabChange = (tab: ConnectionsTab) => {
    void navigate({
      to: "/settings/$section",
      params: { section: "connections" },
      search: { tab },
      replace: true,
    });
  };
  const handleOpenExternalBotRoom = (roomId: string) => {
    const trimmed = roomId.trim();
    if (!trimmed) return;
    setIndexFor(null);
    void navigate({
      to: "/bots",
      search: { room: trimmed },
    });
  };
  const handleClearScheduleSelection = () => {
    if (!scheduleBotId && !scheduleRoutineId) return;
    void navigate({
      to: "/settings/$section",
      params: { section: "schedules" },
      search: {},
      replace: true,
    });
  };
  const { t } = useI18n();
  const { viewportRef, innerRef, selectedRef } = useVisibleSelection<HTMLAnchorElement>();
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const { blocked, bindRef: bindSheetGuard } = useNaraSheetGuard(true, "settings-overlay", false, {
    takeoverFrom: SETTINGS_TAKEOVER_SOURCES,
  });
  const [indexFor, setIndexFor] = useState<string | null>(isIndexRoute ? section : null);
  const indexOpen = indexFor === section;
  const backRef = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef(false);
  const compactNav = useCompactNav();
  const showMobileIndexBanner = compactNav && indexOpen;
  const showWorkspaceBanner = !showMobileIndexBanner;
  const handleBack = useCallback(() => {
    if (router?.history?.canGoBack()) {
      router.history.back();
      return;
    }
    void navigate({ to: "/" });
  }, [navigate, router]);
  const keyStateRef = useRef({ blocked, compactNav, indexOpen, section, handleBack });
  keyStateRef.current = { blocked, compactNav, indexOpen, section, handleBack };
  const bindDialogRef = useCallback(
    (node: HTMLDivElement | null) => {
      dialogRef.current = node;
      if (!node) return;
      const releaseGuard = bindSheetGuard(node);
      const focusableSelector =
        'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
      const hasNestedLayer = () =>
        Boolean(
          document.querySelector(
            '[role="dialog"]:not([data-testid="settings-shell"]), [role="alertdialog"], [role="menu"], [role="listbox"]',
          ),
        );
      const getFocusable = (root: HTMLDivElement, compact: boolean, idxOpen: boolean) =>
        Array.from(root.querySelectorAll<HTMLElement>(focusableSelector)).filter((el) => {
          if (el.hidden || el.tabIndex < 0 || el.closest("[inert]")) return false;
          if (compact && idxOpen && el.closest(".set-workspace")) return false;
          if (compact && !idxOpen && el.closest(".set-rail")) return false;
          return true;
        });
      const onKeyDown = (event: KeyboardEvent) => {
        const state = keyStateRef.current;
        if (
          state.blocked ||
          event.defaultPrevented ||
          isImeComposingEvent(event) ||
          hasNestedLayer()
        )
          return;
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          if (state.compactNav && !state.indexOpen) {
            setIndexFor(state.section);
            return;
          }
          state.handleBack();
          return;
        }
        if (event.key === "Tab") {
          const focusables = getFocusable(node, state.compactNav, state.indexOpen);
          if (focusables.length === 0) {
            event.preventDefault();
            node.focus({ preventScroll: true });
            return;
          }
          const first = focusables[0];
          const last = focusables[focusables.length - 1];
          if (!first || !last) return;
          const current = document.activeElement;
          if (event.shiftKey) {
            if (current === first || current === node || !node.contains(current)) {
              event.preventDefault();
              last.focus({ preventScroll: true });
            }
          } else if (current === last || !node.contains(current)) {
            event.preventDefault();
            first.focus({ preventScroll: true });
          }
        }
      };
      window.addEventListener("keydown", onKeyDown);
      return () => {
        window.removeEventListener("keydown", onKeyDown);
        releaseGuard?.();
      };
    },
    [bindSheetGuard],
  );
  useLayoutEffect(() => {
    if (compactNav && indexOpen) {
      const index = innerRef.current;
      const target =
        index?.querySelector<HTMLElement>('[aria-current="page"]') ?? index?.querySelector("input");
      target?.focus({ preventScroll: true });
    } else if (compactNav && returnFocus.current) {
      backRef.current?.focus({ preventScroll: true });
      returnFocus.current = false;
    } else if (dialogRef.current && !dialogRef.current.contains(document.activeElement)) {
      const target = compactNav
        ? (backRef.current ?? dialogRef.current)
        : (dialogRef.current.querySelector<HTMLElement>('[aria-current="page"]') ??
          dialogRef.current);
      target.focus({ preventScroll: true });
    }
  }, [compactNav, indexOpen, innerRef]);
  const queryTerms = searchQuery.trim().normalize("NFC").toLowerCase().split(/\s+/).filter(Boolean);
  const matchesQuery = (label: string, extra: string) => {
    if (queryTerms.length === 0) return true;
    const haystack = `${label} ${extra}`.normalize("NFC").toLowerCase();
    return queryTerms.every((term) => haystack.includes(term));
  };
  const filteredGroups = GROUP_ORDER.map((group) => ({
    ...group,
    sections: visibleSections.filter(
      (s) => s.group === group.id && matchesQuery(t(s.labelKey), `${t(s.descKey)} ${s.keywords}`),
    ),
    links: CROSS_LINKS.filter(
      (link) => link.group === group.id && matchesQuery(t(link.labelKey), link.keywords),
    ),
  })).filter((g) => g.sections.length > 0 || g.links.length > 0);

  return (
    <>
      {!compactNav && (
        <button
          type="button"
          aria-label={t("settings.close")}
          data-testid="settings-scrim"
          className="nara-scrim border-0 p-0"
          onClick={handleBack}
        />
      )}
      <div
        ref={bindDialogRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={t("settings.title")}
        className="set"
        data-testid="settings-shell"
        data-mode={compactNav ? "fullscreen" : "overlay"}
        data-index-open={indexOpen || undefined}
      >
        <nav
          aria-label={t("settings.sectionNav")}
          style={{ ...sidebarPalette, "--set-rail-width": "248px" } as CSSProperties}
          className="set-rail"
          data-testid="settings-rail"
        >
          <div ref={viewportRef} className="set-rail-content scroll-thin">
            <div className="set-index-head">
              {compactNav && (
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  onClick={handleBack}
                  aria-label={t("settings.close")}
                  title={t("settings.close")}
                  data-testid="settings-exit-btn"
                  className="size-11 shrink-0"
                >
                  <ArrowLeft className="size-5" aria-hidden="true" />
                </Button>
              )}
              <h2 className="set-index-title">{t("settings.title")}</h2>
            </div>
            {showMobileIndexBanner ? <HostDisconnectBanner /> : null}
            <div
              ref={innerRef}
              className="set-index scroll-thin"
              data-testid="settings-section-picker"
            >
              <label className="set-search">
                <Search className="size-[var(--sz-icon-md)] shrink-0" aria-hidden="true" />
                <input
                  type="search"
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  aria-label={t("settings.searchPlaceholder")}
                  placeholder={t("settings.searchPlaceholder")}
                  data-testid="settings-search-input"
                />
              </label>
              {filteredGroups.length > 0 ? (
                filteredGroups.map((group) => (
                  <section
                    key={group.id}
                    className="set-group"
                    data-settings-group={group.id}
                    aria-labelledby={`settings-group-${group.id}`}
                  >
                    <div id={`settings-group-${group.id}`} className="set-group-title">
                      {t(group.labelKey)}
                    </div>
                    {group.sections.map((s) => {
                      const current = s.id === active?.id;
                      const linkProps = {
                        ref: current ? selectedRef : undefined,
                        to: "/settings/$section",
                        params: { section: s.id },
                        state: true,
                        replace: true,
                        "aria-current": current ? "page" : undefined,
                        onClick: (event: MouseEvent<HTMLAnchorElement>) => {
                          if (
                            !indexOpen ||
                            event.button !== 0 ||
                            event.ctrlKey ||
                            event.altKey ||
                            event.shiftKey ||
                            event.metaKey
                          )
                            return;
                          returnFocus.current = true;
                          setIndexFor(null);
                        },
                        "data-section": s.id,
                        className:
                          "set-row nara-focus-inset ds-press hover:bg-[var(--hov)] hover:text-[var(--fg)] pointer-coarse:min-h-[var(--sz-control-lg)]",
                      } as const;
                      const content = (
                        <>
                          <s.icon
                            className={cn(
                              "size-[var(--sz-icon-md)] shrink-0",
                              current ? "text-[var(--tile-fg)]" : "text-[var(--fg3)]",
                            )}
                          />
                          <span className="min-w-0 flex-1">
                            {t(s.labelKey)}
                            <small className="hidden text-[length:var(--t-ui)] font-normal text-[var(--fg3)] compact-navigation:block">
                              {t(s.descKey)}
                            </small>
                          </span>
                          {s.id === "updates" &&
                            !current &&
                            updateNotice.hasUpdate &&
                            updateNotice.accessibleLabel && (
                              <UpdateNoticeDot
                                label={updateNotice.accessibleLabel}
                                testId="settings-nav-updates-dot"
                              />
                            )}
                          <ChevronRight className="hidden size-[var(--sz-icon-md)] shrink-0 compact-navigation:block" />
                        </>
                      );
                      return s.id === "usage" ? (
                        <Link key={s.id} {...linkProps} data-testid="settings-nav-usage">
                          {content}
                        </Link>
                      ) : s.id === "connections" ? (
                        <Link key={s.id} {...linkProps} data-testid="settings-nav-connections">
                          {content}
                        </Link>
                      ) : (
                        <Link key={s.id} {...linkProps}>
                          {content}
                        </Link>
                      );
                    })}
                    {group.links.map((link) => (
                      <SettingsCrossNavLink key={link.to} link={link} label={t(link.labelKey)} />
                    ))}
                  </section>
                ))
              ) : (
                <p
                  className="mt-[var(--s6u)] px-[var(--s2_5u)] text-[length:var(--t-body)] text-[var(--fg3)]"
                  data-testid="settings-search-empty"
                >
                  {t("settings.searchEmpty")}
                </p>
              )}
            </div>
          </div>
        </nav>

        <div className="set-workspace">
          <header
            className="set-head"
            data-testid="settings-head"
            data-mobile-topbar={compactNav ? "true" : undefined}
          >
            {compactNav && (
              <Button
                ref={backRef}
                type="button"
                size="icon"
                variant="ghost"
                aria-label={t("settings.title")}
                title={t("settings.title")}
                onClick={() => setIndexFor(section)}
                data-testid="settings-mobile-back-btn"
                className="size-11 shrink-0"
              >
                <ArrowLeft className="size-5" aria-hidden="true" />
              </Button>
            )}
            {active ? (
              <h1
                tabIndex={-1}
                className="min-w-0 flex-1 truncate text-[length:var(--t-title)] font-semibold text-[var(--fg)]"
                data-testid="settings-section-heading"
              >
                {t(active.headingKey ?? active.labelKey)}
              </h1>
            ) : null}
            {!compactNav && (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                onClick={handleBack}
                aria-label={t("settings.close")}
                title={t("settings.close")}
                data-testid="settings-exit-btn"
                className="size-9 shrink-0 rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--s2)] hover:text-[var(--fg)] pointer-coarse:size-11"
              >
                <X className="size-5" aria-hidden="true" />
              </Button>
            )}
          </header>
          {showWorkspaceBanner ? <HostDisconnectBanner /> : null}
          <div className="set-body scroll-thin" key={active?.id}>
            <div className={cn("set-detail", active?.id === "connections" && "max-w-5xl")}>
              {active?.render(
                section || "general",
                providerTab,
                isConnectionsTab(connectionsTab) ? connectionsTab : undefined,
                handleConnectionsTabChange,
                botOptions,
                handleOpenExternalBotRoom,
                { botId: scheduleBotId, routineId: scheduleRoutineId },
                handleClearScheduleSelection,
              )}
            </div>
          </div>
        </div>
      </div>
    </>
  );
}
