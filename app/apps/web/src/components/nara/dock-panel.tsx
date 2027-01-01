import { ArrowLeft, Maximize2, Minimize2, X } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export const NARA_DOCK_WIDTH = {
  default: 400,
  wide: 560,
  wideMin: 520,
} as const;

export type NaraDockState = "ready" | "empty" | "loading" | "error" | "offline";

export function NaraDock({
  title,
  headerContent,
  headerActions,
  children,
  wide = false,
  fill = false,
  state = "ready",
  onToggleWide,
  onClose,
  mobileFullScreen = false,
  closeLabel = "Close panel",
  wideLabel = "옆 칸 넓게 보기",
  narrowLabel = "옆 칸 좁게 보기",
  className,
}: {
  title?: string;
  headerContent?: ReactNode;
  headerActions?: ReactNode;
  children: ReactNode;
  wide?: boolean;
  fill?: boolean;
  state?: NaraDockState;
  onToggleWide?: () => void;
  onClose?: () => void;
  mobileFullScreen?: boolean;
  closeLabel?: string;
  wideLabel?: string;
  narrowLabel?: string;
  className?: string;
}) {
  return (
    <aside
      data-part="dock"
      data-full-screen={mobileFullScreen ? "true" : "false"}
      data-state={state}
      data-wide={wide ? "true" : "false"}
      data-fill={fill ? "true" : "false"}
      className={cn("nara-dock ds-drawer-enter h-full shrink-0", className)}
    >
      <div
        className={cn(
          "flex shrink-0",
          mobileFullScreen ? "flex-col" : "h-12 items-center gap-1 bg-[var(--sunk)]/60 px-2",
        )}
      >
        {mobileFullScreen ? (
          <div className="flex h-12 shrink-0 items-center gap-1 bg-[var(--bg)] px-2">
            {onClose && (
              <button
                type="button"
                onClick={onClose}
                aria-label={closeLabel}
                data-testid="nara-dock-back"
                className="nara-focus-inset grid size-11 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
              >
                <ArrowLeft className="size-5" aria-hidden="true" />
              </button>
            )}
            <b className="min-w-0 flex-1 truncate pl-1 text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
              {title ?? ""}
            </b>
            {headerActions}
          </div>
        ) : null}
        {headerContent || !mobileFullScreen ? (
          <div
            className={cn(
              "flex min-w-0 items-center gap-1 overflow-x-auto scroll-thin",
              mobileFullScreen ? "shrink-0 bg-[var(--sunk)]/60 px-2 py-1" : "flex-1",
            )}
          >
            {headerContent ??
              (!mobileFullScreen && title ? (
                <b className="truncate px-2 text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
                  {title}
                </b>
              ) : null)}
          </div>
        ) : null}
        {!mobileFullScreen ? headerActions : null}
        {!mobileFullScreen && onToggleWide ? (
          <button
            type="button"
            onClick={onToggleWide}
            aria-label={wide ? narrowLabel : wideLabel}
            data-testid="nara-dock-width-toggle"
            className="nara-focus-inset grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            {wide ? (
              <Minimize2 className="size-3.5" aria-hidden="true" />
            ) : (
              <Maximize2 className="size-3.5" aria-hidden="true" />
            )}
          </button>
        ) : null}
        {!mobileFullScreen && onClose ? (
          <button
            type="button"
            onClick={onClose}
            aria-label={closeLabel}
            className="nara-focus-inset grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            <X className="size-4" aria-hidden="true" />
          </button>
        ) : null}
      </div>
      <div className="relative min-h-0 flex-1">{children}</div>
    </aside>
  );
}
