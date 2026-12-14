import type { UiLanguage } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { Keyboard, Languages, Moon, Settings, Sun } from "lucide-react";
import { StatusDot } from "@/components/common/status-dot";
import { useSettings } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { isMockMode } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { runnerStatusText } from "@/lib/runner-status";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { resolveTheme, useThemeStore } from "@/stores/theme";
import { useUiStore } from "@/stores/ui";

function IconButton({
  label,
  testId,
  children,
  onClick,
}: {
  label: string;
  testId?: string;
  children: React.ReactNode;
  onClick?: () => void;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon-sm"
          className="size-8 pointer-coarse:size-[var(--sz-control-lg)] shrink-0 rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--s2)] hover:text-[var(--fg)]"
          onClick={onClick}
          aria-label={label}
          data-testid={testId}
        >
          {children}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}

/** Runner status line plus quick actions. `compact` renders a vertical stack for the rail. */
export function SidebarFooter({ compact = false }: { compact?: boolean }) {
  const runner = useConnectionStore((s) => s.runner);
  const socket = useConnectionStore((s) => s.socket);
  const preference = useThemeStore((s) => s.preference);
  const setThemePreference = useThemeStore((s) => s.setPreference);
  const openShortcuts = useUiStore((s) => s.setShortcutsOpen);
  const { lang, setLanguage, t } = useI18n();
  const { update } = useSettings();
  const dark = resolveTheme(preference) === "dark";

  const { tone, label, detail } = runnerStatusText(socket, runner);
  const handleToggleLanguage = () => {
    const next: UiLanguage = lang === "en" ? "ko" : "en";
    setLanguage(next);
    update({ appearance: { language: next } });
  };
  const handleToggleTheme = () => {
    const next = dark ? "light" : "dark";
    setThemePreference(next);
    update({ appearance: { theme: next } });
  };

  return (
    <div
      className={cn(
        "flex border-t border-[var(--line)] px-2.5 py-1.5",
        compact ? "flex-col items-center gap-1" : "min-h-[38px] items-center gap-0.5",
      )}
    >
      {!compact && (
        <div
          className="flex min-w-0 flex-1 items-center gap-[var(--s2u)] px-[var(--s1_5u)] text-[length:var(--t-2xs)] text-[var(--fg3)]"
          role="status"
          title={detail}
        >
          <StatusDot tone={tone} />
          <span className="min-w-0 truncate whitespace-nowrap">{label}</span>
          {isMockMode && (
            <span className="rounded border border-border px-1 text-3xs tracking-wide text-muted-foreground/80 uppercase">
              mock
            </span>
          )}
        </div>
      )}
      {compact && (
        <div role="status" title={detail}>
          <StatusDot tone={tone} className="mb-1" />
          <span className="sr-only">{label}</span>
        </div>
      )}
      <IconButton label={t("footer.shortcuts")} onClick={() => openShortcuts(true)}>
        <Keyboard />
      </IconButton>
      <IconButton
        label={t("footer.language")}
        testId="sidebar-language-toggle"
        onClick={handleToggleLanguage}
      >
        <Languages />
      </IconButton>
      <IconButton
        label={dark ? t("footer.lightTheme") : t("footer.darkTheme")}
        onClick={handleToggleTheme}
      >
        {dark ? <Sun /> : <Moon />}
      </IconButton>
      {compact && (
        <Tooltip>
          <TooltipTrigger asChild>
            <Button
              variant="ghost"
              size="icon-sm"
              className="size-8 pointer-coarse:size-[var(--sz-control-lg)] shrink-0 rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--s2)] hover:text-[var(--fg)]"
              aria-label={t("footer.settings")}
              asChild
            >
              <Link to="/settings/$section" params={{ section: "general" }}>
                <Settings />
              </Link>
            </Button>
          </TooltipTrigger>
          <TooltipContent>{t("footer.settings")}</TooltipContent>
        </Tooltip>
      )}
    </div>
  );
}
