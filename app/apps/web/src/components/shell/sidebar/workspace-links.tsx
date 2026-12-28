import {
  Calendar,
  Layers,
  Link2,
  type LucideIcon,
  MessagesSquare,
  Search,
  ShieldCheck,
  Sparkles,
  SquarePen,
} from "lucide-react";
import type { ReactNode } from "react";
import { isImeComposingEvent } from "@/components/af/af-task-navigation";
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
      className="flex shrink-0 items-center gap-[var(--s2_5u)]"
    >
      <Logo tile size={shellMetrics.sidebar.logo} />
      <span className="min-w-0 truncate text-[length:var(--t-h2)] font-bold tracking-[-0.04em] text-foreground">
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
}: {
  filter: string;
  setFilter: (value: string) => void;
  hideShortcut?: boolean;
}) {
  const { t } = useI18n();
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  return (
    <div className="mx-[var(--s3u)] mt-[var(--s3u)] flex shrink-0 items-center rounded-[var(--r-md)] border-0 bg-[var(--hov)] shadow-none transition-colors focus-within:bg-[var(--s2)]">
      <button
        type="button"
        data-testid="sidebar-search-btn"
        onClick={(event) => openPalette(true, event.currentTarget)}
        className="grid size-[var(--shell-filter-control)] shrink-0 place-items-center rounded-[var(--r-sm)] border-0 bg-transparent shadow-none outline-none focus-visible:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] max-md:size-[var(--sz-control-lg)] pointer-coarse:size-[var(--sz-control-lg)]"
        aria-label={t("nav.search")}
        title={t("nav.searchTip", { shortcut: formatCombo(shortcut("palette").combo) })}
      >
        <Search className="size-[var(--sz-icon-md)]" />
      </button>
      <input
        type="search"
        data-testid="sidebar-filter-input"
        className="min-w-0 flex-1 self-stretch border-0 bg-transparent pr-[var(--s2u)] text-[length:var(--t-ui)] shadow-none caret-[var(--fg)] outline-none"
        aria-label={t("nav.filterProjects")}
        placeholder={t("nav.filterProjects")}
        value={filter}
        onChange={(event) => setFilter(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Escape" && isImeComposingEvent(event)) {
            event.preventDefault();
            event.stopPropagation();
          }
        }}
      />
      {!hideShortcut && (
        <Hotkey
          keys={formatCombo(shortcut("filterSidebar").combo)}
          className="mr-[var(--s2_5u)] shrink-0 max-md:hidden pointer-coarse:hidden"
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

export function WorkspaceLinks({
  totalConfirmCount = 0,
  filter = "",
}: {
  totalConfirmCount?: number;
  filter?: string;
}) {
  const { t, lang } = useI18n();
  const work = lang === "ko" ? "작업 흐름" : "Workflows";
  const entries = [
    {
      to: "/new",
      icon: <WorkspaceIcon icon={SquarePen} data-testid="sidebar-new-chat" />,
      label: t("nav.newChat"),
    },
    {
      to: "/inbox",
      icon: <WorkspaceIcon icon={ShieldCheck} data-testid="sidebar-inbox" />,
      label: t("nav.inbox"),
    },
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
  ] as const;
  const query = filter.trim().normalize().toLowerCase();
  return entries
    .filter(({ label }) => label.normalize().toLowerCase().includes(query))
    .map(({ to, icon, label }) => (
      <NavRow
        key={to}
        href={to === "/settings" ? "/settings#af-workflow" : to}
        link={
          to === "/settings"
            ? {
                to: "/settings/$section",
                params: { section: "general" },
                hash: "af-workflow",
              }
            : { to }
        }
      >
        {icon}
        <span className="min-w-0 flex-1 truncate font-medium">{label}</span>
        {to === "/inbox" && totalConfirmCount > 0 && (
          <span
            data-testid="sidebar-inbox-total-badge"
            className="flex h-[var(--lh-ui)] min-w-[var(--lh-ui)] shrink-0 items-center justify-center rounded-full bg-[var(--needs)] px-[var(--s1_5u)] font-mono text-[length:var(--t-3xs)] font-semibold text-[var(--action-ink)] tabular-nums"
          >
            {totalConfirmCount}
          </span>
        )}
      </NavRow>
    ));
}
