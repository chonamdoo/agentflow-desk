import { RefreshCw, Star } from "lucide-react";
import { Fragment, type KeyboardEvent } from "react";
import { ProviderMark } from "@/components/common/bits";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { AccountBadgeState, PickerTab } from "./logic";
import { AccountCornerBadge } from "./trigger";

export interface RailAccountDisplay {
  badge: AccountBadgeState | null;
  label: string | null;
}

function tabLabel(tab: PickerTab, account?: RailAccountDisplay): string {
  if (tab.kind === "favorites") return "즐겨찾기";
  if (tab.lockedReason) return tab.lockedReason;
  const { availability, provider } = tab;
  const name = account?.label ? `${provider.displayName} · ${account.label}` : provider.displayName;
  if (availability.ready) return name;
  return `${name}: ${availability.reason}${availability.detail ? `. ${availability.detail}` : ""}`;
}

/** A locked provider's tile that opens the handoff dialog instead of a tab (§9). */
const offersHandoff = (tab: PickerTab, onHandoff: unknown) =>
  Boolean(onHandoff) && tab.kind === "provider" && tab.handoff === "ready";

/**
 * Up and Down move between open tabs and select them, and stop on tiles that offer a handoff
 * without selecting them (Enter or Space opens it); Right goes to the search box.
 */
function onRailKeyDown(
  e: KeyboardEvent<HTMLDivElement>,
  tabs: PickerTab[],
  selectedId: string,
  onSelect: (id: string) => void,
  onFocusSearch: () => void,
  onHandoff: ((providerId: string) => void) | undefined,
) {
  if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  if (e.key === "ArrowRight") {
    e.preventDefault();
    onFocusSearch();
    return;
  }
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
  e.preventDefault();
  const reachable = tabs.filter((t) => !t.lockedReason || offersHandoff(t, onHandoff));
  const navTabs = reachable.length > 0 ? reachable : tabs;
  const focused = (e.target as HTMLElement).closest?.<HTMLElement>("[data-picker-tab]");
  const from = focused?.dataset.pickerTab ?? selectedId;
  const index = navTabs.findIndex((t) => t.id === from);
  const next =
    navTabs[Math.min(navTabs.length - 1, Math.max(0, index + (e.key === "ArrowDown" ? 1 : -1)))];
  if (!next) return;
  if (!next.lockedReason) onSelect(next.id);
  const tiles = e.currentTarget.querySelectorAll<HTMLElement>("[data-picker-tab]");
  Array.from(tiles)
    .find((tile) => tile.dataset.pickerTab === next.id)
    ?.focus();
}

/**
 * The provider rail on the left of the picker: Favourites, then one tile per provider. Tiles of
 * providers that are not set up are dimmed (and still open, to show how to fix them); tiles
 * that can't be used here, such as other providers in a running session, are disabled with the
 * reason on hover, unless they offer a handoff (§9): those open it on click.
 */
export function ProviderRail({
  tabs,
  selectedId,
  onSelect,
  onFocusSearch,
  onHandoff,
  refresh,
  accountDisplays,
}: {
  tabs: PickerTab[];
  selectedId: string;
  onSelect: (id: string) => void;
  onFocusSearch: () => void;
  /** A locked provider's tile that offers a handoff was clicked. */
  onHandoff?: (providerId: string) => void;
  /** "Refresh models" at the foot of the rail, for the shown tab's provider(s). */
  refresh?: { label: string; busy: boolean; onRefresh: () => void };
  accountDisplays?: Readonly<Record<string, RailAccountDisplay>>;
}) {
  const { t } = useI18n();
  const hasSelected = tabs.some((tab) => tab.id === selectedId);
  return (
    <div
      role="toolbar"
      aria-label="프로바이더"
      aria-orientation="vertical"
      data-picker-rail
      className="flex w-[53px] shrink-0 flex-col gap-1 overflow-y-auto border-r border-[var(--line)] bg-transparent p-1 no-scrollbar"
      onKeyDown={(e) => onRailKeyDown(e, tabs, selectedId, onSelect, onFocusSearch, onHandoff)}
    >
      {tabs.map((tab, index) => {
        const selected = tab.id === selectedId;
        const tabFocusable = selected || (!hasSelected && index === 0);
        const handoff = offersHandoff(tab, onHandoff) ? onHandoff : undefined;
        const locked = Boolean(tab.lockedReason) && !handoff;
        const account = tab.kind === "provider" ? accountDisplays?.[tab.id] : undefined;
        const label = tabLabel(tab, account);
        return (
          <Fragment key={tab.id}>
            <Tooltip>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  data-picker-tab={tab.id}
                  data-picker-handoff={handoff ? true : undefined}
                  aria-label={label}
                  aria-pressed={handoff ? undefined : selected}
                  aria-haspopup={handoff ? "dialog" : undefined}
                  aria-disabled={locked || undefined}
                  tabIndex={tabFocusable ? 0 : -1}
                  onClick={() => {
                    if (handoff) handoff(tab.id);
                    else if (!locked) onSelect(tab.id);
                  }}
                  className={cn(
                    "nara-focus-inset relative flex aspect-square w-full items-center justify-center rounded-[var(--r-md)] outline-none transition-colors hover:bg-[var(--hov)]",
                    selected && "bg-[var(--sel)]",
                    locked && "cursor-not-allowed opacity-40 hover:bg-transparent",
                    handoff && "opacity-60 hover:opacity-100",
                  )}
                >
                  {tab.kind === "favorites" ? (
                    <Star className="size-4 fill-current text-status-waiting" aria-hidden />
                  ) : (
                    <span className="relative flex shrink-0">
                      <ProviderMark
                        provider={tab.provider.id}
                        className={cn(
                          "size-6 text-[length:var(--t-2xs)]",
                          !tab.availability.ready && "opacity-50",
                        )}
                      />
                      {account?.badge && <AccountCornerBadge badge={account.badge} surface="s1" />}
                    </span>
                  )}
                  {tab.kind === "provider" && !tab.availability.ready && !tab.lockedReason && (
                    <span
                      aria-hidden
                      className={cn(
                        "absolute right-1 size-1.5 rounded-full bg-status-waiting ring-2 ring-popover",
                        account?.badge ? "top-1" : "bottom-1",
                      )}
                    />
                  )}
                  {selected && (
                    <span
                      aria-hidden
                      className="absolute top-1/2 -right-1 h-4 w-0.75 -translate-y-1/2 rounded-full bg-[var(--fg)]"
                    />
                  )}
                </button>
              </TooltipTrigger>
              <TooltipContent side="left" sideOffset={8} className="max-w-60">
                {label}
              </TooltipContent>
            </Tooltip>
            {tab.kind === "favorites" && (
              <div aria-hidden className="mx-1 border-b border-border" />
            )}
          </Fragment>
        );
      })}
      {refresh && (
        <Tooltip>
          <TooltipTrigger asChild>
            <button
              type="button"
              data-picker-refresh
              aria-label={refresh.label}
              aria-busy={refresh.busy || undefined}
              disabled={refresh.busy}
              onClick={refresh.onRefresh}
              className="nara-focus-inset mt-auto flex aspect-square w-full shrink-0 items-center justify-center rounded-[var(--r-md)] text-[var(--fg3)] outline-none transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:cursor-wait"
            >
              <RefreshCw className={cn("size-3.5", refresh.busy && "animate-spin")} aria-hidden />
            </button>
          </TooltipTrigger>
          <TooltipContent side="left" sideOffset={8} className="max-w-60">
            {refresh.busy ? t("models.refreshing") : refresh.label}
          </TooltipContent>
        </Tooltip>
      )}
    </div>
  );
}
