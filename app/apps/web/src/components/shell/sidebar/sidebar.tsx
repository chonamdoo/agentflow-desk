import { isSideChatSession, type Session } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import {
  Bot,
  ChartColumnBig,
  ChevronRight,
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
import { useState } from "react";
import { Hotkey, SectionLabel } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { statusTone } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { splitPinned } from "@/lib/project-order";
import { useSnapshot } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import { type BotEyeState, BotGlyph } from "../bot-glyph";
import { Logo } from "../logo";
import { NavRow, rowBase } from "./nav-row";
import { SortableProjectGroup } from "./project-list";
import { SidebarFooter } from "./sidebar-footer";

const SIDEBAR_SPLIT_KEY = "agentflow.sidebarBranches.v1";

interface BranchState {
  orchestrator: boolean;
  bots: boolean;
}

function readBranchState(): BranchState {
  try {
    const raw = window.localStorage.getItem(SIDEBAR_SPLIT_KEY);
    if (!raw) return { orchestrator: true, bots: true };
    const parsed = JSON.parse(raw) as Partial<BranchState>;
    return {
      orchestrator: parsed.orchestrator !== false,
      bots: parsed.bots !== false,
    };
  } catch {
    return { orchestrator: true, bots: true };
  }
}

function writeBranchState(next: BranchState): void {
  try {
    window.localStorage.setItem(SIDEBAR_SPLIT_KEY, JSON.stringify(next));
  } catch {
    return;
  }
}

function orchestratorEyeState(session: Session | undefined): BotEyeState {
  if (!session) return "idle";
  const tone = statusTone[session.status];
  if (tone === "running") return "working";
  if (tone === "waiting") return "needs";
  if (tone === "failed") return "failed";
  if (tone === "done") return "done";
  return "idle";
}

function WaitingOnYou({
  sessions,
  projectName,
}: {
  sessions: Session[];
  projectName: (id: string | null) => string;
}) {
  const { t } = useI18n();
  if (sessions.length === 0) return null;
  return (
    <div className="mx-3 mt-2 rounded-[var(--r-lg,12px)] border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_28%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_7%,var(--s1,var(--card)))] p-1 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]">
      <div className="flex items-center gap-2 px-2 pt-1 pb-0.5">
        <span className="text-3xs font-semibold tracking-[0.085em] text-[var(--needs,var(--status-waiting))] uppercase">
          {t("nav.waitingOnYou")}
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

export function Sidebar({ width, onClose }: { width: number | string; onClose?: () => void }) {
  const { data } = useSnapshot();
  const { t } = useI18n();
  const toggleSidebar = useLayoutStore((s) => s.toggleSidebar);
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const openAddProject = useUiStore((s) => s.setAddProjectOpen);
  const [branches, setBranches] = useState<BranchState>(() => readBranchState());

  const toggleBranch = (branch: keyof BranchState) => {
    setBranches((prev) => {
      const next = { ...prev, [branch]: !prev[branch] };
      writeBranchState(next);
      return next;
    });
  };

  const inbox = data?.inbox.filter((i) => i.status === "open") ?? [];
  const urgent = inbox.some((i) => i.kind === "approval" || i.kind === "question");
  const orchestrator = data?.sessions.findLast((s) => s.role === "orchestrator" && !s.archivedAt);
  const waiting =
    data?.sessions.filter(
      (s) => s.status === "waiting" && s.role === "agent" && !isSideChatSession(s),
    ) ?? [];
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
            aria-label={t("nav.closeMenu")}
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
                aria-label={t("nav.collapseSidebar")}
              >
                <PanelLeftClose />
              </Button>
            </TooltipTrigger>
            <TooltipContent>{t("nav.collapseSidebarTip")}</TooltipContent>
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
          <span className="min-w-0 truncate">{t("nav.searchOrRun")}</span>
          <Hotkey keys="Ctrl K" className="ml-auto shrink-0" />
        </button>
      </div>

      <nav className="flex flex-col gap-1 px-3" data-testid="sidebar-tree-root">
        <div data-testid="sidebar-branch-orchestrator" className="flex flex-col gap-0.5">
          <button
            type="button"
            aria-expanded={branches.orchestrator}
            data-testid="sidebar-toggle-orchestrator"
            onClick={() => toggleBranch("orchestrator")}
            className="flex h-6 items-center gap-1.5 px-2 text-3xs font-bold tracking-[0.09em] text-fg4 uppercase transition-colors hover:text-fg2"
          >
            <ChevronRight
              className={cn(
                "size-3 shrink-0 transition-transform duration-150",
                branches.orchestrator && "rotate-90",
              )}
            />
            <Bot className="size-3 shrink-0" />
            <span>{t("nav.orchestrator")}</span>
          </button>
          {branches.orchestrator && (
            <>
              <NavRow href="/" link={{ to: "/" }}>
                <span data-testid="sidebar-orchestrator" className="flex shrink-0 items-center">
                  <BotGlyph
                    silhouette="hex"
                    eyeState={orchestratorEyeState(orchestrator)}
                    hue="var(--agent-7)"
                    ground="var(--sunk)"
                    size={18}
                    showPip
                  />
                </span>
                <span className="min-w-0 flex-1 truncate font-medium">{t("nav.orchestrator")}</span>
                {orchestrator && <StatusDot status={orchestrator.status} />}
              </NavRow>
              <NavRow href="/think" link={{ to: "/think" }}>
                <Lightbulb className="size-4 shrink-0 text-muted-foreground" />
                <span className="min-w-0 flex-1 truncate">{t("nav.think")}</span>
              </NavRow>
            </>
          )}
        </div>

        <div data-testid="sidebar-branch-bots" className="flex flex-col gap-0.5">
          <button
            type="button"
            aria-expanded={branches.bots}
            data-testid="sidebar-toggle-bots"
            onClick={() => toggleBranch("bots")}
            className="flex h-6 items-center gap-1.5 px-2 text-3xs font-bold tracking-[0.09em] text-fg4 uppercase transition-colors hover:text-fg2"
          >
            <ChevronRight
              className={cn(
                "size-3 shrink-0 transition-transform duration-150",
                branches.bots && "rotate-90",
              )}
            />
            <Cpu className="size-3 shrink-0" />
            <span>{t("nav.bots")}</span>
          </button>
          {branches.bots && (
            <NavRow href="/bots" link={{ to: "/bots" }}>
              <span data-testid="sidebar-bots" className="flex shrink-0 items-center">
                <BotGlyph
                  silhouette="circle"
                  eyeState="working"
                  hue="var(--agent-2)"
                  ground="var(--sunk)"
                  size={18}
                  showPip
                />
              </span>
              <span className="min-w-0 flex-1 truncate font-medium">{t("nav.bots")}</span>
            </NavRow>
          )}
        </div>

        <div className="my-0.5 h-px bg-[var(--line)]" />

        <div className="flex flex-col gap-0.5">
          <NavRow href="/inbox" link={{ to: "/inbox" }}>
            <Inbox className="size-4 shrink-0 text-muted-foreground" />
            <span className="min-w-0 flex-1 truncate">{t("nav.inbox")}</span>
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
          <NavRow href="/channels" link={{ to: "/channels" }}>
            <MessageSquare
              className="size-4 shrink-0 text-muted-foreground"
              data-testid="sidebar-channels"
            />
            <span className="min-w-0 flex-1 truncate">{t("nav.channels")}</span>
          </NavRow>
          <NavRow href="/reports" link={{ to: "/reports" }}>
            <ChartColumnBig className="size-4 shrink-0 text-muted-foreground" />
            <span className="min-w-0 flex-1 truncate">{t("nav.usage")}</span>
          </NavRow>
          <NavRow href="/incidents" link={{ to: "/incidents" }}>
            <ShieldAlert className="size-4 shrink-0 text-muted-foreground" />
            <span className="min-w-0 flex-1 truncate">{t("nav.incidents")}</span>
          </NavRow>
        </div>
      </nav>

      <WaitingOnYou sessions={waiting} projectName={projectName} />

      <ScrollArea
        data-testid="sidebar-projects"
        className="mt-3 min-h-0 flex-1 [&_[data-slot=scroll-area-viewport]>div]:block!"
      >
        <div className="flex min-w-0 flex-col gap-1 px-3 pb-3">
          {pinned.length > 0 && (
            <section aria-label={t("nav.pinnedProjects")} className="flex flex-col gap-1">
              <div className="flex h-7 items-center gap-1.5 pt-1 pl-2">
                <Pin className="size-3 text-muted-foreground/70" />
                <SectionLabel>{t("nav.pinned")}</SectionLabel>
              </div>
              <SortableProjectGroup
                projects={pinned}
                sessions={data?.sessions ?? []}
                label={t("nav.pinned")}
              />
            </section>
          )}
          <section aria-label={t("nav.projects")} className="flex flex-col gap-1">
            <div className={cn("flex h-7 items-center pl-2", pinned.length > 0 && "mt-2")}>
              <SectionLabel>{t("nav.projects")}</SectionLabel>
              <Tooltip>
                <TooltipTrigger asChild>
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    className="ml-auto text-muted-foreground"
                    aria-label={t("nav.addProject")}
                    onClick={() => openAddProject(true)}
                  >
                    <Plus />
                  </Button>
                </TooltipTrigger>
                <TooltipContent>{t("nav.addAProject")}</TooltipContent>
              </Tooltip>
            </div>
            <SortableProjectGroup
              projects={others}
              sessions={data?.sessions ?? []}
              label={t("nav.projects")}
              fixedOrder={fixedOrder}
            />
          </section>
          {data && data.projects.length === 0 && (
            <button
              type="button"
              onClick={() => openAddProject(true)}
              className={cn(rowBase, "text-muted-foreground")}
            >
              <FolderPlus className="size-4" /> {t("nav.addFirstProject")}
            </button>
          )}
          {data && (
            <Link
              to="/setup"
              className="mt-2 px-2 text-3xs text-muted-foreground/60 hover:text-muted-foreground"
            >
              {t("nav.runSetupAgain")}
            </Link>
          )}
        </div>
      </ScrollArea>

      <SidebarFooter />
    </aside>
  );
}
