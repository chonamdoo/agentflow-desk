import { Link, useNavigate } from "@tanstack/react-router";
import { Activity, CheckCircle2, Cpu, FolderSearch, Home, PanelLeftOpen, Search } from "lucide-react";
import { Fragment, type ReactNode } from "react";
import { ProjectChooser } from "@/components/ui/project-chooser";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useI18n } from "@/lib/i18n";
import { useSnapshot } from "@/lib/queries";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { SIDEBAR, useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import { Logo } from "../logo";
import { useIsActive } from "./nav-row";
import { ProjectTile } from "./project-group";
import { SidebarFooter } from "./sidebar-footer";

const NON_ACTIONABLE_INBOX_KINDS = new Set(["message", "automation_result"]);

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
            "relative flex size-9 pointer-coarse:size-10 items-center justify-center rounded-[var(--r-md,9px)] text-muted-foreground transition-colors hover:bg-[var(--s2,var(--sidebar-accent))] hover:text-foreground [&>a]:flex [&>a]:size-full [&>a]:items-center [&>a]:justify-center [&>button]:flex [&>button]:size-full [&>button]:items-center [&>button]:justify-center",
            active &&
              "bg-[var(--s2,var(--sidebar-accent))] text-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--sidebar-border))]",
          )}
        >
          {children}
        </div>
      </TooltipTrigger>
      <TooltipContent side="right">{label}</TooltipContent>
    </Tooltip>
  );
}

export function SidebarRail({ onExpand }: { onExpand?: () => void } = {}) {
  const { data } = useSnapshot();
  const { t } = useI18n();
  const navigate = useNavigate();
  const projects = data?.projects.filter((p) => !p.archivedAt) ?? [];
  const waitingProjects = new Set<string>();
  for (const session of data?.sessions ?? []) {
    if (session.projectId && !session.archivedAt && session.status === "waiting") {
      waitingProjects.add(session.projectId);
    }
  }
  const toggleLayout = useLayoutStore((s) => s.toggleSidebar);
  const toggleSidebar = onExpand ?? toggleLayout;
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const homeActive = useIsActive("/");
  const inboxActive = useIsActive("/inbox");
  const botsActive = useIsActive("/bots", false);
  const healthStudioActive = useIsActive("/health-studio", false);
  const inboxCount =
    data?.inbox.filter((i) => i.status === "open" && !NON_ACTIONABLE_INBOX_KINDS.has(i.kind))
      .length ?? 0;

  return (
    <aside
      style={{ width: SIDEBAR.rail }}
      data-testid="app-sidebar-rail"
      className="flex h-full shrink-0 flex-col items-center bg-[var(--sunk,var(--sidebar))]"
    >
      <div className="flex h-12 items-center">
        <Logo className="size-[22px]" small />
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
          <button type="button" onClick={() => openPalette(true)} aria-label={t("nav.search")}>
            <Search className="size-4" />
          </button>
        </RailItem>
        <RailItem label={t("nav.home")} active={homeActive}>
          <Link to="/" aria-label={t("nav.home")}>
            <Home className="size-4" />
          </Link>
        </RailItem>
        <RailItem label={t("nav.railInbox", { count: inboxCount })} active={inboxActive}>
          <Link to="/inbox" aria-label={t("nav.inbox")}>
            <CheckCircle2 className="size-4" />
            {inboxCount > 0 && (
              <span className="absolute top-1 right-1 flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-status-waiting px-1 text-[9px] font-bold text-black/80">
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
        {projects.length > 0 && (
          <RailItem label={t("home.switchProject")}>
            <ProjectChooser
              projects={projects}
              title={t("home.switchProject")}
              onSelect={(projectId) => void navigate({ to: "/projects/$projectId", params: { projectId } })}
            >
              <button type="button" aria-label={t("home.switchProject")} data-testid="rail-switch-project">
                <FolderSearch className="size-4" />
              </button>
            </ProjectChooser>
          </RailItem>
        )}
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
      <SidebarFooter compact />
    </aside>
  );
}
