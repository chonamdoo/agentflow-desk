import { CODEDEN_VERSION } from "@codeden/contracts";
import { Link, useNavigate } from "@tanstack/react-router";
import {
  AppWindow,
  Bell,
  Bot,
  ChartColumnBig,
  Cpu,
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
import type { ReactNode } from "react";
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
import { SettingsSection } from "@/components/settings/settings-ui";
import { SettingsShortcuts } from "@/components/settings/shortcuts-section";
import { UpdateCheck } from "@/components/settings/update-check";
import { Logo } from "@/components/shell/logo";
import { isMockMode } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { useSnapshot } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { PageHeader } from "./page-header";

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
      render: () => <GeneralSettings />,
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
  const active = SECTIONS.find((s) => s.id === section) ?? SECTIONS[0];
  const navigate = useNavigate();
  const { t } = useI18n();
  return (
    <>
      <PageHeader
        icon={<Settings2 />}
        title={t("settings.title")}
        meta={active ? t(active.labelKey) : undefined}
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
          {SECTIONS.map((s) => (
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
          {SECTIONS.slice(0, 2).map((s) => {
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
          {SECTIONS.slice(2).map((s) => {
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
