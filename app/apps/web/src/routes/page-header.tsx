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
      className="ph min-h-[52px] shrink-0 flex-wrap gap-y-1.5 bg-[color-mix(in_oklch,var(--bg)_82%,transparent)] px-4 py-1.5 backdrop-blur-md sm:min-h-[52px] sm:px-6 sm:py-1.5"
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
      {icon && <span className="pi shrink-0 text-fg3 [&_svg]:size-[18px]">{icon}</span>}
      <h1 className="t min-w-[5rem] max-w-full flex-1 truncate t-title text-fg sm:flex-initial">
        {title}
      </h1>
      {badges && <div className="flex max-w-full flex-wrap items-center gap-1.5">{badges}</div>}
      {meta && <div className="m hidden max-w-full truncate sm:block">{meta}</div>}
      {actions && (
        <div className="ml-auto flex max-w-full flex-wrap items-center justify-end gap-[var(--s2u)]">
          {actions}
        </div>
      )}
    </header>
  );
}
