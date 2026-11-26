import { Link, type LinkProps, useRouterState } from "@tanstack/react-router";
import type { MouseEvent, ReactNode } from "react";
import { cn } from "@/lib/utils";

export const rowBase =
  "group/row relative flex h-8 pointer-coarse:h-10 w-full min-w-0 items-center gap-2 rounded-[var(--r-md,9px)] px-2.5 text-[12.5px] font-medium text-sidebar-foreground/75 outline-none transition-[background-color,color,transform,box-shadow] duration-[var(--dur-2)] ease-[var(--e-spring)] hover:bg-[var(--s2,var(--sidebar-accent))]/75 hover:text-sidebar-accent-foreground active:scale-[0.985] focus-visible:ring-2 focus-visible:ring-sidebar-ring";
export const rowActive =
  "bg-[var(--s2,var(--sidebar-accent))] font-semibold text-sidebar-accent-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--sidebar-border)),var(--lift-1)] before:absolute before:inset-y-1.5 before:-left-[5px] before:w-[3px] before:rounded-full before:bg-[var(--ember,var(--primary))]";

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
      data-ctx-open={ctxOpen ? "" : undefined}
      onContextMenu={onContextMenu}
      className={cn(rowBase, active && rowActive, className)}
    >
      {children}
    </Link>
  );
}
