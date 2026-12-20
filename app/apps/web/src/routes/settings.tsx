import { CODEDEN_VERSION } from "@codeden/contracts";
import { Link, useNavigate, useRouter } from "@tanstack/react-router";
import {
  AppWindow,
  ArrowLeft,
  Bell,
  BookmarkCheck,
  Bot,
  ChartColumnBig,
  ChevronRight,
  Cpu,
  Ellipsis,
  GitBranch,
  GitPullRequest,
  History,
  Home,
  ImageIcon,
  Info,
  Keyboard,
  type LucideIcon,
  MessageSquare,
  RefreshCw,
  Search,
  Settings,
  Settings2,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  X,
} from "lucide-react";
import { type CSSProperties, type ReactNode, useLayoutEffect, useRef, useState } from "react";
import { AfWorkflowDialog } from "@/components/af/af-workflow-dialog";
import { RecallMemorySettings } from "@/components/recall/recall-panels";
import { CodeReviewSettings } from "@/components/settings/code-review-settings";
import {
  AutonomySettings,
  GeneralSettings,
  ProviderSettings,
  UtilitySettings,
} from "@/components/settings/sections-core";
import { DesktopSettings } from "@/components/settings/sections-desktop";
import { GithubSettings } from "@/components/settings/sections-github";
import { ImageSettings } from "@/components/settings/sections-images";
import { NotificationSettings } from "@/components/settings/sections-media";
import { NetworkSettings } from "@/components/settings/sections-network";
import { VoiceSettings } from "@/components/settings/sections-voice";
import { SettingRow, SettingsSection } from "@/components/settings/settings-ui";
import { SettingsShortcuts } from "@/components/settings/shortcuts-section";
import { SkillEvaluationSettings } from "@/components/settings/skill-evaluation";
import { UpdateCheck } from "@/components/settings/update-check";
import { WebUpdateSection } from "@/components/settings/web-update-card";
import { Logo } from "@/components/shell/logo";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { SubscriptionStrip } from "@/components/shell/sidebar/subscription-strip";
import {
  SidebarBrand,
  SidebarFilter,
  WorkspaceLinks,
} from "@/components/shell/sidebar/workspace-links";
import { Button } from "@/components/ui/button";
import { isMockMode } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { useOptionalSnapshotData, useSnapshot, useSnapshotData } from "@/lib/queries";
import { sidebarPalette } from "@/lib/shell-metrics";
import { useVisibleSelection } from "@/lib/use-visible-selection";
import { cn } from "@/lib/utils";
import { useWindowWidth } from "@/lib/viewport";
import { resolveSidebarWidth } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";

function CodingWorkflowSettingsCard() {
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
      title="코딩 작업 흐름"
      description="저장소별 코딩 작업 단계와 분기 조건을 확인하고 사용자 정의 작업 흐름을 편집합니다."
      testId="settings-coding-workflow-card"
    >
      <SettingRow
        label="작업 흐름 편집"
        help="변경한 작업 흐름은 다음 작업부터 적용되며 실행 중인 작업에는 영향을 주지 않습니다."
      >
        <div className="flex flex-wrap items-center gap-2">
          {projectOptions.length > 1 && (
            <select
              aria-label="작업 흐름 대상 프로젝트"
              data-testid="settings-workflow-project-select"
              value={targetProjectId}
              onChange={(e) => setSelectedProjectId(e.target.value)}
              className="in h-8 px-2.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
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
            작업 흐름 편집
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
  const version = useSnapshot().data?.serverVersion ?? CODEDEN_VERSION;
  const { t } = useI18n();
  return (
    <SettingsSection title={t("settings.about.title")}>
      {/* A narrow card (a phone, a squeezed column): the logo above the text, which keeps the width. */}
      <div className="@container">
        <div className="flex flex-col items-start gap-3 p-5 @[30rem]:flex-row @[30rem]:items-center @[30rem]:gap-4">
          <Logo className="size-10 @[30rem]:size-12" />
          <div className="min-w-0">
            <div className="text-[length:var(--t-title)] font-semibold">
              AgentFlow{" "}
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
  render: (section: string, providerTab?: ProviderSettingsTab) => ReactNode;
}

interface SettingsCrossLink {
  to: "/bots" | "/channels" | "/agents" | "/reports" | "/incidents" | "/setup";
  group: SettingsGroupId;
  labelKey: MessageKey;
  keywords: string;
  icon: LucideIcon;
}

const GROUP_ORDER: { id: SettingsGroupId; labelKey: MessageKey }[] = [
  { id: "personal", labelKey: "settings.group.personal" },
  { id: "workspace", labelKey: "settings.group.workspace" },
  { id: "system", labelKey: "settings.group.system" },
  { id: "more", labelKey: "settings.group.more" },
];

const SECTIONS: SettingsSectionDef[] = [
  {
    id: "general",
    group: "personal",
    labelKey: "settings.nav.general",
    descKey: "settings.desc.general",
    keywords:
      "일반 테마 언어 다크 라이트 후속 재시도 워크트리 정지 작업 흐름 general theme language",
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
      "기기 업데이트 네트워크 페어링 모바일 원격 tailscale 버전 릴리스 노트 새로고침 cli devices updates network pairing remote version release notes refresh",
    icon: RefreshCw,
    render: () => (
      <>
        <SettingsSection
          rows
          title="CLI 업데이트"
          description="공식 CLI 버전과 자동 업데이트 설정은 모델 · 계정 화면에서 통합 관리합니다."
        >
          <SettingRow
            label="도구별 CLI 업데이트"
            help="설정 → 모델 · 계정 → CLI 업데이트 화면으로 바로 이동합니다."
          >
            <Button asChild variant="field" size="sm" data-testid="updates-to-cli-updates-link">
              <Link
                to="/settings/$section"
                params={{ section: "providers" }}
                search={{ tab: "cli-updates" }}
              >
                도구별 버전 보기
              </Link>
            </Button>
          </SettingRow>
        </SettingsSection>
        <WebUpdateSection />
        <NetworkSettings />
      </>
    ),
  },
  ...(platform.capabilities.osIntegration
    ? [
        {
          id: "desktop",
          group: "system" as const,
          labelKey: "settings.nav.desktop" as const,
          descKey: "settings.desc.desktop" as const,
          keywords: "앱 데스크톱 시스템 desktop app os",
          icon: AppWindow,
          render: () => <DesktopSettings />,
        },
      ]
    : []),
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
];

const CROSS_LINKS: SettingsCrossLink[] = [
  {
    to: "/bots",
    group: "workspace",
    labelKey: "settings.nav.bots",
    keywords: "봇 관리 그룹 대화 bots groups",
    icon: Bot,
  },
  {
    to: "/channels",
    group: "workspace",
    labelKey: "settings.nav.connections",
    keywords: "연결 채널 수신 channels connections",
    icon: MessageSquare,
  },
  {
    to: "/agents",
    group: "workspace",
    labelKey: "settings.nav.devConfig",
    keywords: "개발 설정 에이전트 구성 mcp 훅 스킬 agents config",
    icon: SlidersHorizontal,
  },
  {
    to: "/reports",
    group: "system",
    labelKey: "settings.nav.usage",
    keywords: "사용량 리포트 비용 예산 usage reports cost budget",
    icon: ChartColumnBig,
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
    case "/channels":
      return (
        <Link to="/channels" data-testid="settings-nav-connections" className={cls}>
          {body}
        </Link>
      );
    case "/agents":
      return (
        <Link to="/agents" data-testid="settings-nav-dev-config" className={cls}>
          {body}
        </Link>
      );
    case "/reports":
      return (
        <Link to="/reports" data-testid="settings-nav-usage" className={cls}>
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

function SettingsWorkspaceNav() {
  const [filter, setFilter] = useState("");
  const { t } = useI18n();
  return (
    <>
      <SidebarBrand />
      <SidebarFilter filter={filter} setFilter={setFilter} label={t("nav.filterLinks")} />
      <nav className="set-links" aria-label={t("nav.navigation")}>
        <WorkspaceLinks filter={filter} settings />
      </nav>
    </>
  );
}

function SettingsFooter() {
  const { t } = useI18n();
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  return (
    <div className="set-footer">
      <div className="flex items-center gap-[var(--s1u)] px-[var(--s3u)] py-[var(--s1u)]">
        <Link
          to="/settings/$section"
          params={{ section: "general" }}
          replace
          aria-current="location"
          className="set-row min-w-0 flex-1 bg-[var(--tile-bg)]! text-[var(--tile-fg)]!"
        >
          <Settings className="size-[var(--sz-icon-md)] shrink-0" />
          <span className="min-w-0 truncate">{t("settings.title")}</span>
        </Link>
        <Button
          asChild
          variant="ghost"
          size="icon"
          className="pointer-coarse:size-[var(--sz-control-lg)]"
        >
          <Link
            to="/reports"
            title={t("subscriptions.reports")}
            aria-label={t("subscriptions.reports")}
          >
            <History />
          </Link>
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon"
          className="pointer-coarse:size-[var(--sz-control-lg)]"
          aria-label={t("nav.searchOrRun")}
          title={t("nav.searchOrRun")}
          onClick={(event) => openPalette(true, event.currentTarget)}
        >
          <Ellipsis />
        </Button>
      </div>
      <SubscriptionStrip />
    </div>
  );
}

export function SettingsPage({
  section,
  providerTab,
}: {
  section: string;
  providerTab?: ProviderSettingsTab;
}) {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const utilityModelAvailable = isCapabilityAvailable(capabilities, "settings.utility_model");
  const parallelReviewAvailable = isCapabilityAvailable(capabilities, "af.parallel_review");
  const visibleSections = SECTIONS.filter((s) => {
    if (s.id === "utility" && !utilityModelAvailable) return false;
    if (s.id === "code-review" && !parallelReviewAvailable) return false;
    return true;
  });
  const resolvedSectionId =
    section === "network" ? "updates" : section === "voice" ? "notifications" : section;
  const active = visibleSections.find((s) => s.id === resolvedSectionId) ?? visibleSections[0];
  const [searchQuery, setSearchQuery] = useState("");
  const navigate = useNavigate();
  const router = useRouter({ warn: false });
  const { t } = useI18n();
  const { viewportRef, innerRef, selectedRef } = useVisibleSelection<HTMLAnchorElement>();
  const [indexFor, setIndexFor] = useState<string | null>(null);
  const indexOpen = indexFor === section;
  const backRef = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef(false);
  useLayoutEffect(() => {
    if (indexOpen) {
      const index = innerRef.current;
      const target =
        index?.querySelector<HTMLElement>('[aria-current="page"]') ?? index?.querySelector("input");
      target?.focus();
    } else if (returnFocus.current) {
      backRef.current?.focus({ preventScroll: true });
      returnFocus.current = false;
    }
  }, [indexOpen, innerRef]);
  const width = resolveSidebarWidth(null, useWindowWidth());
  const handleBack = () => {
    if (router?.history?.canGoBack()) {
      router.history.back();
      return;
    }
    void navigate({ to: "/" });
  };
  const queryTerms = searchQuery.trim().normalize("NFC").toLowerCase().split(/\s+/).filter(Boolean);
  const matchesQuery = (label: string, extra: string) => {
    if (queryTerms.length === 0) return true;
    const haystack = `${label} ${extra}`.normalize("NFC").toLowerCase();
    return queryTerms.every((term) => haystack.includes(term));
  };
  const activeGroup = GROUP_ORDER.find((g) => g.id === active?.group) ?? GROUP_ORDER[0];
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
    <div
      className="set min-h-0 flex-1"
      data-testid="settings-shell"
      data-index-open={indexOpen || undefined}
    >
      <aside
        aria-label={t("settings.sectionNav")}
        style={{ ...sidebarPalette, "--set-rail-width": `${width}px` } as CSSProperties}
        className="set-rail"
        data-testid="settings-rail"
      >
        <div ref={viewportRef} className="set-rail-content scroll-thin">
          <div className="contents compact-navigation:hidden">
            <SettingsWorkspaceNav />
          </div>
          <Button
            type="button"
            variant="unstyled"
            size="unstyled"
            onClick={handleBack}
            title={t("settings.exitToWork")}
            data-testid="settings-exit-btn"
            className="set-exit ds-press"
          >
            <Home className="size-[var(--sz-icon-md)] shrink-0 compact-navigation:hidden" />
            <ArrowLeft className="hidden size-[var(--sz-icon-md)] shrink-0 compact-navigation:block" />
            <span>{t("settings.exitToWork")}</span>
          </Button>
          <div
            ref={innerRef}
            className="set-index scroll-thin"
            data-testid="settings-section-picker"
          >
            <div className="set-index-head">
              <h2 className="set-index-title">{t("settings.title")}</h2>
              <MobileNavButton className="hidden compact-navigation:inline-flex" />
            </div>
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
                    return (
                      <Link
                        key={s.id}
                        ref={current ? selectedRef : undefined}
                        to="/settings/$section"
                        params={{ section: s.id }}
                        replace
                        aria-current={current ? "page" : undefined}
                        onClick={(event) => {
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
                        }}
                        data-section={s.id}
                        className="set-row ds-press hover:bg-[var(--s1)] hover:text-foreground pointer-coarse:min-h-[var(--sz-control-lg)]"
                      >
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
                        <ChevronRight className="hidden size-[var(--sz-icon-md)] shrink-0 compact-navigation:block" />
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
        <SettingsFooter />
      </aside>

      <div className="set-workspace">
        <header className="set-head" data-testid="settings-head">
          <Button
            ref={backRef}
            type="button"
            size="default"
            variant="ghost"
            onClick={() => setIndexFor(section)}
            data-testid="settings-mobile-back-btn"
            className="hidden min-h-[var(--sz-control-lg)] gap-[var(--s1_5u)] px-[var(--s3u)] compact-navigation:inline-flex"
          >
            <ArrowLeft className="size-[var(--set-navigation-icon)]" />
            {t("settings.title")}
          </Button>
          <span className="compact-navigation:hidden" data-testid="settings-breadcrumb">
            {t("settings.title")} / {activeGroup ? t(activeGroup.labelKey) : ""}
          </span>
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            aria-label={t("settings.close")}
            title={t("settings.close")}
            onClick={handleBack}
            data-testid="settings-close-btn"
            className="shrink-0 compact-navigation:size-[var(--sz-control-lg)] pointer-coarse:size-[var(--sz-control-lg)]"
          >
            <X className="size-[var(--sz-icon-md)]" />
          </Button>
        </header>
        <div className="set-body scroll-thin" key={active?.id}>
          <div className="set-detail">
            {active ? (
              <>
                <h1 className="set-heading" data-testid="settings-section-heading">
                  {t(active.headingKey ?? active.labelKey)}
                </h1>
                <p className="set-subtitle" data-testid="settings-section-subtitle">
                  {t(active.descKey)}
                </p>
              </>
            ) : null}
            {active?.render(section, providerTab)}
          </div>
        </div>
      </div>
    </div>
  );
}
