import type { Session } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import {
  Bot,
  ChartColumnBig,
  Cpu,
  FolderPlus,
  Inbox,
  Lightbulb,
  MessageSquare,
  PanelLeftClose,
  Pin,
  Plus,
  Search,
  ShieldAlert,
  X,
} from "lucide-react";
import { AfGlobalHoldButton } from "@/components/af/af-hold-banner";
import { Hotkey, SectionLabel } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { splitPinned } from "@/lib/project-order";
import { useSnapshot } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import { Logo } from "../logo";
import { NavRow, rowBase } from "./nav-row";
import { SortableProjectGroup } from "./project-list";
import { SidebarFooter } from "./sidebar-footer";

/** Waiting sessions in a soft amber box; hidden when nothing waits (§11.1). */
function WaitingOnYou({
  sessions,
  projectName,
}: {
  sessions: Session[];
  projectName: (id: string | null) => string;
}) {
  if (sessions.length === 0) return null;
  return (
    <div className="mx-3 mt-2 rounded-[var(--r-lg,12px)] border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_28%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_7%,var(--s1,var(--card)))] p-1 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]">
      <div className="flex items-center gap-2 px-2 pt-1 pb-0.5">
        <span className="text-3xs font-semibold tracking-[0.085em] text-[var(--needs,var(--status-waiting))] uppercase">
          Waiting on you
        </span>
        <span className="ml-auto font-mono text-3xs font-semibold text-[var(--needs,var(--status-waiting))] tabular-nums">
          {sessions.length}
        </span>
      </div>
      {sessions.slice(0, 4).map((s) => (
        <NavRow
          key={s.id}
          href={`/sessions/${s.id}`}
          link={{ to: "/sessions/$sessionId", params: { sessionId: s.id } }}
          className="h-auto py-1"
        >
          <StatusDot status={s.status} className="mt-0.5 self-start" />
          <span className="min-w-0 flex-1">
            <span className="block truncate">{s.title ?? s.purpose}</span>
            <span className="block truncate text-3xs text-muted-foreground">
              {projectName(s.projectId)}
            </span>
          </span>
        </NavRow>
      ))}
    </div>
  );
}

/**
 * Left sidebar (§13): orchestrator, inbox, waiting work, projects, runner status. In the
 * phone/tablet drawer, `onClose` replaces the collapse button.
 */
export function Sidebar({ width, onClose }: { width: number | string; onClose?: () => void }) {
  const { data } = useSnapshot();
  const toggleSidebar = useLayoutStore((s) => s.toggleSidebar);
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const openAddProject = useUiStore((s) => s.setAddProjectOpen);

  const inbox = data?.inbox.filter((i) => i.status === "open") ?? [];
  const urgent = inbox.some((i) => i.kind === "approval" || i.kind === "question");
  const orchestrator = data?.sessions.findLast((s) => s.role === "orchestrator" && !s.archivedAt);
  const waiting = data?.sessions.filter((s) => s.status === "waiting" && s.role === "agent") ?? [];
  const projectName = (id: string | null) => data?.projects.find((p) => p.id === id)?.name ?? "";
  const fixedOrder = Boolean(data?.af?.projects.length);
  const projects = data?.projects ?? [];
  const { pinned, others } = fixedOrder ? { pinned: [], others: projects } : splitPinned(projects);

  return (
    <aside
      style={{ width }}
      className="flex h-full shrink-0 flex-col overflow-hidden bg-[var(--sunk,var(--sidebar))] text-sidebar-foreground"
    >
      <div className="flex h-12 shrink-0 items-center gap-2.5 border-b border-[var(--line,var(--sidebar-border))] pr-2 pl-4">
        <Logo className="size-6 shrink-0" />
        <span className="min-w-0 truncate text-[14px] font-bold tracking-tight text-foreground">
          AgentFlow
        </span>
        {onClose ? (
          <Button
            variant="ghost"
            size="icon-sm"
            className="ml-auto shrink-0 text-muted-foreground"
            onClick={onClose}
            aria-label="Close menu"
          >
            <X />
          </Button>
        ) : (
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="icon-sm"
                className="ml-auto shrink-0 text-muted-foreground"
                onClick={toggleSidebar}
                aria-label="Collapse sidebar"
              >
                <PanelLeftClose />
              </Button>
            </TooltipTrigger>
            <TooltipContent>Collapse sidebar · Ctrl B</TooltipContent>
          </Tooltip>
        )}
      </div>

      <div className="px-3 pt-2.5 pb-2">
        <button
          type="button"
          onClick={() => openPalette(true)}
          className="flex h-8 w-full min-w-0 items-center gap-2 rounded-[var(--r-md,9px)] bg-[var(--s1,var(--background))] px-2.5 text-[12.5px] text-muted-foreground shadow-[inset_0_0_0_1px_var(--line-2,var(--sidebar-border))] transition-colors hover:bg-[var(--s2,var(--sidebar-accent))] hover:text-foreground pointer-coarse:h-10"
        >
          <Search className="size-3.5 shrink-0" />
          <span className="min-w-0 truncate">Search or run…</span>
          <Hotkey keys="Ctrl K" className="ml-auto shrink-0" />
        </button>
      </div>

      <nav className="flex flex-col gap-0.5 px-3" data-testid="sidebar-tree-root">
        <NavRow href="/" link={{ to: "/" }}>
          <span
            data-testid="sidebar-orchestrator"
            className="flex size-4 shrink-0 items-center justify-center rounded-[5px] bg-[color-mix(in_oklch,var(--ember,var(--primary))_16%,transparent)] text-[var(--ember,var(--primary))]"
          >
            <Bot className="size-3 shrink-0" />
          </span>
          <span className="min-w-0 flex-1 truncate font-medium">Orchestrator</span>
          {orchestrator && <StatusDot status={orchestrator.status} />}
        </NavRow>
        <NavRow href="/inbox" link={{ to: "/inbox" }}>
          <Inbox className="size-4 shrink-0 text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate">Inbox</span>
          {inbox.length > 0 && (
            <span
              data-testid="sidebar-inbox-total-badge"
              className={cn(
                "flex h-[18px] min-w-[18px] shrink-0 items-center justify-center rounded-full px-1.5 font-mono text-3xs font-semibold tabular-nums",
                urgent
                  ? "bg-[var(--needs,var(--status-waiting))] text-[var(--ember-ink,#181410)]"
                  : "bg-[var(--s2,var(--sidebar-accent))] text-sidebar-foreground shadow-[inset_0_0_0_1px_var(--line,var(--sidebar-border))]",
              )}
            >
              {inbox.length}
            </span>
          )}
        </NavRow>
        <NavRow href="/bots" link={{ to: "/bots" }}>
          <Cpu className="size-4 shrink-0 text-muted-foreground" data-testid="sidebar-bots" />
          <span className="min-w-0 flex-1 truncate">Bots</span>
        </NavRow>
        <NavRow href="/channels" link={{ to: "/channels" }}>
          <MessageSquare
            className="size-4 shrink-0 text-muted-foreground"
            data-testid="sidebar-channels"
          />
          <span className="min-w-0 flex-1 truncate">Channels</span>
        </NavRow>
        <NavRow href="/reports" link={{ to: "/reports" }}>
          <ChartColumnBig className="size-4 shrink-0 text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate">Usage</span>
        </NavRow>
        <NavRow href="/incidents" link={{ to: "/incidents" }}>
          <ShieldAlert className="size-4 shrink-0 text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate">Incidents</span>
        </NavRow>
        <NavRow href="/think" link={{ to: "/think" }}>
          <Lightbulb className="size-4 shrink-0 text-muted-foreground" />
          <span className="min-w-0 flex-1 truncate">Think / Ideas</span>
        </NavRow>
      </nav>

      {data?.af && (
        <div className="px-3 pt-2">
          <AfGlobalHoldButton compact />
        </div>
      )}

      <WaitingOnYou sessions={waiting} projectName={projectName} />

      {/*
        The scroll area wraps its content in a `display: table` box that grows to the widest
        row, which stops `truncate` from ever applying. A block box keeps rows at the sidebar's
        width, so titles end in an ellipsis and trailing details stay visible.
      */}
      <ScrollArea
        data-testid="sidebar-projects"
        className="mt-3 min-h-0 flex-1 [&_[data-slot=scroll-area-viewport]>div]:block!"
      >
        <div className="flex min-w-0 flex-col gap-1 px-3 pb-3">
          {pinned.length > 0 && (
            <section aria-label="Pinned projects" className="flex flex-col gap-1">
              <div className="flex h-7 items-center gap-1.5 pt-1 pl-2">
                <Pin className="size-3 text-muted-foreground/70" />
                <SectionLabel>Pinned</SectionLabel>
              </div>
              <SortableProjectGroup
                projects={pinned}
                sessions={data?.sessions ?? []}
                label="Pinned"
              />
            </section>
          )}
          <section aria-label="Projects" className="flex flex-col gap-1">
            <div className={cn("flex h-7 items-center pl-2", pinned.length > 0 && "mt-2")}>
              <SectionLabel>Projects</SectionLabel>
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    className="ml-auto text-muted-foreground"
                    aria-label="Add project"
                    onClick={() => openAddProject(true)}
                  >
                    <Plus />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>Add a project</TooltipContent>
              </Tooltip>
            </div>
            <SortableProjectGroup
              projects={others}
              sessions={data?.sessions ?? []}
              label="Projects"
              fixedOrder={fixedOrder}
            />
          </section>
          {data && data.projects.length === 0 && (
            <button
              type="button"
              onClick={() => openAddProject(true)}
              className={cn(rowBase, "text-muted-foreground")}
            >
              <FolderPlus className="size-4" /> Add your first project
            </button>
          )}
          {data && (
            <Link
              to="/setup"
              className="mt-2 px-2 text-3xs text-muted-foreground/60 hover:text-muted-foreground"
            >
              Run first-time setup again
            </Link>
          )}
        </div>
      </ScrollArea>

      <SidebarFooter />
    </aside>
  );
}
