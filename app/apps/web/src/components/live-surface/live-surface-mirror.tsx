import {
  isLiveSurfaceCapabilityAvailable,
  type LiveSurfaceSummary,
  supportsLiveSurfaceBackButton,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import {
  ArrowLeft,
  Camera,
  ChevronDown,
  CloudOff,
  Globe,
  Home,
  Keyboard,
  MoreHorizontal,
  ShieldAlert,
  Smartphone,
  X,
} from "lucide-react";
import { useRef, useState, useSyncExternalStore } from "react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { listLiveSurfaces, liveSurfacesQueryKey } from "@/lib/live-surface-api";
import { LiveSurfaceConnection, type LiveSurfaceSnapshot } from "@/lib/live-surface-ws";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";

function surfaceKindIcon(kind: LiveSurfaceSummary["kind"]) {
  if (kind === "chrome") return <Globe className="size-4 shrink-0" />;
  return <Smartphone className="size-4 shrink-0" />;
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
        onClick={onOpen}
        className="inline-flex max-w-full items-center gap-2 rounded-full border border-[var(--line)] bg-[var(--card)] px-3 py-1.5 text-xs font-medium text-[var(--fg)] shadow-[var(--lift-1)] hover:bg-[var(--s2)]"
      >
        {current ? surfaceKindIcon(current.kind) : null}
        <span className="truncate">{label}</span>
      </button>
    </div>
  );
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
  readonly onSendText: (text: string, isComposing: boolean) => void;
  readonly onReconnect: () => void;
  readonly onCapture?: (frameUrl: string) => void;
  readonly onFrameRendered?: (generation: number, frameSeq: number) => void;
}) {
  const [menuMode, setMenuMode] = useState<"none" | "switch" | "more">("none");
  const [textBarOpen, setTextBarOpen] = useState(false);
  const [textValue, setTextValue] = useState("");
  const [composing, setComposing] = useState(false);
  const dragStartRef = useRef<{ x: number; y: number } | null>(null);

  const effectiveKind = snapshot.kind !== "unknown" ? snapshot.kind : activeSurface.kind;
  const effectiveState = snapshot.surfaceId ? snapshot.state : activeSurface.state;
  const effectiveCanControl =
    !readOnly && (snapshot.surfaceId ? snapshot.canControl : activeSurface.canControl);
  const effectiveOwner = snapshot.surfaceId ? snapshot.controlOwner : activeSurface.controlOwner;
  const sensitiveRedacted =
    (snapshot.surfaceId ? snapshot.reasonCode : activeSurface.reasonCode) ===
    "sensitive_screen_redacted";
  const disconnected =
    effectiveState === "reconnecting" || effectiveState === "ended" || effectiveState === "error";
  const backSupported = supportsLiveSurfaceBackButton(effectiveKind);
  const canClaimOrOperate = effectiveCanControl && !disconnected && !sensitiveRedacted;
  const isUserControlling = effectiveCanControl && effectiveOwner === "user";
  const canOperateKeys = isUserControlling && !disconnected && !sensitiveRedacted;
  const geometry = snapshot.geometry ??
    activeSurface.geometry ?? { width: 1080, height: 2400, rotationDeg: 0 };

  const normalizeEventPoint = (
    el: HTMLElement,
    clientX: number,
    clientY: number,
  ): { x: number; y: number } => {
    const rect = el.getBoundingClientRect();
    const x = rect.width > 0 ? Math.max(0, Math.min(1, (clientX - rect.left) / rect.width)) : 0;
    const y = rect.height > 0 ? Math.max(0, Math.min(1, (clientY - rect.top) / rect.height)) : 0;
    return { x, y };
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) {
          setMenuMode("none");
          setTextBarOpen(false);
          onClose();
        }
      }}
    >
      <DialogContent
        data-testid="live-surface-dialog"
        className="flex max-h-[92vh] w-[min(96vw,560px)] flex-col gap-0 overflow-hidden border-[var(--line)] bg-[var(--s1)] p-0"
      >
        <DialogTitle className="sr-only">실행 화면 {activeSurface.displayName}</DialogTitle>
        <div className="relative flex items-center gap-1 border-b border-[var(--line)] px-2 py-2">
          <Button
            type="button"
            variant="ghost"
            size="icon"
            data-testid="live-surface-close"
            aria-label="닫기"
            onClick={() => {
              setMenuMode("none");
              setTextBarOpen(false);
              onClose();
            }}
          >
            <X className="size-4" />
          </Button>
          <button
            type="button"
            data-testid="live-surface-switcher"
            aria-expanded={menuMode === "switch"}
            aria-label={`기기 바꾸기, 지금 ${activeSurface.displayName}`}
            onClick={() => setMenuMode((m) => (m === "switch" ? "none" : "switch"))}
            className="flex min-w-0 flex-1 items-center gap-1.5 rounded-[var(--r-md)] px-2 py-1 text-left hover:bg-[var(--s2)]"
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
              <Button
                type="button"
                variant="ghost"
                size="icon"
                data-testid="live-surface-key-home"
                aria-label="홈"
                title={isUserControlling ? "홈" : "넘겨받은 뒤 조작할 수 있어요"}
                disabled={!canOperateKeys}
                onClick={() => onKey("home")}
              >
                <Home className="size-4" />
              </Button>
              {backSupported && (
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  data-testid="live-surface-key-back"
                  aria-label="뒤로"
                  title={isUserControlling ? "뒤로" : "넘겨받은 뒤 조작할 수 있어요"}
                  disabled={!canOperateKeys}
                  onClick={() => onKey("back")}
                >
                  <ArrowLeft className="size-4" />
                </Button>
              )}
            </>
          )}
          <Button
            type="button"
            variant="ghost"
            size="icon"
            data-testid="live-surface-more"
            aria-label="더 보기"
            aria-expanded={menuMode === "more"}
            onClick={() => setMenuMode((m) => (m === "more" ? "none" : "more"))}
          >
            <MoreHorizontal className="size-4" />
          </Button>
          {menuMode !== "none" && (
            <fieldset
              aria-label={menuMode === "more" ? "더 보기" : "기기 바꾸기"}
              className="absolute right-2 top-full z-20 mt-1 w-56 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--card)] p-1 shadow-[var(--lift-2)]"
            >
              {menuMode === "more" ? (
                <>
                  <button
                    type="button"
                    data-testid="live-surface-capture"
                    disabled={!snapshot.frameUrl || !onCapture}
                    onClick={() => {
                      if (snapshot.frameUrl && onCapture) onCapture(snapshot.frameUrl);
                      setMenuMode("none");
                    }}
                    className="flex w-full items-center gap-2 rounded-[var(--r-sm)] px-2.5 py-2 text-left text-xs text-[var(--fg)] hover:bg-[var(--s2)] disabled:opacity-50"
                  >
                    <Camera className="size-4" />
                    <span>화면 캡처</span>
                  </button>
                  {canClaimOrOperate && (
                    <button
                      type="button"
                      data-testid="live-surface-text-toggle"
                      onClick={() => {
                        setTextBarOpen(true);
                        setMenuMode("none");
                        if (!isUserControlling) onClaimControl();
                      }}
                      className="flex w-full items-center gap-2 rounded-[var(--r-sm)] px-2.5 py-2 text-left text-xs text-[var(--fg)] hover:bg-[var(--s2)]"
                    >
                      <Keyboard className="size-4" />
                      <span>글자 입력</span>
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => setMenuMode("switch")}
                    className="flex w-full items-center gap-2 rounded-[var(--r-sm)] px-2.5 py-2 text-left text-xs text-[var(--fg)] hover:bg-[var(--s2)]"
                  >
                    <Smartphone className="size-4" />
                    <span>기기 바꾸기</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setMenuMode("none");
                      onClose();
                    }}
                    className="flex w-full items-center gap-2 rounded-[var(--r-sm)] px-2.5 py-2 text-left text-xs text-[var(--fg)] hover:bg-[var(--s2)]"
                  >
                    <X className="size-4" />
                    <span>닫기</span>
                  </button>
                </>
              ) : (
                surfaces.map((item) => (
                  <button
                    key={item.surfaceId}
                    type="button"
                    data-testid={`live-surface-switch-item-${item.surfaceId}`}
                    aria-current={item.surfaceId === activeSurface.surfaceId}
                    onClick={() => {
                      onSelectSurface(item.surfaceId);
                      setMenuMode("none");
                    }}
                    className="flex w-full items-center gap-2 rounded-[var(--r-sm)] px-2.5 py-2 text-left text-xs text-[var(--fg)] hover:bg-[var(--s2)]"
                  >
                    {surfaceKindIcon(item.kind)}
                    <span className="min-w-0 flex-1 truncate">{item.displayName}</span>
                  </button>
                ))
              )}
            </fieldset>
          )}
        </div>

        <div className="flex min-h-[260px] flex-1 items-center justify-center bg-[var(--s2)] p-3">
          <div
            data-testid="live-surface-canvas"
            role="application"
            aria-label={`${activeSurface.displayName} 화면`}
            style={{ aspectRatio: `${geometry.width} / ${geometry.height}` }}
            onPointerDown={(e) => {
              if (!isUserControlling || disconnected || sensitiveRedacted) return;
              dragStartRef.current = normalizeEventPoint(e.currentTarget, e.clientX, e.clientY);
            }}
            onPointerUp={(e) => {
              if (!isUserControlling || disconnected || sensitiveRedacted) return;
              const start = dragStartRef.current;
              dragStartRef.current = null;
              if (!start) return;
              const end = normalizeEventPoint(e.currentTarget, e.clientX, e.clientY);
              const dist = Math.hypot(end.x - start.x, end.y - start.y);
              if (dist > 0.04) {
                onSwipe(start, end);
              } else {
                onTap(end);
              }
            }}
            onWheel={(e) => {
              if (!isUserControlling || disconnected || sensitiveRedacted) return;
              const point = normalizeEventPoint(e.currentTarget, e.clientX, e.clientY);
              onScroll(point, e.deltaX, e.deltaY);
            }}
            className="relative max-h-[62vh] w-full max-w-full overflow-hidden rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--card)]"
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
            ) : snapshot.frameUrl ? (
              <img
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
                className="h-full w-full object-contain select-none"
              />
            ) : (
              <div className="flex h-full w-full items-center justify-center p-4 text-xs text-[var(--fg3)]">
                {disconnected ? "실행 화면 연결 대기 중" : "첫 화면을 기다리는 중"}
              </div>
            )}
          </div>
        </div>

        {textBarOpen && canClaimOrOperate && (
          <form
            data-testid="live-surface-text-bar"
            className="flex items-center gap-2 border-t border-[var(--line)] bg-[var(--card)] px-3 py-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (!isUserControlling || composing || !textValue.trim()) return;
              onSendText(textValue, false);
              setTextValue("");
            }}
          >
            <Input
              data-testid="live-surface-text-input"
              value={textValue}
              onCompositionStart={() => setComposing(true)}
              onCompositionEnd={() => setComposing(false)}
              onChange={(e) => setTextValue(e.target.value)}
              placeholder={`${activeSurface.displayName}에 넣을 글`}
              aria-label={`${activeSurface.displayName}에 넣을 글`}
            />
            <Button
              type="submit"
              size="sm"
              data-testid="live-surface-text-send"
              disabled={!isUserControlling || composing || !textValue.trim()}
            >
              넣기
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label="글자 입력 닫기"
              onClick={() => setTextBarOpen(false)}
            >
              <X className="size-4" />
            </Button>
          </form>
        )}

        <div className="flex items-center justify-between gap-2 border-t border-[var(--line)] bg-[var(--card)] px-3 py-2 text-xs">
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
                onClick={onReconnect}
              >
                다시 연결
              </Button>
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
              <span data-testid="live-surface-control-owner">
                {isUserControlling
                  ? "내가 다루는 중"
                  : `${snapshot.controlOwnerLabel ?? activeSurface.controlOwnerLabel ?? "에이전트"}가 다루는 중`}
              </span>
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
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}

function LiveSurfaceSessionBody({
  surfaces,
  viewOnly,
}: {
  readonly surfaces: readonly LiveSurfaceSummary[];
  readonly viewOnly: boolean;
}) {
  const connectionRef = useRef<LiveSurfaceConnection | null>(null);
  if (connectionRef.current === null) {
    connectionRef.current = new LiveSurfaceConnection();
  }
  const connection = connectionRef.current;
  const snapshot = useSyncExternalStore(
    connection.subscribe,
    connection.getSnapshot,
    connection.getSnapshot,
  );
  const [open, setOpen] = useState(false);
  const [selectedSurfaceId, setSelectedSurfaceId] = useState<string | null>(null);

  const activeSurface =
    surfaces.find((s) => s.surfaceId === selectedSurfaceId) ?? surfaces[0] ?? null;
  if (!activeSurface) return null;

  const openSurface = (surfaceId: string) => {
    setSelectedSurfaceId(surfaceId);
    setOpen(true);
    void connection.open(surfaceId, "expanded");
  };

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
    <>
      <LiveSurfaceChip
        surfaces={surfaces}
        activeSurface={activeSurface}
        onOpen={() => openSurface(activeSurface.surfaceId)}
      />
      <LiveSurfaceMirrorDialog
        open={open}
        surfaces={surfaces}
        activeSurface={activeSurface}
        snapshot={snapshot}
        readOnly={viewOnly}
        onClose={() => {
          setOpen(false);
          connection.close();
        }}
        onSelectSurface={(surfaceId) => openSurface(surfaceId)}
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
          connection.sendText(text, composing);
        }}
        onReconnect={() => {
          void connection.open(activeSurface.surfaceId, "expanded");
        }}
        onCapture={captureFrame}
        onFrameRendered={(generation, frameSeq) => {
          connection.ackFrame(generation, frameSeq);
        }}
      />
    </>
  );
}

export function LiveSurfaceSessionEntry({ sessionId }: { readonly sessionId: string }) {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const enabled = isLiveSurfaceCapabilityAvailable(capabilities, "live.surface");
  const viewOnly = useConnectionStore((s) => s.viewOnly);

  const listQuery = useQuery({
    queryKey: liveSurfacesQueryKey(sessionId),
    queryFn: () => listLiveSurfaces(sessionId),
    enabled: enabled && sessionId.length > 0,
    retry: false,
  });

  if (!enabled) return null;
  const surfaces = listQuery.data?.surfaces ?? [];
  if (surfaces.length === 0) return null;

  return <LiveSurfaceSessionBody key={sessionId} surfaces={surfaces} viewOnly={viewOnly} />;
}
