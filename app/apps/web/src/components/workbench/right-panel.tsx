import type { DiffScope } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import {
  Bot,
  FileDiff,
  Files,
  GitPullRequest,
  Globe,
  Info,
  ListChecks,
  type LucideIcon,
  MessageSquareText,
  PictureInPicture2,
} from "lucide-react";
import { useEffect, useMemo } from "react";
import {
  NaraDock,
  NaraOverviewCard,
  type NaraOverviewSection,
  NaraPip,
  NaraPipStrip,
  NaraRightStack,
  useNaraPipStore,
} from "@/components/nara";
import { DiffPanel, FilesPanel } from "@/components/on-demand";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSession, useSessionLookup } from "@/lib/queries";
import { hasRightPanel, isNotGitRepo } from "@/lib/session-workspace";
import { useSideChatClosedNote, useToggleRightPanel } from "@/lib/side-chat";
import { cn } from "@/lib/utils";
import { type RightTab, useLayoutStore } from "@/stores/layout";
import { BrowserPanel } from "./browser-panel";
import { ChildThreadPanel } from "./child-thread-panel";
import { DetailsPanel } from "./details-panel";
import { GitHubPanel } from "./github-panel";
import { SideChatPanel } from "./side-chat-panel";
import { listSessionWorkItems, sessionWorkItemsKey } from "./work-items-api";
import { WorkItemsPanel } from "./work-items-panel";

const SESSION_DIFF_SCOPE: DiffScope = { kind: "session" };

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

const GIT_STATUS_LABELS: Record<string, string> = {
  "??": "새 파일",
  M: "수정",
  A: "추가",
  D: "삭제",
  R: "이름 바뀜",
};

function formatOverviewGitStatus(status: string): string {
  return GIT_STATUS_LABELS[status.trim()] ?? status;
}

function splitFileLabel(path: string): { label: string; meta?: string } {
  const parts = path.split(/[\\/]/);
  const label = parts.at(-1) ?? path;
  const dir = parts.length > 1 ? parts.slice(0, -1).join("/") : "";
  return dir ? { label, meta: dir } : { label };
}

export function SessionRightStack({
  sessionId,
  showOverview = true,
  className,
}: {
  sessionId: string;
  showOverview?: boolean;
  className?: string;
}) {
  const client = useClient();
  const session = useSession(sessionId);
  const hasWorkbench = hasRightPanel(session);
  const openRightTab = useLayoutStore((s) => s.openRightTab);
  const pip = useNaraPipStore((s) => s.item);
  const pipCollapsed = useNaraPipStore((s) => s.collapsed);
  const pipWide = useNaraPipStore((s) => s.wide);
  const togglePipCollapsed = useNaraPipStore((s) => s.toggleCollapsed);
  const togglePipWide = useNaraPipStore((s) => s.toggleWide);
  const clearPip = useNaraPipStore((s) => s.clearPip);

  const enabled = Boolean(showOverview && sessionId && hasWorkbench);
  const git = useQuery({
    queryKey: ["git-status", sessionId],
    queryFn: () => client.gitStatus(sessionId),
    enabled,
    staleTime: 10_000,
    retry: false,
  });
  const workItemsQuery = useQuery({
    queryKey: sessionWorkItemsKey(sessionId),
    queryFn: () => listSessionWorkItems(sessionId),
    enabled: Boolean(enabled && client.kind === "http"),
    staleTime: 10_000,
    retry: false,
  });

  const sections = useMemo<NaraOverviewSection[]>(() => {
    const out: NaraOverviewSection[] = [];
    const files = git.data?.files ?? [];
    if (files.length > 0) {
      out.push({
        id: "changes",
        title: "바뀐 파일",
        initialCount: 3,
        items: files.map((file) => {
          const { label, meta } = splitFileLabel(file.path);
          return {
            id: file.path,
            label,
            meta,
            statusLabel: formatOverviewGitStatus(file.status),
            statusTone: "go",
            onSelect: () => openRightTab("diff"),
          };
        }),
      });
    }
    const openWorkItems = (workItemsQuery.data?.workItems ?? []).filter(
      (item) => item.status !== "verified_done" && item.status !== "dropped_by_user",
    );
    if (openWorkItems.length > 0) {
      out.push({
        id: "work-items",
        title: "할 일",
        initialCount: 3,
        items: openWorkItems.map((item) => ({
          id: item.id,
          label: item.title,
          statusLabel: item.status,
          statusTone: item.status === "blocked" ? "warn" : "default",
          onSelect: () => openRightTab("work-items"),
        })),
      });
    }
    return out;
  }, [git.data?.files, workItemsQuery.data?.workItems, openRightTab]);

  const activePip = pip && pip.sessionId === sessionId ? pip : null;
  if ((!showOverview || sections.length === 0) && !activePip) return null;

  return (
    <NaraRightStack className={className}>
      {showOverview && <NaraOverviewCard sections={sections} />}
      {activePip && (
        <NaraPip
          item={activePip}
          collapsed={pipCollapsed}
          wide={pipWide}
          onToggleCollapse={togglePipCollapsed}
          onToggleWide={togglePipWide}
          onExpand={() => {
            clearPip();
            openRightTab("browser");
          }}
          onClose={clearPip}
        />
      )}
    </NaraRightStack>
  );
}

export function SessionPipStrip({ sessionId }: { sessionId: string }) {
  const pip = useNaraPipStore((s) => s.item);
  const clearPip = useNaraPipStore((s) => s.clearPip);
  const openRightTab = useLayoutStore((s) => s.openRightTab);
  if (!pip || pip.sessionId !== sessionId) return null;
  return (
    <div className="px-3 pb-2">
      <NaraPipStrip
        item={pip}
        onOpen={() => {
          clearPip();
          openRightTab("browser");
        }}
      />
    </div>
  );
}

export function RightPanel({
  sessionId,
  width,
  wide,
  fill = false,
  overlay = false,
  canPinPip = false,
  onToggleWide,
}: {
  sessionId: string;
  width: number | string;
  wide?: boolean;
  fill?: boolean;
  overlay?: boolean;
  canPinPip?: boolean;
  onToggleWide?: () => void;
}) {
  const { t, lang } = useI18n();
  const tab = useLayoutStore((s) => s.rightTab);
  const openTab = useLayoutStore((s) => s.openRightTab);
  const toggleRight = useLayoutStore((s) => s.toggleRight);
  const child = useLayoutStore((s) => s.childThread);
  const sideChat = useLayoutStore((s) => s.sideChat);
  const closeSideChat = useLayoutStore((s) => s.closeSideChat);
  const noteClosed = useSideChatClosedNote();
  const togglePanel = useToggleRightPanel();
  const setPip = useNaraPipStore((s) => s.setPip);
  const { session: openedSideChat } = useSessionLookup(sideChat?.sessionId);
  const session = useSession(sessionId);
  const hasWorkbench = hasRightPanel(session);
  const showChild = Boolean(child && child.sessionId === sessionId);
  const showSideChat = Boolean(sideChat && sideChat.parentSessionId === sessionId);
  const client = useClient();
  const modifiedCount = useRightPanelAutoOpen(sessionId, hasWorkbench);
  const workItemsQuery = useQuery({
    queryKey: sessionWorkItemsKey(sessionId),
    queryFn: () => listSessionWorkItems(sessionId),
    enabled: Boolean(sessionId && hasWorkbench && client.kind === "http"),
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

  const tabs: { id: RightTab; label: string; icon: LucideIcon; count?: string }[] = [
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

  const validTab = tabs.some((item) => item.id === tab) ? tab : "diff";
  const active =
    tab === "thread" && showChild
      ? "thread"
      : showSideChat && (!hasWorkbench || tab === "side-chat")
        ? "side-chat"
        : !hasWorkbench && showChild
          ? "thread"
          : validTab;

  const pinBrowserToPip = () => {
    setPip({
      id: `browser:${sessionId}`,
      sessionId,
      name: lang === "ko" ? "브라우저" : "Browser",
      kind: "browser",
    });
    togglePanel(false, sessionId);
  };

  return (
    <NaraDock
      wide={wide}
      fill={fill}
      overlay={overlay}
      onToggleWide={onToggleWide}
      onClose={() => togglePanel(false, sessionId)}
      closeLabel="Close panel"
      className="border-l border-[var(--line)] bg-[var(--s1)]"
      headerContent={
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
            />
          )}
          {showChild && (
            <TabButton
              active={active === "thread"}
              onClick={() => openTab("thread")}
              icon={Bot}
              label={lang === "ko" ? "서브에이전트" : "Subagent"}
            />
          )}
          {hasWorkbench &&
            tabs.map((item) => (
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
      }
      headerActions={
        active === "browser" && hasWorkbench && canPinPip ? (
          <button
            type="button"
            onClick={pinBrowserToPip}
            aria-label={lang === "ko" ? "작은 화면으로 보기" : "Pin to mini view"}
            data-testid="nara-pin-pip"
            className="nara-focus-inset grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            <PictureInPicture2 className="size-3.5" aria-hidden="true" />
          </button>
        ) : undefined
      }
    >
      {active === "diff" && hasWorkbench && <DiffPanel sessionId={sessionId} />}
      {active === "files" && hasWorkbench && <FilesPanel sessionId={sessionId} />}
      {active === "work-items" && hasWorkbench && (
        <WorkItemsPanel key={sessionId} sessionId={sessionId} />
      )}
      {active === "browser" && hasWorkbench && <BrowserPanel sessionId={sessionId} />}
      {active === "github" && hasWorkbench && <GitHubPanel sessionId={sessionId} />}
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
            if (!hasWorkbench) toggleRight(false, sessionId);
            noteClosed(sessionId, openedSideChat);
          }}
        />
      )}
    </NaraDock>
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
}: {
  active: boolean;
  onClick: () => void;
  icon: LucideIcon;
  label: string;
  count?: string;
  compact?: boolean;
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
        "nara-focus-inset flex h-7 shrink-0 items-center gap-1 rounded-[var(--r-md)] px-1.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] pointer-coarse:min-h-11",
        active && "bg-[var(--sel)] text-[var(--fg)]",
      )}
    >
      <Icon className="size-3.5" />
      {(!compact || active) && <span>{label}</span>}
      {count && (
        <span
          aria-hidden="true"
          className="rounded-[var(--r-pill)] bg-[var(--s3)] px-1.5 font-mono text-[length:var(--t-2xs)] leading-4 text-[var(--fg2)] tabular-nums"
        >
          {count}
        </span>
      )}
    </button>
  );
}
