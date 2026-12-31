import { X } from "lucide-react";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useId,
  useRef,
  useState,
} from "react";
import { isImeComposingEvent } from "@/components/af/af-task-navigation";
import { cn } from "@/lib/utils";

const openDialogStack: string[] = [];

interface NaraSheetGuardValue {
  activeSheetId: string | null;
  claimSheet: (id: string, takeoverFrom?: readonly string[]) => boolean;
  releaseSheet: (id: string) => void;
}

const NaraSheetGuardContext = createContext<NaraSheetGuardValue>({
  activeSheetId: null,
  claimSheet: () => true,
  releaseSheet: () => {},
});

export function NaraSheetGuardProvider({ children }: { children: ReactNode }) {
  const [activeSheetId, setActiveSheetId] = useState<string | null>(null);

  const claimSheet = useCallback((id: string, takeoverFrom?: readonly string[]) => {
    let accepted = false;
    setActiveSheetId((current) => {
      if (current === null || current === id || takeoverFrom?.includes(current)) {
        accepted = true;
        return id;
      }
      return current;
    });
    return accepted;
  }, []);

  const releaseSheet = useCallback((id: string) => {
    setActiveSheetId((current) => (current === id ? null : current));
  }, []);

  return (
    <NaraSheetGuardContext.Provider value={{ activeSheetId, claimSheet, releaseSheet }}>
      {children}
    </NaraSheetGuardContext.Provider>
  );
}

export function useNaraSheetGuard(
  open: boolean,
  id: string,
  bypass = false,
  options?: { takeoverFrom?: readonly string[] },
) {
  const takeoverFrom = options?.takeoverFrom;
  const { activeSheetId, claimSheet, releaseSheet } = useContext(NaraSheetGuardContext);
  const canTakeover = activeSheetId !== null && Boolean(takeoverFrom?.includes(activeSheetId));
  const blocked = !bypass && open && activeSheetId !== null && activeSheetId !== id && !canTakeover;

  const bindRef = useCallback(
    (node: HTMLElement | null) => {
      if (!node || !open || bypass) return;
      claimSheet(id, takeoverFrom);
      return () => releaseSheet(id);
    },
    [open, id, bypass, claimSheet, releaseSheet, takeoverFrom],
  );

  return { blocked, activeSheetId, bindRef };
}

export function useDialogBehavior(
  id: string,
  onClose: () => void,
  bindRef?: (node: HTMLElement | null) => (() => void) | undefined,
) {
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const bindRefRef = useRef(bindRef);
  bindRefRef.current = bindRef;

  return useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      const previous =
        document.activeElement instanceof HTMLElement ? document.activeElement : null;
      const releaseGuard = bindRefRef.current?.(node);
      openDialogStack.push(id);
      const focusableSelector =
        'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';
      const getFocusable = () =>
        Array.from(node.querySelectorAll<HTMLElement>(focusableSelector)).filter(
          (el) => el.tabIndex >= 0 && el.getClientRects().length > 0 && !el.closest("[inert]"),
        );
      const firstFocusable = getFocusable()[0];
      (firstFocusable ?? node).focus();
      const onKeyDown = (event: KeyboardEvent) => {
        if (isImeComposingEvent(event)) return;
        if (openDialogStack.at(-1) !== id) return;
        if (event.key === "Escape") {
          event.stopPropagation();
          onCloseRef.current();
          return;
        }
        if (event.key === "Tab") {
          const focusables = getFocusable();
          if (focusables.length === 0) {
            event.preventDefault();
            node.focus();
            return;
          }
          const first = focusables[0]!;
          const last = focusables[focusables.length - 1]!;
          const active = document.activeElement;
          if (event.shiftKey) {
            if (active === first || active === node || !node.contains(active)) {
              event.preventDefault();
              last.focus();
            }
          } else if (active === last || !node.contains(active)) {
            event.preventDefault();
            first.focus();
          }
        }
      };
      window.addEventListener("keydown", onKeyDown);
      return () => {
        window.removeEventListener("keydown", onKeyDown);
        const idx = openDialogStack.lastIndexOf(id);
        if (idx >= 0) openDialogStack.splice(idx, 1);
        releaseGuard?.();
        if (previous?.isConnected) previous.focus();
      };
    },
    [id],
  );
}

export function NaraSheet({
  open,
  title,
  onClose,
  kind = "sheet",
  full = false,
  closeLabel = "닫기",
  children,
  className,
}: {
  open: boolean;
  title: string;
  onClose: () => void;
  kind?: "sheet" | "overlay";
  full?: boolean;
  closeLabel?: string;
  children: ReactNode;
  className?: string;
}) {
  const id = useId();
  const { blocked, bindRef } = useNaraSheetGuard(open, id);
  const sheetRef = useDialogBehavior(id, onClose, bindRef);

  if (!open || blocked) return null;

  return (
    <>
      <button
        type="button"
        aria-label={closeLabel}
        className="nara-scrim border-0 p-0"
        onClick={onClose}
      />
      <div
        ref={sheetRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        data-part="sheet"
        data-kind={kind}
        data-full={full ? "true" : undefined}
        className={cn("nara-sheet outline-none", className)}
      >
        <div
          aria-hidden="true"
          className="mx-auto mb-2 hidden h-1 w-9 shrink-0 rounded-[var(--r-pill)] bg-[var(--fg4)] max-md:block"
        />
        <div className="flex shrink-0 items-center gap-1 px-2 pb-2">
          <h2 className="min-w-0 flex-1 truncate text-[length:var(--t-h2)] font-semibold text-[var(--fg)]">
            {title}
          </h2>
          <button
            type="button"
            onClick={onClose}
            aria-label={closeLabel}
            className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:size-11"
          >
            <X className="size-4" aria-hidden="true" />
          </button>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-2">{children}</div>
      </div>
    </>
  );
}

export function NaraOverlayScreen({
  open,
  title,
  onClose,
  full = true,
  children,
  className,
}: {
  open: boolean;
  title: string;
  onClose: () => void;
  full?: boolean;
  children: ReactNode;
  className?: string;
}) {
  return (
    <NaraSheet
      open={open}
      title={title}
      onClose={onClose}
      kind="overlay"
      full={full}
      className={className}
    >
      {children}
    </NaraSheet>
  );
}

export interface NaraAlertAction {
  label: string;
  onSelect: () => void;
  primary?: boolean;
  loading?: boolean;
  disabled?: boolean;
}

export function NaraAlert({
  open,
  title,
  description,
  actions,
  onClose,
  allowOverSheet = false,
  className,
}: {
  open: boolean;
  title: string;
  description?: string;
  actions: readonly NaraAlertAction[];
  onClose: () => void;
  allowOverSheet?: boolean;
  className?: string;
}) {
  const id = useId();
  const { blocked, bindRef } = useNaraSheetGuard(open, id, allowOverSheet);
  const dialogRef = useDialogBehavior(id, onClose, bindRef);
  const cappedActions = actions.slice(0, 2);

  if (!open || blocked) return null;

  return (
    <>
      <button
        type="button"
        aria-label="닫기"
        className="nara-scrim z-50 border-0 p-0"
        onClick={onClose}
      />
      <div
        ref={dialogRef}
        tabIndex={-1}
        role="alertdialog"
        aria-modal="true"
        aria-label={title}
        data-part="sheet"
        data-kind="alert"
        data-action-count={cappedActions.length}
        className={cn("nara-sheet z-50 text-center outline-none", className)}
      >
        <h2 className="shrink-0 text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
          {title}
        </h2>
        {description && (
          <p className="mt-1 min-h-0 flex-1 overflow-y-auto break-words text-[length:var(--t-body)] text-[var(--fg3)]">
            {description}
          </p>
        )}
        <div className="mt-4 flex shrink-0 gap-2">
          {cappedActions.map((action) => (
            <button
              key={action.label}
              type="button"
              disabled={action.disabled || action.loading}
              onClick={action.onSelect}
              className={cn(
                "nara-focus-inset inline-flex min-h-9 flex-1 items-center justify-center rounded-[var(--r-md)] px-4 text-[length:var(--t-body)] font-medium disabled:cursor-default disabled:opacity-40 max-md:min-h-11",
                action.primary
                  ? "bg-[var(--action)] font-semibold text-[var(--action-ink)]"
                  : "bg-[var(--s2)] text-[var(--fg)] enabled:hover:bg-[var(--s3)] dark:bg-[var(--s3)] dark:enabled:hover:bg-[color-mix(in_oklch,var(--s3)_88%,var(--fg))]",
              )}
            >
              {action.loading ? "처리 중..." : action.label}
            </button>
          ))}
        </div>
      </div>
    </>
  );
}
