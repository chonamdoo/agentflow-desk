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
  singleRow = false,
  onChange,
}: {
  value: SidebarStatusFilter;
  counts: SidebarStatusCounts;
  singleRow?: boolean;
  onChange: (next: SidebarStatusFilter) => void;
}) {
  const { t } = useI18n();
  return (
    <fieldset
      aria-label={t("nav.filterGroup")}
      data-testid="sidebar-status-filter"
      className="mx-[var(--s3u)] mt-[var(--s2u)] min-w-0 shrink-0 border-0 p-0"
    >
      <div
        className={cn(
          "grid min-w-0 max-w-full gap-1",
          singleRow
            ? "grid-cols-[repeat(4,max-content)] justify-between gap-0.5 overflow-x-auto scroll-thin [@media(max-height:479.98px)]:grid-cols-2 [@media(max-height:479.98px)]:gap-1 [@media(max-height:479.98px)]:overflow-visible"
            : "grid-cols-2 max-md:grid-cols-[repeat(4,max-content)] max-md:justify-between max-md:gap-0.5 max-md:overflow-x-auto max-md:scroll-thin [@media(max-height:479.98px)]:grid-cols-2 [@media(max-height:479.98px)]:gap-1 [@media(max-height:479.98px)]:overflow-visible",
        )}
      >
        {FILTER_OPTIONS.map((option) => {
          const active = value === option.value;
          const count = counts[option.value];
          const cls = cn(
            "nara-focus-inset flex min-h-8 min-w-0 shrink-0 flex-row flex-nowrap items-center justify-between gap-1 whitespace-nowrap rounded-[var(--r-pill)] px-2.5 text-[length:var(--t-2xs)] transition-colors max-md:min-h-[var(--sz-control-lg)] max-md:justify-center max-md:gap-1 max-md:px-1.5 pointer-coarse:min-h-[var(--sz-control-lg)] [@media(max-height:479.98px)]:min-h-[var(--sz-control-lg)] [@media(max-height:479.98px)]:justify-between [@media(max-height:479.98px)]:px-2.5",
            active
              ? "bg-[var(--sel)] font-medium text-[var(--fg)]"
              : "bg-transparent text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
          );
          const content = (
            <>
              <span className="whitespace-nowrap">{t(option.labelKey)}</span>
              <em className="shrink-0 not-italic tabular-nums text-[var(--fg3)]">{count}</em>
            </>
          );
          if (option.value === "all") {
            return (
              <button
                key={option.value}
                type="button"
                data-testid="sidebar-filter-all"
                aria-pressed={active}
                onClick={() => onChange("all")}
                className={cls}
              >
                {content}
              </button>
            );
          }
          if (option.value === "running") {
            return (
              <button
                key={option.value}
                type="button"
                data-testid="sidebar-filter-running"
                aria-pressed={active}
                onClick={() => onChange("running")}
                className={cls}
              >
                {content}
              </button>
            );
          }
          if (option.value === "waiting") {
            return (
              <button
                key={option.value}
                type="button"
                data-testid="sidebar-filter-waiting"
                aria-pressed={active}
                onClick={() => onChange("waiting")}
                className={cls}
              >
                {content}
              </button>
            );
          }
          return (
            <button
              key={option.value}
              type="button"
              data-testid="sidebar-filter-unread"
              aria-pressed={active}
              onClick={() => onChange("unread")}
              className={cls}
            >
              {content}
            </button>
          );
        })}
      </div>
    </fieldset>
  );
}
