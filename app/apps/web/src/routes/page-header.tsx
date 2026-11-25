import type { ReactNode } from "react";
import { MobileNavButton } from "@/components/shell/mobile-nav";

export function PageHeader({
  icon,
  title,
  badges,
  meta,
  actions,
}: {
  icon?: ReactNode;
  title: ReactNode;
  badges?: ReactNode;
  meta?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <header
      data-slot="page-header"
      className="ph min-h-[52px] shrink-0 flex-wrap gap-y-1 bg-[color-mix(in_oklch,var(--bg)_82%,transparent)] px-4 py-1.5 backdrop-blur-md sm:h-[52px] sm:flex-nowrap sm:px-6 sm:py-0"
    >
      <MobileNavButton />
      {icon && <span className="pi shrink-0 text-fg3 [&_svg]:size-[18px]">{icon}</span>}
      <h1 className="t min-w-[5rem] flex-1 truncate t-title text-fg sm:flex-none">{title}</h1>
      {badges && <div className="flex shrink-0 items-center gap-1.5">{badges}</div>}
      {meta && <div className="m hidden truncate sm:block">{meta}</div>}
      {actions && (
        <div className="ml-auto flex max-w-full shrink-0 items-center gap-1.5 overflow-x-auto">
          {actions}
        </div>
      )}
    </header>
  );
}
