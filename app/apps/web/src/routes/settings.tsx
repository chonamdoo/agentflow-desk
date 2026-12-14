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
  RefreshCw,
  Settings2,
  ShieldAlert,
  ShieldCheck,
  SlidersHorizontal,
  Smartphone,
  Sparkles,
} from "lucide-react";
import { type ReactNode, useState } from "react";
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
import { WebUpdateSection } from "@/components/settings/web-update-card";
import { Logo } from "@/components/shell/logo";
import { Button } from "@/components/ui/button";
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
            {isMockMode && (
              <p className="mt-1 text-2xs text-status-waiting">{t("settings.about.mockBanner")}</p>
            )}
          </div>
        </div>
      </div>
    </SettingsSection>
  );
}

const SECTIONS: { id: string; labelKey: MessageKey; icon: LucideIcon; render: () => ReactNode }[] =
  [
    {
      id: "general",
      labelKey: "settings.nav.general",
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
      id: "providers",
      labelKey: "settings.nav.providers",
      icon: Bot,
      render: () => <ProviderSettings />,
    },
    {
      id: "autonomy",
      labelKey: "settings.nav.autonomy",
      icon: ShieldCheck,
      render: () => <AutonomySettings />,
    },
    {
      id: "github",
      labelKey: "settings.nav.github",
      icon: GitPullRequest,
      render: () => <GithubSettings />,
    },
    { id: "voice", labelKey: "settings.nav.voice", icon: Mic, render: () => <VoiceSettings /> },
    {
      id: "images",
      labelKey: "settings.nav.images",
      icon: ImageIcon,
      render: () => <ImageSettings />,
    },
    {
      id: "utility",
      labelKey: "settings.nav.utility",
      icon: Cpu,
      render: () => <UtilitySettings />,
    },
    {
      id: "notifications",
      labelKey: "settings.nav.notifications",
      icon: Bell,
      render: () => <NotificationSettings />,
    },
    {
      id: "network",
      labelKey: "settings.nav.network",
      icon: Smartphone,
      render: () => <NetworkSettings />,
    },
    {
      id: "updates",
      labelKey: "settings.nav.updates",
      icon: RefreshCw,
      render: () => <WebUpdateSection />,
    },
    ...(platform.capabilities.osIntegration
      ? [
          {
            id: "desktop",
            labelKey: "settings.nav.desktop" as const,
            icon: AppWindow,
            render: () => <DesktopSettings />,
          },
        ]
      : []),
    {
      id: "shortcuts",
      labelKey: "settings.nav.shortcuts",
      icon: Keyboard,
      render: () => <SettingsShortcuts />,
    },
    { id: "about", labelKey: "settings.nav.about", icon: Info, render: () => <About /> },
  ];

export function SettingsPage({ section }: { section: string }) {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const utilityModelAvailable = isCapabilityAvailable(capabilities, "settings.utility_model");
  const visibleSections = utilityModelAvailable
    ? SECTIONS
    : SECTIONS.filter((s) => s.id !== "utility");
  const active = visibleSections.find((s) => s.id === section) ?? visibleSections[0];
  const navigate = useNavigate();
  const router = useRouter({ warn: false });
  const { t } = useI18n();
  const handleBack = () => {
    if (router?.history?.canGoBack()) {
      router.history.back();
      return;
    }
    void navigate({ to: "/" });
  };
  return (
    <>
      <PageHeader
        icon={<Settings2 />}
        title={t("settings.title")}
        meta={active ? t(active.labelKey) : undefined}
        onBack={handleBack}
      />
      <div className="shrink-0 border-b border-border px-4 py-2 md:hidden">
        <select
          aria-label={t("settings.sectionPicker")}
          className="in h-10 px-3 text-[13px]"
          value={active?.id}
          onChange={(e) =>
            void navigate({ to: "/settings/$section", params: { section: e.target.value } })
          }
          data-testid="settings-section-picker"
        >
          {visibleSections.map((s) => (
            <option key={s.id} value={s.id}>
              {t(s.labelKey)}
            </option>
          ))}
        </select>
      </div>
      <div className="set min-h-0 flex-1 max-md:flex max-md:flex-col">
        <nav
          aria-label={t("settings.sectionNav")}
          className="set-rail hidden space-y-0.5 md:block"
          data-testid="settings-rail"
        >
          {visibleSections.slice(0, 2).map((s) => {
            const current = s.id === active?.id;
            return (
              <Link
                key={s.id}
                to="/settings/$section"
                params={{ section: s.id }}
                aria-current={current ? "page" : undefined}
                data-section={s.id}
                className={cn(
                  "set-row ds-press hover:bg-[var(--s1)] hover:text-foreground pointer-coarse:min-h-10",
                  current &&
                    "bg-[var(--s2)] font-[620] text-foreground shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line),var(--lift-1)]",
                )}
              >
                <s.icon className={cn("size-4 shrink-0", current && "text-[var(--ember)]")} />
                <span>{t(s.labelKey)}</span>
              </Link>
            );
          })}
          <Link
            to="/channels"
            data-testid="settings-nav-connections"
            className="set-row transition-colors hover:bg-[var(--s1)] hover:text-foreground"
          >
            <MessageSquare className="size-4 shrink-0" />
            <span>{t("settings.nav.connections")}</span>
          </Link>
          <Link
            to="/agents"
            data-testid="settings-nav-dev-config"
            className="set-row transition-colors hover:bg-[var(--s1)] hover:text-foreground"
          >
            <SlidersHorizontal className="size-4 shrink-0" />
            <span>{t("settings.nav.devConfig")}</span>
          </Link>
          <Link
            to="/reports"
            data-testid="settings-nav-usage"
            className="set-row transition-colors hover:bg-[var(--s1)] hover:text-foreground"
          >
            <ChartColumnBig className="size-4 shrink-0" />
            <span>{t("settings.nav.usage")}</span>
          </Link>
          <Link
            to="/incidents"
            data-testid="settings-nav-safety"
            className="set-row transition-colors hover:bg-[var(--s1)] hover:text-foreground"
          >
            <ShieldAlert className="size-4 shrink-0" />
            <span>{t("settings.nav.safety")}</span>
          </Link>
          <hr className="hr my-2.5 mx-2" />
          {visibleSections.slice(2).map((s) => {
            const current = s.id === active?.id;
            return (
              <Link
                key={s.id}
                to="/settings/$section"
                params={{ section: s.id }}
                aria-current={current ? "page" : undefined}
                data-section={s.id}
                className={cn(
                  "set-row ds-press hover:bg-[var(--s1)] hover:text-foreground pointer-coarse:min-h-10",
                  current &&
                    "bg-[var(--s2)] font-[620] text-foreground shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line),var(--lift-1)]",
                )}
              >
                <s.icon className={cn("size-4 shrink-0", current && "text-[var(--ember)]")} />
                <span>{t(s.labelKey)}</span>
              </Link>
            );
          })}
          <hr className="hr my-2.5 mx-2" />
          <Link
            to="/setup"
            className="set-row transition-colors hover:bg-[var(--s1)] hover:text-foreground"
          >
            <Sparkles className="size-4 shrink-0" />
            <span>{t("settings.nav.firstRunSetup")}</span>
          </Link>
        </nav>
        <div className="set-body min-h-0 flex-1 scroll-thin">
          <div className="mx-auto w-full max-w-3xl">{active?.render()}</div>
        </div>
      </div>
    </>
  );
}
