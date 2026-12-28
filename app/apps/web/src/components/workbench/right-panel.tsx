import type { DiffScope, SessionWorkItemStatus } from "@codeden/contracts";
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
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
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
import { HostLocationRow } from "@/components/shell/host-location-row";
import { HostResourceNote, HostServersSection } from "@/components/shell/host-resources";
import { useClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { isActive } from "@/lib/format";
import { resolveHostPressureKind } from "@/lib/host-resources";
import { useI18n } from "@/lib/i18n";
import { useLivePollInterval } from "@/lib/live-poll";
import { useClientDisconnected } from "@/lib/offline-guard";
import { useSession, useSessionLookup } from "@/lib/queries";
import { NARA_TIER_BREAKPOINTS } from "@/lib/responsive-tier";
import { hasRightPanel, hasSessionPanel, isNotGitRepo } from "@/lib/session-workspace";
import { useSideChatClosedNote, useToggleRightPanel } from "@/lib/side-chat";
import { cn } from "@/lib/utils";
import { useWindowWidth } from "@/lib/viewport";
import { useConnectionStore } from "@/stores/connection";
import { useShownHostResources } from "@/stores/host-alert-mute";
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
  const session = useSession(sessionId);
  const gitPollMs = useLivePollInterval(15_000, Boolean(session && isActive(session.status)));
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
    refetchInterval: (query) => (isNotGitRepo(query.state.error) ? false : gitPollMs),
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: "always",
  });
  const diffEnabled = enabled && Boolean(session?.rootThreadId);
  const diff = useQuery({
    queryKey: ["diff", sessionId ?? "", "auto-open"],
    queryFn: async () => {
      try {
        return await client.getDiff(sessionId ?? "", SESSION_DIFF_SCOPE);
      } catch (error) {
        if (
          error instanceof ApiRequestError &&
          (error.code === "session_file_evidence_unavailable" ||
            error.code === "turn_file_evidence_unavailable" ||
            error.code === "no_checkpoints")
        ) {
          return null;
        }
        throw error;
      }
    },
    enabled: diffEnabled,
    staleTime: 10_000,
    retry: false,
  });

  const modifiedCount = useMemo(() => {
    const paths = new Set<string>();
    for (const f of git.data?.files ?? []) paths.add(f.path);
    for (const f of diff.data?.files ?? []) paths.add(f.path);
    return paths.size;
  }, [git.data?.files, diff.data?.files]);

  const windowWidth = useWindowWidth();
  useEffect(() => {
    if (
      !sessionId ||
      !hasWorkbench ||
      dismissedForSession ||
      modifiedCount === 0 ||
      windowWidth < NARA_TIER_BREAKPOINTS[2]
    ) {
      return;
    }
    autoOpenRightForSession(sessionId);
  }, [
    hasWorkbench,
    dismissedForSession,
    modifiedCount,
    sessionId,
    autoOpenRightForSession,
    windowWidth,
  ]);

  return modifiedCount;
}

const GIT_STATUS_LABELS: Record<string, { ko: string; en: string }> = {
  "??": { ko: "새 파일", en: "Untracked" },
  M: { ko: "수정", en: "Modified" },
  A: { ko: "추가", en: "Added" },
  D: { ko: "삭제", en: "Deleted" },
  R: { ko: "이름 바뀜", en: "Renamed" },
};

function formatOverviewGitStatus(status: string, lang: "ko" | "en"): string {
  const mapped = GIT_STATUS_LABELS[status.trim()];
  return mapped ? mapped[lang] : status;
}

function workItemStatusLabel(
  status: SessionWorkItemStatus,
  lang: "ko" | "en",
  openLabel: string,
): string {
  switch (status) {
    case "open":
      return openLabel;
    case "in_progress":
      return lang === "ko" ? "진행 중" : "In progress";
    case "blocked":
      return lang === "ko" ? "차단됨" : "Blocked";
    case "verified_done":
      return lang === "ko" ? "검증 완료" : "Verified done";
    case "dropped_by_user":
      return lang === "ko" ? "사용자 철회" : "Dropped by user";
  }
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
  const { t, lang } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const client = useClient();
  const session = useSession(sessionId);
  const hasWorkbench = hasRightPanel(session);
  const openRightTab = useLayoutStore((s) => s.openRightTab);
  const offline = useClientDisconnected();
  const hostResources = useShownHostResources();
  const hostServers = useConnectionStore((s) => s.hostServers);
  const hostServersLoaded = useConnectionStore((s) => s.hostServersLoaded);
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
        title: locale === "ko" ? "바뀐 파일" : "Changed files",
        initialCount: 3,
        items: files.map((file) => {
          const { label, meta } = splitFileLabel(file.path);
          return {
            id: file.path,
            label,
            meta,
            statusLabel: formatOverviewGitStatus(file.status, locale),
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
      const openLabel = t("status.issue.open");
      out.push({
        id: "work-items",
        title: locale === "ko" ? "할 일" : "To-do",
        initialCount: 3,
        items: openWorkItems.map((item) => ({
          id: item.id,
          label: item.title,
          statusLabel: workItemStatusLabel(item.status, locale, openLabel),
          statusTone: item.status === "blocked" ? "warn" : "default",
          onSelect: () => openRightTab("work-items"),
        })),
      });
    }
    return out;
  }, [git.data?.files, workItemsQuery.data?.workItems, openRightTab, locale, t]);

  const pressureKind = offline ? null : resolveHostPressureKind(hostResources);
  const showHostSection = showOverview && !offline && (pressureKind !== null || hostServersLoaded);
  const activePip = pip && pip.sessionId === sessionId ? pip : null;
  if (!showOverview && !activePip) return null;

  const hostHeaderContent = (
    <section data-overview-section="host-resources" className="flex flex-col gap-[var(--s2u)]">
      <HostLocationRow />
      {pressureKind !== null && <HostResourceNote resources={hostResources} variant="stack" />}
      {showHostSection && (
        <HostServersSection
          servers={hostServers}
          sessionId={sessionId}
          currentProjectId={session?.projectId ?? undefined}
          hasWorkbench={hasWorkbench}
        />
      )}
    </section>
  );

  return (
    <NaraRightStack className={className}>
      {showOverview && (
        <NaraOverviewCard
          headerContent={hostHeaderContent}
          sections={sections}
          expandLabel={(count) => (locale === "ko" ? `더 보기 (${count})` : `Show more (${count})`)}
          collapseLabel={locale === "ko" ? "접기" : "Collapse"}
        />
      )}
      {activePip && (
        <NaraPip
          item={activePip}
          lang={locale}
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
  const { lang } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const pip = useNaraPipStore((s) => s.item);
  const clearPip = useNaraPipStore((s) => s.clearPip);
  const openRightTab = useLayoutStore((s) => s.openRightTab);
  if (!pip || pip.sessionId !== sessionId) return null;
  return (
    <div className="nara-pst-wrap">
      <NaraPipStrip
        item={pip}
        lang={locale}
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
  mobileFullScreen = false,
  canPinPip = false,
  allowSessionTabs = false,
  onToggleWide,
}: {
  sessionId: string;
  width: number | string;
  wide?: boolean;
  fill?: boolean;
  mobileFullScreen?: boolean;
  canPinPip?: boolean;
  allowSessionTabs?: boolean;
  onToggleWide?: () => void;
}) {
  const { t, lang } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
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
  const hasDiffAndDetails = hasWorkbench || (allowSessionTabs && hasSessionPanel(session));
  const showChild = Boolean(child && child.sessionId === sessionId);
  const showSideChat = Boolean(sideChat && sideChat.parentSessionId === sessionId);
  const client = useClient();
  const modifiedCount = useRightPanelAutoOpen(sessionId, hasWorkbench);
  const [browserOpen, setBrowserOpen] = useState(false);
  const bodyRef = useRef<HTMLDivElement | null>(null);
  const observeBrowser = useCallback((node: HTMLDivElement | null) => {
    bodyRef.current = node;
    if (!node) return;
    const sync = () => setBrowserOpen(Boolean(node.querySelector('[data-testid="browser-panel"]')));
    sync();
    const observer =
      typeof MutationObserver !== "undefined" ? new MutationObserver(() => sync()) : null;
    observer?.observe(node, { childList: true, subtree: true });
    return () => observer?.disconnect();
  }, []);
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
      label: locale === "ko" ? "변경" : "Diff",
      icon: FileDiff,
      ...(modifiedCount > 0 ? { count: formatTabCount(modifiedCount) } : {}),
    },
    { id: "files", label: locale === "ko" ? "폴더" : "Files", icon: Files },
    {
      id: "work-items",
      label: locale === "ko" ? "할 일" : "To-do",
      icon: ListChecks,
      ...(openWorkItemsCount > 0 ? { count: formatTabCount(openWorkItemsCount) } : {}),
    },
    { id: "browser", label: locale === "ko" ? "브라우저" : "Browser", icon: Globe },
    { id: "github", label: locale === "ko" ? "이슈 · PR" : "Issue / PR", icon: GitPullRequest },
    { id: "details", label: locale === "ko" ? "세부 정보" : "Details", icon: Info },
  ];

  const showSessionTabs =
    hasWorkbench || (hasDiffAndDetails && (!showSideChat || tab !== "side-chat"));
  const visibleTabs = hasWorkbench
    ? tabs
    : showSessionTabs
      ? tabs.filter((item) => item.id === "diff" || item.id === "details")
      : [];
  const validTab = visibleTabs.some((item) => item.id === tab)
    ? tab
    : hasDiffAndDetails
      ? "diff"
      : "details";
  const active =
    tab === "thread" && showChild
      ? "thread"
      : showSideChat && (!hasDiffAndDetails || tab === "side-chat")
        ? "side-chat"
        : !hasDiffAndDetails && showChild
          ? "thread"
          : validTab;

  const pinBrowserToPip = () => {
    const canvas = bodyRef.current?.querySelector<HTMLCanvasElement>(
      '[data-testid="browser-panel"] canvas',
    );
    let previewUrl: string | undefined;
    try {
      const captured = canvas?.toDataURL("image/png");
      if (captured && captured.length > 32) previewUrl = captured;
    } catch {
      previewUrl = undefined;
    }
    const activeTabTitle =
      bodyRef.current
        ?.querySelector('[data-testid="browser-panel"] [role="tab"][aria-selected="true"]')
        ?.textContent?.trim() || undefined;
    setPip({
      id: `browser:${sessionId}`,
      sessionId,
      name: activeTabTitle || (locale === "ko" ? "브라우저" : "Browser"),
      kind: "browser",
      previewUrl,
    });
    togglePanel(false, sessionId);
  };

  const activeTitle =
    active === "side-chat"
      ? t("sideChat.title")
      : active === "thread"
        ? locale === "ko"
          ? "서브에이전트"
          : "Subagent"
        : (tabs.find((item) => item.id === active)?.label ??
          (locale === "ko" ? "세부 정보" : "Details"));

  return (
    <NaraDock
      title={activeTitle}
      wide={wide}
      fill={fill}
      mobileFullScreen={mobileFullScreen}
      onToggleWide={onToggleWide}
      onClose={() => togglePanel(false, sessionId)}
      closeLabel={
        mobileFullScreen ? t("search.back") : locale === "ko" ? "패널 닫기" : "Close panel"
      }
      wideLabel={locale === "ko" ? "옆 칸 넓게 보기" : "Widen side panel"}
      narrowLabel={locale === "ko" ? "옆 칸 좁게 보기" : "Narrow side panel"}
      className="bg-[var(--s1)]"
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
              label={locale === "ko" ? "서브에이전트" : "Subagent"}
            />
          )}
          {visibleTabs.map((item) => (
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
        active === "browser" && hasWorkbench && canPinPip && browserOpen ? (
          <button
            type="button"
            onClick={pinBrowserToPip}
            aria-label={locale === "ko" ? "작은 화면으로 보기" : "Pin to mini view"}
            data-testid="nara-pin-pip"
            className="nara-focus-inset grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            <PictureInPicture2 className="size-3.5" aria-hidden="true" />
          </button>
        ) : undefined
      }
    >
      <div className="flex h-full min-h-0 flex-col">
        <HostLocationRow className="px-[var(--s3u)] pt-[var(--s2u)]" />
        <div ref={observeBrowser} className="relative flex min-h-0 flex-1 flex-col">
          {active === "diff" && hasDiffAndDetails && <DiffPanel sessionId={sessionId} />}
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
        </div>
      </div>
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
