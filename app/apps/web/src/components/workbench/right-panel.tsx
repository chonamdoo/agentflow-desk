import { type DiffScope, isWorkTaskSession } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import {
  Bot,
  FileDiff,
  Files,
  GitPullRequest,
  Globe,
  Info,
  ListChecks,
  ListTodo,
  type LucideIcon,
  MessageSquareText,
  X,
} from "lucide-react";
import { useEffect, useMemo } from "react";
import { DiffPanel, FilesPanel } from "@/components/on-demand";
import { Button } from "@/components/ui/button";
import { WorkPanel } from "@/components/work/work-panel";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSession, useSessionLookup } from "@/lib/queries";
import { hasRightPanel, isNotGitRepo } from "@/lib/session-workspace";
import { useSideChatClosedNote, useToggleRightPanel } from "@/lib/side-chat";
import { cn } from "@/lib/utils";
import { useWorkBoard } from "@/lib/work-tasks";
import { type RightTab, useLayoutStore } from "@/stores/layout";
import { BrowserPanel } from "./browser-panel";
import { ChildThreadPanel } from "./child-thread-panel";
import { DetailsPanel } from "./details-panel";
import { GitHubPanel } from "./github-panel";
import { SideChatPanel } from "./side-chat-panel";
import { listSessionWorkItems, sessionWorkItemsKey } from "./work-items-api";
import { WorkItemsPanel } from "./work-items-panel";

const SESSION_DIFF_SCOPE: DiffScope = { kind: "session" };
const TASK_SESSION_TABS: RightTab[] = ["work-items", "github", "details"];

function formatTabCount(count: number): string {
  return count > 99 ? "99+" : String(count);
}

export function useRightPanelAutoOpen(
  sessionId: string | undefined,
  hasWorkbench: boolean,
): number {
  const client = useClient();
  const autoOpenRightForSession = useLayoutStore((s) => s.autoOpenRightForSession);
  const dismissedForSession = useLayoutStore((s) =>
    sessionId ? Boolean(s.dismissedRightForSession[sessionId]) : false,
  );
  const enabled = Boolean(sessionId && hasWorkbench);
  const git = useQuery({
    queryKey: ["git-status", sessionId ?? ""],
    queryFn: () => client.gitStatus(sessionId ?? ""),
    enabled,
    staleTime: 10_000,
    retry: false,
    refetchInterval: (query) => (isNotGitRepo(query.state.error) ? false : 15_000),
  });
  const diff = useQuery({
    queryKey: ["diff", sessionId ?? "", SESSION_DIFF_SCOPE],
    queryFn: () => client.getDiff(sessionId ?? "", SESSION_DIFF_SCOPE),
    enabled,
    staleTime: 10_000,
    retry: false,
  });

  const modifiedCount = useMemo(() => {
    const paths = new Set<string>();
    for (const f of git.data?.files ?? []) paths.add(f.path);
    for (const f of diff.data?.files ?? []) paths.add(f.path);
    return paths.size;
  }, [git.data?.files, diff.data?.files]);

  useEffect(() => {
    if (!sessionId || !hasWorkbench || dismissedForSession || modifiedCount === 0) return;
    autoOpenRightForSession(sessionId);
  }, [hasWorkbench, dismissedForSession, modifiedCount, sessionId, autoOpenRightForSession]);

  return modifiedCount;
}

export function RightPanel({ sessionId, width }: { sessionId: string; width: number | string }) {
  const { t, lang } = useI18n();
  const tab = useLayoutStore((s) => s.rightTab);
  const openTab = useLayoutStore((s) => s.openRightTab);
  const toggleRight = useLayoutStore((s) => s.toggleRight);
  const child = useLayoutStore((s) => s.childThread);
  const sideChat = useLayoutStore((s) => s.sideChat);
  const closeSideChat = useLayoutStore((s) => s.closeSideChat);
  const noteClosed = useSideChatClosedNote();
  const togglePanel = useToggleRightPanel();
  const { session: openedSideChat } = useSessionLookup(sideChat?.sessionId);
  const session = useSession(sessionId);
  const hasWorkbench = hasRightPanel(session);
  const work = useWorkBoard(session);
  const showWork = work.ownerId !== null;
  const taskSession = showWork && session !== undefined && isWorkTaskSession(session);
  const hasRecords = hasWorkbench || taskSession;
  const showChild = Boolean(child && child.sessionId === sessionId);
  const showSideChat = Boolean(sideChat && sideChat.parentSessionId === sessionId);
  const client = useClient();
  const modifiedCount = useRightPanelAutoOpen(sessionId, hasWorkbench);
  const workItemsQuery = useQuery({
    queryKey: sessionWorkItemsKey(sessionId),
    queryFn: () => listSessionWorkItems(sessionId),
    enabled: Boolean(sessionId && hasRecords && client.kind === "http"),
    staleTime: 10_000,
    retry: false,
  });
  const openWorkItemsCount = useMemo(
    () =>
      (workItemsQuery.data?.workItems ?? []).filter(
        (item) => item.status !== "verified_done" && item.status !== "dropped_by_user",
      ).length,
    [workItemsQuery.data?.workItems],
  );

  const workbenchTabs: { id: RightTab; label: string; icon: LucideIcon; count?: string }[] = [
    {
      id: "diff",
      label: lang === "ko" ? "변경" : "Diff",
      icon: FileDiff,
      ...(modifiedCount > 0 ? { count: formatTabCount(modifiedCount) } : {}),
    },
    { id: "files", label: lang === "ko" ? "폴더" : "Files", icon: Files },
    {
      id: "work-items",
      label: lang === "ko" ? "할 일" : "To-do",
      icon: ListChecks,
      ...(openWorkItemsCount > 0 ? { count: formatTabCount(openWorkItemsCount) } : {}),
    },
    { id: "browser", label: lang === "ko" ? "브라우저" : "Browser", icon: Globe },
    { id: "github", label: lang === "ko" ? "이슈 · PR" : "Issue / PR", icon: GitPullRequest },
    { id: "details", label: lang === "ko" ? "세부 정보" : "Details", icon: Info },
  ];

  const tabs = [
    ...(showWork ? [{ id: "work" as const, label: t("work.tab"), icon: ListTodo }] : []),
    ...workbenchTabs.filter(
      (item) => hasWorkbench || (taskSession && TASK_SESSION_TABS.includes(item.id)),
    ),
  ];
  const validTab = tabs.some((item) => item.id === tab)
    ? tab
    : hasWorkbench || !showWork
      ? "diff"
      : "work";
  const active =
    tab === "thread" && showChild
      ? "thread"
      : showSideChat && (tab === "side-chat" || (!hasWorkbench && !showWork))
        ? "side-chat"
        : !hasWorkbench && !showWork && showChild
          ? "thread"
          : validTab;

  return (
    <aside className="ds-drawer-enter flex h-full w-full shrink-0 flex-col border-l border-[var(--line,var(--border))] bg-[var(--s1,var(--panel))] shadow-[var(--lift-2)]">
      <div className="flex h-12 shrink-0 items-center gap-0.5 border-b border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]/60 px-2">
        <div
          className="flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto scroll-thin"
          role="tablist"
        >
          {showSideChat && (
            <TabButton
              active={active === "side-chat"}
              onClick={() => openTab("side-chat")}
              icon={MessageSquareText}
              label={t("sideChat.title")}
              accent
            />
          )}
          {showChild && (
            <TabButton
              active={active === "thread"}
              onClick={() => openTab("thread")}
              icon={Bot}
              label={lang === "ko" ? "서브에이전트" : "Subagent"}
              accent
            />
          )}
          {tabs.map((item) => (
            <TabButton
              key={item.id}
              active={active === item.id}
              onClick={() => openTab(item.id)}
              icon={item.icon}
              label={item.label}
              count={item.count}
              compact={typeof width === "number" && width < 470}
            />
          ))}
        </div>
        <Button
          variant="ghost"
          size="icon-sm"
          className="shrink-0 text-muted-foreground"
          onClick={() => togglePanel(false, sessionId)}
          aria-label="Close panel"
        >
          <X />
        </Button>
      </div>
      <div className="relative min-h-0 flex-1">
        {active === "work" && showWork && <WorkPanel work={work} sessionId={sessionId} />}
        {active === "diff" && hasWorkbench && <DiffPanel sessionId={sessionId} />}
        {active === "files" && hasWorkbench && <FilesPanel sessionId={sessionId} />}
        {active === "work-items" && hasRecords && (
          <WorkItemsPanel key={sessionId} sessionId={sessionId} />
        )}
        {active === "browser" && hasWorkbench && <BrowserPanel sessionId={sessionId} />}
        {active === "github" && hasRecords && <GitHubPanel sessionId={sessionId} />}
        {active === "details" && session && <DetailsPanel session={session} />}
        {active === "thread" && showChild && child && (
          <ChildThreadPanel
            key={`${child.threadId}:${child.focusItemId ?? ""}`}
            sessionId={sessionId}
            threadId={child.threadId}
            focusItemId={child.focusItemId}
          />
        )}
        {active === "side-chat" && showSideChat && sideChat && (
          <SideChatPanel
            key={sideChat.sessionId}
            sessionId={sideChat.sessionId}
            onClose={() => {
              closeSideChat();
              if (!hasWorkbench && !showWork) toggleRight(false, sessionId);
              noteClosed(sessionId, openedSideChat);
            }}
          />
        )}
      </div>
    </aside>
  );
}

function keepTabVisible(button: HTMLButtonElement | null) {
  const list = button?.parentElement;
  if (!button || !list) return;

  const observer = new ResizeObserver(() => {
    if (list.scrollWidth <= list.clientWidth) return;
    const bounds = list.getBoundingClientRect();
    const tab = button.getBoundingClientRect();
    if (tab.left < bounds.left) list.scrollLeft += Math.floor(tab.left - bounds.left);
    else if (tab.right > bounds.right) list.scrollLeft += Math.ceil(tab.right - bounds.right);
  });
  observer.observe(list);
  for (const tab of list.children) observer.observe(tab);
  return () => observer.disconnect();
}

function TabButton({
  active,
  onClick,
  icon: Icon,
  label,
  count,
  compact,
  accent,
}: {
  active: boolean;
  onClick: () => void;
  icon: LucideIcon;
  label: string;
  count?: string;
  compact?: boolean;
  accent?: boolean;
}) {
  return (
    <button
      type="button"
      role="tab"
      ref={active ? keepTabVisible : undefined}
      aria-selected={active}
      aria-label={label}
      title={label}
      onClick={onClick}
      className={cn(
        "ds-press flex h-7 shrink-0 items-center gap-1.5 rounded-lg px-2 text-xs font-medium text-[var(--fg3,var(--muted-foreground))] hover:bg-[var(--s2,var(--accent))]/70 hover:text-[var(--fg,var(--foreground))] pointer-coarse:min-h-11",
        active &&
          "bg-[var(--s2,var(--accent))] text-[var(--fg,var(--foreground))] shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border)),var(--lift-1)]",
        accent && "text-[var(--sealed,oklch(0.720_0.170_278))]",
      )}
    >
      <Icon className="size-3.5" />
      {(!compact || active) && <span>{label}</span>}
      {count && (
        <span
          aria-hidden="true"
          className="rounded-full bg-[var(--s3,var(--muted))] px-1.5 py-px font-mono text-[10px] leading-none text-[var(--fg2,var(--foreground))] tabular-nums"
        >
          {count}
        </span>
      )}
    </button>
  );
}
