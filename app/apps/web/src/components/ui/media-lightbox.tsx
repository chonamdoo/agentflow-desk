import {
  ArrowLeft,
  ChevronLeft,
  ChevronRight,
  Download,
  Minus,
  Plus,
  RotateCcw,
  Share2,
  X,
} from "lucide-react";
import { Dialog as DialogPrimitive } from "radix-ui";
import {
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  useCallback,
  useRef,
  useState,
} from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogDescription,
  DialogPortal,
  DialogTitle,
} from "@/components/ui/dialog";
import { middleTruncateFilename } from "@/lib/file-viewer-parsers";
import { useFileViewerI18n } from "@/lib/i18n/messages/file-viewer-messages";
import { cn } from "@/lib/utils";
import { useWindowHeight, useWindowWidth } from "@/lib/viewport";

export interface MediaLightboxItem {
  readonly id?: string;
  readonly src: string;
  readonly name: string;
  readonly caption?: string;
  readonly downloadName?: string;
  readonly mediaKind?: "image" | "video";
  readonly mimeType?: string;
}

export interface MediaLightboxProps {
  readonly items: readonly MediaLightboxItem[];
  readonly index: number;
  readonly open: boolean;
  readonly onIndexChange: (index: number) => void;
  readonly onOpenChange: (open: boolean) => void;
  readonly onDownload?: (item: MediaLightboxItem) => void;
  readonly onShare?: (item: MediaLightboxItem) => void;
  readonly returnFocus?: () => void;
  readonly allowDownload?: boolean;
  readonly allowShare?: boolean;
}

const ZOOM_MIN = 1;
const ZOOM_MAX = 8;
const ZOOM_STEP = 1.25;
const DOUBLE_TAP_ZOOM = 2;
const DOUBLE_TAP_MS = 320;
const SWIPE_WIDTH_RATIO = 0.2;
const SWIPE_DIRECTION_RATIO = 1.5;

const INITIAL_TRANSFORM: {
  readonly zoom: number;
  readonly pan: { readonly x: number; readonly y: number };
} = { zoom: ZOOM_MIN, pan: { x: 0, y: 0 } };

function clampIndex(index: number, length: number): number {
  if (length <= 0) return 0;
  return Math.max(0, Math.min(length - 1, index));
}

function clampZoom(value: number): number {
  return Math.max(ZOOM_MIN, Math.min(ZOOM_MAX, Number(value.toFixed(3))));
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  const tag = target.tagName.toUpperCase();
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || tag === "VIDEO" || tag === "AUDIO";
}

function isGuardedLightboxKeyEvent(event: KeyboardEvent | ReactKeyboardEvent): boolean {
  const isComposing =
    "nativeEvent" in event
      ? event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229
      : event.isComposing || event.keyCode === 229;
  if (isComposing) return true;
  if (event.ctrlKey || event.metaKey || event.altKey) return true;
  return isEditableTarget(event.target);
}

export function MediaLightbox({
  items,
  index,
  open,
  onIndexChange,
  onOpenChange,
  onDownload,
  onShare,
  returnFocus,
  allowDownload = true,
  allowShare = false,
}: MediaLightboxProps) {
  const { t } = useFileViewerI18n();
  const windowWidth = useWindowWidth();
  const windowHeight = useWindowHeight();
  const isCompact = windowWidth < 600 || windowHeight < 480;

  const closeRef = useRef<HTMLButtonElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const openerRef = useRef<HTMLElement | null>(null);
  const lastTapRef = useRef<number>(0);
  const dragRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    originX: number;
    originY: number;
    zoomAtStart: number;
    moved: boolean;
  } | null>(null);

  const safeIndex = clampIndex(index, items.length);
  const viewKey = `${open ? "1" : "0"}:${safeIndex}`;
  const [prevViewKey, setPrevViewKey] = useState(viewKey);
  const [transform, setTransform] = useState(INITIAL_TRANSFORM);
  const [menuOpen, setMenuOpen] = useState(false);

  if (prevViewKey !== viewKey) {
    setPrevViewKey(viewKey);
    setTransform(INITIAL_TRANSFORM);
    setMenuOpen(false);
  }

  const activeZoom = open ? transform.zoom : ZOOM_MIN;
  const activePan = open ? transform.pan : INITIAL_TRANSFORM.pan;
  const activeMenuOpen = open && menuOpen;

  const current = items[safeIndex];
  const count = items.length;
  const hasMultiple = count > 1;
  const canPrev = hasMultiple && safeIndex > 0;
  const canNext = hasMultiple && safeIndex < count - 1;

  const resetTransform = useCallback(() => {
    lastTapRef.current = 0;
    setTransform(INITIAL_TRANSFORM);
  }, []);

  const goTo = useCallback(
    (nextIndex: number) => {
      if (count <= 1) return;
      const clamped = clampIndex(nextIndex, count);
      if (clamped === safeIndex) return;
      lastTapRef.current = 0;
      setTransform(INITIAL_TRANSFORM);
      setMenuOpen(false);
      onIndexChange(clamped);
    },
    [count, onIndexChange, safeIndex],
  );

  const zoomIn = useCallback(() => {
    setTransform((prev) => ({
      zoom: clampZoom(prev.zoom * ZOOM_STEP),
      pan: prev.pan,
    }));
  }, []);

  const zoomOut = useCallback(() => {
    setTransform((prev) => {
      const nextZoom = clampZoom(prev.zoom / ZOOM_STEP);
      return nextZoom <= ZOOM_MIN ? INITIAL_TRANSFORM : { zoom: nextZoom, pan: prev.pan };
    });
  }, []);

  const toggleDoubleTapZoom = useCallback(() => {
    setTransform((prev) =>
      prev.zoom > ZOOM_MIN ? INITIAL_TRANSFORM : { zoom: DOUBLE_TAP_ZOOM, pan: prev.pan },
    );
  }, []);

  const handleClose = useCallback(() => {
    lastTapRef.current = 0;
    setTransform(INITIAL_TRANSFORM);
    setMenuOpen(false);
    onOpenChange(false);
  }, [onOpenChange]);

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (isGuardedLightboxKeyEvent(event)) return;

    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (activeMenuOpen) {
        setMenuOpen(false);
        return;
      }
      handleClose();
      return;
    }

    if (event.key === "ArrowLeft") {
      event.preventDefault();
      if (canPrev) goTo(safeIndex - 1);
      return;
    }
    if (event.key === "ArrowRight") {
      event.preventDefault();
      if (canNext) goTo(safeIndex + 1);
      return;
    }
    if (event.key === "+" || event.key === "=") {
      event.preventDefault();
      zoomIn();
      return;
    }
    if (event.key === "-") {
      event.preventDefault();
      zoomOut();
      return;
    }
    if (event.key === "0") {
      event.preventDefault();
      resetTransform();
    }
  };

  const handlePointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!current || current.mediaKind === "video") return;
    if (event.button !== 0 && event.pointerType === "mouse") return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    dragRef.current = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      originX: activePan.x,
      originY: activePan.y,
      zoomAtStart: activeZoom,
      moved: false,
    };
  };

  const handlePointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    const dx = event.clientX - drag.startX;
    const dy = event.clientY - drag.startY;
    if (Math.abs(dx) > 4 || Math.abs(dy) > 4) drag.moved = true;
    if (drag.zoomAtStart > ZOOM_MIN) {
      setTransform((prev) =>
        prev.zoom > ZOOM_MIN
          ? { zoom: prev.zoom, pan: { x: drag.originX + dx, y: drag.originY + dy } }
          : INITIAL_TRANSFORM,
      );
    }
  };

  const handlePointerUp = (event: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    dragRef.current = null;
    event.currentTarget.releasePointerCapture?.(event.pointerId);

    const dx = event.clientX - drag.startX;
    const dy = event.clientY - drag.startY;

    if (!drag.moved) {
      if (event.pointerType !== "mouse") {
        const now = Date.now();
        if (now - lastTapRef.current <= DOUBLE_TAP_MS) {
          lastTapRef.current = 0;
          toggleDoubleTapZoom();
        } else {
          lastTapRef.current = now;
        }
      }
      return;
    }

    if (drag.zoomAtStart > ZOOM_MIN) {
      return;
    }

    if (!hasMultiple) return;
    const stageWidth = stageRef.current?.getBoundingClientRect().width ?? windowWidth;
    const absX = Math.abs(dx);
    const absY = Math.abs(dy);
    if (absX >= stageWidth * SWIPE_WIDTH_RATIO && absX >= absY * SWIPE_DIRECTION_RATIO) {
      if (dx < 0 && canNext) goTo(safeIndex + 1);
      else if (dx > 0 && canPrev) goTo(safeIndex - 1);
    }
  };

  const handleBackdropClick = (event: ReactMouseEvent<HTMLElement>) => {
    if (event.target instanceof HTMLElement && event.target.dataset.lightboxBackdrop === "true") {
      if (activeMenuOpen) setMenuOpen(false);
      else handleClose();
    }
  };

  const handleDownload = (item: MediaLightboxItem) => {
    setMenuOpen(false);
    if (onDownload) {
      onDownload(item);
      return;
    }
    if (!item.src) return;
    const anchor = document.createElement("a");
    anchor.href = item.src;
    anchor.download = item.downloadName ?? item.name;
    anchor.rel = "noopener noreferrer";
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
  };

  if (!current || count === 0) return null;

  const displayName = middleTruncateFilename(current.name, isCompact ? 20 : 34);
  const titleLabel = t("viewerItemCounter", {
    name: displayName,
    index: safeIndex + 1,
    total: count,
  });
  const zoomPercent = `${Math.round(activeZoom * 100)}%`;

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) handleClose();
        else onOpenChange(true);
      }}
    >
      <DialogPortal>
        <DialogPrimitive.Overlay
          data-slot="media-lightbox-overlay"
          data-testid="media-lightbox-scrim"
          className="fixed inset-0 z-50 bg-[var(--scrim)]"
        />
        <DialogPrimitive.Content
          data-testid="media-lightbox"
          data-theme="dark"
          data-compact={isCompact ? "true" : "false"}
          data-lightbox-backdrop="true"
          onKeyDown={handleKeyDown}
          onClick={handleBackdropClick}
          onEscapeKeyDown={(event) => {
            event.preventDefault();
            if (isGuardedLightboxKeyEvent(event)) return;
            if (activeMenuOpen) setMenuOpen(false);
            else handleClose();
          }}
          onOpenAutoFocus={(event) => {
            event.preventDefault();
            lastTapRef.current = 0;
            if (typeof document !== "undefined" && document.activeElement instanceof HTMLElement) {
              openerRef.current = document.activeElement;
            }
            closeRef.current?.focus();
          }}
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            if (returnFocus) {
              returnFocus();
            } else if (openerRef.current?.isConnected) {
              openerRef.current.focus();
            }
          }}
          {...(current.caption ? {} : { "aria-describedby": undefined })}
          className={cn(
            "fixed inset-0 z-50 flex items-center justify-center outline-none",
            isCompact ? "p-0" : "p-6",
          )}
        >
          <div
            data-testid="media-lightbox-dialog"
            className={cn(
              "relative flex flex-col overflow-hidden bg-[var(--sunk)] text-[var(--fg)] shadow-[var(--lift-3)]",
              isCompact
                ? "h-full w-full rounded-none"
                : "h-full max-h-full w-full max-w-full rounded-[var(--r-lg)] border border-[var(--line)]",
            )}
          >
            <header
              data-testid="media-lightbox-header"
              className={cn(
                "flex shrink-0 items-center gap-2 border-b border-[var(--line)] bg-[var(--s1)] px-3",
                isCompact ? "min-h-[var(--sz-control-lg)] py-1" : "min-h-[var(--sz-control-lg)] py-2",
              )}
            >
              {isCompact && (
                <Button
                  ref={closeRef}
                  type="button"
                  variant="ghost"
                  size="icon"
                  data-testid="lightbox-close"
                  aria-label={t("back")}
                  onClick={handleClose}
                  className="size-[var(--sz-control-lg)] shrink-0 text-[var(--fg)] hover:bg-[var(--hov)]"
                >
                  <ArrowLeft className="size-5" aria-hidden="true" />
                </Button>
              )}
              <DialogTitle
                data-testid="lightbox-title"
                className="min-w-0 flex-1 truncate text-[length:var(--t-ui)] font-medium text-[var(--fg)]"
                title={current.name}
              >
                {titleLabel}
              </DialogTitle>
              <div className="relative flex shrink-0 items-center gap-1">
                {allowShare && (
                  <Button
                    type="button"
                    variant="ghost"
                    size={isCompact ? "icon" : "sm"}
                    data-testid="lightbox-share"
                    aria-label={t("share")}
                    aria-expanded={activeMenuOpen}
                    onClick={() => {
                      if (onShare) onShare(current);
                      else setMenuOpen((prev) => !prev);
                    }}
                    className={cn(
                      "shrink-0 text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
                      isCompact && "size-[var(--sz-control-lg)]",
                    )}
                  >
                    <Share2 className="size-4" aria-hidden="true" />
                    {!isCompact && <span>{t("share")}</span>}
                  </Button>
                )}
                {allowDownload && (
                  <Button
                    type="button"
                    variant="ghost"
                    size={isCompact ? "icon" : "sm"}
                    data-testid="lightbox-download"
                    aria-label={t("download")}
                    onClick={() => handleDownload(current)}
                    className={cn(
                      "shrink-0 text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
                      isCompact && "size-[var(--sz-control-lg)]",
                    )}
                  >
                    <Download className="size-4" aria-hidden="true" />
                    {!isCompact && <span>{t("download")}</span>}
                  </Button>
                )}
                {!isCompact && (
                  <Button
                    ref={closeRef}
                    type="button"
                    variant="ghost"
                    size="icon"
                    data-testid="lightbox-close"
                    aria-label={t("close")}
                    onClick={handleClose}
                    className="size-[var(--sz-control-md)] shrink-0 text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                  >
                    <X className="size-5" aria-hidden="true" />
                  </Button>
                )}
                {activeMenuOpen && (
                  <div
                    role="menu"
                    data-testid="lightbox-action-menu"
                    className="absolute top-full right-0 z-10 mt-1 flex min-w-36 flex-col rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-1 shadow-[var(--lift-2)]"
                  >
                    {allowDownload && (
                      <button
                        type="button"
                        role="menuitem"
                        onClick={() => handleDownload(current)}
                        className="flex min-h-[var(--sz-control-md)] items-center gap-2 rounded-[var(--r-sm)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)]"
                      >
                        <Download className="size-4" aria-hidden="true" />
                        <span>{t("download")}</span>
                      </button>
                    )}
                    <button
                      type="button"
                      role="menuitem"
                      onClick={() => setMenuOpen(false)}
                      className="flex min-h-[var(--sz-control-md)] items-center gap-2 rounded-[var(--r-sm)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg3)] hover:bg-[var(--hov)]"
                    >
                      <span>{t("close")}</span>
                    </button>
                  </div>
                )}
              </div>
            </header>

            <div className="flex min-h-0 flex-1 items-center gap-2 p-2">
              {!isCompact && hasMultiple && (
                <div className="flex shrink-0 items-center justify-center px-1">
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    data-testid="lightbox-prev"
                    aria-label={t("previousFile")}
                    disabled={!canPrev}
                    onClick={() => goTo(safeIndex - 1)}
                    className="size-[var(--sz-control-md)] rounded-[var(--r-pill)] text-[var(--fg)] hover:bg-[var(--hov)] disabled:opacity-30"
                  >
                    <ChevronLeft className="size-5" aria-hidden="true" />
                  </Button>
                </div>
              )}

              <div
                ref={stageRef}
                data-testid="media-lightbox-stage"
                onPointerDown={handlePointerDown}
                onPointerMove={handlePointerMove}
                onPointerUp={handlePointerUp}
                onPointerCancel={() => {
                  dragRef.current = null;
                }}
                onDoubleClick={() => {
                  if (current.mediaKind !== "video") toggleDoubleTapZoom();
                }}
                className={cn(
                  "flex min-h-0 min-w-0 flex-1 items-center justify-center self-stretch overflow-hidden bg-[var(--sunk)]",
                  activeZoom > ZOOM_MIN ? "cursor-grab active:cursor-grabbing" : "cursor-zoom-in",
                )}
                style={{ touchAction: activeZoom > ZOOM_MIN ? "none" : "pan-y" }}
              >
                {!current.src ? (
                  <div
                    data-testid="lightbox-loading"
                    className="flex size-full items-center justify-center text-[length:var(--t-2xs)] text-[var(--fg3)]"
                  >
                    {t("loading")}
                  </div>
                ) : current.mediaKind === "video" ? (
                  <video
                    data-testid="lightbox-video"
                    src={current.src}
                    controls
                    playsInline
                    className="max-h-full max-w-full object-contain"
                  >
                    <track kind="captions" />
                  </video>
                ) : (
                  <img
                    data-testid="lightbox-image"
                    src={current.src}
                    alt={current.caption ?? current.name}
                    draggable={false}
                    className="max-h-full max-w-full select-none object-contain transition-transform duration-[var(--dur-1)]"
                    style={{
                      transform: `translate3d(${activePan.x}px, ${activePan.y}px, 0) scale(${activeZoom})`,
                    }}
                  />
                )}
              </div>

              {!isCompact && hasMultiple && (
                <div className="flex shrink-0 items-center justify-center px-1">
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    data-testid="lightbox-next"
                    aria-label={t("nextFile")}
                    disabled={!canNext}
                    onClick={() => goTo(safeIndex + 1)}
                    className="size-[var(--sz-control-md)] rounded-[var(--r-pill)] text-[var(--fg)] hover:bg-[var(--hov)] disabled:opacity-30"
                  >
                    <ChevronRight className="size-5" aria-hidden="true" />
                  </Button>
                </div>
              )}
            </div>

            {current.caption && (
              <DialogDescription
                data-testid="lightbox-caption"
                className="shrink-0 truncate px-4 pb-1 text-center text-[length:var(--t-2xs)] text-[var(--fg3)]"
              >
                {current.caption}
              </DialogDescription>
            )}

            <footer
              data-testid="media-lightbox-footer"
              className={cn(
                "flex shrink-0 items-center justify-center gap-2 border-t border-[var(--line)] bg-[var(--s1)] px-3",
                isCompact ? "min-h-[var(--sz-control-lg)] py-1.5" : "min-h-[var(--sz-control-lg)] py-2",
              )}
            >
              {isCompact && hasMultiple && (
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  data-testid="lightbox-prev"
                  aria-label={t("previousFile")}
                  disabled={!canPrev}
                  onClick={() => goTo(safeIndex - 1)}
                  className="size-[var(--sz-control-lg)] shrink-0 text-[var(--fg)] hover:bg-[var(--hov)] disabled:opacity-30"
                >
                  <ChevronLeft className="size-5" aria-hidden="true" />
                </Button>
              )}
              {current.mediaKind !== "video" && (
                <div className="flex items-center gap-1.5">
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    data-testid="lightbox-zoom-out"
                    aria-label={t("zoomOut")}
                    disabled={activeZoom <= ZOOM_MIN}
                    onClick={zoomOut}
                    className={cn(
                      "shrink-0 text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-30",
                      isCompact ? "size-[var(--sz-control-lg)]" : "size-[var(--sz-control-md)]",
                    )}
                  >
                    <Minus className="size-4" aria-hidden="true" />
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    data-testid="lightbox-zoom-reset"
                    aria-label={t("zoomReset")}
                    onClick={resetTransform}
                    className={cn(
                      "shrink-0 font-mono text-[length:var(--t-2xs)] text-[var(--fg)] tabular-nums hover:bg-[var(--hov)]",
                      isCompact ? "min-h-[var(--sz-control-lg)] px-3" : "min-h-[var(--sz-control-md)] px-3",
                    )}
                  >
                    {activeZoom === ZOOM_MIN ? (
                      t("fit")
                    ) : (
                      <>
                        <RotateCcw className="size-3.5" aria-hidden="true" />
                        <span>{zoomPercent}</span>
                      </>
                    )}
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    data-testid="lightbox-zoom-in"
                    aria-label={t("zoomIn")}
                    disabled={activeZoom >= ZOOM_MAX}
                    onClick={zoomIn}
                    className={cn(
                      "shrink-0 text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-30",
                      isCompact ? "size-[var(--sz-control-lg)]" : "size-[var(--sz-control-md)]",
                    )}
                  >
                    <Plus className="size-4" aria-hidden="true" />
                  </Button>
                </div>
              )}
              {isCompact && hasMultiple && (
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  data-testid="lightbox-next"
                  aria-label={t("nextFile")}
                  disabled={!canNext}
                  onClick={() => goTo(safeIndex + 1)}
                  className="size-[var(--sz-control-lg)] shrink-0 text-[var(--fg)] hover:bg-[var(--hov)] disabled:opacity-30"
                >
                  <ChevronRight className="size-5" aria-hidden="true" />
                </Button>
              )}
            </footer>
          </div>
        </DialogPrimitive.Content>
      </DialogPortal>
    </Dialog>
  );
}
