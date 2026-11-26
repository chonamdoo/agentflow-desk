import {
  Bot,
  FileDiff,
  Files,
  GitPullRequest,
  Globe,
  Info,
  type LucideIcon,
  MessageSquareText,
  SquareTerminal,
  X,
} from "lucide-react";
import { DiffPanel, FilesPanel, TerminalView } from "@/components/on-demand";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/queries";
import { hasRightPanel } from "@/lib/session-workspace";
import { cn } from "@/lib/utils";
import { type RightTab, useLayoutStore } from "@/stores/layout";
import { BrowserPanel } from "./browser-panel";
import { ChildThreadPanel } from "./child-thread-panel";
import { DetailsPanel } from "./details-panel";
import { GitHubPanel } from "./github-panel";
import { SideChatPanel } from "./side-chat-panel";

const TABS: { id: RightTab; label: string; icon: LucideIcon }[] = [
  { id: "diff", label: "Diff", icon: FileDiff },
  { id: "files", label: "Files", icon: Files },
  { id: "browser", label: "Browser", icon: Globe },
  { id: "terminal", label: "Terminal", icon: SquareTerminal },
  { id: "github", label: "Issue / PR", icon: GitPullRequest },
  { id: "details", label: "Details", icon: Info },
];

/** Right panel (§13): diff, files, browser, terminal, issue/PR, details, and subagent threads. */
export function RightPanel({ sessionId, width }: { sessionId: string; width: number | string }) {
  const { t } = useI18n();
  const tab = useLayoutStore((s) => s.rightTab);
  const openTab = useLayoutStore((s) => s.openRightTab);
  const toggleRight = useLayoutStore((s) => s.toggleRight);
  const child = useLayoutStore((s) => s.childThread);
  const sideChat = useLayoutStore((s) => s.sideChat);
  const closeSideChat = useLayoutStore((s) => s.closeSideChat);
  const session = useSession(sessionId);
  const hasWorkbench = hasRightPanel(session);
  const showChild = Boolean(child && child.sessionId === sessionId);
  const showSideChat = Boolean(sideChat && sideChat.parentSessionId === sessionId);
  const active =
    !hasWorkbench && showSideChat
      ? "side-chat"
      : tab === "thread" && !showChild
        ? "diff"
        : tab === "side-chat" && !showSideChat
          ? "diff"
          : tab;

  return (
    <aside
      style={{ width }}
      className="ds-drawer-enter flex h-full shrink-0 flex-col border-l border-[var(--line,var(--border))] bg-[var(--s1,var(--panel))] shadow-[var(--lift-2)]"
    >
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
              label="Subagent"
              accent
            />
          )}
          {hasWorkbench &&
            TABS.map((t) => (
              <TabButton
                key={t.id}
                active={active === t.id}
                onClick={() => openTab(t.id)}
                icon={t.icon}
                label={t.label}
                compact={typeof width === "number" && width < 470}
              />
            ))}
        </div>
        <Button
          variant="ghost"
          size="icon-sm"
          className="shrink-0 text-muted-foreground"
          onClick={() => toggleRight(false)}
          aria-label="Close panel"
        >
          <X />
        </Button>
      </div>
      <div className="relative min-h-0 flex-1">
        {active === "diff" && hasWorkbench && <DiffPanel sessionId={sessionId} />}
        {active === "files" && hasWorkbench && <FilesPanel sessionId={sessionId} />}
        {active === "browser" && hasWorkbench && <BrowserPanel sessionId={sessionId} />}
        {active === "terminal" && hasWorkbench && (
          <TerminalView key={sessionId} sessionId={sessionId} />
        )}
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
              if (!hasWorkbench) toggleRight(false);
            }}
          />
        )}
      </div>
    </aside>
  );
}

function TabButton({
  active,
  onClick,
  icon: Icon,
  label,
  compact,
  accent,
}: {
  active: boolean;
  onClick: () => void;
  icon: LucideIcon;
  label: string;
  compact?: boolean;
  accent?: boolean;
}) {
  return (
    <button
      type="button"
      role="tab"
      aria-selected={active}
      title={label}
      onClick={onClick}
      className={cn(
        "ds-press flex h-7 shrink-0 items-center gap-1.5 rounded-lg px-2 text-xs font-medium text-[var(--fg3,var(--muted-foreground))] hover:bg-[var(--s2,var(--accent))]/70 hover:text-[var(--fg,var(--foreground))]",
        active &&
          "bg-[var(--s2,var(--accent))] text-[var(--fg,var(--foreground))] shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border)),var(--lift-1)]",
        accent && "text-[var(--sealed,oklch(0.720_0.170_278))]",
      )}
    >
      <Icon className="size-3.5" />
      {(!compact || active) && label}
    </button>
  );
}
