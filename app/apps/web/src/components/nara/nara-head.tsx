import { ChevronLeft, MoreHorizontal } from "lucide-react";
import type { ReactNode } from "react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { cn } from "@/lib/utils";

export interface NaraHeadAction {
  id: string;
  label: string;
  icon?: ReactNode;
  onSelect: () => void;
  disabled?: boolean;
  ariaLabel?: string;
}

const MAX_INLINE_ACTIONS = 3;

export function NaraHead({
  title,
  subtitle,
  leading,
  onBack,
  backLabel = "뒤로",
  actions = [],
  overflowLabel = "더 보기",
  loading = false,
  className,
}: {
  title: string;
  subtitle?: string;
  leading?: ReactNode;
  onBack?: () => void;
  backLabel?: string;
  actions?: readonly NaraHeadAction[];
  overflowLabel?: string;
  loading?: boolean;
  className?: string;
}) {
  const inlineActions = actions.slice(0, MAX_INLINE_ACTIONS);
  const overflowActions = actions.slice(MAX_INLINE_ACTIONS);

  return (
    <header
      data-part="head"
      data-mobile-topbar="true"
      data-loading={loading ? "true" : undefined}
      className={cn(
        "flex h-13 shrink-0 items-center gap-1 border-b border-[var(--line)] bg-[var(--paper,var(--s1))] px-3 md:pl-6",
        className,
      )}
    >
      {onBack && (
        <button
          type="button"
          onClick={onBack}
          aria-label={backLabel}
          className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:size-11"
        >
          <ChevronLeft className="size-4" aria-hidden="true" />
        </button>
      )}
      {leading}
      <div className="flex min-w-0 flex-1 items-baseline gap-2 whitespace-nowrap max-md:flex-col max-md:gap-0">
        {loading ? (
          <span
            data-testid="nara-head-skeleton"
            className="h-3.5 w-36 rounded-[var(--r-sm)] bg-[var(--s2)]"
            aria-busy="true"
          />
        ) : (
          <>
            <h1
              title={title}
              className="min-w-0 truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)]"
            >
              {title}
            </h1>
            {subtitle && (
              <span className="shrink-0 truncate text-[length:var(--t-ui)] text-[var(--fg4)]">
                {subtitle}
              </span>
            )}
          </>
        )}
      </div>
      {!loading && (
        <div className="flex shrink-0 items-center gap-1">
          {inlineActions.map((action) => (
            <button
              key={action.id}
              type="button"
              disabled={action.disabled}
              aria-label={action.ariaLabel ?? action.label}
              title={action.label}
              data-head-action={action.id}
              onClick={action.onSelect}
              className="nara-focus-inset inline-flex h-9 shrink-0 items-center justify-center gap-1.5 rounded-[var(--r-md)] px-2.5 text-[length:var(--t-ui)] font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:cursor-default disabled:opacity-40 max-md:min-h-11 max-md:min-w-11"
            >
              {action.icon}
              {!action.icon && <span>{action.label}</span>}
            </button>
          ))}
          {overflowActions.length > 0 && (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <button
                  type="button"
                  aria-label={overflowLabel}
                  data-testid="nara-head-overflow"
                  className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:size-11"
                >
                  <MoreHorizontal className="size-4" aria-hidden="true" />
                </button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                {overflowActions.map((action) => (
                  <DropdownMenuItem
                    key={action.id}
                    disabled={action.disabled}
                    onSelect={action.onSelect}
                  >
                    {action.icon}
                    <span>{action.label}</span>
                  </DropdownMenuItem>
                ))}
              </DropdownMenuContent>
            </DropdownMenu>
          )}
        </div>
      )}
    </header>
  );
}
