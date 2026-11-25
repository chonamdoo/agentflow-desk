import type { ReactNode } from "react";
import { MobileNavButton } from "@/components/shell/mobile-nav";

/** Top bar of non-thread pages, matching the thread header height. */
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
    <header className="flex min-h-[52px] shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-b border-line bg-[color-mix(in_oklch,var(--bg)_82%,transparent)] px-4 py-1.5 backdrop-blur-md sm:h-[52px] sm:flex-nowrap sm:px-6 sm:py-0">
      <MobileNavButton />
      {icon && <span className="text-fg3 [&_svg]:size-[18px]">{icon}</span>}
      <h1 className="min-w-[5rem] flex-1 truncate t-title text-fg sm:flex-none">{title}</h1>
      {badges && <div className="flex shrink-0 items-center gap-1.5">{badges}</div>}
      {meta && <div className="hidden truncate font-mono t-2xs text-fg4 sm:block">{meta}</div>}
      {actions && (
        <div className="ml-auto flex max-w-full shrink-0 items-center gap-1.5 overflow-x-auto">
          {actions}
        </div>
      )}
    </header>
  );
}
