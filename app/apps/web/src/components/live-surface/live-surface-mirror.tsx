import {
  isLiveSurfaceCapabilityAvailable,
  type LiveSurfaceListResponse,
  type LiveSurfaceSummary,
} from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowLeft,
  Camera,
  Check,
  ChevronDown,
  ChevronRight,
  CloudOff,
  Globe,
  Home,
  Keyboard,
  LayoutGrid,
  MoreHorizontal,
  Power,
  RefreshCw,
  RotateCw,
  ShieldAlert,
  Smartphone,
  X,
} from "lucide-react";
import { useCallback, useRef, useState, useSyncExternalStore } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import {
  deleteLiveSurface,
  listLiveSurfaces,
  liveSurfacesQueryKey,
} from "@/lib/live-surface-api";
import { LiveSurfaceConnection, type LiveSurfaceSnapshot } from "@/lib/live-surface-ws";
import { useOptionalSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";

function surfaceKindIcon(kind: LiveSurfaceSummary["kind"]) {
  if (kind === "chrome") return <Globe className="size-4 shrink-0" />;
  return <Smartphone className="size-4 shrink-0" />;
}

function platformCapabilityForKind(kind: LiveSurfaceSummary["kind"]) {
  if (kind === "android") return "live.android" as const;
  if (kind === "ios") return "live.ios" as const;
  if (kind === "chrome") return "live.chrome" as const;
  return null;
}

export function mapClientPointToImage(
  el: HTMLElement,
  clientX: number,
  clientY: number,
  contentWidth: number,
  contentHeight: number,
  isRotated = false,
): { x: number; y: number } | null {
  const rect = el.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0 || contentWidth <= 0 || contentHeight <= 0) {
    return null;
  }
  const displayContentWidth = isRotated ? contentHeight : contentWidth;
  const displayContentHeight = isRotated ? contentWidth : contentHeight;
  const containerAspect = rect.width / rect.height;
  const contentAspect = displayContentWidth / displayContentHeight;
  let renderWidth = rect.width;
  let renderHeight = rect.height;
  let offsetX = 0;
  let offsetY = 0;
  if (contentAspect > containerAspect) {
    renderHeight = rect.width / contentAspect;
    offsetY = (rect.height - renderHeight) / 2;
  } else if (contentAspect < containerAspect) {
    renderWidth = rect.height * contentAspect;
    offsetX = (rect.width - renderWidth) / 2;
  }
  const relX = clientX - rect.left - offsetX;
  const relY = clientY - rect.top - offsetY;
  if (relX < 0 || relX > renderWidth || relY < 0 || relY > renderHeight) {
    return null;
  }
  const u = relX / renderWidth;
  const v = relY / renderHeight;
  if (!isRotated) {
    return { x: u, y: v };
  }
  return { x: v, y: 1 - u };
}

export function formatLiveSurfaceChipText(
  surfaces: readonly LiveSurfaceSummary[],
  activeSurface: LiveSurfaceSummary | null,
): string {
  const target = activeSurface ?? surfaces[0];
  if (!target) return "";
  if (target.state === "reconnecting") return `다시 연결하는 중 · ${target.displayName}`;
  if (target.state === "ended" || target.state === "error") {
    return `실행 화면 끊김 · ${target.displayName}`;
  }
  if (surfaces.length > 1) return `실행 화면 ${surfaces.length}개 열림`;
  return `실행 화면 열림 · ${target.displayName}`;
}

export function LiveSurfaceChip({
  surfaces,
  activeSurface,
  onOpen,
}: {
  readonly surfaces: readonly LiveSurfaceSummary[];
  readonly activeSurface: LiveSurfaceSummary | null;
  readonly onOpen: () => void;
}) {
  if (surfaces.length === 0) return null;
  const label = formatLiveSurfaceChipText(surfaces, activeSurface);
  const current = activeSurface ?? surfaces[0];
  return (
    <div className="mx-auto w-full max-w-[46rem] px-3 pb-1.5 sm:px-6">
      <button
        type="button"
        data-testid="live-surface-chip"
        aria-haspopup="dialog"
        onClick={onOpen}
        className="inline-flex max-w-full items-center gap-2 rounded-full border border-[var(--line)] bg-[var(--card)] px-3 py-1.5 text-xs font-medium text-[var(--fg)] shadow-[var(--lift-1)] hover:bg-[var(--s2)]"
      >
        {current ? surfaceKindIcon(current.kind) : null}
        <span className="truncate">{label}</span>
      </button>
    </div>
  );
}

function formatLiveSurfaceTime(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return null;
  const hh = String(date.getHours()).padStart(2, "0");
  const mm = String(date.getMinutes()).padStart(2, "0");
  const ss = String(date.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}

export function LiveSurfaceMirrorDialog({
  open,
  surfaces,
  activeSurface,
  snapshot,
  readOnly,
  onClose,
  onSelectSurface,
  onClaimControl,
  onReleaseControl,
  onTap,
  onSwipe,
  onScroll,
  onKey,
  onSendText,
  onReconnect,
  onRecents,
  onPowerOff,
  onCapture,
  onFrameRendered,
}: {
  readonly open: boolean;
  readonly surfaces: readonly LiveSurfaceSummary[];
  readonly activeSurface: LiveSurfaceSummary;
  readonly snapshot: LiveSurfaceSnapshot;
  readonly readOnly: boolean;
  readonly onClose: () => void;
  readonly onSelectSurface: (surfaceId: string) => void;
  readonly onClaimControl: () => void;
  readonly onReleaseControl: () => void;
  readonly onTap: (point: { x: number; y: number }) => void;
  readonly onSwipe: (start: { x: number; y: number }, end: { x: number; y: number }) => void;
  readonly onScroll: (point: { x: number; y: number }, deltaX: number, deltaY: number) => void;
  readonly onKey: (key: "home" | "back" | "enter") => void;
  readonly onSendText: (text: string, isComposing: boolean) => string | null;
  readonly onReconnect: () => void;
  readonly onRecents?: () => void;
  readonly onPowerOff?: () => Promise<void> | void;
  readonly onCapture?: (frameUrl: string) => void;
  readonly onFrameRendered?: (generation: number, frameSeq: number) => void;
}) {
  const [menuMode, setMenuMode] = useState<"none" | "switch" | "more">("none");
  const [menuOpenedFrom, setMenuOpenedFrom] = useState<"more" | "switch">("more");
  const [rotatedSurfaceId, setRotatedSurfaceId] = useState<string | null>(null);
  const [poweringOff, setPoweringOff] = useState(false);
  const [powerOffError, setPowerOffError] = useState<string | null>(null);
  const [textBarOpen, setTextBarOpen] = useState(false);
  const [textValue, setTextValue] = useState("");
  const [textNotice, setTextNotice] = useState<string | null>(null);
  const [pendingTextInputId, setPendingTextInputId] = useState<string | null>(null);
  const [composing, setComposing] = useState(false);
  const dragStartRef = useRef<{ x: number; y: number } | null>(null);
  const imgRef = useRef<HTMLImageElement | null>(null);
  const menuRef = useRef<HTMLFieldSetElement | null>(null);
  const moreBtnRef = useRef<HTMLButtonElement | null>(null);
  const switchBtnRef = useRef<HTMLButtonElement | null>(null);
  const currentSurfaceIdRef = useRef(activeSurface.surfaceId);
  currentSurfaceIdRef.current = activeSurface.surfaceId;

  const effectiveKind = snapshot.kind !== "unknown" ? snapshot.kind : activeSurface.kind;
  const effectiveState = snapshot.surfaceId ? snapshot.state : activeSurface.state;
  const effectiveActions = snapshot.surfaceId ? snapshot.actions : activeSurface.actions;
  const effectiveCanControl =
    !readOnly && (snapshot.surfaceId ? snapshot.canControl : activeSurface.canControl);
  const effectiveOwner = snapshot.surfaceId ? snapshot.controlOwner : activeSurface.controlOwner;
  const effectiveReasonCode = snapshot.surfaceId ? snapshot.reasonCode : activeSurface.reasonCode;
  const sensitiveRedacted =
    effectiveReasonCode === "sensitive_screen" ||
    effectiveReasonCode === "sensitive_screen_redacted";
  const deviceLocked = effectiveReasonCode === "device_locked";
  const disconnected =
    effectiveState === "reconnecting" || effectiveState === "ended" || effectiveState === "error";

  const [prevSurfaceId, setPrevSurfaceId] = useState(activeSurface.surfaceId);
  const [prevOpen, setPrevOpen] = useState(open);
  const [prevDisconnected, setPrevDisconnected] = useState(disconnected);
  if (
    prevSurfaceId !== activeSurface.surfaceId ||
    prevOpen !== open ||
    prevDisconnected !== disconnected
  ) {
    const surfaceChanged = prevSurfaceId !== activeSurface.surfaceId;
    setPrevSurfaceId(activeSurface.surfaceId);
    setPrevOpen(open);
    setPrevDisconnected(disconnected);
    if (surfaceChanged || !open || disconnected) {
      setPendingTextInputId(null);
      setTextNotice(null);
      setComposing(false);
      setTextBarOpen(false);
      setMenuMode("none");
      setPoweringOff(false);
      setPowerOffError(null);
      if (surfaceChanged) {
        setTextValue("");
        setRotatedSurfaceId(null);
      }
    }
  } else if (
    pendingTextInputId !== null &&
    snapshot.lastTextAck &&
    snapshot.lastTextAck.inputId === pendingTextInputId
  ) {
    setPendingTextInputId(null);
    if (snapshot.lastTextAck.accepted) {
      setTextValue("");
      setTextNotice("글자를 넣었어요");
    } else {
      setTextNotice(snapshot.lastTextAck.message ?? "입력이 거부되었어요");
    }
  }

  const homeSupported = effectiveActions.home;
  const backSupported = effectiveActions.back;
  const textSupported = effectiveActions.unicodeText;
  const canClaimOrOperate =
    effectiveCanControl && !disconnected && !sensitiveRedacted && !deviceLocked;
  const isUserControlling =
    effectiveCanControl && effectiveOwner === "user" && snapshot.holdsLocalControlLease;
  const isOtherDeviceControlling =
    effectiveCanControl && effectiveOwner === "user" && !snapshot.holdsLocalControlLease;
  const canOperateKeys = isUserControlling && !disconnected && !sensitiveRedacted && !deviceLocked;
  const canCapture = Boolean(
    snapshot.frameUrl && onCapture && !sensitiveRedacted && !deviceLocked && !disconnected,
  );
  const lastFrameTimeText = formatLiveSurfaceTime(
    snapshot.lastFrameAt ?? activeSurface.lastFrameAt,
  );
  const geometry = snapshot.geometry ??
    activeSurface.geometry ?? { width: 1080, height: 2400, rotationDeg: 0 };
  const isRotated = rotatedSurfaceId === activeSurface.surfaceId;
  const displayWidth = isRotated ? geometry.height : geometry.width;
  const displayHeight = isRotated ? geometry.width : geometry.height;
  const isLandscapeCanvas = displayWidth > displayHeight;
  const hasAuthoritativeControlState =
    snapshot.surfaceId === activeSurface.surfaceId &&
    (snapshot.connected || snapshot.state === "live" || snapshot.state === "paused");
  const powerOffCanControl = hasAuthoritativeControlState
    ? snapshot.canControl
    : activeSurface.canControl;
  const canPowerOff = Boolean(onPowerOff) && !readOnly && powerOffCanControl && !poweringOff;

  const resetTransientInputState = () => {
    setMenuMode("none");
    setMenuOpenedFrom("more");
    setTextBarOpen(false);
    setPendingTextInputId(null);
    setTextNotice(null);
    setComposing(false);
    setPoweringOff(false);
    setPowerOffError(null);
    dragStartRef.current = null;
  };

  const handleReconnect = () => {
    setPendingTextInputId(null);
    setTextNotice(null);
    setComposing(false);
    onReconnect();
  };

  const normalizeEventPoint = (
    el: HTMLElement,
    clientX: number,
    clientY: number,
  ): { x: number; y: number } | null => {
    const imgEl = imgRef.current;
    const targetEl = isRotated ? el : (imgEl ?? el);
    const contentWidth = imgEl && imgEl.naturalWidth > 0 ? imgEl.naturalWidth : geometry.width;
    const contentHeight = imgEl && imgEl.naturalHeight > 0 ? imgEl.naturalHeight : geometry.height;
    return mapClientPointToImage(targetEl, clientX, clientY, contentWidth, contentHeight, isRotated);
  };

  const displayedErrorMessage = powerOffError ?? snapshot.lastErrorMessage;

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) {
          resetTransientInputState();
          onClose();
        }
      }}
    >
      <DialogContent
        data-testid="live-surface-dialog"
        showCloseButton={false}
        onEscapeKeyDown={(event) => {
          if (menuMode === "switch" && menuOpenedFrom === "more") {
            event.preventDefault();
            setMenuMode("more");
            return;
          }
          if (menuMode !== "none") {
            event.preventDefault();
            setMenuMode("none");
          }
        }}
        onPointerDownCapture={(event) => {
          if (menuMode === "none") return;
          const target = event.target as Node | null;
          if (!target) return;
          if (
            menuRef.current?.contains(target) ||
            moreBtnRef.current?.contains(target) ||
            switchBtnRef.current?.contains(target)
          ) {
            return;
          }
          event.preventDefault();
          event.stopPropagation();
          dragStartRef.current = null;
          setMenuMode("none");
        }}
        onPointerDownOutside={(event) => {
          if (menuMode === "none") return;
          event.preventDefault();
          event.stopPropagation();
          dragStartRef.current = null;
          setMenuMode("none");
        }}
        onInteractOutside={(event) => {
          if (menuMode === "none") return;
          event.preventDefault();
          event.stopPropagation();
          dragStartRef.current = null;
          setMenuMode("none");
        }}
        className="max-h-[92dvh] w-[min(96vw,560px)] gap-0 overflow-visible border-0 bg-transparent p-0 shadow-none sm:max-w-140 max-md:fixed max-md:inset-0 max-md:top-0 max-md:left-0 max-md:h-dvh max-md:max-h-dvh max-md:w-screen max-md:max-w-none max-md:translate-x-0 max-md:translate-y-0 max-md:rounded-none"
      >
        <DialogTitle className="sr-only">실행 화면 {activeSurface.displayName}</DialogTitle>
        <div
          data-testid="live-surface-shell"
          className="flex max-h-[92dvh] w-full flex-col overflow-hidden rounded-[var(--r-xl)] border border-[var(--line)] bg-popover text-fg shadow-[var(--lift-3)] max-md:h-dvh max-md:max-h-dvh max-md:rounded-none max-md:border-0 max-md:bg-[var(--bg)] max-md:pt-[env(safe-area-inset-top)] max-md:shadow-none"
        >
        <div
          data-testid="live-surface-mirror-bar"
          className="nara-mirror-bar relative flex shrink-0 items-center gap-1 border-b border-[var(--line)] px-2 py-2 max-md:mx-auto max-md:my-2 max-md:min-h-11 max-md:w-[min(360px,calc(100%-24px))] max-md:rounded-[var(--r-pill)] max-md:border-b-0 max-md:bg-[var(--lift)] max-md:px-1 max-md:py-0 max-md:shadow-[var(--lift-1)]"
        >
          <Button
            type="button"
            variant="ghost"
            size="icon"
            data-testid="live-surface-close"
            aria-label="닫기"
            className="max-md:size-11 max-md:rounded-full max-md:text-[var(--fg)]"
            onClick={() => {
              resetTransientInputState();
              onClose();
            }}
          >
            <X className="size-4 max-md:size-5" />
          </Button>
          <span
            data-testid="live-surface-device-name"
            className={cn(
              "hidden min-w-0 flex-1 truncate text-center text-[length:var(--t-body)] font-semibold text-[var(--fg)] max-md:block",
              !readOnly && homeSupported && "max-md:ml-[var(--sz-control-lg)]",
            )}
          >
            {activeSurface.displayName}
          </span>
          <button
            ref={switchBtnRef}
            type="button"
            data-testid="live-surface-switcher"
            aria-expanded={menuMode === "switch"}
            aria-label={`기기 바꾸기, 지금 ${activeSurface.displayName}`}
            onClick={() => {
              setMenuOpenedFrom("switch");
              setMenuMode((m) => (m === "switch" ? "none" : "switch"));
            }}
            className="flex min-w-0 flex-1 items-center gap-1.5 rounded-[var(--r-md)] px-2 py-1 text-left hover:bg-[var(--s2)] max-md:hidden"
          >
            {surfaceKindIcon(effectiveKind)}
            <span className="min-w-0 flex-1 truncate">
              <span className="block truncate text-sm font-semibold text-[var(--fg)]">
                {activeSurface.displayName}
              </span>
              {activeSurface.subtitle && (
                <span className="block truncate text-2xs text-[var(--fg3)]">
                  {activeSurface.subtitle}
                </span>
              )}
            </span>
            <ChevronDown className="size-4 shrink-0 text-[var(--fg3)]" />
          </button>
          {!readOnly && (
            <>
              {homeSupported && (
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  data-testid="live-surface-key-home"
                  aria-label="홈"
                  title={isUserControlling ? "홈" : "넘겨받은 뒤 조작할 수 있어요"}
                  disabled={!canOperateKeys}
                  className="max-md:size-11 max-md:rounded-full max-md:text-[var(--fg)]"
                  onClick={() => onKey("home")}
                >
                  <Home className="size-4 max-md:size-5" />
                </Button>
              )}
              {backSupported && (
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  data-testid="live-surface-key-back"
                  aria-label="뒤로"
                  title={isUserControlling ? "뒤로" : "넘겨받은 뒤 조작할 수 있어요"}
                  disabled={!canOperateKeys}
                  className="max-md:hidden"
                  onClick={() => onKey("back")}
                >
                  <ArrowLeft className="size-4" />
                </Button>
              )}
            </>
          )}
          <Button
            ref={moreBtnRef}
            type="button"
            variant="ghost"
            size="icon"
            data-testid="live-surface-more"
            aria-label="기기 옵션"
            aria-expanded={menuMode !== "none"}
            className="max-md:size-11 max-md:rounded-full max-md:text-[var(--fg)]"
            onClick={() => {
              setMenuOpenedFrom("more");
              setMenuMode((m) => (m === "none" ? "more" : "none"));
            }}
          >
            <MoreHorizontal className="size-4 max-md:size-5" />
          </Button>
        </div>

        <div className="flex min-h-0 flex-1 items-center justify-center overflow-hidden bg-[var(--s2)] p-3 max-md:bg-[var(--bg)]">
          <div
            data-testid="live-surface-canvas"
            data-rotated={isRotated ? "true" : undefined}
            role="application"
            aria-label={`${activeSurface.displayName} 화면`}
            style={{
              aspectRatio: `${displayWidth} / ${displayHeight}`,
              containerType: isRotated ? "size" : undefined,
            }}
            onPointerDown={(e) => {
              if (!isUserControlling || disconnected || sensitiveRedacted || deviceLocked) return;
              const start = normalizeEventPoint(e.currentTarget, e.clientX, e.clientY);
              dragStartRef.current = start;
            }}
            onPointerUp={(e) => {
              if (!isUserControlling || disconnected || sensitiveRedacted || deviceLocked) return;
              const start = dragStartRef.current;
              dragStartRef.current = null;
              if (!start) return;
              const end = normalizeEventPoint(e.currentTarget, e.clientX, e.clientY);
              if (!end) return;
              const dist = Math.hypot(end.x - start.x, end.y - start.y);
              if (dist > 0.04) {
                onSwipe(start, end);
              } else {
                onTap(end);
              }
            }}
            onPointerCancel={() => {
              dragStartRef.current = null;
            }}
            onWheel={(e) => {
              if (!isUserControlling || disconnected || sensitiveRedacted || deviceLocked) return;
              const point = normalizeEventPoint(e.currentTarget, e.clientX, e.clientY);
              if (!point) return;
              const deltaX = isRotated ? e.deltaY : e.deltaX;
              const deltaY = isRotated ? -e.deltaX : e.deltaY;
              onScroll(point, deltaX, deltaY);
            }}
            className={cn(
              "relative max-w-full overflow-hidden rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--card)]",
              isRotated || isLandscapeCanvas
                ? "w-full max-h-[62vh] max-md:max-h-full"
                : "h-[62vh] min-h-65 max-h-full max-md:h-full max-md:min-h-0",
            )}
          >
            {sensitiveRedacted ? (
              <div
                data-testid="live-surface-sensitive-notice"
                role="status"
                className="flex h-full w-full flex-col items-center justify-center gap-2 p-4 text-center text-xs text-[var(--fg2)]"
              >
                <ShieldAlert className="size-6 text-[var(--fg3)]" />
                <p className="font-medium text-[var(--fg)]">민감한 화면이 가려졌습니다</p>
                <p>인증·결제 화면이 표시되는 동안 실시간 미러링이 일시 정지됩니다.</p>
              </div>
            ) : !disconnected && snapshot.frameUrl ? (
              <img
                ref={imgRef}
                src={snapshot.frameUrl}
                alt={`${activeSurface.displayName} live frame`}
                draggable={false}
                onLoad={() => {
                  if (snapshot.frameHeader && onFrameRendered) {
                    onFrameRendered(snapshot.frameHeader.generation, snapshot.frameHeader.frameSeq);
                  }
                }}
                onError={() => {
                  if (snapshot.frameHeader && onFrameRendered) {
                    onFrameRendered(snapshot.frameHeader.generation, snapshot.frameHeader.frameSeq);
                  }
                }}
                style={isRotated ? { width: "100cqh", height: "100cqw" } : undefined}
                className={cn(
                  "object-contain select-none transition-transform duration-[var(--dur-2)] motion-reduce:transition-none",
                  isRotated
                    ? "absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 rotate-90"
                    : "h-full w-full",
                )}
              />
            ) : (
              <div className="flex h-full w-full items-center justify-center p-4 text-xs text-[var(--fg3)]">
                {disconnected ? "실행 화면 연결 대기 중" : "첫 화면을 기다리는 중"}
              </div>
            )}
          </div>
        </div>

        {textBarOpen && canClaimOrOperate && textSupported && (
          <div className="shrink-0 border-t border-[var(--line)] bg-[var(--card)] px-3 py-2">
            <form
              data-testid="live-surface-text-bar"
              className="flex items-center gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                if (!isUserControlling || composing || !textValue.trim()) return;
                const sentId = onSendText(textValue, false);
                if (sentId) {
                  setPendingTextInputId(sentId);
                  setTextNotice("전송하는 중");
                }
              }}
            >
              <Input
                data-testid="live-surface-text-input"
                value={textValue}
                onCompositionStart={() => setComposing(true)}
                onCompositionEnd={() => setComposing(false)}
                onChange={(e) => {
                  setTextValue(e.target.value);
                  if (textNotice) setTextNotice(null);
                }}
                placeholder={`${activeSurface.displayName}에 넣을 글`}
                aria-label={`${activeSurface.displayName}에 넣을 글`}
              />
              <Button
                type="submit"
                size="sm"
                data-testid="live-surface-text-send"
                disabled={
                  !isUserControlling ||
                  composing ||
                  !textValue.trim() ||
                  pendingTextInputId !== null
                }
              >
                넣기
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="icon"
                aria-label="글자 입력 닫기"
                onClick={() => {
                  setTextBarOpen(false);
                  setTextNotice(null);
                }}
              >
                <X className="size-4" />
              </Button>
            </form>
            {textNotice && (
              <p
                data-testid="live-surface-text-status"
                role="status"
                className="mt-1 text-2xs text-[var(--fg2)]"
              >
                {textNotice}
              </p>
            )}
          </div>
        )}

        <div className="flex shrink-0 flex-col gap-1 border-t border-[var(--line)] bg-[var(--card)] px-3 py-2 text-xs max-md:pb-[max(0.5rem,env(safe-area-inset-bottom))]">
          {displayedErrorMessage && (
            <p
              data-testid="live-surface-error-notice"
              role="alert"
              className="truncate text-2xs text-[var(--bad)]"
            >
              {displayedErrorMessage}
            </p>
          )}
          {disconnected ? (
            <div
              role="status"
              data-testid="live-surface-disconnected-notice"
              className="flex w-full items-center justify-between gap-2 text-[var(--fg2)]"
            >
              <span className="inline-flex items-center gap-1.5">
                <CloudOff className="size-4 text-[var(--fg3)]" />
                {effectiveState === "reconnecting" ? "다시 연결하는 중" : "연결이 끊겼어요"}
              </span>
              <Button
                type="button"
                size="sm"
                variant="outline"
                data-testid="live-surface-reconnect"
                onClick={handleReconnect}
              >
                다시 연결
              </Button>
            </div>
          ) : deviceLocked ? (
            <div
              role="status"
              data-testid="live-surface-device-locked-notice"
              className="flex items-center gap-1.5 text-[var(--fg2)]"
            >
              <ShieldAlert className="size-4 text-[var(--fg3)]" />
              <span>기기가 잠겨 있어요 · 잠금을 푼 뒤 다룰 수 있어요</span>
            </div>
          ) : !effectiveCanControl ? (
            <div
              role="status"
              data-testid="live-surface-readonly-notice"
              className="flex items-center gap-1.5 text-[var(--fg2)]"
            >
              <ShieldAlert className="size-4 text-[var(--fg3)]" />
              <span>보기만 할 수 있어요 · 조작은 허용한 컴퓨터에서 해요</span>
            </div>
          ) : (
            <div className="flex w-full items-center justify-between gap-2 text-[var(--fg2)]">
              <span data-testid="live-surface-control-owner" className="min-w-0 truncate">
                {isUserControlling
                  ? "내가 다루는 중"
                  : isOtherDeviceControlling
                    ? "다른 기기에서 다루는 중"
                    : `${snapshot.controlOwnerLabel ?? activeSurface.controlOwnerLabel ?? "에이전트"}가 다루는 중`}
              </span>
              <div className="flex shrink-0 items-center gap-2">
                {lastFrameTimeText && (
                  <span
                    data-testid="live-surface-last-frame-at"
                    className="font-mono text-2xs text-[var(--fg3)]"
                  >
                    {lastFrameTimeText}
                  </span>
                )}
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  data-testid="live-surface-control-toggle"
                  onClick={() => (isUserControlling ? onReleaseControl() : onClaimControl())}
                >
                  {isUserControlling ? "돌려주기" : "넘겨받기"}
                </Button>
              </div>
            </div>
          )}
        </div>
        </div>
        {menuMode !== "none" && (
          <>
            <div
              aria-hidden="true"
              className="absolute inset-0 z-40"
              onPointerDown={(event) => {
                event.preventDefault();
                event.stopPropagation();
                dragStartRef.current = null;
                setMenuMode("none");
              }}
            />
            <fieldset
              ref={menuRef}
              data-testid="live-surface-options-menu"
              data-mode={menuMode}
              aria-label={menuMode === "more" ? "기기 옵션" : "기기 목록"}
              className={cn(
                "nara-mirror-menu absolute top-[52px] z-50 max-h-[calc(100dvh-env(safe-area-inset-top)-env(safe-area-inset-bottom)-68px)] w-[min(248px,calc(100vw-24px))] overflow-y-auto rounded-[var(--r-lg)] bg-[var(--card)] p-1.5 shadow-[var(--lift-2)] max-md:right-3 max-md:top-[calc(env(safe-area-inset-top)+56px)]",
                menuMode === "switch" && menuOpenedFrom === "switch"
                  ? "left-2 max-md:left-auto"
                  : "right-2",
              )}
            >
              {menuMode === "more" ? (
                <>
                  {surfaces.length > 1 && (
                    <button
                      type="button"
                      data-testid="live-surface-switch-trigger"
                      onClick={() => {
                        setMenuOpenedFrom("more");
                        setMenuMode("switch");
                      }}
                      className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)]"
                    >
                      <Smartphone className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                      <span className="min-w-0 flex-1 truncate">기기 전환</span>
                      <ChevronRight className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                    </button>
                  )}
                  <button
                    type="button"
                    data-testid="live-surface-reload"
                    onClick={() => {
                      setMenuMode("none");
                      handleReconnect();
                    }}
                    className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)]"
                  >
                    <RefreshCw className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                    <span className="min-w-0 flex-1 truncate">화면 새로고침</span>
                  </button>
                  {!readOnly && backSupported && canOperateKeys && (
                    <button
                      type="button"
                      data-testid="live-surface-menu-back"
                      onClick={() => {
                        setMenuMode("none");
                        onKey("back");
                      }}
                      className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)]"
                    >
                      <ArrowLeft className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                      <span className="min-w-0 flex-1 truncate">뒤로가기</span>
                    </button>
                  )}
                  <button
                    type="button"
                    data-testid="live-surface-recents"
                    disabled={!onRecents || !canOperateKeys}
                    aria-disabled={!onRecents || !canOperateKeys}
                    title={
                      !onRecents
                        ? "이 기기에서는 앱 전환을 아직 지원하지 않아요"
                        : isUserControlling
                          ? "앱 전환"
                          : "넘겨받은 뒤 조작할 수 있어요"
                    }
                    onClick={() => {
                      if (!onRecents || !canOperateKeys) return;
                      setMenuMode("none");
                      onRecents();
                    }}
                    className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)] disabled:cursor-default disabled:text-[var(--fg4)]"
                  >
                    <LayoutGrid className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                    <span className="min-w-0 flex-1 truncate">앱 전환</span>
                  </button>
                  <button
                    type="button"
                    data-testid="live-surface-rotate"
                    aria-pressed={isRotated}
                    onClick={() => {
                      setRotatedSurfaceId((prev) =>
                        prev === activeSurface.surfaceId ? null : activeSurface.surfaceId,
                      );
                      setMenuMode("none");
                    }}
                    className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)]"
                  >
                    <RotateCw className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                    <span className="min-w-0 flex-1 truncate">화면 회전</span>
                  </button>
                  <button
                    type="button"
                    data-testid="live-surface-capture"
                    disabled={!canCapture}
                    onClick={() => {
                      if (canCapture && snapshot.frameUrl && onCapture) {
                        onCapture(snapshot.frameUrl);
                      }
                      setMenuMode("none");
                    }}
                    className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)] disabled:cursor-default disabled:text-[var(--fg4)]"
                  >
                    <Camera className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                    <span className="min-w-0 flex-1 truncate">화면 캡처</span>
                  </button>
                  {canClaimOrOperate && textSupported && (
                    <button
                      type="button"
                      data-testid="live-surface-text-toggle"
                      onClick={() => {
                        setTextBarOpen(true);
                        setTextNotice(null);
                        setMenuMode("none");
                        if (!isUserControlling) onClaimControl();
                      }}
                      className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)]"
                    >
                      <Keyboard className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                      <span className="min-w-0 flex-1 truncate">글자 입력</span>
                    </button>
                  )}
                  <button
                    type="button"
                    data-testid="live-surface-power-off"
                    disabled={!canPowerOff}
                    onClick={() => {
                      if (!canPowerOff || !onPowerOff) return;
                      const requestingSurfaceId = activeSurface.surfaceId;
                      setPoweringOff(true);
                      setPowerOffError(null);
                      setMenuMode("none");
                      const runPowerOff = async () => {
                        try {
                          await onPowerOff();
                        } catch (error) {
                          if (currentSurfaceIdRef.current !== requestingSurfaceId) return;
                          setPoweringOff(false);
                          setPowerOffError(
                            error instanceof Error && error.message
                              ? error.message
                              : "기기를 종료하지 못했어요",
                          );
                        }
                      };
                      void runPowerOff();
                    }}
                    className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)] disabled:cursor-default disabled:text-[var(--fg4)]"
                  >
                    <Power className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                    <span className="min-w-0 flex-1 truncate">기기 종료</span>
                  </button>
                </>
              ) : (
                <>
                  {menuOpenedFrom === "more" ? (
                    <button
                      type="button"
                      data-testid="live-surface-switch-back"
                      onClick={() => setMenuMode("more")}
                      className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] font-semibold text-[var(--fg)] hover:bg-[var(--hov)]"
                    >
                      <ArrowLeft className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                      <span className="min-w-0 flex-1 truncate">기기 목록</span>
                    </button>
                  ) : (
                    <div className="flex min-h-10 items-center px-3 text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
                      기기 목록
                    </div>
                  )}
                  {surfaces.map((item) => {
                    const selected = item.surfaceId === activeSurface.surfaceId;
                    return (
                      <button
                        key={item.surfaceId}
                        type="button"
                        data-testid={`live-surface-switch-item-${item.surfaceId}`}
                        aria-current={selected}
                        onClick={() => {
                          resetTransientInputState();
                          onSelectSurface(item.surfaceId);
                        }}
                        className={cn(
                          "nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)]",
                          selected && "bg-[var(--sel)]",
                        )}
                      >
                        {surfaceKindIcon(item.kind)}
                        <span className="min-w-0 flex-1 truncate">{item.displayName}</span>
                        {selected && <Check className="size-4 shrink-0 text-[var(--fg)]" aria-hidden="true" />}
                      </button>
                    );
                  })}
                </>
              )}
            </fieldset>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}

function LiveSurfaceActiveDialog({
  surfaces,
  activeSurface,
  connection,
  viewOnly,
  onClose,
  onSelectSurface,
  onReconnect,
  onPowerOff,
}: {
  readonly surfaces: readonly LiveSurfaceSummary[];
  readonly activeSurface: LiveSurfaceSummary;
  readonly connection: LiveSurfaceConnection;
  readonly viewOnly: boolean;
  readonly onClose: () => void;
  readonly onSelectSurface: (surfaceId: string) => void;
  readonly onReconnect: () => void;
  readonly onPowerOff?: () => Promise<void> | void;
}) {
  const snapshot = useSyncExternalStore(
    connection.subscribe,
    connection.getSnapshot,
    connection.getSnapshot,
  );

  const captureFrame = (frameUrl: string) => {
    const ext = snapshot.frameHeader?.codec === "png" ? "png" : "jpg";
    const safeName =
      activeSurface.displayName.replace(/[^a-zA-Z0-9_-]+/g, "-").slice(0, 40) || "surface";
    const link = document.createElement("a");
    link.href = frameUrl;
    link.download = `${safeName}-${Date.now()}.${ext}`;
    document.body.appendChild(link);
    link.click();
    link.remove();
  };

  return (
    <LiveSurfaceMirrorDialog
      open
      surfaces={surfaces}
      activeSurface={activeSurface}
      snapshot={snapshot}
      readOnly={viewOnly}
      onClose={onClose}
      onSelectSurface={onSelectSurface}
      onClaimControl={() => {
        connection.claimControl();
      }}
      onReleaseControl={() => {
        connection.releaseControl();
      }}
      onTap={(point) => {
        connection.sendTap(point);
      }}
      onSwipe={(start, end) => {
        connection.sendSwipe(start, end);
      }}
      onScroll={(point, dx, dy) => {
        connection.sendScroll(point, dx, dy);
      }}
      onKey={(key) => {
        connection.sendKey(key);
      }}
      onSendText={(text, composing) => connection.sendText(text, composing)}
      onReconnect={onReconnect}
      onPowerOff={onPowerOff}
      onCapture={captureFrame}
      onFrameRendered={(generation, frameSeq) => {
        connection.ackFrame(generation, frameSeq);
      }}
    />
  );
}

export function LiveSurfaceSessionBody({
  surfaces,
  viewOnly,
  onRefreshSurfaces,
  onTerminalSurface,
  onPowerOffSurface,
  createConnection,
}: {
  readonly surfaces: readonly LiveSurfaceSummary[];
  readonly viewOnly: boolean;
  readonly onRefreshSurfaces: () => void;
  readonly onTerminalSurface: (surfaceId: string) => void;
  readonly onPowerOffSurface?: (surfaceId: string) => Promise<void> | void;
  readonly createConnection?: () => LiveSurfaceConnection;
}) {
  const [activeSession, setActiveSession] = useState<{
    readonly surfaceId: string;
    readonly connection: LiveSurfaceConnection;
  } | null>(null);
  const activeSessionRef = useRef(activeSession);
  activeSessionRef.current = activeSession;
  const pendingPowerOffRef = useRef<{
    readonly surfaceId: string;
    readonly connection: LiveSurfaceConnection;
  } | null>(null);
  const surfacesRef = useRef(surfaces);
  surfacesRef.current = surfaces;

  const selectedSurface = activeSession
    ? (surfaces.find((s) => s.surfaceId === activeSession.surfaceId) ?? null)
    : null;
  const powerOffInFlightForActive =
    activeSession !== null &&
    pendingPowerOffRef.current !== null &&
    pendingPowerOffRef.current.surfaceId === activeSession.surfaceId &&
    pendingPowerOffRef.current.connection === activeSession.connection;
  if (activeSession !== null && selectedSurface === null && !powerOffInFlightForActive) {
    setActiveSession(null);
  }

  const chipSurface = selectedSurface ?? surfaces[0] ?? null;
  if (!chipSurface) return null;

  const openSurface = (surfaceId: string) => {
    pendingPowerOffRef.current = null;
    const prev = activeSessionRef.current;
    if (prev) {
      prev.connection.close();
    }
    const nextConnection = createConnection ? createConnection() : new LiveSurfaceConnection();
    nextConnection.setCallbacks({
      onTerminalSurface: (removedId) => {
        onTerminalSurface(removedId);
      },
      onVisibilityVisible: () => {
        onRefreshSurfaces();
      },
    });
    const nextSession = { surfaceId, connection: nextConnection };
    activeSessionRef.current = nextSession;
    setActiveSession(nextSession);
    onRefreshSurfaces();
    void nextConnection.open(surfaceId, "expanded");
  };

  return (
    <>
      <LiveSurfaceChip
        surfaces={surfaces}
        activeSurface={chipSurface}
        onOpen={() => openSurface(chipSurface.surfaceId)}
      />
      {activeSession && selectedSurface ? (
        <LiveSurfaceActiveDialog
          key={activeSession.surfaceId}
          surfaces={surfaces}
          activeSurface={selectedSurface}
          connection={activeSession.connection}
          viewOnly={viewOnly}
          onClose={() => {
            pendingPowerOffRef.current = null;
            activeSession.connection.close();
            activeSessionRef.current = null;
            setActiveSession(null);
            onRefreshSurfaces();
          }}
          onSelectSurface={(surfaceId) => openSurface(surfaceId)}
          onReconnect={() => {
            onRefreshSurfaces();
            void activeSession.connection.open(selectedSurface.surfaceId, "expanded");
          }}
          onPowerOff={
            onPowerOffSurface
              ? async () => {
                  const targetId = selectedSurface.surfaceId;
                  const targetConnection = activeSession.connection;
                  pendingPowerOffRef.current = {
                    surfaceId: targetId,
                    connection: targetConnection,
                  };
                  try {
                    await onPowerOffSurface(targetId);
                    targetConnection.close();
                    const pending = pendingPowerOffRef.current;
                    const shouldAdvance =
                      activeSessionRef.current?.connection === targetConnection &&
                      pending !== null &&
                      pending.connection === targetConnection &&
                      pending.surfaceId === targetId;
                    if (pendingPowerOffRef.current?.connection === targetConnection) {
                      pendingPowerOffRef.current = null;
                    }
                    if (!shouldAdvance) {
                      return;
                    }
                    const nextRemaining =
                      surfacesRef.current.find((s) => s.surfaceId !== targetId) ?? null;
                    if (nextRemaining) {
                      openSurface(nextRemaining.surfaceId);
                    } else {
                      activeSessionRef.current = null;
                      setActiveSession(null);
                    }
                  } catch (error) {
                    if (pendingPowerOffRef.current?.connection === targetConnection) {
                      pendingPowerOffRef.current = null;
                    }
                    const message =
                      error instanceof Error && error.message
                        ? error.message
                        : "미러링을 종료하지 못했어요";
                    toast.error("미러링을 종료하지 못했어요", { description: message });
                    throw error;
                  }
                }
              : undefined
          }
        />
      ) : null}
    </>
  );
}

export function useLiveSurfaceSession(
  sessionId: string,
  options?: { readonly enabled?: boolean },
) {
  const active = options?.enabled !== false;
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const capabilitiesRef = useRef(capabilities);
  capabilitiesRef.current = capabilities;
  const enabled = isLiveSurfaceCapabilityAvailable(capabilities, "live.surface");
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const queryClient = useQueryClient();
  const [activeSession, setActiveSession] = useState<{
    readonly sessionId: string;
    readonly surfaceId: string;
    readonly connection: LiveSurfaceConnection;
  } | null>(null);
  const activeSessionRef = useRef(activeSession);
  activeSessionRef.current = activeSession;
  const pendingPowerOffRef = useRef<{
    readonly sessionId: string;
    readonly surfaceId: string;
    readonly connection: LiveSurfaceConnection;
  } | null>(null);
  const sessionIdRef = useRef(sessionId);
  sessionIdRef.current = sessionId;

  const shouldQuery = active || activeSession?.sessionId === sessionId;
  const listQuery = useQuery({
    queryKey: liveSurfacesQueryKey(sessionId),
    queryFn: () => listLiveSurfaces(sessionId),
    enabled: shouldQuery && enabled && sessionId.length > 0,
    retry: false,
    refetchInterval: (query) => {
      if (typeof document !== "undefined" && document.visibilityState === "hidden") {
        return false;
      }
      return (query.state.data?.surfaces.length ?? 0) === 0 ? 5000 : 15_000;
    },
  });

  const remoteControlEnabled = isLiveSurfaceCapabilityAvailable(
    capabilities,
    "live.remote_control",
  );
  const surfaces = enabled
    ? (listQuery.data?.surfaces ?? []).filter((surface) => {
        const platformKey = platformCapabilityForKind(surface.kind);
        return platformKey !== null && isLiveSurfaceCapabilityAvailable(capabilities, platformKey);
      })
    : [];
  const effectiveViewOnly = viewOnly || !remoteControlEnabled;

  const sessionMatch = activeSession?.sessionId === sessionId ? activeSession : null;
  const selectedSurface = sessionMatch
    ? (surfaces.find((s) => s.surfaceId === sessionMatch.surfaceId) ?? null)
    : null;
  const powerOffInFlightForActive =
    sessionMatch !== null &&
    pendingPowerOffRef.current !== null &&
    pendingPowerOffRef.current.sessionId === sessionId &&
    pendingPowerOffRef.current.surfaceId === sessionMatch.surfaceId &&
    pendingPowerOffRef.current.connection === sessionMatch.connection;
  if (
    activeSession !== null &&
    (activeSession.sessionId !== sessionId ||
      (selectedSurface === null && !powerOffInFlightForActive))
  ) {
    setActiveSession(null);
  }

  const chipSurface = selectedSurface ?? surfaces[0] ?? null;

  const listRefetchRef = useRef(listQuery.refetch);
  listRefetchRef.current = listQuery.refetch;
  const chipSurfaceIdRef = useRef<string | null>(null);
  chipSurfaceIdRef.current = chipSurface?.surfaceId ?? null;

  const onTerminalSurface = useCallback(
    (surfaceId: string) => {
      const currentSessionId = sessionIdRef.current;
      queryClient.setQueryData<LiveSurfaceListResponse>(
        liveSurfacesQueryKey(currentSessionId),
        (prev) =>
          prev
            ? {
                ...prev,
                surfaces: prev.surfaces.filter((s) => s.surfaceId !== surfaceId),
              }
            : prev,
      );
      void listRefetchRef.current();
    },
    [queryClient],
  );

  const openSurface = useCallback(
    (surfaceId: string) => {
      pendingPowerOffRef.current = null;
      const prev = activeSessionRef.current;
      if (prev) {
        prev.connection.close();
      }
      const nextConnection = new LiveSurfaceConnection();
      nextConnection.setCallbacks({
        onTerminalSurface,
        onVisibilityVisible: () => {
          void listRefetchRef.current();
        },
      });
      const nextSession = { sessionId: sessionIdRef.current, surfaceId, connection: nextConnection };
      activeSessionRef.current = nextSession;
      setActiveSession(nextSession);
      void listRefetchRef.current();
      void nextConnection.open(surfaceId, "expanded");
    },
    [onTerminalSurface],
  );

  const openDefault = useCallback(() => {
    const id = chipSurfaceIdRef.current;
    if (id) openSurface(id);
  }, [openSurface]);

  const dialog =
    sessionMatch && selectedSurface ? (
      <LiveSurfaceActiveDialog
        key={sessionMatch.surfaceId}
        surfaces={surfaces}
        activeSurface={selectedSurface}
        connection={sessionMatch.connection}
        viewOnly={effectiveViewOnly}
        onClose={() => {
          pendingPowerOffRef.current = null;
          sessionMatch.connection.close();
          activeSessionRef.current = null;
          setActiveSession(null);
          void listQuery.refetch();
        }}
        onSelectSurface={(surfaceId) => openSurface(surfaceId)}
        onReconnect={() => {
          void listQuery.refetch();
          void sessionMatch.connection.open(selectedSurface.surfaceId, "expanded");
        }}
        onPowerOff={
          effectiveViewOnly
            ? undefined
            : async () => {
                const targetId = selectedSurface.surfaceId;
                const targetConnection = sessionMatch.connection;
                pendingPowerOffRef.current = {
                  sessionId,
                  surfaceId: targetId,
                  connection: targetConnection,
                };
                try {
                  await deleteLiveSurface(targetId);
                  targetConnection.close();
                  const isStillActive = () => {
                    const pending = pendingPowerOffRef.current;
                    return (
                      sessionIdRef.current === sessionId &&
                      activeSessionRef.current?.sessionId === sessionId &&
                      activeSessionRef.current.connection === targetConnection &&
                      pending !== null &&
                      pending.sessionId === sessionId &&
                      pending.connection === targetConnection &&
                      pending.surfaceId === targetId
                    );
                  };
                  if (sessionIdRef.current === sessionId) {
                    queryClient.setQueryData<LiveSurfaceListResponse>(
                      liveSurfacesQueryKey(sessionId),
                      (prev) =>
                        prev
                          ? {
                              ...prev,
                              surfaces: prev.surfaces.filter((s) => s.surfaceId !== targetId),
                            }
                          : prev,
                    );
                  }
                  if (!isStillActive()) {
                    if (sessionIdRef.current === sessionId) {
                      void listQuery.refetch();
                    }
                    return;
                  }
                  const refetchResult = await listQuery.refetch();
                  const shouldAdvance = isStillActive();
                  if (pendingPowerOffRef.current?.connection === targetConnection) {
                    pendingPowerOffRef.current = null;
                  }
                  if (!shouldAdvance) {
                    return;
                  }
                  if (
                    refetchResult.isError ||
                    !refetchResult.data ||
                    !isLiveSurfaceCapabilityAvailable(capabilitiesRef.current, "live.surface")
                  ) {
                    activeSessionRef.current = null;
                    setActiveSession(null);
                    return;
                  }
                  const freshList = refetchResult.data.surfaces.filter((surface) => {
                    const platformKey = platformCapabilityForKind(surface.kind);
                    return (
                      platformKey !== null &&
                      isLiveSurfaceCapabilityAvailable(capabilitiesRef.current, platformKey)
                    );
                  });
                  const nextRemaining = freshList.find((s) => s.surfaceId !== targetId) ?? null;
                  if (nextRemaining) {
                    openSurface(nextRemaining.surfaceId);
                  } else {
                    activeSessionRef.current = null;
                    setActiveSession(null);
                  }
                } catch (error) {
                  if (pendingPowerOffRef.current?.connection === targetConnection) {
                    pendingPowerOffRef.current = null;
                  }
                  void listQuery.refetch();
                  const message =
                    error instanceof Error && error.message
                      ? error.message
                      : "미러링을 종료하지 못했어요";
                  toast.error("미러링을 종료하지 못했어요", { description: message });
                  throw error;
                }
              }
        }
      />
    ) : null;

  return {
    enabled,
    surfaces,
    chipSurface,
    viewOnly: effectiveViewOnly,
    openDefault,
    openSurface,
    onRefreshSurfaces: () => {
      void listQuery.refetch();
    },
    onTerminalSurface,
    dialog,
  };
}

export function LiveSurfaceSessionEntry({ sessionId }: { readonly sessionId: string }) {
  const { enabled, surfaces, chipSurface, openDefault, dialog } = useLiveSurfaceSession(sessionId);
  if (!enabled || surfaces.length === 0 || !chipSurface) return null;

  return (
    <>
      <LiveSurfaceChip surfaces={surfaces} activeSurface={chipSurface} onOpen={openDefault} />
      {dialog}
    </>
  );
}
