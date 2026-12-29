import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export type SidebarStatusFilter = "all" | "running" | "waiting" | "unread";

export interface SidebarStatusCounts {
  readonly all: number;
  readonly running: number;
  readonly waiting: number;
  readonly unread: number;
}

const FILTER_OPTIONS: readonly {
  readonly value: SidebarStatusFilter;
  readonly labelKey:
    | "nav.filterAll"
    | "nav.filterRunning"
    | "nav.filterWaiting"
    | "nav.filterUnread";
}[] = [
  { value: "all", labelKey: "nav.filterAll" },
  { value: "running", labelKey: "nav.filterRunning" },
  { value: "waiting", labelKey: "nav.filterWaiting" },
  { value: "unread", labelKey: "nav.filterUnread" },
];

export function StatusFilterCapsules({
  value,
  counts,
  onChange,
}: {
  value: SidebarStatusFilter;
  counts: SidebarStatusCounts;
  onChange: (next: SidebarStatusFilter) => void;
}) {
  const { t } = useI18n();
  return (
    <fieldset
      aria-label={t("nav.filterGroup")}
      data-testid="sidebar-status-filter"
      className="mx-0 mt-2 min-w-0 shrink-0 border-0 p-0"
    >
      <div className="grid min-w-0 max-w-full grid-cols-[repeat(2,minmax(0,1fr))] gap-1">
        {FILTER_OPTIONS.map((option) => {
          const active = value === option.value;
          const count = counts[option.value];
          const testId =
            option.value === "all"
              ? "sidebar-filter-all"
              : option.value === "running"
                ? "sidebar-filter-running"
                : option.value === "waiting"
                  ? "sidebar-filter-waiting"
                  : "sidebar-filter-unread";
          return (
            <button
              key={option.value}
              type="button"
              data-testid={testId}
              data-active={active ? "true" : "false"}
              aria-pressed={active}
              onClick={() => onChange(option.value)}
              className="nara-focus-inset group/flt flex min-h-7 min-w-0 shrink-0 items-center justify-center border-0 bg-transparent p-0 whitespace-nowrap outline-none"
            >
              <span
                className={cn(
                  "flex h-7 w-full min-w-0 items-center justify-center gap-1.5 rounded-[var(--r-pill)] px-2 text-[length:var(--t-2xs)] transition-colors",
                  active
                    ? "bg-[var(--sel)] font-medium text-[var(--fg)]"
                    : "bg-transparent text-[var(--fg3)] group-hover/flt:bg-[var(--hov)] group-hover/flt:text-[var(--fg)]",
                )}
              >
                <span className="whitespace-nowrap">{t(option.labelKey)}</span>
                <em className="shrink-0 not-italic tabular-nums text-[var(--fg3)]">{count}</em>
              </span>
            </button>
          );
        })}
      </div>
    </fieldset>
  );
}
