import {
  Calendar,
  CheckCircle2,
  Home,
  Link2,
  type LucideIcon,
  MessagesSquare,
  Search,
  Sparkles,
} from "lucide-react";
import type { ReactNode } from "react";
import { Hotkey } from "@/components/common/bits";
import { useI18n } from "@/lib/i18n";
import { shellMetrics } from "@/lib/shell-metrics";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { useUiStore } from "@/stores/ui";
import { Logo } from "../logo";
import { NavRow } from "./nav-row";

export function SidebarBrand({ children }: { children?: ReactNode }) {
  return (
    <div
      style={{
        height: shellMetrics.headerHeight,
        paddingInline: shellMetrics.sidebar.brandInset,
      }}
      className="flex shrink-0 items-center gap-[var(--s2_5u)] border-b border-line"
    >
      <Logo tile size={shellMetrics.sidebar.logo} />
      <span className="min-w-0 truncate text-[length:var(--t-h2)] font-bold tracking-[-0.04em] text-foreground">
        AgentFlow
      </span>

      {children}
    </div>
  );
}

export function SidebarFilter({
  filter,
  setFilter,
  label,
}: {
  label?: string;
  filter: string;
  setFilter: (value: string) => void;
}) {
  const { t } = useI18n();
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  return (
    <div className="mx-[var(--s3u)] mt-[var(--s3u)] flex shrink-0 items-center rounded-[var(--r-md)] border border-transparent bg-[var(--s2)] focus-within:ring-2 focus-within:ring-[var(--ring)]">
      <button
        type="button"
        data-testid="sidebar-search-btn"
        onClick={(event) => openPalette(true, event.currentTarget)}
        className="grid size-[var(--shell-filter-control)] shrink-0 place-items-center rounded-[var(--r-sm)] outline-none focus-visible:bg-[var(--s1)] focus-visible:ring-2 focus-visible:ring-[var(--ring)] max-md:size-[var(--sz-control-lg)] pointer-coarse:size-[var(--sz-control-lg)]"
        aria-label={t("nav.search")}
        title={t("nav.searchTip", { shortcut: formatCombo(shortcut("palette").combo) })}
      >
        <Search className="size-[var(--sz-icon-md)]" />
      </button>
      <input
        type="search"
        data-testid="sidebar-filter-input"
        className="min-w-0 flex-1 self-stretch bg-transparent pr-[var(--s2u)] text-[length:var(--t-ui)] outline-none"
        aria-label={label ?? t("nav.filterProjects")}
        placeholder={label ?? t("nav.filterProjects")}
        value={filter}
        onChange={(event) => setFilter(event.target.value)}
      />
      <Hotkey
        keys={formatCombo(shortcut("filterSidebar").combo)}
        className="mr-[var(--s2_5u)] shrink-0"
      />
    </div>
  );
}

export function WorkspaceLinks({
  totalConfirmCount = 0,
  filter = "",
  settings = false,
}: {
  totalConfirmCount?: number;
  filter?: string;
  settings?: boolean;
}) {
  const { t, lang } = useI18n();
  const work = lang === "ko" ? "작업 흐름" : "Workflows";
  const shared = { query: filter.trim().normalize().toLowerCase(), settings };
  return (
    <>
      <WorkspaceLink
        {...shared}
        to="/"
        icon={Home}
        label={t("nav.home")}
        data-testid="sidebar-home"
      />
      <WorkspaceLink
        {...shared}
        to="/inbox"
        icon={CheckCircle2}
        label={t("nav.inbox")}
        data-testid="sidebar-inbox"
      >
        {totalConfirmCount > 0 && (
          <span
            data-testid="sidebar-inbox-total-badge"
            className="flex h-[var(--lh-ui)] min-w-[var(--lh-ui)] shrink-0 items-center justify-center rounded-full bg-[var(--needs)] px-[var(--s1_5u)] font-mono text-[length:var(--t-3xs)] font-semibold text-[var(--action-ink)] tabular-nums"
          >
            {totalConfirmCount}
          </span>
        )}
      </WorkspaceLink>
      <WorkspaceLink {...shared} to="/channels" icon={Link2} label={t("nav.channels")} />
      <WorkspaceLink
        {...shared}
        to="/settings"
        icon={MessagesSquare}
        label={work}
        data-testid="sidebar-workflows"
      />
      <WorkspaceLink
        {...shared}
        to="/schedules"
        icon={Calendar}
        label={t("nav.schedules")}
        data-testid="sidebar-schedules"
      />
      <WorkspaceLink
        {...shared}
        to="/health-studio"
        icon={Sparkles}
        label={t("nav.healthStudio")}
        data-testid="sidebar-health-studio"
      />
    </>
  );
}

function WorkspaceLink({
  query,
  settings,
  to,
  icon: Icon,
  label,
  "data-testid": testId,
  children,
}: {
  query: string;
  settings: boolean;
  to: "/" | "/inbox" | "/channels" | "/settings" | "/schedules" | "/health-studio";
  icon: LucideIcon;
  label: string;
  "data-testid"?: string;
  children?: ReactNode;
}) {
  if (!label.normalize().toLowerCase().includes(query)) return null;
  return (
    <NavRow
      href={to === "/settings" ? "/settings#af-workflow" : to}
      link={
        to === "/settings"
          ? {
              to: "/settings/$section",
              params: { section: "general" },
              hash: "af-workflow",
              replace: settings,
            }
          : { to }
      }
    >
      <Icon
        className="size-[var(--sz-icon-md)] shrink-0 text-muted-foreground"
        data-testid={settings ? undefined : testId}
      />
      <span className="min-w-0 flex-1 truncate font-medium">{label}</span>
      {children}
    </NavRow>
  );
}
