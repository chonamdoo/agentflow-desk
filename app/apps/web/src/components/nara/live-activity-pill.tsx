import type { ItemOf, LiveSurfaceKind, LiveSurfaceState } from "@codeden/contracts";
import {
  ArrowLeft,
  ChevronDown,
  ChevronRight,
  Globe,
  Smartphone,
  Square,
  Users,
} from "lucide-react";
import { useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useSubagentStop } from "@/components/thread/cards/use-subagent-stop";
import { resolveElapsedLabel, useSheetClock } from "@/components/thread/subtasks-sheet";
import { subagentState } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { cn } from "@/lib/utils";
import { useVirtualViewport } from "@/lib/viewport";
import { NaraProviderMark } from "./nara-msg";
import { NaraSheet } from "./nara-sheet";

function formatDevicePillText(
  count: number,
  name: string | null | undefined,
  state: LiveSurfaceState | undefined,
): string {
  const displayName = name?.trim() || "기기";
  if (state === "reconnecting") return `다시 연결하는 중 · ${displayName}`;
  if (state === "ended" || state === "error") return `실행 화면 끊김 · ${displayName}`;
  if (count > 1) return `기기 ${count}대 열림`;
  return displayName;
}

function formatDeviceAriaLabel(
  count: number,
  name: string | null | undefined,
  state: LiveSurfaceState | undefined,
): string {
  const displayName = name?.trim() || "기기";
  if (state === "reconnecting") return `다시 연결하는 중 · ${displayName}, 실행 화면 열기`;
  if (state === "ended" || state === "error")
    return `실행 화면 끊김 · ${displayName}, 실행 화면 열기`;
  if (count > 1) return `기기 ${count}대 열림, 실행 화면 열기`;
  return `${displayName}, 실행 화면 열기`;
}

function DeviceStatusDot({
  state,
  disconnected,
}: {
  readonly state: LiveSurfaceState | undefined;
  readonly disconnected: boolean;
}) {
  const isError = state === "ended" || state === "error";
  const isReconnecting = state === "reconnecting";
  const isLive = !isError && !isReconnecting && !disconnected;
  return (
    <span
      aria-hidden="true"
      data-testid="live-activity-device-dot"
      className={cn(
        "size-1.5 shrink-0 rounded-full",
        isError
          ? "bg-[var(--failed)]"
          : isReconnecting
            ? "border border-[var(--fg3)] bg-transparent"
            : isLive
              ? "bg-[var(--fg)]"
              : "bg-[var(--fg4)]",
      )}
    />
  );
}

export interface LiveActivityPillProps {
  readonly devicesCount: number;
  readonly activeDeviceName?: string | null;
  readonly activeDeviceKind?: LiveSurfaceKind;
  readonly activeDeviceState?: LiveSurfaceState;
  readonly activeAgentsCount: number;
  readonly totalAgentsCount: number;
  readonly onOpenDevices?: () => void;
  readonly onOpenAgents?: () => void;
  readonly showScrollToBottom?: boolean;
  readonly hasNewResponse?: boolean;
  readonly onScrollToBottom?: () => void;
  readonly hidden?: boolean;
  readonly className?: string;
}

export function LiveActivityPill({
  devicesCount,
  activeDeviceName,
  activeDeviceKind = "unknown",
  activeDeviceState = "live",
  activeAgentsCount,
  totalAgentsCount,
  onOpenDevices,
  onOpenAgents,
  showScrollToBottom = false,
  hasNewResponse = false,
  onScrollToBottom,
  hidden = false,
  className,
}: LiveActivityPillProps) {
  const { keyboardOpen } = useVirtualViewport();
  const connectionLost = useLiveConnectionLost();
  const hasDevices = devicesCount > 0;
  const hasAgents = activeAgentsCount > 0;
  const hasActivity = hasDevices || hasAgents;
  const showScroll = showScrollToBottom && Boolean(onScrollToBottom);
  if (hidden || keyboardOpen || (!hasActivity && !showScroll)) return null;

  const both = hasDevices && hasAgents;
  const activityMode = both ? "both" : hasDevices ? "devices" : hasAgents ? "agents" : "none";
  const resolvedTotal = Math.max(activeAgentsCount, totalAgentsCount);
  const deviceLabel = formatDevicePillText(devicesCount, activeDeviceName, activeDeviceState);
  const deviceAria = formatDeviceAriaLabel(devicesCount, activeDeviceName, activeDeviceState);
  const showGlobe = devicesCount === 1 && activeDeviceKind === "chrome";

  return (
    <div
      data-testid="live-activity-dock"
      data-scroll-visible={showScroll ? "true" : "false"}
      data-activity-mode={activityMode}
      className={cn(
        "nara-live-activity-wrap mx-auto flex w-full max-w-[var(--sz-composer-max-width)] items-center justify-center px-3 pb-2 sm:px-6",
        className,
      )}
    >
      {hasActivity && (
        <div
          role="group"
          aria-label="실행 상태"
          data-part="view"
          data-testid="live-activity-pill"
          data-mode={activityMode}
          className="nara-live-activity inline-flex min-w-0 max-w-full items-center overflow-hidden rounded-[var(--r-pill)] bg-[var(--s2)] shadow-[var(--lift-1)] transition-transform duration-[var(--dur-2)] ease-out motion-reduce:transition-none"
        >
          {hasDevices && (
            <button
              type="button"
              data-testid="live-surface-chip"
              aria-haspopup="dialog"
              aria-label={deviceAria}
              onClick={onOpenDevices}
              className={cn(
                "nara-focus-inset inline-flex min-h-9 max-w-full items-center justify-center gap-1.5 px-4 text-[length:var(--t-ui)] font-medium text-[var(--fg)] tabular-nums transition-colors hover:bg-[var(--hov)] max-md:min-h-11 max-md:min-w-11 touch:min-h-11 touch:min-w-11",
                both && "pr-3",
              )}
            >
              {showGlobe ? (
                <Globe className="size-4 shrink-0" aria-hidden="true" />
              ) : (
                <Smartphone className="size-4 shrink-0" aria-hidden="true" />
              )}
              <DeviceStatusDot state={activeDeviceState} disconnected={connectionLost} />
              {both ? (
                <span data-testid="live-activity-device-count">{devicesCount}</span>
              ) : (
                <>
                  <span className="truncate max-md:hidden">{deviceLabel}</span>
                  <span
                    data-testid="live-activity-device-count"
                    className="hidden tabular-nums max-md:inline"
                  >
                    {devicesCount}
                  </span>
                </>
              )}
            </button>
          )}
          {both && <span aria-hidden="true" className="h-5 w-px shrink-0 bg-[var(--line-2)]" />}
          {hasAgents && (
            <button
              type="button"
              data-testid="subagent-wait-strip"
              aria-haspopup="dialog"
              aria-label={`에이전트 ${resolvedTotal}개 중 ${activeAgentsCount}개 실행 중`}
              onClick={onOpenAgents}
              className={cn(
                "nara-focus-inset inline-flex min-h-9 max-w-full items-center justify-center gap-1.5 px-4 text-[length:var(--t-ui)] font-medium text-[var(--fg)] tabular-nums transition-colors hover:bg-[var(--hov)] max-md:min-h-11 max-md:min-w-11 touch:min-h-11 touch:min-w-11",
                both && "pl-3",
              )}
            >
              <Users className="size-4 shrink-0" aria-hidden="true" />
              <span
                aria-hidden="true"
                data-testid="live-activity-agents-dot"
                className={cn(
                  "size-1.5 shrink-0 rounded-full",
                  connectionLost
                    ? "bg-[var(--fg4)]"
                    : "bg-[var(--fg)] shadow-[0_0_0_3px_var(--hov)]",
                )}
              />
              <span className="truncate">
                {activeAgentsCount}/{resolvedTotal}
                {both ? "" : " 실행 중"}
              </span>
            </button>
          )}
        </div>
      )}
      {onScrollToBottom && (
        <div
          className={cn(
            "nara-scroll-dock-slot grid shrink-0 items-center transition-[grid-template-columns,margin-left,opacity,transform] duration-[var(--dur-2)] ease-out motion-reduce:transition-none",
            showScroll
              ? hasActivity
                ? "ml-2 grid-cols-[1fr] scale-100 opacity-100"
                : "ml-0 grid-cols-[1fr] scale-100 opacity-100"
              : "pointer-events-none ml-0 grid-cols-[0fr] scale-75 opacity-0",
          )}
        >
          <div className="min-w-0 overflow-hidden">
            <button
              type="button"
              data-testid="scroll-to-bottom-button"
              data-has-new={hasNewResponse ? "true" : undefined}
              aria-label={hasNewResponse ? "새 응답 · 맨 아래로 이동" : "맨 아래로 이동"}
              aria-hidden={!showScroll}
              disabled={!showScroll}
              tabIndex={showScroll ? 0 : -1}
              onClick={onScrollToBottom}
              className={cn(
                "nara-focus-inset inline-flex h-9 shrink-0 items-center justify-center rounded-full bg-[var(--s2)] text-[var(--fg)] shadow-[var(--lift-1)] transition-[padding,background-color] duration-[var(--dur-2)] ease-out hover:bg-[var(--hov)] motion-reduce:transition-none max-md:h-11 touch:h-11",
                hasNewResponse
                  ? "gap-1.5 px-3 text-[length:var(--t-2xs)] font-medium whitespace-nowrap"
                  : "w-9 max-md:w-11 touch:w-11",
              )}
            >
              <ChevronDown className="size-4 shrink-0" aria-hidden="true" />
              {hasNewResponse && <span>새 응답</span>}
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function agentStateLabel(item: ItemOf<"subagent">): string {
  const status = subagentState(item);
  if (status === "unconfirmed") return "확인할 수 없음";
  if (status === "in_progress") {
    if (item.waiting === "approval") return "승인 대기";
    if (item.waiting === "usage_limit") return "한도 대기";
    if (item.waiting === "turn") return "차례 대기";
    return "작업 중";
  }
  if (status === "completed") return "완료";
  if (status === "failed") return "실패";
  return "멈춤";
}

function AgentSheetRow({
  sessionId,
  item,
  startedAt,
  providerLabel,
  now,
  onOpenDetail,
  registerRowButton,
}: {
  readonly sessionId: string;
  readonly item: ItemOf<"subagent">;
  readonly startedAt: string | undefined;
  readonly providerLabel: string | undefined;
  readonly now: number;
  readonly onOpenDetail: (itemId: string) => void;
  readonly registerRowButton: (itemId: string, node: HTMLButtonElement | null) => void;
}) {
  const { lang } = useI18n();
  const { canStop, stopPhase, requestStop } = useSubagentStop(sessionId, item);
  const title = item.description || item.agentType || "하위 작업";
  const running = item.status === "in_progress";
  const elapsed = resolveElapsedLabel(item, startedAt, now, lang);
  const metaParts = [agentStateLabel(item), elapsed, item.agentType].filter(Boolean);
  const showRealStop = running && canStop;
  const connectionLost = useLiveConnectionLost();

  return (
    <div
      data-testid="agents-sheet-row"
      data-status={item.status}
      className="flex min-h-12 items-center gap-2 rounded-[var(--r-md)] px-2 py-2.5 text-[var(--fg)] hover:bg-[var(--hov)]"
    >
      <button
        ref={(node) => registerRowButton(item.id, node)}
        type="button"
        onClick={() => onOpenDetail(item.id)}
        className="nara-focus-inset flex min-w-0 flex-1 items-start gap-2.5 rounded-[var(--r-sm)] text-left"
      >
        <span
          aria-hidden="true"
          className={cn(
            "nara-agent-dot mt-1.5 size-2 shrink-0 rounded-full",
            running && !connectionLost
              ? "bg-[var(--fg)] shadow-[0_0_0_4px_var(--hov)]"
              : running
                ? "bg-[var(--fg2)]"
                : "bg-[var(--fg4)]",
          )}
        />
        <span className="min-w-0 flex-1">
          <span className="line-clamp-3 block text-[length:var(--t-body)] font-medium break-words">
            {title}
          </span>
          <span className="mt-1 flex items-center gap-1.5 text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {providerLabel && (
              <NaraProviderMark
                name={providerLabel}
                className="size-4 text-[length:var(--t-3xs)]"
              />
            )}
            <span className="truncate tabular-nums">{metaParts.join(" · ")}</span>
          </span>
        </span>
      </button>
      {showRealStop ? (
        <button
          type="button"
          data-testid="agents-sheet-stop"
          aria-label={`${title} 멈추기`}
          onClick={() => void requestStop()}
          className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-full bg-[var(--hov)] text-[var(--fg2)] hover:bg-[var(--s3)] hover:text-[var(--fg)] max-md:size-11 touch:size-11"
        >
          <Square className="size-3.5 fill-current" aria-hidden="true" />
        </button>
      ) : stopPhase === "stopping" ? (
        <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">멈추는 중</span>
      ) : stopPhase === "requested" ? (
        <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">멈춤 요청됨</span>
      ) : stopPhase === "unknown" ? (
        <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">확인 필요</span>
      ) : null}
      <button
        type="button"
        aria-label={`${title} 상세 보기`}
        onClick={() => onOpenDetail(item.id)}
        className="nara-focus-inset grid size-9 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:size-11 touch:size-11"
      >
        <ChevronRight className="size-4" aria-hidden="true" />
      </button>
    </div>
  );
}

export interface AgentsSheetProps {
  readonly open: boolean;
  readonly sessionId: string;
  readonly subagents: readonly ItemOf<"subagent">[];
  readonly startedAtById?: Readonly<Record<string, string>>;
  readonly providerLabel?: string;
  readonly onSelectSubagent?: (childThreadId: string) => void;
  readonly onClose: () => void;
}

function AgentsSheetBody({
  sessionId,
  subagents,
  startedAtById,
  providerLabel,
  onSelectSubagent,
  onClose,
}: AgentsSheetProps) {
  const { lang } = useI18n();
  const connectionLost = useLiveConnectionLost();
  const [detailItemId, setDetailItemId] = useState<string | null>(null);
  const backBtnRef = useRef<HTMLButtonElement | null>(null);
  const rowBtnRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const lastOpenedItemIdRef = useRef<string | null>(null);
  const runningCount = subagents.filter((item) => item.status === "in_progress").length;
  const shouldTick =
    !connectionLost &&
    subagents.some((item) => {
      if (item.status !== "in_progress" || typeof item.stats?.durationMs === "number") {
        return false;
      }
      const startedAt = startedAtById?.[item.id];
      return Boolean(startedAt && Number.isFinite(Date.parse(startedAt)));
    });
  const now = useSheetClock(shouldTick, connectionLost);
  const detailItem = detailItemId
    ? (subagents.find((item) => item.id === detailItemId) ?? null)
    : null;
  if (detailItemId !== null && detailItem === null) {
    setDetailItemId(null);
  }

  const registerRowButton = (itemId: string, node: HTMLButtonElement | null) => {
    if (node) rowBtnRefs.current.set(itemId, node);
    else rowBtnRefs.current.delete(itemId);
  };

  const openDetail = (itemId: string) => {
    lastOpenedItemIdRef.current = itemId;
    setDetailItemId(itemId);
    requestAnimationFrame(() => backBtnRef.current?.focus());
  };

  const closeDetail = () => {
    const previousId = lastOpenedItemIdRef.current;
    setDetailItemId(null);
    requestAnimationFrame(() => {
      if (previousId) rowBtnRefs.current.get(previousId)?.focus();
    });
  };

  const title = detailItem ? "에이전트 상세" : `에이전트 · ${runningCount}개 실행 중`;

  return createPortal(
    <NaraSheet open title={title} closeLabel="닫기" onClose={onClose}>
      <div data-testid="agents-sheet" className="flex flex-col gap-1 pb-2">
        {detailItem ? (
          <div data-testid="agents-sheet-detail" className="space-y-3 px-2">
            <button
              ref={backBtnRef}
              type="button"
              data-testid="agents-sheet-back"
              onClick={closeDetail}
              className="nara-focus-inset inline-flex min-h-9 items-center gap-1.5 rounded-[var(--r-md)] px-2 text-[length:var(--t-ui)] font-medium text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:min-h-11"
            >
              <ArrowLeft className="size-4" aria-hidden="true" />
              <span>목록으로</span>
            </button>
            <h3 className="text-[length:var(--t-title)] font-semibold break-words text-[var(--fg)]">
              {detailItem.description || detailItem.agentType || "하위 작업"}
            </h3>
            <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 text-[length:var(--t-ui)]">
              <dt className="text-[var(--fg3)]">상태</dt>
              <dd className="text-[var(--fg)]">{agentStateLabel(detailItem)}</dd>
              {resolveElapsedLabel(detailItem, startedAtById?.[detailItem.id], now, lang) && (
                <>
                  <dt className="text-[var(--fg3)]">지난 시간</dt>
                  <dd className="tabular-nums text-[var(--fg)]">
                    {resolveElapsedLabel(detailItem, startedAtById?.[detailItem.id], now, lang)}
                  </dd>
                </>
              )}
              {providerLabel && (
                <>
                  <dt className="text-[var(--fg3)]">프로바이더</dt>
                  <dd className="truncate text-[var(--fg)]">{providerLabel}</dd>
                </>
              )}
              {detailItem.agentType && (
                <>
                  <dt className="text-[var(--fg3)]">유형</dt>
                  <dd className="truncate text-[var(--fg)]">{detailItem.agentType}</dd>
                </>
              )}
              {detailItem.summary && (
                <>
                  <dt className="text-[var(--fg3)]">요약</dt>
                  <dd className="break-words text-[var(--fg)]">{detailItem.summary}</dd>
                </>
              )}
            </dl>
            {onSelectSubagent && (
              <button
                type="button"
                data-testid="agents-sheet-open-thread"
                onClick={() => {
                  onClose();
                  onSelectSubagent(detailItem.childThreadId);
                }}
                className="nara-focus-inset mt-2 inline-flex min-h-10 w-full items-center justify-center rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)] max-md:min-h-11"
              >
                작업 보기
              </button>
            )}
          </div>
        ) : subagents.length === 0 ? (
          <p className="px-2 py-4 text-[length:var(--t-ui)] text-[var(--fg3)]">
            표시할 에이전트가 없어요.
          </p>
        ) : (
          subagents.map((item) => (
            <AgentSheetRow
              key={item.id}
              sessionId={sessionId}
              item={item}
              startedAt={startedAtById?.[item.id]}
              providerLabel={providerLabel}
              now={now}
              onOpenDetail={openDetail}
              registerRowButton={registerRowButton}
            />
          ))
        )}
      </div>
    </NaraSheet>,
    document.body,
  );
}

export function AgentsSheet(props: AgentsSheetProps) {
  if (!props.open) return null;
  return <AgentsSheetBody key={props.sessionId} {...props} />;
}
