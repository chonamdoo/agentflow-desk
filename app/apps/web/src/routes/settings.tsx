import { CODEDEN_VERSION } from "@codeden/contracts";
import { Link, useNavigate, useRouter } from "@tanstack/react-router";
import {
  AppWindow,
  Bell,
  Bot,
  ChartColumnBig,
  Cpu,
  GitBranch,
  GitPullRequest,
  ImageIcon,
  Info,
  Keyboard,
  type LucideIcon,
  MessageSquare,
  Mic,
  Settings2,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Smartphone,
  Sparkles,
} from "lucide-react";
import { type ReactNode, useState, useSyncExternalStore } from "react";
import { AfWorkflowDialog } from "@/components/af/af-workflow-dialog";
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
import { UpdateCheck } from "@/components/settings/update-check";
import { Logo } from "@/components/shell/logo";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { BudgetsPanel } from "@/components/usage/budgets";
import { isMockMode } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { useOptionalSnapshotData, useSnapshot, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { PageHeader } from "./page-header";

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
  const [workflowProject, setWorkflowProject] = useState<string | null>(null);
  const targetProjectId = selectedProjectId
    ? projectOptions.find((p) => p.id === selectedProjectId)?.id
    : projectOptions[0]?.id;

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
          {projectOptions.length > 0 && (
            <select
              aria-label="작업 흐름 대상 프로젝트"
              data-testid="settings-workflow-project-select"
              value={targetProjectId ?? ""}
              onChange={(e) => setSelectedProjectId(e.target.value)}
              className="in h-9 min-w-0 max-w-full px-2.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
            >
              {!targetProjectId && <option value="">프로젝트 선택</option>}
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
            onClick={() => setWorkflowProject(targetProjectId ?? null)}
          >
            <GitBranch className="mr-1.5 size-3.5" />
            작업 흐름 편집
          </Button>
        </div>
      </SettingRow>
      {workflowProject && projectOptions.some((project) => project.id === workflowProject) && (
        <AfWorkflowDialog
          open
          projectId={workflowProject}
          onOpenChange={(open) => {
            if (!open) setWorkflowProject(null);
          }}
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
            <div className="text-[15px] font-semibold">
              AgentFlow{" "}
              <span className="font-mono text-xs font-normal text-muted-foreground">
                v{version}
              </span>
            </div>
            <p className="mt-0.5 text-[13px] text-muted-foreground">
              {t("settings.about.tagline")}
            </p>
            <p className="mt-1 text-2xs text-muted-foreground">
              {t("settings.about.noticesBefore")}{" "}
              <code className="font-mono">THIRD_PARTY_NOTICES.txt</code>{" "}
              {t("settings.about.noticesAfter")}
            </p>
            <UpdateCheck />
            <Link className="mt-3 inline-block text-sm underline" to="/settings/$section" params={{ section: "diagnostics" }}>
              {t("settings.diagnostics")}
            </Link>
            {isMockMode && (
              <p className="mt-1 text-2xs text-status-waiting">{t("settings.about.mockBanner")}</p>
            )}
          </div>
        </div>
      </div>
    </SettingsSection>
  );
}

function viewportSize() {
  return `${window.innerWidth} × ${window.innerHeight}`;
}

function subscribeViewport(update: () => void) {
  window.addEventListener("resize", update);
  return () => window.removeEventListener("resize", update);
}

function Diagnostics() {
  const { t } = useI18n();
  const { data } = useSnapshot();
  const size = useSyncExternalStore(subscribeViewport, viewportSize);
  return (
    <SettingsSection title={t("settings.diagnostics")} testId="settings-diagnostics">
      <SettingRow label="AgentFlow">
        <span className="font-mono">{data?.serverVersion ?? "—"}</span>
      </SettingRow>
      <SettingRow label={t("settings.nav.providers")}>
        {data ? t("runner.state", { state: data.runner.state }) : "—"}
      </SettingRow>
      <SettingRow label={t("settings.viewport")}>{size}</SettingRow>
      <div className="flex flex-wrap gap-4 px-4 py-3 text-sm underline">
        <Link to="/settings/$section" params={{ section: "network" }}>{t("settings.nav.network")}</Link>
        <Link to="/channels">{t("settings.nav.connections")}</Link>
      </div>
    </SettingsSection>
  );
}

function WorkflowSettings() {
  const { t } = useI18n();
  return (
    <>
      <CodingWorkflowSettingsCard />
      <div className="flex flex-wrap gap-3">
        <Button asChild variant="outline"><Link to="/agents">{t("settings.nav.devConfig")}</Link></Button>
        <Button asChild variant="outline"><Link to="/agents" search={{ tab: "mcp" }}>MCP</Link></Button>
      </div>
    </>
  );
}

const GROUPS = ["settings.personal", "settings.workspace", "settings.system"] as const;
type Group = (typeof GROUPS)[number];
type Section = {
  id: string;
  group: Group;
  labelKey: MessageKey;
  icon: LucideIcon;
  keywords?: string;
} & (
  | { render: () => ReactNode }
  | { to: "/channels" | "/agents" | "/reports" | "/incidents" | "/setup" | "/bots"; testId?: string }
);

const SECTIONS: Section[] = [
  {
    id: "general", group: "settings.personal", labelKey: "settings.nav.general", icon: Settings2,
    keywords: "appearance theme language 테마 외관 언어 글자",
    render: () => (
      <>
        <GeneralSettings />
        <div id="af-workflow"><CodingWorkflowSettingsCard /></div>
      </>
    ),
  },
  {
    id: "providers", group: "settings.personal", labelKey: "settings.nav.providers", icon: Bot,
    keywords: "model account login provider 로그인 제공자 프로바이더", render: () => <ProviderSettings />,
  },
  {
    id: "notifications", group: "settings.personal", labelKey: "settings.nav.notifications", icon: Bell,
    keywords: "quiet hours sound 조용한 시간 소리", render: () => <NotificationSettings />,
  },
  {
    id: "voice", group: "settings.personal", labelKey: "settings.nav.voice", icon: Mic,
    keywords: "microphone dictation 마이크 받아쓰기", render: () => <VoiceSettings />,
  },
  {
    id: "shortcuts", group: "settings.personal", labelKey: "settings.nav.shortcuts", icon: Keyboard,
    keywords: "key keyboard hotkey 키보드", render: () => <SettingsShortcuts />,
  },
  {
    id: "images", group: "settings.personal", labelKey: "settings.nav.images", icon: ImageIcon,
    render: () => <ImageSettings />,
  },
  {
    id: "utility", group: "settings.personal", labelKey: "settings.nav.utility", icon: Cpu,
    keywords: "보조 모델", render: () => <UtilitySettings />,
  },
  {
    id: "autonomy", group: "settings.workspace", labelKey: "settings.nav.autonomy", icon: ShieldCheck,
    keywords: "permission project approval 승인 자율", render: () => <AutonomySettings />,
  },
  {
    id: "bots", group: "settings.workspace", labelKey: "nav.bots", icon: Bot,
    keywords: "color profile avatar 색상 프로필 아바타 캐릭터", to: "/bots",
  },
  {
    id: "workflow", group: "settings.workspace", labelKey: "settings.workflow", icon: GitBranch,
    keywords: "MCP skills hooks 스킬 훅", render: () => <WorkflowSettings />,
  },
  {
    id: "dev-config", group: "settings.workspace", labelKey: "settings.nav.devConfig", icon: SlidersHorizontal,
    to: "/agents", testId: "settings-nav-dev-config",
  },
  {
    id: "connections", group: "settings.workspace", labelKey: "settings.nav.connections", icon: MessageSquare,
    to: "/channels", testId: "settings-nav-connections",
  },
  {
    id: "github", group: "settings.workspace", labelKey: "settings.nav.github", icon: GitPullRequest,
    render: () => <GithubSettings />,
  },
  {
    id: "budgets", group: "settings.workspace", labelKey: "settings.budgets", icon: ChartColumnBig,
    keywords: "cost spend 비용 한도", render: () => <BudgetsPanel />,
  },
  {
    id: "usage", group: "settings.workspace", labelKey: "settings.nav.usage", icon: ChartColumnBig,
    keywords: "report 리포트", to: "/reports", testId: "settings-nav-usage",
  },
  {
    id: "network", group: "settings.system", labelKey: "settings.nav.network", icon: Smartphone,
    keywords: "device remote 기기 원격 접속", render: () => <NetworkSettings />,
  },
  {
    id: "desktop", group: "settings.system", labelKey: "settings.nav.desktop", icon: AppWindow,
    render: () => <DesktopSettings />,
  },
  {
    id: "diagnostics", group: "settings.system", labelKey: "settings.diagnostics", icon: Info,
    keywords: "diagnosis 진단", render: () => <Diagnostics />,
  },
  {
    id: "safety", group: "settings.system", labelKey: "settings.nav.safety", icon: ShieldAlert,
    to: "/incidents", testId: "settings-nav-safety",
  },
  {
    id: "about", group: "settings.system", labelKey: "settings.nav.about", icon: Info,
    keywords: "device updates version 기기 업데이트 버전 앱 정보", render: () => <About />,
  },
  {
    id: "setup", group: "settings.system", labelKey: "settings.nav.firstRunSetup", icon: Sparkles,
    to: "/setup",
  },
];

export function SettingsPage({ section }: { section: string }) {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const utilityModelAvailable = isCapabilityAvailable(capabilities, "settings.utility_model");
  const visible = SECTIONS.filter((s) =>
    (s.id !== "utility" || utilityModelAvailable) &&
    (s.id !== "desktop" || platform.capabilities.osIntegration),
  );
  const active = visible.find((s) => s.id === section && "render" in s) ?? visible[0];
  const navigate = useNavigate();
  const router = useRouter({ warn: false });
  const { t } = useI18n();
  const [search, setSearch] = useState("");
  const term = search.trim().normalize("NFC").toLowerCase();
  const matches = term
    ? visible.filter((s) =>
        `${t(s.labelKey)} ${s.id} ${s.keywords ?? ""}`.normalize("NFC").toLowerCase().includes(term),
      )
    : visible;
  const handleBack = () => {
    if (search) setSearch("");
    else if (router?.history?.canGoBack()) router.history.back();
    else void navigate({ to: "/" });
  };
  const choose = (item: Section) => {
    setSearch("");
    if ("to" in item) void navigate({ to: item.to });
    else void navigate({ to: "/settings/$section", params: { section: item.id } });
  };
  return (
    <>
      <PageHeader
        icon={<Settings2 />}
        title={t("settings.title")}
        meta={active ? t(active.labelKey) : undefined}
        onBack={handleBack}
      />
      <div className="flex shrink-0 flex-wrap items-center gap-2 border-b border-border px-4 py-2">
        <Input
          type="search"
          data-testid="settings-search"
          aria-label={t("settings.find")}
          placeholder={t("settings.find")}
          value={search}
          className="h-10 min-w-0 flex-1 md:max-w-sm"
          onChange={(e) => setSearch(e.target.value)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === "Escape" && search) {
              e.preventDefault();
              e.stopPropagation();
              setSearch("");
            } else if (e.key === "Enter" && term && matches[0]) {
              e.preventDefault();
              choose(matches[0]);
            }
          }}
        />
        <select
          aria-label={t("settings.sectionPicker")}
          className="in h-10 max-w-[48%] px-2 text-[13px] md:hidden"
          value={active?.id}
          onChange={(e) => {
            const item = visible.find((s) => s.id === e.target.value);
            if (item) choose(item);
          }}
          data-testid="settings-section-picker"
        >
          {GROUPS.map((group) => (
            <optgroup key={group} label={t(group)}>
              {visible.filter((s) => s.group === group).map((s) => (
                <option key={s.id} value={s.id}>{t(s.labelKey)}</option>
              ))}
            </optgroup>
          ))}
        </select>
      </div>
      <div className="set min-h-0 flex-1 max-md:flex max-md:flex-col">
        <nav
          aria-label={t("settings.sectionNav")}
          className={cn("set-rail space-y-0.5", term ? "min-h-0 overflow-auto" : "hidden md:block")}
          data-testid="settings-rail"
        >
          {matches.length === 0 && <p role="status" className="p-3 text-sm">{t("search.noMatchesTitle")}</p>}
          {GROUPS.map((group) => {
            const items = matches.filter((s) => s.group === group);
            if (!items.length) return null;
            return (
              <section key={group} aria-label={t(group)}>
                <h2 className="px-3 pt-4 pb-1 text-xs font-semibold text-muted-foreground">{t(group)}</h2>
                {items.map((s) => {
                  const current = s.id === active?.id;
                  const row = (
                    <>
                      <s.icon className={cn("size-4 shrink-0", current && "text-[var(--ember)]")} />
                      <span className="min-w-0 [overflow-wrap:anywhere]">{t(s.labelKey)}</span>
                    </>
                  );
                  const className = cn(
                    "set-row ds-press hover:bg-[var(--s1)] hover:text-foreground pointer-coarse:min-h-11",
                    current && "bg-[var(--s2)] font-semibold text-foreground",
                  );
                  return "to" in s ? (
                    <Link key={s.id} to={s.to} data-testid={s.testId} className={className} onClick={() => setSearch("")}>
                      {row}
                    </Link>
                  ) : (
                    <Link
                      key={s.id}
                      to="/settings/$section"
                      params={{ section: s.id }}
                      aria-current={current ? "page" : undefined}
                      data-section={s.id}
                      className={className}
                      onClick={() => setSearch("")}
                    >
                      {row}
                    </Link>
                  );
                })}
              </section>
            );
          })}
        </nav>
        <div key={active?.id} className={cn("set-body min-h-0 flex-1 scroll-thin", term && "max-md:hidden")}>
          <div className="mx-auto w-full max-w-3xl">
            {active && "render" in active && active.render()}
          </div>
        </div>
      </div>
    </>
  );
}
