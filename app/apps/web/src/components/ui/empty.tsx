import { cn } from "cn";
import type * as React from "react";
import { BrandLogo } from "@/components/ui/brand-logo";
import { DsIcon, type DsIconName } from "@/components/ui/ds-icon";

export interface EmptySuggestion {
  icon?: DsIconName;
  prompt: string;
  onSelect: () => void;
}

export interface EmptyViewProps extends Omit<React.ComponentProps<"div">, "title"> {
  icon?: React.ReactNode;
  iconName?: DsIconName;
  brandWatermark?: boolean;
  surface?: "plain" | "card";
  title: React.ReactNode;
  description?: React.ReactNode;
  actions?: React.ReactNode;
  suggestions?: readonly EmptySuggestion[];
  suggestionsHint?: React.ReactNode;
}

export function EmptyView({
  icon,
  iconName,
  brandWatermark = false,
  surface = "plain",
  title,
  description,
  actions,
  suggestions,
  suggestionsHint,
  className,
  ...props
}: EmptyViewProps) {
  const cappedSuggestions = suggestions?.slice(0, 4);
  const card = surface === "card";
  return (
    <div
      data-slot="empty-view"
      className={cn(
        "empty",
        card &&
          "gap-[var(--s1_5u)] rounded-[var(--r-lg)] bg-lift px-[var(--s6u)] py-[var(--s7u)] short-page:p-[var(--s4u)]",
        className,
      )}
      {...props}
    >
      {brandWatermark ? (
        <span className="opacity-55">
          <BrandLogo size={44} variant="ember" />
        </span>
      ) : iconName ? (
        <span className={card ? "text-fg3" : "ink4"}>
          <DsIcon name={iconName} size={card ? 36 : 34} />
        </span>
      ) : (
        icon
      )}
      <div
        className={cn(
          "grid justify-items-center",
          card ? "gap-[var(--s1_5u)]" : "gap-[var(--s2u)]",
        )}
      >
        <div className={card ? "font-semibold text-fg" : "t-title text-fg"}>{title}</div>
        {description && (
          <div className={card ? "text-[length:var(--t-ui)] text-fg3" : "t-2xs ink3 measure"}>
            {description}
          </div>
        )}
      </div>
      {actions && (
        <div className="flex flex-wrap items-center justify-center gap-[var(--s2u)]">{actions}</div>
      )}
      {cappedSuggestions && cappedSuggestions.length > 0 && (
        <div className="mt-[var(--s2u)] w-full max-w-180">
          <div className="grid grid-cols-1 gap-[var(--s3u)] sm:grid-cols-2">
            {cappedSuggestions.map((item) => (
              <button
                key={item.prompt}
                type="button"
                onClick={item.onSelect}
                className="nara-focus-inset flex cursor-pointer items-center gap-[var(--s3u)] rounded-[var(--r-lg)] border-0 bg-[var(--s2)] px-[var(--s4u)] py-[var(--s4u)] text-left text-[var(--fg)] transition-colors duration-[var(--dur-1)] hover:bg-[var(--s3)]"
              >
                {item.icon && (
                  <span className="shrink-0 text-ember">
                    <DsIcon name={item.icon} size={18} />
                  </span>
                )}
                <span className="min-w-0 flex-1 t-ui">{item.prompt}</span>
              </button>
            ))}
          </div>
          {suggestionsHint && (
            <p className="mt-[var(--s4u)] text-center t-2xs ink3">{suggestionsHint}</p>
          )}
        </div>
      )}
    </div>
  );
}

export function RowSkeleton({ count = 3, className }: { count?: number; className?: string }) {
  const slots = Array.from({ length: count }, (_, idx) => `skeleton-row-${idx + 1}`);
  return (
    <div
      data-slot="row-skeleton"
      aria-busy="true"
      aria-live="polite"
      className={cn("flex flex-col gap-2.5", className)}
    >
      {slots.map((slotKey) => (
        <div
          key={slotKey}
          className="flex items-start gap-[var(--s3u)] rounded-[var(--r-lg)] bg-[var(--s2)] p-[var(--s3u)]"
        >
          <span className="sk size-8 shrink-0 rounded-full" />
          <span className="grid min-w-0 flex-1 gap-[var(--s2u)]">
            <span className="sk h-3 w-[62%]" />
            <span className="sk h-2.5 w-[40%]" />
            <span className="sk h-4 w-29 rounded-full" />
          </span>
        </div>
      ))}
    </div>
  );
}
