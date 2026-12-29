import type { UiLanguage } from "@codeden/contracts";
import { Link, useParams } from "@tanstack/react-router";
import {
  ChartPie,
  Ellipsis,
  History,
  Keyboard,
  Languages,
  Moon,
  Search,
  Settings,
  Sun,
} from "lucide-react";
import { lazy, Suspense, useRef, useState } from "react";
import { StatusDot } from "@/components/common/status-dot";
import { useSettings } from "@/components/settings/settings-ui";
import { useConfirmedUpdateNotice } from "@/components/shell/sidebar/sidebar-update-notice";
import { Button } from "@/components/ui/button";
import { UpdateNoticeDot } from "@/components/ui/design-system";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { isMockMode } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { isWorkTaskSession } from "@/lib/pm-work-tasks";
import { useSnapshot } from "@/lib/queries";
import { runnerStatusText } from "@/lib/runner-status";
import { shellMetrics } from "@/lib/shell-metrics";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { useResolvedTheme, useThemeStore } from "@/stores/theme";
import { useUiStore } from "@/stores/ui";

const TranscriptSearchDialog = lazy(() =>
  import("@/routes/search").then((m) => ({ default: m.TranscriptSearchDialog })),
);

function useTranscriptDialog() {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const dialog = open ? (
    <Suspense fallback={null}>
      <TranscriptSearchDialog trigger={trigger} onClose={() => setOpen(false)} />
    </Suspense>
  ) : null;
  return { dialog, trigger, openSearch: () => setOpen(true) };
}

const actionClass =
  "h-auto min-h-[var(--sz-control-md)] justify-start rounded-[var(--r-md)] py-[var(--s1u)] text-left whitespace-normal pointer-coarse:min-h-[var(--sz-control-lg)]";
const triggerClass =
  "relative size-[calc(var(--sz-control-md)-var(--s1u))] text-fg2 pointer-coarse:size-[var(--sz-control-lg)]";
const panelClass =
  "max-h-[var(--radix-popover-content-available-height)] max-w-[var(--radix-popover-content-available-width)] gap-[var(--s0_5u)] overflow-y-auto p-[var(--s1_5u)]";

function RecentSessions({ close }: { close: () => void }) {
  const { data, isError } = useSnapshot();
  const { t } = useI18n();
  const recent = data?.sessions
    .filter(
      (session) => session.role === "agent" && !session.archivedAt && !isWorkTaskSession(session),
    )
    .sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt))
    .slice(0, 10);
  return (
    <>
      <strong className="px-[var(--s3u)] py-[var(--s2u)]">{t("footer.recent")}</strong>
      {recent?.length ? (
        recent.map((session) => (
          <Button key={session.id} variant="ghost" className={actionClass} asChild>
            <Link to="/sessions/$sessionId" params={{ sessionId: session.id }} onClick={close}>
              <StatusDot status={session.status} />
              <span className="truncate">
                {session.title?.trim() || session.purpose.trim() || t("footer.untitledRecent")}
              </span>
            </Link>
          </Button>
        ))
      ) : (
        <span role="status" className="px-[var(--s3u)] py-[var(--s2u)] text-fg3">
          {recent
            ? t("footer.emptyRecent")
            : isError
              ? t("footer.failedRecent")
              : t("footer.loadingRecent")}
        </span>
      )}
    </>
  );
}

export function SidebarHistory({
  inDrawer = false,
  onNavigate,
}: {
  inDrawer?: boolean;
  onNavigate?: () => void;
} = {}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const { trigger, dialog, openSearch } = useTranscriptDialog();

  if (inDrawer) {
    return (
      <div
        data-testid="sidebar-tools-history"
        className="flex min-w-0 flex-col gap-0.5 border-t border-[var(--line)] pt-1"
      >
        <RecentSessions close={() => onNavigate?.()} />
      </div>
    );
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          ref={trigger}
          variant="ghost"
          size="icon-sm"
          className={triggerClass}
          aria-label={t("footer.recent")}
          title={t("footer.recent")}
        >
          <History className="size-[calc(var(--sz-icon-md)+var(--shell-stroke))]" />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        aria-label={t("footer.recent")}
        side="top"
        align="end"
        className={panelClass}
        collisionPadding={shellMetrics.subscriptions.viewportInset}
      >
        <RecentSessions close={() => setOpen(false)} />
        <Button
          variant="ghost"
          className={actionClass}
          onClick={() => {
            setOpen(false);
            openSearch();
          }}
        >
          <Search />
          {t("footer.search")}
        </Button>
      </PopoverContent>
      {dialog}
    </Popover>
  );
}

function IconButton({
  label,
  testId,
  expanded,
  children,
  onClick,
}: {
  label: string;
  testId?: string;
  expanded?: boolean;
  children: React.ReactNode;
  onClick?: () => void;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size={expanded ? "default" : "icon-sm"}
          className={
            expanded
              ? actionClass
              : "size-8 pointer-coarse:size-[var(--sz-control-lg)] rounded-[var(--r-md)]"
          }
          onClick={onClick}
          aria-label={label}
          data-testid={testId}
        >
          {children}
          {expanded && label}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  );
}

/** Runner status line plus quick actions. `compact` renders a vertical stack for the rail. */
export function SidebarFooter({
  compact = false,
  desktop = false,
  inDrawer = false,
  onAction,
  onCloseDrawer,
}: {
  compact?: boolean;
  desktop?: boolean;
  inDrawer?: boolean;
  onAction?: () => void;
  onCloseDrawer?: () => void;
}) {
  const [open, setOpen] = useState(false);

  const { sessionId } = useParams({ strict: false });
  const { trigger, dialog, openSearch } = useTranscriptDialog();
  const runner = useConnectionStore((s) => s.runner);
  const socket = useConnectionStore((s) => s.socket);
  const setThemePreference = useThemeStore((s) => s.setPreference);
  const openShortcuts = useUiStore((s) => s.setShortcutsOpen);
  const setUsageOverlayOpen = useUiStore((s) => s.setUsageOverlayOpen);
  const updateNotice = useConfirmedUpdateNotice();
  const { lang, setLanguage, t } = useI18n();
  const { update } = useSettings();
  const dark = useResolvedTheme() === "dark";
  const connectionLost = useLiveConnectionLost();

  const { tone, label, detail } = runnerStatusText(socket, runner);
  const handleToggleLanguage = () => {
    const next: UiLanguage = lang === "en" ? "ko" : "en";
    setOpen(false);
    setLanguage(next);
    update({ appearance: { language: next } });
    if (!inDrawer) onAction?.();
  };
  const handleToggleTheme = () => {
    const next = dark ? "light" : "dark";
    setOpen(false);
    setThemePreference(next);
    update({ appearance: { theme: next } });
    if (!inDrawer) onAction?.();
  };

  const actions = (
    <>
      <IconButton
        expanded={desktop}
        label={t("footer.shortcuts")}
        onClick={() => {
          setOpen(false);
          onAction?.();
          onCloseDrawer?.();
          openShortcuts(true);
        }}
      >
        <Keyboard />
      </IconButton>
      <IconButton
        expanded={desktop}
        label={t("footer.language")}
        testId="sidebar-language-toggle"
        onClick={handleToggleLanguage}
      >
        <Languages />
      </IconButton>
      <IconButton
        expanded={desktop}
        label={dark ? t("footer.lightTheme") : t("footer.darkTheme")}
        onClick={handleToggleTheme}
      >
        {dark ? <Sun /> : <Moon />}
      </IconButton>
    </>
  );

  if (inDrawer) {
    return (
      <div className="flex flex-col gap-0.5">
        {actions}
        {!connectionLost && (
          <div
            data-testid="sidebar-tools-status"
            className="px-[var(--s3u)] py-[var(--s2u)] text-xs whitespace-pre-wrap text-fg3 [overflow-wrap:anywhere]"
            role="status"
          >
            <StatusDot tone={tone} /> {label}
            {isMockMode && " · mock"}
            {detail !== label && <div>{detail}</div>}
          </div>
        )}
      </div>
    );
  }

  if (desktop) {
    return (
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild>
          <Button
            ref={trigger}
            variant="ghost"
            size="icon-sm"
            className={triggerClass}
            aria-label={t("footer.more")}
            title={t("footer.more")}
            aria-description={tone !== "done" ? label : undefined}
          >
            <Ellipsis className="size-[calc(var(--sz-icon-md)+var(--shell-stroke))]" />
            {tone !== "done" && (
              <span
                aria-hidden="true"
                className="absolute top-0 right-0 inline-flex"
                title={detail}
              >
                <StatusDot tone={tone} />
              </span>
            )}
          </Button>
        </PopoverTrigger>
        <PopoverContent
          aria-label={t("footer.more")}
          side="top"
          align="end"
          className={panelClass}
          collisionPadding={shellMetrics.subscriptions.viewportInset}
          style={{
            width: shellMetrics.sidebar.minWidth - 2 * shellMetrics.subscriptions.viewportInset,
          }}
        >
          <Button
            variant="ghost"
            className={actionClass}
            onClick={() => {
              setOpen(false);
              openSearch();
            }}
          >
            <Search />
            {t("footer.search")}
          </Button>
          <Button
            variant="ghost"
            className={actionClass}
            onClick={() => {
              setOpen(false);
              setUsageOverlayOpen(true);
            }}
          >
            <ChartPie />
            {t("footer.usage")}
          </Button>
          {actions}
          <div
            className="px-[var(--s3u)] py-[var(--s2u)] text-xs whitespace-pre-wrap text-fg3 [overflow-wrap:anywhere]"
            role="status"
          >
            <StatusDot tone={tone} /> {label}
            {isMockMode && " · mock"}
            {detail !== label && <div>{detail}</div>}
          </div>
        </PopoverContent>
        {dialog}
      </Popover>
    );
  }

  return (
    <div
      className={cn(
        "flex px-2.5 py-1.5",
        compact ? "flex-col items-center gap-1" : "min-h-9.5 items-center gap-0.5",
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
            <span className="rounded-[var(--r-sm)] bg-[var(--hov)] px-1 text-3xs tracking-wide text-muted-foreground/80 uppercase">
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
      {actions}
      {compact && (
        <>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                className="size-8 pointer-coarse:size-[var(--sz-control-lg)] shrink-0 rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                aria-label={t("nav.usage")}
                data-testid="sidebar-rail-usage-btn"
                onClick={() => setUsageOverlayOpen(true)}
              >
                <ChartPie />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="right">{t("nav.usage")}</TooltipContent>
          </Tooltip>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                className="relative size-8 pointer-coarse:size-[var(--sz-control-lg)] shrink-0 rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                aria-label={
                  updateNotice.hasUpdate && updateNotice.accessibleLabel
                    ? `${t("footer.settings")} · ${updateNotice.accessibleLabel}`
                    : t("footer.settings")
                }
                asChild
              >
                <Link
                  to="/settings/$section"
                  params={{ section: "general" }}
                  state={{ settingsSessionId: sessionId }}
                >
                  <Settings />
                  {updateNotice.hasUpdate && updateNotice.accessibleLabel && (
                    <UpdateNoticeDot
                      label={updateNotice.accessibleLabel}
                      testId="sidebar-rail-update-notice"
                      className="absolute top-1.5 right-1.5"
                    />
                  )}
                </Link>
              </Button>
            </TooltipTrigger>
            <TooltipContent>{t("footer.settings")}</TooltipContent>
          </Tooltip>
        </>
      )}
    </div>
  );
}
