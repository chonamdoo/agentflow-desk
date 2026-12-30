import { Link } from "@tanstack/react-router";
import {
  Calendar,
  Inbox,
  Layers,
  Link2,
  type LucideIcon,
  MessagesSquare,
  Search,
  Sparkles,
  SquarePen,
  Users,
} from "lucide-react";
import type { ReactNode } from "react";
import { isImeComposingEvent } from "@/components/af/af-task-navigation";
import { Hotkey } from "@/components/common/bits";
import { useI18n } from "@/lib/i18n";
import { formatCombo, formatComboParts, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { Logo } from "../logo";
import { NavRow } from "./nav-row";

export function SidebarBrand({
  children,
  isDrawer = false,
}: {
  children?: ReactNode;
  isDrawer?: boolean;
}) {
  return (
    <div
      className={cn(
        "-mt-[var(--s0_5u)] mb-[var(--s2_5u)] flex shrink-0 items-center gap-2 px-2",
        isDrawer ? "min-h-11 py-1" : "h-10",
      )}
    >
      <Logo tile size={24} />
      <span className="min-w-0 flex-1 truncate text-[length:var(--t-title)] leading-tight font-semibold tracking-[-0.02em] text-foreground">
        Nara
      </span>
      {children}
    </div>
  );
}

export function SidebarFilter({
  filter,
  setFilter,
  hideShortcut = false,
  onBlurEmpty,
  inputRef,
}: {
  filter: string;
  setFilter: (value: string) => void;
  hideShortcut?: boolean;
  onBlurEmpty?: () => void;
  inputRef?: (node: HTMLInputElement | null) => void;
}) {
  const { t } = useI18n();
  return (
    <div className="mx-2 mb-1 flex shrink-0 items-center rounded-[var(--r-md)] border-0 bg-[var(--well)] shadow-none transition-colors focus-within:bg-[var(--s2)]">
      <span className="grid size-8 shrink-0 place-items-center text-[var(--fg3)]">
        <Search className="size-4" />
      </span>
      <input
        ref={inputRef}
        type="search"
        data-testid="sidebar-filter-input"
        className="min-w-0 flex-1 self-stretch border-0 bg-transparent pr-2 text-[length:var(--t-ui)] shadow-none caret-[var(--fg)] outline-none"
        aria-label={t("nav.filterProjects")}
        placeholder={t("nav.filterProjects")}
        value={filter}
        onChange={(event) => setFilter(event.target.value)}
        onBlur={() => {
          if (!filter.trim()) onBlurEmpty?.();
        }}
        onKeyDown={(event) => {
          if (event.key === "Escape" && isImeComposingEvent(event)) {
            event.preventDefault();
            event.stopPropagation();
            return;
          }
          if (event.key === "Escape" && !filter.trim()) {
            onBlurEmpty?.();
          }
        }}
      />
      {!hideShortcut && (
        <Hotkey
          keys={formatCombo(shortcut("filterSidebar").combo)}
          className="mr-2 shrink-0 max-md:hidden pointer-coarse:hidden"
        />
      )}
    </div>
  );
}

function WorkspaceIcon({
  icon: Icon,
  "data-testid": testId,
}: {
  icon: LucideIcon;
  "data-testid"?: string;
}) {
  return (
    <Icon
      className="size-[var(--sz-icon-md)] shrink-0 text-muted-foreground"
      data-testid={testId}
    />
  );
}

export function WorkToolLinks({ onNavigate }: { onNavigate?: () => void }) {
  const { t, lang } = useI18n();
  const work = lang === "ko" ? "작업 흐름" : "Workflows";
  const entries = [
    {
      to: "/channels",
      icon: <WorkspaceIcon icon={Link2} />,
      label: t("nav.channels"),
    },
    {
      to: "/settings",
      icon: <WorkspaceIcon icon={MessagesSquare} data-testid="sidebar-workflows" />,
      label: work,
    },
    {
      to: "/schedules",
      icon: <WorkspaceIcon icon={Calendar} data-testid="sidebar-schedules" />,
      label: t("nav.schedules"),
    },
    {
      to: "/studios",
      icon: <WorkspaceIcon icon={Layers} data-testid="sidebar-studios" />,
      label: t("nav.studios"),
    },
    {
      to: "/health-studio",
      icon: <WorkspaceIcon icon={Sparkles} data-testid="sidebar-health-studio" />,
      label: t("nav.healthStudio"),
    },
    {
      to: "/bots",
      icon: <WorkspaceIcon icon={Users} />,
      label: t("nav.botsAndRooms"),
    },
  ] as const;

  return (
    <div className="flex flex-col gap-0.5">
      {entries.map(({ to, icon, label }) => (
        <Link
          key={to}
          to={to === "/settings" ? "/settings/$section" : to}
          params={to === "/settings" ? { section: "tasks" } : undefined}
          hash={to === "/settings" ? "af-workflow" : undefined}
          onClick={onNavigate}
          className="flex min-h-9 items-center gap-3 rounded-[var(--r-md)] px-2 py-1 text-[length:var(--t-body)] font-medium text-[var(--fg2)] outline-none transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] pointer-coarse:min-h-11"
        >
          <span className="grid size-5 shrink-0 place-items-center">{icon}</span>
          <span className="min-w-0 flex-1 truncate">{label}</span>
        </Link>
      ))}
    </div>
  );
}

export function WorkspaceLinks({ totalConfirmCount = 0 }: { totalConfirmCount?: number }) {
  const { t } = useI18n();
  const entries = [
    {
      to: "/new",
      icon: <WorkspaceIcon icon={SquarePen} data-testid="sidebar-new-chat" />,
      label: t("nav.newChat"),
      testId: undefined,
    },
    {
      to: "/search",
      icon: <WorkspaceIcon icon={Search} />,
      label: t("nav.search"),
      testId: "sidebar-search-btn",
      hotkey: formatComboParts(shortcut("palette").combo).join(" "),
    },
    {
      to: "/inbox",
      icon: <WorkspaceIcon icon={Inbox} data-testid="sidebar-inbox" />,
      label: t("nav.inbox"),
      testId: undefined,
      hotkey: undefined,
    },
  ] as const;

  return entries.map(({ to, icon, label, testId, ...rest }) => (
    <NavRow
      key={to}
      href={to}
      link={{ to }}
      className="min-h-9 gap-3 rounded-[var(--r-md)] px-2 py-1"
    >
      <span className="grid size-5 shrink-0 place-items-center" data-testid={testId}>
        {icon}
      </span>
      <span className="min-w-0 flex-1 truncate font-medium">{label}</span>
      {"hotkey" in rest && rest.hotkey && (
        <span
          aria-hidden="true"
          className="ml-auto shrink-0 font-mono text-[length:var(--t-2xs)] tracking-wider text-[var(--fg4)] max-md:hidden pointer-coarse:hidden"
        >
          {rest.hotkey}
        </span>
      )}
      {to === "/inbox" && totalConfirmCount > 0 && (
        <span
          data-testid="sidebar-inbox-total-badge"
          className="shrink-0 text-[length:var(--t-ui)] leading-none font-semibold text-[var(--needs)] tabular-nums"
        >
          {totalConfirmCount}
        </span>
      )}
    </NavRow>
  ));
}
