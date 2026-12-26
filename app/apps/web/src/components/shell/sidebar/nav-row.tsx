import { Link, type LinkProps, useRouterState } from "@tanstack/react-router";
import type { MouseEvent, ReactNode } from "react";
import { cn } from "@/lib/utils";

export const rowBase =
  "group/row relative flex min-h-[var(--shell-nav-height)] pointer-coarse:min-h-[var(--sz-control-lg)] w-full min-w-0 items-center gap-[calc(var(--s3u)+var(--shell-stroke))] rounded-[var(--r-md)] px-[var(--s3u)] text-[length:var(--t-body)] font-medium";
export const rowActive = "font-semibold";

/**
 * The rows under a project (PM, sessions, automations, archived): a guide line drawn under the
 * project's chevron, with the rows a little to its right.
 */
export const childGroup = "ml-3.5 flex flex-col gap-px border-l border-sidebar-foreground/15 pl-1";
/**
 * A row inside `childGroup`: its icon sits past the project tile, and the selected-row accent
 * bar lands on the guide line.
 */
export const childRow = "pl-5 before:-left-[6px]";
/** A nested group inside a child row's group (automation items): its guide sits under the icon. */
export const grandchildGroup =
  "ml-6.5 flex flex-col gap-px border-l border-sidebar-foreground/15 pl-1";

/** True when `href` is the current path. */
export function useIsActive(href: string, exact = true): boolean {
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  return exact ? pathname === href : pathname.startsWith(href);
}

/** A sidebar row that links somewhere, with the selected-row accent bar. */
export function NavRow({
  href,
  link,
  children,
  className,
  exact = true,
  title,
  ctxOpen,
  onContextMenu,
}: {
  href: string;
  link: LinkProps;
  children: ReactNode;
  className?: string;
  exact?: boolean;
  title?: string;
  ctxOpen?: boolean;
  onContextMenu?: (event: MouseEvent<HTMLAnchorElement>) => void;
}) {
  const active = useIsActive(href, exact);
  return (
    <Link
      {...link}
      title={title}
      data-sidebar-row=""
      data-active={active ? "true" : undefined}
      aria-current={active ? "page" : undefined}
      data-ctx-open={ctxOpen ? "" : undefined}
      onContextMenu={onContextMenu}
      className={cn(rowBase, active && rowActive, className)}
    >
      {children}
    </Link>
  );
}
