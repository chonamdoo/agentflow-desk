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
  title,
  description,
  actions,
  suggestions,
  suggestionsHint,
  className,
  ...props
}: EmptyViewProps) {
  const cappedSuggestions = suggestions?.slice(0, 4);
  return (
    <div data-slot="empty-view" className={cn("empty", className)} {...props}>
      {brandWatermark ? (
        <span className="opacity-55">
          <BrandLogo size={44} variant="ember" />
        </span>
      ) : iconName ? (
        <span className="ink4">
          <DsIcon name={iconName} size={34} />
        </span>
      ) : (
        icon
      )}
      <div className="grid justify-items-center gap-[7px]">
        <div className="t-title text-fg">{title}</div>
        {description && <div className="t-2xs ink3 measure">{description}</div>}
      </div>
      {actions && (
        <div className="flex flex-wrap items-center justify-center gap-[var(--s2u)]">{actions}</div>
      )}
      {cappedSuggestions && cappedSuggestions.length > 0 && (
        <div className="mt-[var(--s2u)] w-full max-w-[720px]">
          <div className="grid grid-cols-1 gap-[var(--s3u)] sm:grid-cols-2">
            {cappedSuggestions.map((item) => (
              <button
                key={item.prompt}
                type="button"
                onClick={item.onSelect}
                className="flex cursor-pointer items-center gap-[11px] rounded-[var(--r-lg)] border-0 bg-s2 px-[17px] py-[15px] text-left text-fg shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line)] transition-all duration-[var(--dur-1)] hover:-translate-y-px hover:bg-s3 hover:shadow-[inset_0_1px_0_var(--hl-2),inset_0_0_0_1px_var(--line-2),var(--lift-2)]"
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
          className="flex items-start gap-[var(--s3u)] rounded-[var(--r-lg)] bg-s1 p-[var(--s3u)] shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line)]"
        >
          <span className="sk size-8 shrink-0 rounded-full" />
          <span className="grid min-w-0 flex-1 gap-[var(--s2u)]">
            <span className="sk h-3 w-[62%]" />
            <span className="sk h-2.5 w-[40%]" />
            <span className="sk h-[17px] w-[116px] rounded-full" />
          </span>
        </div>
      ))}
    </div>
  );
}
