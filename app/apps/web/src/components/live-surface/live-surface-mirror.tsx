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
  Layers,
  Maximize2,
  Minimize2,
  MoreHorizontal,
  Power,
  RefreshCw,
  RotateCw,
  ShieldAlert,
  Smartphone,
  X,
} from "lucide-react";
import {
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  useCallback,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { toast } from "sonner";
import { isImeComposingEvent } from "@/components/af/af-task-navigation";
import { ResizeHandle } from "@/components/shell/resize-handle";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { deleteLiveSurface, listLiveSurfaces, liveSurfacesQueryKey } from "@/lib/live-surface-api";
import {
  isAuthRevokedLiveSurfaceCode,
  LiveSurfaceConnection,
  type LiveSurfaceSnapshot,
} from "@/lib/live-surface-ws";
import { useOptionalSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useConnectionStore } from "@/stores/connection";
import { LIVE_MIRROR_PANEL, useLiveSurfaceStore } from "@/stores/live-surface";

const CONNECTION_ERROR_CODES = new Set([
  "socket_error",
  "socket_open_failed",
  "reconnect_exhausted",
]);

function surfaceKindIcon(kind: LiveSurfaceSummary["kind"]) {
  if (kind === "chrome") return <Globe className="size-4 shrink-0" aria-hidden="true" />;
  return <Smartphone className="size-4 shrink-0" aria-hidden="true" />;
}

function platformCapabilityForKind(kind: LiveSurfaceSummary["kind"]) {
  if (kind === "android") return "live.android" as const;
  if (kind === "ios") return "live.ios" as const;
  if (kind === "chrome") return "live.chrome" as const;
  return null;
}

function resolveLiveSurfaceControlState(
  activeSurface: LiveSurfaceSummary,
  snapshot: LiveSurfaceSnapshot,
  readOnly: boolean,
) {
  const effectiveKind = snapshot.kind !== "unknown" ? snapshot.kind : activeSurface.kind;
  const effectiveState = snapshot.surfaceId ? snapshot.state : activeSurface.state;
  const effectiveActions = snapshot.surfaceId ? snapshot.actions : activeSurface.actions;
  const effectiveReasonCode = snapshot.surfaceId ? snapshot.reasonCode : activeSurface.reasonCode;
  const authRevoked = isAuthRevokedLiveSurfaceCode(effectiveReasonCode);
  const effectiveCanControl =
    !readOnly &&
    !authRevoked &&
    (snapshot.surfaceId ? snapshot.canControl : activeSurface.canControl);
  const effectiveOwner = snapshot.surfaceId ? snapshot.controlOwner : activeSurface.controlOwner;
  const sensitiveRedacted =
    effectiveReasonCode === "sensitive_screen" ||
    effectiveReasonCode === "sensitive_screen_redacted";
  const deviceLocked = effectiveReasonCode === "device_locked";
  const disconnected =
    effectiveState === "reconnecting" || effectiveState === "ended" || effectiveState === "error";
  const isUserControlling =
    effectiveCanControl && effectiveOwner === "user" && snapshot.holdsLocalControlLease;
  const hardInputReset =
    disconnected || sensitiveRedacted || deviceLocked || authRevoked || !effectiveCanControl;
  const inputBlocked = hardInputReset || !isUserControlling;
  return {
    effectiveKind,
    effectiveState,
    effectiveActions,
    effectiveCanControl,
    effectiveOwner,
    sensitiveRedacted,
    deviceLocked,
    authRevoked,
    disconnected,
    isUserControlling,
    hardInputReset,
    inputBlocked,
  };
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
        aria-label={label}
        onClick={onOpen}
        className="inline-flex max-w-full items-center gap-2 rounded-full border border-[var(--line)] bg-[var(--card)] px-3 py-1.5 text-xs font-medium text-[var(--fg)] shadow-[var(--lift-1)] hover:bg-[var(--s2)] max-md:min-h-11"
      >
        {current ? surfaceKindIcon(current.kind) : null}
        <span className="truncate max-md:hidden">{label}</span>
        <span className="hidden tabular-nums max-md:inline">{surfaces.length}</span>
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

function surfaceKindLabel(kind: LiveSurfaceSummary["kind"]): string {
  if (kind === "android") return "Android";
  if (kind === "ios") return "iOS";
  if (kind === "chrome") return "Chrome";
  return "기기";
}

function getFocusableElements(root: HTMLElement): HTMLElement[] {
  const selector = [
    "button:not([disabled])",
    "a[href]",
    "input:not([disabled])",
    "select:not([disabled])",
    "textarea:not([disabled])",
    '[tabindex]:not([tabindex="-1"])',
  ].join(",");
  return Array.from(root.querySelectorAll<HTMLElement>(selector)).filter(
    (el) => el.getAttribute("aria-hidden") !== "true",
  );
}

export function LiveSurfaceMirrorPanel({
  mode = "docked",
  expanded = false,
  canExpand = false,
  onToggleExpand,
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
  onRecents,
  onSendText,
  onReconnect,
  onPowerOff,
  onCapture,
  onFrameRendered,
  initialRotatedSurfaceId,
  onRotatedSurfaceIdChange,
  initialTextBarOpen,
  onTextBarOpenChange,
  initialTextValue,
  onTextValueChange,
  onTextCompositionChange,
}: {
  readonly mode?: "docked" | "fullscreen";
  readonly expanded?: boolean;
  readonly canExpand?: boolean;
  readonly onToggleExpand?: () => void;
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
  readonly onRecents?: () => void;
  readonly onSendText: (text: string, isComposing: boolean) => string | null;
  readonly onReconnect: () => void;
  readonly onPowerOff?: () => Promise<void> | void;
  readonly onCapture?: (frameUrl: string) => void;
  readonly onFrameRendered?: (generation: number, frameSeq: number) => void;
  readonly initialRotatedSurfaceId?: string | null;
  readonly onRotatedSurfaceIdChange?: (next: string | null) => void;
  readonly initialTextBarOpen?: boolean;
  readonly onTextBarOpenChange?: (next: boolean) => void;
  readonly initialTextValue?: string;
  readonly onTextValueChange?: (next: string) => void;
  readonly onTextCompositionChange?: (composing: boolean) => void;
}) {
  const [menuMode, setMenuMode] = useState<"none" | "switch" | "more">("none");
  const [menuOpenedFrom, setMenuOpenedFrom] = useState<"more" | "switch">("more");
  const [previousSurfaceId, setPreviousSurfaceId] = useState<string | null>(null);
  const [rotatedSurfaceIdState, setRotatedSurfaceIdState] = useState<string | null>(
    initialRotatedSurfaceId ?? null,
  );
  const [powerOffConfirmOpen, setPowerOffConfirmOpen] = useState(false);
  const [poweringOff, setPoweringOff] = useState(false);
  const [powerOffError, setPowerOffError] = useState<string | null>(null);
  const [textBarOpenState, setTextBarOpenState] = useState(initialTextBarOpen ?? false);
  const [textValueState, setTextValueState] = useState(initialTextValue ?? "");
  const [textNotice, setTextNotice] = useState<string | null>(null);
  const [pendingText, setPendingText] = useState<{
    readonly inputId: string;
    readonly submittedText: string;
  } | null>(null);
  const [composing, setComposing] = useState(false);
  const rotatedSurfaceId =
    initialRotatedSurfaceId !== undefined ? initialRotatedSurfaceId : rotatedSurfaceIdState;
  const setRotatedSurfaceId = (next: string | null | ((prev: string | null) => string | null)) => {
    const resolved = typeof next === "function" ? next(rotatedSurfaceId) : next;
    setRotatedSurfaceIdState(resolved);
    onRotatedSurfaceIdChange?.(resolved);
  };
  const textBarOpen = initialTextBarOpen !== undefined ? initialTextBarOpen : textBarOpenState;
  const setTextBarOpen = (next: boolean) => {
    setTextBarOpenState(next);
    onTextBarOpenChange?.(next);
  };
  const textValue = initialTextValue !== undefined ? initialTextValue : textValueState;
  const setTextValue = (next: string) => {
    setTextValueState(next);
    onTextValueChange?.(next);
  };
  const dragStartRef = useRef<{ x: number; y: number } | null>(null);
  const imgRef = useRef<HTMLImageElement | null>(null);
  const menuRef = useRef<HTMLFieldSetElement | null>(null);
  const moreBtnRef = useRef<HTMLButtonElement | null>(null);
  const expandBtnRef = useRef<HTMLButtonElement | null>(null);
  const switchBtnRef = useRef<HTMLButtonElement | null>(null);
  const currentSurfaceIdRef = useRef(activeSurface.surfaceId);
  currentSurfaceIdRef.current = activeSurface.surfaceId;

  const {
    effectiveKind,
    effectiveState,
    effectiveActions,
    effectiveCanControl,
    effectiveOwner,
    sensitiveRedacted,
    deviceLocked,
    authRevoked,
    disconnected,
    isUserControlling,
    hardInputReset,
    inputBlocked,
  } = resolveLiveSurfaceControlState(activeSurface, snapshot, readOnly);

  const [prevSurfaceId, setPrevSurfaceId] = useState(activeSurface.surfaceId);
  const [prevDisconnected, setPrevDisconnected] = useState(disconnected);
  const [prevSensitiveRedacted, setPrevSensitiveRedacted] = useState(sensitiveRedacted);
  const [prevDeviceLocked, setPrevDeviceLocked] = useState(deviceLocked);
  const [prevHardInputReset, setPrevHardInputReset] = useState(hardInputReset);
  const [prevInputBlocked, setPrevInputBlocked] = useState(inputBlocked);
  if (
    prevSurfaceId !== activeSurface.surfaceId ||
    prevDisconnected !== disconnected ||
    prevSensitiveRedacted !== sensitiveRedacted ||
    prevDeviceLocked !== deviceLocked ||
    prevHardInputReset !== hardInputReset ||
    prevInputBlocked !== inputBlocked
  ) {
    const surfaceChanged = prevSurfaceId !== activeSurface.surfaceId;
    const hardBlocked =
      surfaceChanged ||
      prevDisconnected !== disconnected ||
      prevSensitiveRedacted !== sensitiveRedacted ||
      prevDeviceLocked !== deviceLocked ||
      (prevHardInputReset !== hardInputReset && hardInputReset);
    setPrevSurfaceId(activeSurface.surfaceId);
    setPrevDisconnected(disconnected);
    setPrevSensitiveRedacted(sensitiveRedacted);
    setPrevDeviceLocked(deviceLocked);
    setPrevHardInputReset(hardInputReset);
    setPrevInputBlocked(inputBlocked);
    dragStartRef.current = null;
    if (hardBlocked || inputBlocked) {
      setPendingText(null);
      setComposing(false);
      if (hardBlocked || pendingText !== null) {
        setTextNotice(null);
      }
    }
    if (hardBlocked) {
      setTextBarOpenState(false);
      setTextValueState("");
      setMenuMode("none");
      setPowerOffConfirmOpen(false);
      setPoweringOff(false);
      setPowerOffError(null);
    }
    if (surfaceChanged) {
      setPreviousSurfaceId(prevSurfaceId);
      setRotatedSurfaceIdState(null);
    }
  } else if (
    pendingText !== null &&
    snapshot.lastTextAck &&
    snapshot.lastTextAck.inputId === pendingText.inputId
  ) {
    const submittedText = pendingText.submittedText;
    setPendingText(null);
    if (snapshot.lastTextAck.accepted) {
      if (textValue === submittedText && !composing) {
        setTextValueState("");
      }
      setTextNotice("글자를 넣었어요");
    } else {
      setTextNotice(snapshot.lastTextAck.message ?? "입력이 거부되었어요");
    }
  }

  const homeSupported = effectiveActions.home && effectiveKind !== "chrome";
  const backSupported = effectiveActions.back && effectiveKind === "android";
  const textSupported = effectiveActions.unicodeText;
  const isMobileSurface = effectiveKind === "android" || effectiveKind === "ios";
  const rotateSupported = isMobileSurface;
  const recentsSupported = effectiveActions.swipe && isMobileSurface;
  const canClaimOrOperate =
    effectiveCanControl && !disconnected && !sensitiveRedacted && !deviceLocked;
  const isOtherDeviceControlling =
    effectiveCanControl && effectiveOwner === "user" && !snapshot.holdsLocalControlLease;
  const canOperateKeys = isUserControlling && !disconnected && !sensitiveRedacted && !deviceLocked;
  const canCapture = Boolean(
    snapshot.frameUrl &&
      onCapture &&
      !readOnly &&
      !sensitiveRedacted &&
      !deviceLocked &&
      !disconnected,
  );
  const canToggleExpand = canExpand && Boolean(onToggleExpand);
  const showBackButton = canClaimOrOperate && backSupported;
  const showHomeButton = canClaimOrOperate && homeSupported;
  const showTextButton = canClaimOrOperate && textSupported;
  const hasNavGroup = showBackButton || showHomeButton;
  const hasToolGroup = showTextButton || canCapture;
  const previousSurface =
    previousSurfaceId && previousSurfaceId !== activeSurface.surfaceId
      ? (surfaces.find((s) => s.surfaceId === previousSurfaceId) ?? null)
      : null;
  const lastFrameTimeText = formatLiveSurfaceTime(
    snapshot.lastFrameAt ?? activeSurface.lastFrameAt,
  );
  const statusText = disconnected
    ? effectiveState === "reconnecting"
      ? "다시 연결 중"
      : "연결 끊김"
    : deviceLocked
      ? "잠김"
      : sensitiveRedacted
        ? "민감한 화면"
        : !effectiveCanControl
          ? "보기 전용"
          : isUserControlling
            ? "내가 다루는 중"
            : isOtherDeviceControlling
              ? "다른 기기에서 다루는 중"
              : `${snapshot.controlOwnerLabel ?? activeSurface.controlOwnerLabel ?? "에이전트"}가 다루는 중`;
  const statusDotColor = disconnected
    ? "var(--failed)"
    : deviceLocked || sensitiveRedacted
      ? "var(--needs)"
      : !effectiveCanControl
        ? "var(--fg3)"
        : isUserControlling
          ? "var(--done)"
          : "var(--running)";
  const geometry =
    snapshot.geometry ??
    activeSurface.geometry ??
    (effectiveKind === "chrome"
      ? { width: 16, height: 9, rotationDeg: 0 }
      : { width: 1080, height: 2400, rotationDeg: 0 });
  const isRotated = rotatedSurfaceId === activeSurface.surfaceId;
  const displayWidth = isRotated ? geometry.height : geometry.width;
  const displayHeight = isRotated ? geometry.width : geometry.height;
  const isLandscapeCanvas = displayWidth > displayHeight;
  const hasSnapshotForSurface = snapshot.surfaceId === activeSurface.surfaceId;
  const powerOffRevokedOrEnded =
    authRevoked || (hasSnapshotForSurface && snapshot.state === "ended");
  const hasAuthoritativeControlState =
    hasSnapshotForSurface &&
    (snapshot.connected ||
      snapshot.state === "live" ||
      snapshot.state === "paused" ||
      snapshot.state === "ended" ||
      snapshot.state === "error" ||
      (snapshot.state !== "starting" && !snapshot.canControl));
  const powerOffCanControl = hasAuthoritativeControlState
    ? snapshot.canControl
    : activeSurface.canControl;
  const canPowerOff =
    Boolean(onPowerOff) &&
    !readOnly &&
    !powerOffRevokedOrEnded &&
    powerOffCanControl &&
    !poweringOff;

  const resetTransientInputState = () => {
    setMenuMode("none");
    setMenuOpenedFrom("more");
    setTextBarOpen(false);
    setTextValue("");
    setPendingText(null);
    setTextNotice(null);
    setComposing(false);
    onTextCompositionChange?.(false);
    setPowerOffConfirmOpen(false);
    setPoweringOff(false);
    setPowerOffError(null);
    dragStartRef.current = null;
  };

  const handleClose = () => {
    resetTransientInputState();
    onClose();
  };

  const handleReconnect = () => {
    setPendingText(null);
    setTextNotice(null);
    setComposing(false);
    onTextCompositionChange?.(false);
    setPowerOffConfirmOpen(false);
    setPowerOffError(null);
    dragStartRef.current = null;
    onReconnect();
  };

  const handleConfirmPowerOff = () => {
    if (!canPowerOff || !onPowerOff) return;
    const requestingSurfaceId = activeSurface.surfaceId;
    setPowerOffConfirmOpen(false);
    setPoweringOff(true);
    setPowerOffError(null);
    const runPowerOff = async () => {
      try {
        await onPowerOff();
      } catch (error) {
        if (currentSurfaceIdRef.current !== requestingSurfaceId) return;
        setPoweringOff(false);
        setPowerOffError(
          error instanceof Error && error.message ? error.message : "실행 화면을 종료하지 못했어요",
        );
      }
    };
    void runPowerOff();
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
    return mapClientPointToImage(
      targetEl,
      clientX,
      clientY,
      contentWidth,
      contentHeight,
      isRotated,
    );
  };

  const suppressDuplicateConnectionError =
    disconnected &&
    snapshot.lastErrorCode !== null &&
    CONNECTION_ERROR_CODES.has(snapshot.lastErrorCode);
  const displayedErrorMessage =
    powerOffError ?? (suppressDuplicateConnectionError ? null : snapshot.lastErrorMessage);

  const isFullscreen = mode === "fullscreen";
  const isDesktopExpanded = !isFullscreen && expanded;
  const showSwitcher = surfaces.length > 1;
  const panelClassName = cn(
    "relative flex min-h-0 flex-col overflow-hidden bg-[var(--bg)] text-[var(--fg)]",
    isFullscreen
      ? "fixed inset-0 z-50 h-dvh w-screen pt-[env(safe-area-inset-top)]"
      : isDesktopExpanded
        ? "h-full w-full min-w-0 border-t border-[var(--line)] bg-[var(--s1)]"
        : "h-full w-full min-w-0 border-l border-[var(--line)] bg-[var(--s1)]",
  );
  const processEscapeKey = (
    event: Pick<KeyboardEvent, "preventDefault" | "stopPropagation" | "isComposing" | "keyCode">,
  ) => {
    if (composing || isImeComposingEvent(event)) return;
    if (powerOffConfirmOpen) {
      event.preventDefault();
      event.stopPropagation();
      setPowerOffConfirmOpen(false);
      return;
    }
    if (menuMode === "switch" && menuOpenedFrom === "more") {
      event.preventDefault();
      event.stopPropagation();
      setMenuMode("more");
      return;
    }
    if (menuMode !== "none") {
      event.preventDefault();
      event.stopPropagation();
      setMenuMode("none");
      return;
    }
    if (textBarOpen) {
      event.preventDefault();
      event.stopPropagation();
      setTextBarOpen(false);
      setTextNotice(null);
      return;
    }
    if (canToggleExpand && expanded && onToggleExpand) {
      event.preventDefault();
      event.stopPropagation();
      onToggleExpand();
      requestAnimationFrame(() => {
        expandBtnRef.current?.focus({ preventScroll: true });
      });
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    handleClose();
  };
  const escapeHandlerRef = useRef(processEscapeKey);
  escapeHandlerRef.current = processEscapeKey;
  const handlePanelKeyDown = (event: ReactKeyboardEvent<HTMLElement>) => {
    if (event.key !== "Escape") return;
    if (composing || isImeComposingEvent(event)) return;
    processEscapeKey(event.nativeEvent);
  };
  const bindFullscreenDialog = useCallback((node: HTMLDivElement | null) => {
    if (!node || typeof window === "undefined") return;
    const previousFocus =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (!node.contains(previousFocus)) {
      node.querySelector<HTMLElement>('[data-testid="live-surface-close"]')?.focus();
    }
    const onWindowKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        escapeHandlerRef.current(event);
        return;
      }
      if (event.key !== "Tab") return;
      const focusable = getFocusableElements(node);
      if (focusable.length === 0) {
        event.preventDefault();
        return;
      }
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (!first || !last) {
        event.preventDefault();
        return;
      }
      const active = document.activeElement;
      if (event.shiftKey) {
        if (!active || !node.contains(active) || active === first) {
          event.preventDefault();
          last.focus();
        }
      } else if (!active || !node.contains(active) || active === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onWindowKeyDown);
    return () => {
      window.removeEventListener("keydown", onWindowKeyDown);
      if (previousFocus?.isConnected) {
        previousFocus.focus();
      }
    };
  }, []);
  const handlePanelPointerDownCapture = (event: ReactPointerEvent<HTMLElement>) => {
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
  };

  const panelBody = (
    <>
      <div
        data-testid="live-surface-shell"
        className="relative flex min-h-0 flex-1 flex-col overflow-hidden"
      >
        <header
          data-testid="live-surface-mirror-bar"
          className={cn(
            "nara-mirror-bar relative flex shrink-0 items-center gap-2 border-b border-[var(--line)] px-2.5",
            isFullscreen ? "min-h-12 bg-[var(--bg)]" : "min-h-12 bg-[var(--s1)]",
          )}
        >
          {showSwitcher ? (
            <button
              ref={switchBtnRef}
              type="button"
              data-testid="live-surface-switcher"
              aria-expanded={menuMode === "switch" && menuOpenedFrom === "switch"}
              aria-label={`기기 바꾸기, 지금 ${activeSurface.displayName}`}
              onClick={() => {
                setMenuOpenedFrom("switch");
                setMenuMode((m) =>
                  m === "switch" && menuOpenedFrom === "switch" ? "none" : "switch",
                );
              }}
              className="flex min-h-11 min-w-0 max-w-[55%] items-center gap-1.5 rounded-[var(--r-md)] px-2 py-1 text-left hover:bg-[var(--hov)] md:min-h-9"
            >
              {surfaceKindIcon(effectiveKind)}
              <span
                data-testid="live-surface-device-name"
                className="min-w-0 truncate text-sm font-semibold text-[var(--fg)]"
              >
                {activeSurface.displayName}
              </span>
              <ChevronDown className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            </button>
          ) : (
            <div className="flex min-w-0 max-w-[55%] items-center gap-1.5 px-2">
              {surfaceKindIcon(effectiveKind)}
              <span
                data-testid="live-surface-device-name"
                className="min-w-0 truncate text-sm font-semibold text-[var(--fg)]"
              >
                {activeSurface.displayName}
              </span>
            </div>
          )}
          <div className="flex min-w-0 flex-1 items-center justify-end gap-1.5 px-1">
            <span
              aria-hidden="true"
              className="size-2 shrink-0 rounded-full"
              style={{ backgroundColor: statusDotColor }}
            />
            <span
              data-testid="live-surface-control-owner"
              role="status"
              className="min-w-0 truncate text-xs text-[var(--fg2)]"
            >
              {statusText}
            </span>
          </div>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            data-testid="live-surface-close"
            aria-label="미러링 닫기"
            className="size-11 shrink-0 rounded-[var(--r-md)] text-[var(--fg2)] hover:text-[var(--fg)] md:size-9"
            onClick={handleClose}
          >
            <X className="size-4 max-md:size-5" />
          </Button>
        </header>

        <div
          className={cn(
            "flex min-h-0 flex-1 items-center justify-center overflow-hidden p-3",
            isFullscreen ? "bg-[var(--bg)]" : "bg-[var(--s2)]",
          )}
        >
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
              e.currentTarget.setPointerCapture?.(e.pointerId);
              const start = normalizeEventPoint(e.currentTarget, e.clientX, e.clientY);
              dragStartRef.current = start;
            }}
            onPointerUp={(e) => {
              if (e.currentTarget.hasPointerCapture?.(e.pointerId)) {
                e.currentTarget.releasePointerCapture(e.pointerId);
              }
              if (!isUserControlling || disconnected || sensitiveRedacted || deviceLocked) {
                dragStartRef.current = null;
                return;
              }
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
            onPointerCancel={(e) => {
              if (e.currentTarget.hasPointerCapture?.(e.pointerId)) {
                e.currentTarget.releasePointerCapture(e.pointerId);
              }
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
              "relative max-h-full max-w-full overflow-hidden rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--card)]",
              isRotated || isLandscapeCanvas ? "w-full" : "h-full min-h-48",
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
            ) : !disconnected && !deviceLocked && !authRevoked && snapshot.frameUrl ? (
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
            ) : disconnected ? (
              <div
                data-testid="live-surface-disconnected-notice"
                role="status"
                className="flex h-full w-full flex-col items-center justify-center gap-3 p-4 text-center text-xs text-[var(--fg2)]"
              >
                <CloudOff className="size-6 text-[var(--fg3)]" aria-hidden="true" />
                <p className="font-medium text-[var(--fg)]">
                  {effectiveState === "reconnecting" ? "다시 연결하는 중" : "연결이 끊겼어요"}
                </p>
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
                data-testid="live-surface-device-locked-notice"
                role="status"
                className="flex h-full w-full flex-col items-center justify-center gap-2 p-4 text-center text-xs text-[var(--fg2)]"
              >
                <ShieldAlert className="size-6 text-[var(--fg3)]" aria-hidden="true" />
                <p className="font-medium text-[var(--fg)]">기기가 잠겨 있어요</p>
                <p>잠금을 푼 뒤 다룰 수 있어요.</p>
              </div>
            ) : (
              <div
                data-testid="live-surface-empty-stage"
                className="flex h-full w-full items-center justify-center p-4 text-xs text-[var(--fg3)]"
              >
                첫 화면을 기다리는 중
              </div>
            )}
          </div>
        </div>

        {powerOffConfirmOpen && canPowerOff && (
          <div
            data-testid="live-surface-power-off-confirm"
            role="alertdialog"
            aria-label="실행 화면 종료 확인"
            className="shrink-0 border-t border-[var(--line)] bg-[var(--card)] px-3 py-2.5 text-xs"
          >
            <p className="font-medium text-[var(--fg)]">
              {activeSurface.displayName} 실행 화면 세션을 종료할까요?
            </p>
            <p className="mt-1 text-2xs text-[var(--fg3)]">
              현재 서버는 기기 전원 종료 대신 이 대화의 실행 화면 세션과 제어 연결만 해제합니다.
            </p>
            <div className="mt-2 flex items-center justify-end gap-2">
              <Button
                type="button"
                size="sm"
                variant="ghost"
                data-testid="live-surface-power-off-cancel"
                onClick={() => setPowerOffConfirmOpen(false)}
              >
                취소
              </Button>
              <Button
                type="button"
                size="sm"
                variant="destructive"
                data-testid="live-surface-power-off-confirm-btn"
                onClick={handleConfirmPowerOff}
              >
                세션 종료
              </Button>
            </div>
          </div>
        )}

        {textBarOpen && canClaimOrOperate && textSupported && (
          <div className="shrink-0 border-t border-[var(--line)] bg-[var(--card)] px-3 py-2">
            <form
              data-testid="live-surface-text-bar"
              className="flex items-center gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                if (!isUserControlling || composing || pendingText !== null || !textValue.trim()) {
                  return;
                }
                const sentId = onSendText(textValue, false);
                if (sentId) {
                  setPendingText({ inputId: sentId, submittedText: textValue });
                  setTextNotice("전송하는 중");
                }
              }}
            >
              <Input
                data-testid="live-surface-text-input"
                value={textValue}
                onCompositionStart={() => {
                  setComposing(true);
                  onTextCompositionChange?.(true);
                }}
                onCompositionEnd={() => {
                  setComposing(false);
                  onTextCompositionChange?.(false);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && (composing || isImeComposingEvent(e))) {
                    e.preventDefault();
                  }
                }}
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
                  !isUserControlling || composing || !textValue.trim() || pendingText !== null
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

        {displayedErrorMessage && (
          <p
            data-testid="live-surface-error-notice"
            role="alert"
            className="shrink-0 truncate border-t border-[var(--line)] bg-[var(--card)] px-3 py-1.5 text-2xs text-[var(--bad)]"
          >
            {displayedErrorMessage}
          </p>
        )}

        {!disconnected && !deviceLocked && !sensitiveRedacted && !effectiveCanControl && (
          <div
            role="status"
            data-testid="live-surface-readonly-notice"
            className="flex shrink-0 items-center justify-center gap-1.5 border-t border-[var(--line)] bg-[var(--card)] px-3 py-1.5 text-2xs text-[var(--fg2)]"
          >
            <ShieldAlert className="size-3.5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            <span>보기만 할 수 있어요 · 조작은 허용한 컴퓨터에서 해요</span>
          </div>
        )}

        <div
          className={cn(
            "flex min-w-0 shrink-0 justify-center px-2 py-2",
            isFullscreen
              ? "bg-[var(--bg)] pb-[max(0.5rem,env(safe-area-inset-bottom))]"
              : "bg-[var(--s2)]",
          )}
        >
          <fieldset
            data-testid="live-surface-toolbar"
            aria-label="실행 화면 조작"
            className="inline-flex max-w-full min-w-0 flex-nowrap items-center justify-center gap-0.5 overflow-x-auto rounded-[var(--r-pill)] bg-[var(--s1)] px-1.5 py-1 shadow-[inset_0_0_0_1px_var(--line),var(--lift-1)]"
          >
            {showBackButton && (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                data-testid="live-surface-key-back"
                aria-label="뒤로"
                title={isUserControlling ? "뒤로" : "넘겨받은 뒤 조작할 수 있어요"}
                disabled={!canOperateKeys}
                className="size-11 shrink-0 rounded-full text-[var(--fg2)] hover:text-[var(--fg)] md:size-9"
                onClick={() => {
                  setMenuMode("none");
                  onKey("back");
                }}
              >
                <ArrowLeft className="size-[18px]" />
              </Button>
            )}
            {showHomeButton && (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                data-testid="live-surface-key-home"
                aria-label="기기 홈"
                title={isUserControlling ? "기기 홈" : "넘겨받은 뒤 조작할 수 있어요"}
                disabled={!canOperateKeys}
                className="size-11 shrink-0 rounded-full text-[var(--fg2)] hover:text-[var(--fg)] md:size-9"
                onClick={() => {
                  setMenuMode("none");
                  onKey("home");
                }}
              >
                <Home className="size-[18px]" />
              </Button>
            )}
            {hasNavGroup && hasToolGroup && (
              <span aria-hidden="true" className="mx-1 h-5 w-px shrink-0 bg-[var(--line)]" />
            )}
            {showTextButton && (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                data-testid="live-surface-text-toggle"
                aria-label="글 입력"
                aria-pressed={textBarOpen}
                title="글 입력"
                className={cn(
                  "size-11 shrink-0 rounded-full text-[var(--fg2)] hover:text-[var(--fg)] md:size-9",
                  textBarOpen && "bg-[var(--sel)] text-[var(--fg)]",
                )}
                onClick={() => {
                  const nextOpen = !textBarOpen;
                  setTextBarOpen(nextOpen);
                  setTextNotice(null);
                  setMenuMode("none");
                  if (nextOpen && !isUserControlling) onClaimControl();
                }}
              >
                <Keyboard className="size-[18px]" />
              </Button>
            )}
            {canCapture && (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                data-testid="live-surface-capture"
                aria-label="화면 캡처"
                title="화면 캡처"
                className="size-11 shrink-0 rounded-full text-[var(--fg2)] hover:text-[var(--fg)] md:size-9"
                onClick={() => {
                  if (snapshot.frameUrl && onCapture) {
                    onCapture(snapshot.frameUrl);
                  }
                  setMenuMode("none");
                }}
              >
                <Camera className="size-[18px]" />
              </Button>
            )}
            {(hasNavGroup || hasToolGroup) && (
              <span aria-hidden="true" className="mx-1 h-5 w-px shrink-0 bg-[var(--line)]" />
            )}
            {canToggleExpand && (
              <Button
                ref={expandBtnRef}
                type="button"
                variant="ghost"
                size="icon"
                data-testid="live-surface-expand"
                aria-label={expanded ? "옆에 붙이기" : "크게 보기"}
                aria-pressed={expanded}
                title={expanded ? "옆에 붙이기" : "크게 보기"}
                className={cn(
                  "size-11 shrink-0 rounded-full text-[var(--fg2)] hover:text-[var(--fg)] md:size-9",
                  expanded && "bg-[var(--sel)] text-[var(--fg)]",
                )}
                onClick={() => {
                  setMenuMode("none");
                  onToggleExpand?.();
                }}
              >
                {expanded ? (
                  <Minimize2 className="size-[18px]" />
                ) : (
                  <Maximize2 className="size-[18px]" />
                )}
              </Button>
            )}
            <Button
              ref={moreBtnRef}
              type="button"
              variant="ghost"
              size="icon"
              data-testid="live-surface-more"
              aria-label="더보기"
              aria-expanded={menuMode !== "none" && menuOpenedFrom === "more"}
              title="더보기"
              className={cn(
                "size-11 shrink-0 rounded-full text-[var(--fg2)] hover:text-[var(--fg)] md:size-9",
                menuMode !== "none" &&
                  menuOpenedFrom === "more" &&
                  "bg-[var(--sel)] text-[var(--fg)]",
              )}
              onClick={() => {
                setPowerOffConfirmOpen(false);
                setMenuOpenedFrom("more");
                setMenuMode((m) => (m !== "none" && menuOpenedFrom === "more" ? "none" : "more"));
              }}
            >
              <MoreHorizontal className="size-[18px]" />
            </Button>
          </fieldset>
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
              "nara-mirror-menu absolute z-50 max-h-[calc(100%-112px)] w-[min(248px,calc(100%-24px))] overflow-y-auto rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--card)] p-1.5 shadow-[var(--lift-2)]",
              menuOpenedFrom === "switch" && menuMode === "switch"
                ? isFullscreen
                  ? "left-2 top-[calc(env(safe-area-inset-top)+52px)]"
                  : "left-2 top-[52px]"
                : isFullscreen
                  ? "bottom-[calc(env(safe-area-inset-bottom)+56px)] right-3"
                  : "bottom-[56px] right-2",
            )}
          >
            {menuMode === "more" ? (
              <>
                {previousSurface && (
                  <button
                    type="button"
                    data-testid="live-surface-switch-back"
                    onClick={() => {
                      resetTransientInputState();
                      onSelectSurface(previousSurface.surfaceId);
                    }}
                    className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)]"
                  >
                    <ArrowLeft className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                    <span className="min-w-0 flex-1 truncate">
                      {previousSurface.displayName}로 돌아가기
                    </span>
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
                  <span className="min-w-0 flex-1 truncate">스트림 새로고침</span>
                </button>
                {!readOnly &&
                  !disconnected &&
                  !sensitiveRedacted &&
                  !deviceLocked &&
                  rotateSupported && (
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
                  )}
                {!readOnly &&
                  !disconnected &&
                  !sensitiveRedacted &&
                  !deviceLocked &&
                  recentsSupported && (
                    <button
                      type="button"
                      data-testid="live-surface-recents"
                      disabled={!canOperateKeys}
                      onClick={() => {
                        if (!canOperateKeys) return;
                        setMenuMode("none");
                        if (onRecents) {
                          onRecents();
                        } else {
                          onSwipe({ x: 0.5, y: 0.97 }, { x: 0.5, y: 0.55 });
                        }
                      }}
                      className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)] disabled:cursor-default disabled:text-[var(--fg4)]"
                    >
                      <Layers className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                      <span className="min-w-0 flex-1 truncate">최근 앱</span>
                    </button>
                  )}
                {canClaimOrOperate && (
                  <button
                    type="button"
                    data-testid="live-surface-control-toggle"
                    onClick={() => {
                      setMenuMode("none");
                      if (isUserControlling) {
                        onReleaseControl();
                      } else {
                        onClaimControl();
                      }
                    }}
                    className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)]"
                  >
                    <ShieldAlert className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                    <span className="min-w-0 flex-1 truncate">
                      {isUserControlling ? "돌려주기" : "넘겨받기"}
                    </span>
                  </button>
                )}
                {showSwitcher && (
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
                    <ChevronRight
                      className="size-4 shrink-0 text-[var(--fg3)]"
                      aria-hidden="true"
                    />
                  </button>
                )}
                {lastFrameTimeText && (
                  <div className="flex items-center justify-between px-3 py-1.5 text-2xs text-[var(--fg3)]">
                    <span>마지막 화면</span>
                    <span data-testid="live-surface-last-frame-at" className="font-mono">
                      {lastFrameTimeText}
                    </span>
                  </div>
                )}
                {canPowerOff && (
                  <button
                    type="button"
                    data-testid="live-surface-power-off"
                    onClick={() => {
                      setMenuMode("none");
                      setPowerOffConfirmOpen(true);
                    }}
                    className="nara-focus-inset flex min-h-11 w-full items-center gap-2.5 rounded-[var(--r-md)] px-3 text-left text-[length:var(--t-ui)] text-[var(--bad)] hover:bg-[var(--hov)]"
                  >
                    <Power className="size-4 shrink-0 text-[var(--bad)]" aria-hidden="true" />
                    <span className="min-w-0 flex-1 truncate">실행 화면 종료</span>
                  </button>
                )}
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
                      <span className="min-w-0 flex-1 truncate">
                        {item.displayName}{" "}
                        <span className="text-2xs text-[var(--fg3)]">
                          ({surfaceKindLabel(item.kind)})
                        </span>
                      </span>
                      {selected && (
                        <Check className="size-4 shrink-0 text-[var(--fg)]" aria-hidden="true" />
                      )}
                    </button>
                  );
                })}
              </>
            )}
          </fieldset>
        </>
      )}
    </>
  );

  if (isFullscreen) {
    return (
      <div
        ref={bindFullscreenDialog}
        data-testid="live-surface-panel"
        data-mode={mode}
        role="dialog"
        aria-modal="true"
        aria-label={`실행 화면 ${activeSurface.displayName}`}
        onKeyDown={handlePanelKeyDown}
        onPointerDownCapture={handlePanelPointerDownCapture}
        className={panelClassName}
      >
        {panelBody}
      </div>
    );
  }

  return (
    <aside
      data-testid="live-surface-panel"
      data-mode={mode}
      aria-label={`실행 화면 ${activeSurface.displayName}`}
      onKeyDown={handlePanelKeyDown}
      onPointerDownCapture={handlePanelPointerDownCapture}
      className={panelClassName}
    >
      {panelBody}
    </aside>
  );
}

function LiveSurfaceActivePanel({
  mode,
  expanded,
  canExpand,
  onToggleExpand,
  surfaces,
  activeSurface,
  connection,
  viewOnly,
  onClose,
  onSelectSurface,
  onReconnect,
  onPowerOff,
}: {
  readonly mode: "docked" | "fullscreen";
  readonly expanded?: boolean;
  readonly canExpand?: boolean;
  readonly onToggleExpand?: () => void;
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
  const [rotatedSurfaceId, setRotatedSurfaceId] = useState<string | null>(null);
  const [textBarOpen, setTextBarOpen] = useState(false);
  const [textValue, setTextValue] = useState("");
  const [textComposing, setTextComposing] = useState(false);
  const [pendingText, setPendingText] = useState<{
    readonly inputId: string;
    readonly submittedText: string;
  } | null>(null);
  const { hardInputReset, inputBlocked } = resolveLiveSurfaceControlState(
    activeSurface,
    snapshot,
    viewOnly,
  );
  const [prevHardInputReset, setPrevHardInputReset] = useState(hardInputReset);
  const [prevInputBlocked, setPrevInputBlocked] = useState(inputBlocked);
  if (prevHardInputReset !== hardInputReset || prevInputBlocked !== inputBlocked) {
    setPrevHardInputReset(hardInputReset);
    setPrevInputBlocked(inputBlocked);
    if (hardInputReset) {
      setTextBarOpen(false);
      setTextValue("");
      setTextComposing(false);
      setPendingText(null);
    } else if (inputBlocked) {
      setTextComposing(false);
      setPendingText(null);
    }
  } else if (
    pendingText !== null &&
    snapshot.lastTextAck &&
    snapshot.lastTextAck.inputId === pendingText.inputId
  ) {
    const submittedText = pendingText.submittedText;
    setPendingText(null);
    if (snapshot.lastTextAck.accepted && textValue === submittedText && !textComposing) {
      setTextValue("");
    }
  }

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
    <LiveSurfaceMirrorPanel
      mode={mode}
      expanded={expanded}
      canExpand={canExpand}
      onToggleExpand={onToggleExpand}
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
      onSendText={(text, composing) => {
        const inputId = connection.sendText(text, composing);
        if (inputId) {
          setPendingText({ inputId, submittedText: text });
        }
        return inputId;
      }}
      onReconnect={onReconnect}
      onPowerOff={onPowerOff}
      onCapture={captureFrame}
      onFrameRendered={(generation, frameSeq) => {
        connection.ackFrame(generation, frameSeq);
      }}
      initialRotatedSurfaceId={rotatedSurfaceId}
      onRotatedSurfaceIdChange={setRotatedSurfaceId}
      initialTextBarOpen={textBarOpen}
      onTextBarOpenChange={setTextBarOpen}
      initialTextValue={textValue}
      onTextValueChange={setTextValue}
      onTextCompositionChange={setTextComposing}
    />
  );
}

function useLiveSurfaceQuery(sessionId: string, enabled: boolean, queryEnabled: boolean) {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const remoteControlEnabled = isLiveSurfaceCapabilityAvailable(
    capabilities,
    "live.remote_control",
  );
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const listQuery = useQuery({
    queryKey: liveSurfacesQueryKey(sessionId),
    queryFn: () => listLiveSurfaces(sessionId),
    enabled: queryEnabled && enabled && sessionId.length > 0 && !hostOriginExpired,
    retry: false,
    refetchInterval: (query) => {
      if (useConnectionStore.getState().hostOriginExpired) {
        return false;
      }
      if (typeof document !== "undefined" && document.visibilityState === "hidden") {
        return false;
      }
      return (query.state.data?.surfaces.length ?? 0) === 0 ? 5000 : 15_000;
    },
  });
  const surfaces = enabled
    ? (listQuery.data?.surfaces ?? []).filter((surface) => {
        const platformKey = platformCapabilityForKind(surface.kind);
        return platformKey !== null && isLiveSurfaceCapabilityAvailable(capabilities, platformKey);
      })
    : [];
  return {
    capabilities,
    enabled,
    surfaces,
    viewOnly: viewOnly || !remoteControlEnabled,
    listQuery,
  };
}

export function LiveSurfaceSessionBody({
  mode = "docked",
  surfaces,
  viewOnly,
  onRefreshSurfaces,
  onTerminalSurface,
  onPowerOffSurface,
  createConnection,
}: {
  readonly mode?: "docked" | "fullscreen";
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
        <LiveSurfaceActivePanel
          key={activeSession.surfaceId}
          mode={mode}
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
                        : "실행 화면을 종료하지 못했어요";
                    toast.error("실행 화면을 종료하지 못했어요", { description: message });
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

export function useLiveSurfaceSession(sessionId: string, options?: { readonly enabled?: boolean }) {
  const active = options?.enabled !== false;
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const enabled = isLiveSurfaceCapabilityAvailable(capabilities, "live.surface");
  const queryClient = useQueryClient();
  const storeOpen = useLiveSurfaceStore((s) => s.open);
  const storeSessionId = useLiveSurfaceStore((s) => s.sessionId);
  const storeSurfaceId = useLiveSurfaceStore((s) => s.surfaceId);
  const storeOpenSurface = useLiveSurfaceStore((s) => s.openSurface);
  const storeCloseMirror = useLiveSurfaceStore((s) => s.closeMirror);
  const sessionIdRef = useRef(sessionId);
  sessionIdRef.current = sessionId;

  const isOpenForSession = storeOpen && storeSessionId === sessionId;
  const shouldQuery = active || isOpenForSession;
  const { surfaces, viewOnly, listQuery } = useLiveSurfaceQuery(sessionId, enabled, shouldQuery);

  const selectedSurface = isOpenForSession
    ? (surfaces.find((s) => s.surfaceId === storeSurfaceId) ?? null)
    : null;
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

  const { phone: isPhone } = useViewport();
  const openSurface = useCallback(
    (surfaceId: string) => {
      storeOpenSurface(sessionIdRef.current, surfaceId, {
        viewerMode: isPhone ? "mobile_single" : "expanded",
        callbacks: {
          onTerminalSurface: (targetSessionId, removedId) => {
            queryClient.setQueryData<LiveSurfaceListResponse>(
              liveSurfacesQueryKey(targetSessionId),
              (prev) =>
                prev
                  ? {
                      ...prev,
                      surfaces: prev.surfaces.filter((s) => s.surfaceId !== removedId),
                    }
                  : prev,
            );
            if (sessionIdRef.current === targetSessionId) {
              void listRefetchRef.current();
            }
          },
          onVisibilityVisible: (targetSessionId) => {
            if (sessionIdRef.current === targetSessionId) {
              void listRefetchRef.current();
            }
          },
          onRefreshSurfaces: (targetSessionId) => {
            if (sessionIdRef.current === targetSessionId) {
              void listRefetchRef.current();
            }
          },
        },
      });
    },
    [isPhone, queryClient, storeOpenSurface],
  );

  const openDefault = useCallback(() => {
    const id = chipSurfaceIdRef.current;
    if (id) openSurface(id);
  }, [openSurface]);

  const closeMirror = useCallback(() => {
    storeCloseMirror({
      refresh: true,
      onRefresh: (prevSessionId) => {
        if (sessionIdRef.current === prevSessionId) {
          void listRefetchRef.current();
        }
      },
    });
  }, [storeCloseMirror]);

  return {
    enabled,
    isOpen: isOpenForSession,
    surfaces,
    chipSurface,
    viewOnly,
    openDefault,
    openSurface,
    closeMirror,
    onRefreshSurfaces: () => {
      void listQuery.refetch();
    },
    onTerminalSurface,
  };
}

export function LiveSurfaceMirrorHost({
  sessionId,
  mode,
  expanded = false,
  canExpand = false,
  onToggleExpand,
  width,
  minWidth,
  maxWidth,
  onResize,
  onResetWidth,
}: {
  readonly sessionId: string | undefined;
  readonly mode: "docked" | "fullscreen";
  readonly expanded?: boolean;
  readonly canExpand?: boolean;
  readonly onToggleExpand?: () => void;
  readonly width?: number;
  readonly minWidth?: number;
  readonly maxWidth?: number;
  readonly onResize?: (next: number) => void;
  readonly onResetWidth?: () => void;
}) {
  const safeSessionId = sessionId ?? "";
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const capabilitiesRef = useRef(capabilities);
  capabilitiesRef.current = capabilities;
  const enabled = isLiveSurfaceCapabilityAvailable(capabilities, "live.surface");
  const queryClient = useQueryClient();

  const storeOpen = useLiveSurfaceStore((s) => s.open);
  const storeSessionId = useLiveSurfaceStore((s) => s.sessionId);
  const storeSurfaceId = useLiveSurfaceStore((s) => s.surfaceId);
  const storeConnection = useLiveSurfaceStore((s) => s.connection);
  const powerOffInFlight = useLiveSurfaceStore((s) => s.powerOffInFlight);
  const syncSession = useLiveSurfaceStore((s) => s.syncSession);
  const openSurface = useLiveSurfaceStore((s) => s.openSurface);
  const closeMirror = useLiveSurfaceStore((s) => s.closeMirror);
  const reconnectStore = useLiveSurfaceStore((s) => s.reconnect);
  const setPowerOffInFlight = useLiveSurfaceStore((s) => s.setPowerOffInFlight);
  const clearPowerOffForConnection = useLiveSurfaceStore((s) => s.clearPowerOffForConnection);

  const isOpenForSession = Boolean(
    safeSessionId && storeOpen && storeSessionId === safeSessionId && storeConnection !== null,
  );
  const needsSessionSync = storeOpen && storeSessionId !== (safeSessionId || null);
  const { surfaces, viewOnly, listQuery } = useLiveSurfaceQuery(
    safeSessionId,
    enabled,
    isOpenForSession,
  );

  const selectedSurface = isOpenForSession
    ? (surfaces.find((s) => s.surfaceId === storeSurfaceId) ?? null)
    : null;
  const powerOffInFlightForActive =
    isOpenForSession &&
    powerOffInFlight !== null &&
    powerOffInFlight.sessionId === safeSessionId &&
    powerOffInFlight.surfaceId === storeSurfaceId &&
    powerOffInFlight.connection === storeConnection;
  const shouldCloseMissingSurface =
    isOpenForSession && selectedSurface === null && !powerOffInFlightForActive;

  const listRefetchRef = useRef(listQuery.refetch);
  listRefetchRef.current = listQuery.refetch;
  const sessionIdRef = useRef(safeSessionId);
  sessionIdRef.current = safeSessionId;

  const bindSessionSync = useCallback(
    (node: HTMLSpanElement | null) => {
      if (!node) return;
      syncSession(safeSessionId || null);
    },
    [safeSessionId, syncSession],
  );
  const bindMissingSurfaceClose = useCallback(
    (node: HTMLSpanElement | null) => {
      if (!node) return;
      closeMirror();
    },
    [closeMirror],
  );

  if (needsSessionSync) {
    return <span key={`sync:${safeSessionId}`} hidden aria-hidden="true" ref={bindSessionSync} />;
  }
  if (shouldCloseMissingSurface) {
    return (
      <span
        key={`close:${safeSessionId}:${storeSurfaceId ?? ""}`}
        hidden
        aria-hidden="true"
        ref={bindMissingSurfaceClose}
      />
    );
  }
  if (!isOpenForSession || !selectedSurface || !storeConnection) {
    return null;
  }

  const handleSelectSurface = (nextSurfaceId: string) => {
    openSurface(safeSessionId, nextSurfaceId, {
      viewerMode: mode === "fullscreen" ? "mobile_single" : "expanded",
      callbacks: {
        onTerminalSurface: (targetSessionId, removedId) => {
          queryClient.setQueryData<LiveSurfaceListResponse>(
            liveSurfacesQueryKey(targetSessionId),
            (prev) =>
              prev
                ? {
                    ...prev,
                    surfaces: prev.surfaces.filter((s) => s.surfaceId !== removedId),
                  }
                : prev,
          );
          if (sessionIdRef.current === targetSessionId) {
            void listRefetchRef.current();
          }
        },
        onVisibilityVisible: (targetSessionId) => {
          if (sessionIdRef.current === targetSessionId) {
            void listRefetchRef.current();
          }
        },
        onRefreshSurfaces: (targetSessionId) => {
          if (sessionIdRef.current === targetSessionId) {
            void listRefetchRef.current();
          }
        },
      },
    });
  };

  const handleClose = () => {
    closeMirror({
      refresh: true,
      onRefresh: (prevSessionId) => {
        if (sessionIdRef.current === prevSessionId) {
          void listRefetchRef.current();
        }
      },
    });
  };

  const handleReconnect = () => {
    reconnectStore(mode === "fullscreen" ? "mobile_single" : "expanded", () => {
      void listQuery.refetch();
    });
  };

  const handlePowerOff = viewOnly
    ? undefined
    : async () => {
        const targetId = selectedSurface.surfaceId;
        const targetConnection = storeConnection;
        const targetSessionId = safeSessionId;
        setPowerOffInFlight({
          sessionId: targetSessionId,
          surfaceId: targetId,
          connection: targetConnection,
        });
        try {
          await deleteLiveSurface(targetId);
          targetConnection.close();
          const isStillActive = () => {
            const state = useLiveSurfaceStore.getState();
            const pending = state.powerOffInFlight;
            return (
              sessionIdRef.current === targetSessionId &&
              state.sessionId === targetSessionId &&
              state.connection === targetConnection &&
              pending !== null &&
              pending.sessionId === targetSessionId &&
              pending.connection === targetConnection &&
              pending.surfaceId === targetId
            );
          };
          if (sessionIdRef.current === targetSessionId) {
            queryClient.setQueryData<LiveSurfaceListResponse>(
              liveSurfacesQueryKey(targetSessionId),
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
            if (sessionIdRef.current === targetSessionId) {
              void listQuery.refetch();
            }
            return;
          }
          const refetchResult = await listQuery.refetch();
          const shouldAdvance = isStillActive();
          clearPowerOffForConnection(targetConnection);
          if (!shouldAdvance) {
            return;
          }
          if (
            refetchResult.isError ||
            !refetchResult.data ||
            !isLiveSurfaceCapabilityAvailable(capabilitiesRef.current, "live.surface")
          ) {
            closeMirror();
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
            handleSelectSurface(nextRemaining.surfaceId);
          } else {
            closeMirror();
          }
        } catch (error) {
          clearPowerOffForConnection(targetConnection);
          void listQuery.refetch();
          const message =
            error instanceof Error && error.message
              ? error.message
              : "실행 화면을 종료하지 못했어요";
          toast.error("실행 화면을 종료하지 못했어요", { description: message });
          throw error;
        }
      };

  const panel = (
    <LiveSurfaceActivePanel
      key={selectedSurface.surfaceId}
      mode={mode}
      expanded={expanded}
      canExpand={canExpand}
      onToggleExpand={onToggleExpand}
      surfaces={surfaces}
      activeSurface={selectedSurface}
      connection={storeConnection}
      viewOnly={viewOnly}
      onClose={handleClose}
      onSelectSurface={handleSelectSurface}
      onReconnect={handleReconnect}
      onPowerOff={handlePowerOff}
    />
  );

  const resolvedWidth = width ?? LIVE_MIRROR_PANEL.default;
  const resolvedMin = minWidth ?? LIVE_MIRROR_PANEL.min;
  const resolvedMax = maxWidth ?? LIVE_MIRROR_PANEL.max;

  return (
    <>
      {mode === "docked" && !expanded && onResize && (
        <ResizeHandle
          key="live-surface-resize-handle"
          testId="live-surface-resize-handle"
          label="실행 화면 패널 너비 조절"
          value={resolvedWidth}
          min={resolvedMin}
          max={resolvedMax}
          step={LIVE_MIRROR_PANEL.step}
          direction={-1}
          onResize={onResize}
          onReset={onResetWidth}
        />
      )}
      <div
        key="live-surface-panel-slot"
        data-testid="live-surface-dock-slot"
        data-expanded={mode === "docked" && expanded ? "true" : undefined}
        className={
          mode === "fullscreen"
            ? "contents"
            : expanded
              ? "absolute inset-x-0 bottom-0 top-[var(--mirror-content-top,52px)] z-40 flex min-h-0"
              : "flex h-full min-h-0 shrink-0"
        }
        style={mode === "fullscreen" || expanded ? undefined : { width: resolvedWidth }}
      >
        {panel}
      </div>
    </>
  );
}

export function LiveSurfaceSessionEntry({ sessionId }: { readonly sessionId: string }) {
  const { enabled, surfaces, chipSurface, openDefault } = useLiveSurfaceSession(sessionId);
  if (!enabled || surfaces.length === 0 || !chipSurface) return null;

  return <LiveSurfaceChip surfaces={surfaces} activeSurface={chipSurface} onOpen={openDefault} />;
}
