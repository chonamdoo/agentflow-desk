import type { Project } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { Activity, Cpu, Inbox, PanelLeftOpen, Search } from "lucide-react";
import { Fragment, type ReactNode, useMemo } from "react";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { SIDEBAR, useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import { Logo } from "../logo";
import { useIsActive } from "./nav-row";
import { ProjectTile } from "./project-group";
import { useConfirmCount } from "./sidebar-bots";
import { SidebarFooter } from "./sidebar-footer";
import { SidebarUpdateNotice } from "./sidebar-update-notice";

function RailItem({
  label,
  active,
  children,
}: {
  label: string;
  active?: boolean;
  children: ReactNode;
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <div
          className={cn(
            "relative flex size-9 shrink-0 pointer-coarse:size-11 items-center justify-center rounded-[var(--r-md)] text-fg3 transition-colors hover:bg-[var(--hov)] hover:text-fg has-[:focus-visible]:bg-[var(--hov)] has-[:focus-visible]:text-fg has-[:focus-visible]:outline-[length:var(--border-focus)] has-[:focus-visible]:outline-solid has-[:focus-visible]:outline-[var(--fg3)] has-[:focus-visible]:outline-offset-[calc(-1*var(--border-focus))] [&>a]:flex [&>a]:size-full [&>a]:items-center [&>a]:justify-center [&>a]:outline-none [&>button]:flex [&>button]:size-full [&>button]:items-center [&>button]:justify-center [&>button]:outline-none",
            active && "bg-[var(--sel)] text-fg has-[:focus-visible]:bg-[var(--sel)]",
          )}
        >
          {children}
        </div>
      </TooltipTrigger>
      <TooltipContent side="right">{label}</TooltipContent>
    </Tooltip>
  );
}

const EMPTY_PROJECTS: Project[] = [];
const EMPTY_PROJECT_IDS: string[] = [];

export function SidebarRail({ onExpand }: { onExpand?: () => void } = {}) {
  const projects = useSnapshotData((s) => s.projects, EMPTY_PROJECTS);
  const waitingProjectIds = useSnapshotData(
    (snap) =>
      [
        ...new Set(
          snap.sessions.flatMap((session) =>
            session.status === "waiting" && session.projectId ? [session.projectId] : [],
          ),
        ),
      ].sort(),
    EMPTY_PROJECT_IDS,
  );
  const waitingProjects = useMemo(() => new Set(waitingProjectIds), [waitingProjectIds]);
  const { t } = useI18n();
  const toggleLayout = useLayoutStore((s) => s.toggleSidebar);
  const toggleSidebar = onExpand ?? toggleLayout;
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const inboxActive = useIsActive("/inbox");
  const botsActive = useIsActive("/bots", false);
  const healthStudioActive = useIsActive("/health-studio", false);
  const inboxCount = useConfirmCount();

  return (
    <aside
      style={{ width: SIDEBAR.rail }}
      data-testid="app-sidebar-rail"
      className="flex h-full shrink-0 flex-col items-center border-r border-[var(--line)] bg-[var(--rail,var(--sidebar))]"
    >
      <div className="flex h-12 items-center">
        <Logo className="size-5.5" small />
      </div>
      <div className="flex flex-col items-center gap-1">
        <RailItem
          label={t("nav.expandSidebarTip", { shortcut: formatCombo(shortcut("sidebar").combo) })}
        >
          <button type="button" onClick={toggleSidebar} aria-label={t("nav.expandSidebar")}>
            <PanelLeftOpen className="size-4" />
          </button>
        </RailItem>
        <RailItem label={t("nav.searchTip", { shortcut: formatCombo(shortcut("palette").combo) })}>
          <button
            type="button"
            onClick={(event) => openPalette(true, event.currentTarget)}
            aria-label={t("nav.search")}
          >
            <Search className="size-4" />
          </button>
        </RailItem>
        <RailItem label={t("nav.railInbox", { count: inboxCount })} active={inboxActive}>
          <Link to="/inbox" aria-label={t("nav.inbox")}>
            <Inbox className="size-4" />
            {inboxCount > 0 && (
              <span className="absolute top-1 right-1 flex h-4 min-w-4 items-center justify-center rounded-full bg-status-waiting px-1 text-[length:var(--t-2xs)] leading-none font-bold text-[var(--bg)]">
                {inboxCount}
              </span>
            )}
          </Link>
        </RailItem>
        <RailItem label={t("nav.bots")} active={botsActive}>
          <Link to="/bots" aria-label={t("nav.bots")}>
            <Cpu className="size-4" />
          </Link>
        </RailItem>
        <RailItem label={t("nav.healthStudio")} active={healthStudioActive}>
          <Link to="/health-studio" aria-label={t("nav.healthStudio")}>
            <Activity className="size-4" />
          </Link>
        </RailItem>
      </div>
      <div className="my-3 h-px w-6 bg-sidebar-border" />
      <div className="flex min-h-0 flex-1 flex-col items-center gap-1 overflow-y-auto pb-8 scroll-pb-8 scroll-thin">
        {projects.map((p, i) => {
          const waiting = waitingProjects.has(p.id);
          const endsPinned = p.pinned && projects[i + 1]?.pinned === false;
          return (
            <Fragment key={p.id}>
              <RailItem label={p.pinned ? t("nav.railPinned", { name: p.name }) : p.name}>
                <Link to="/projects/$projectId" params={{ projectId: p.id }} aria-label={p.name}>
                  <ProjectTile project={p} className="size-6 rounded-md text-xs" />
                  {waiting && (
                    <span className="absolute top-1 right-1 size-2 rounded-full bg-status-waiting ring-2 ring-sidebar" />
                  )}
                </Link>
              </RailItem>
              {endsPinned && <div className="my-1 h-px w-4 shrink-0 bg-sidebar-border" />}
            </Fragment>
          );
        })}
      </div>
      <SidebarUpdateNotice compact />
      <SidebarFooter compact />
    </aside>
  );
}
