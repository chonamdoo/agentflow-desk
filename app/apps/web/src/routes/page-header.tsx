import { ArrowLeft } from "lucide-react";
import type { ReactNode } from "react";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { Button } from "@/components/ui/button";

export function PageHeader({
  icon,
  title,
  badges,
  meta,
  actions,
  onBack,
}: {
  icon?: ReactNode;
  title: ReactNode;
  badges?: ReactNode;
  meta?: ReactNode;
  actions?: ReactNode;
  onBack?: () => void;
}) {
  return (
    <header
      data-slot="page-header"
      data-mobile-topbar="true"
      className="ph min-h-13 shrink-0 flex-wrap gap-x-[var(--s2u)] gap-y-1.5 bg-[var(--paper)] px-3 py-1.5 sm:px-6 sm:py-1.5"
    >
      <MobileNavButton />
      {onBack && (
        <Button
          type="button"
          size="icon-sm"
          variant="ghost"
          onClick={onBack}
          aria-label="Back"
          title="Back"
          data-testid="page-header-back"
        >
          <ArrowLeft />
        </Button>
      )}
      {icon && <span className="pi shrink-0 text-fg3 [&_svg]:size-4.5">{icon}</span>}
      <h1 className="t min-w-0 max-w-full flex-1 truncate t-title text-fg md:flex-initial">
        {title}
      </h1>
      {badges && (
        <div className="flex max-w-full flex-wrap items-center gap-1.5 max-md:shrink-0 max-md:flex-nowrap">
          {badges}
        </div>
      )}
      {meta && <div className="m hidden max-w-full truncate md:block">{meta}</div>}
      {actions && (
        <div
          data-slot="page-header-actions"
          className="ml-auto flex shrink-0 max-w-full flex-wrap items-center justify-end gap-[var(--s2u)] max-md:flex-nowrap max-md:gap-[var(--s1u)]"
        >
          {actions}
        </div>
      )}
    </header>
  );
}
