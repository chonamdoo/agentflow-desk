import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export type NaraShellState = "ready" | "empty" | "loading" | "waiting" | "error" | "offline";

export function NaraShell({
  sidebar,
  header,
  notice,
  main,
  rightStack,
  dock,
  footer,
  mobileNav,
  waitingCount,
  state = "ready",
  className,
}: {
  sidebar?: ReactNode;
  header?: ReactNode;
  notice?: ReactNode;
  main: ReactNode;
  rightStack?: ReactNode;
  dock?: ReactNode;
  footer?: ReactNode;
  mobileNav?: ReactNode;
  waitingCount?: number;
  state?: NaraShellState;
  className?: string;
}) {
  return (
    <div
      data-part="shell"
      data-state={state}
      data-waiting-count={waitingCount && waitingCount > 0 ? waitingCount : undefined}
      className={cn(
        "flex h-dvh min-h-0 overflow-hidden bg-[var(--bg)] text-[var(--fg)]",
        className,
      )}
    >
      {sidebar}
      <div className="flex min-h-0 min-w-0 flex-1">
        <div
          data-nara-stack-host={rightStack ? "true" : undefined}
          className="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-[var(--paper,var(--s1))]"
        >
          {header}
          {notice}
          <div
            data-nara-content-slot="true"
            className="flex min-h-0 flex-1 flex-col overflow-hidden"
          >
            {state === "loading" ? (
              <div className="flex flex-1 flex-col gap-3 p-6" aria-busy="true">
                <span className="h-3 w-2/3 rounded-[var(--r-sm)] bg-[var(--s2)]" />
                <span className="h-3 w-1/2 rounded-[var(--r-sm)] bg-[var(--s2)]" />
                <span className="h-3 w-1/3 rounded-[var(--r-sm)] bg-[var(--s2)]" />
              </div>
            ) : (
              main
            )}
          </div>
          {footer}
          {mobileNav}
          {rightStack}
        </div>
        {dock}
      </div>
    </div>
  );
}
