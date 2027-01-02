import type { Snapshot } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import {
  AlertCircle,
  ArrowLeft,
  ArrowUpRight,
  ChevronRight,
  RefreshCw,
  Send,
  Square,
  X,
} from "lucide-react";
import { useCallback, useRef, useState } from "react";
import { toast } from "sonner";
import { ProviderMark } from "@/components/common/bits";
import { useSubagentStop } from "@/components/thread/cards/use-subagent-stop";
import { formatWorkingElapsed } from "@/components/thread/working-card";
import { Badge, BotCharacter, Button, type DsStatusTone } from "@/components/ui/design-system";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { pausePmWorkTask, pmWorkTasksKeys } from "@/lib/pm-work-tasks";
import { snapshotKey, useCachedProviders, useSession } from "@/lib/queries";
import { useSecondClock } from "@/lib/second-clock";
import { threadItems } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
import {
  captureSessionAgentsGeneration,
  fetchSessionAgents,
  isSessionAgentsUnobserved,
  reconcileSessionAgentsRevision,
  type SessionAgentItem,
  type SessionAgentScope,
  SessionAgentsApiError,
  type SessionAgentsResponse,
  type SessionAgentTarget,
  sessionAgentsKey,
} from "./session-agents-api";

const PAGE_LIMIT = 50;

const AGENT_STATUS_META: Record<
  string,
  { readonly ko: string; readonly en: string; readonly tone: DsStatusTone }
> = {
  running: { ko: "진행 중", en: "Running", tone: "running" },
  waiting: { ko: "대기", en: "Waiting", tone: "needs" },
  blocked: { ko: "막힘", en: "Blocked", tone: "needs" },
  done: { ko: "완료", en: "Done", tone: "done" },
  failed: { ko: "실패", en: "Failed", tone: "failed" },
  cancelled: { ko: "취소됨", en: "Cancelled", tone: "idle" },
  unconfirmed: { ko: "확인할 수 없음", en: "Unconfirmed", tone: "needs" },
};

const AGENT_REASON_LABELS: Record<string, { readonly ko: string; readonly en: string }> = {
  superseded: { ko: "새 시도로 대체됨", en: "Superseded" },
  turn: { ko: "차례 대기", en: "Waiting for turn" },
  approval: { ko: "승인 대기", en: "Waiting for approval" },
  usage_limit: { ko: "사용량 한도", en: "Usage limit" },
  declined: { ko: "거절됨", en: "Declined" },
  question: { ko: "질문 대기", en: "Waiting for answer" },
  result: { ko: "결과 확인 대기", en: "Review result" },
  dependency: { ko: "선행 작업 대기", en: "Waiting on dependency" },
  slot: { ko: "실행 자리 대기", en: "Waiting for slot" },
  host_hold: { ko: "실행 대기", en: "Host hold" },
  turn_failed: { ko: "실행 실패", en: "Turn failed" },
  start_unknown: { ko: "시작 미확인", en: "Start unconfirmed" },
  estop: { ko: "긴급 중지", en: "Emergency stopped" },
  user: { ko: "사용자 일시 정지", en: "Paused by user" },
  server_restarted: { ko: "서버 재시작", en: "Server restarted" },
  turn_interrupted: { ko: "실행 중단됨", en: "Turn interrupted" },
  no_result: { ko: "제출된 결과 없음", en: "No submitted result" },
  run_needs_you: { ko: "사용자 확인 필요", en: "Needs attention" },
  run_blocked: { ko: "실행 막힘", en: "Run blocked" },
  start_failed: { ko: "시작 실패", en: "Failed to start" },
  run_failed: { ko: "작업 실패", en: "Run failed" },
  cancelled: { ko: "취소됨", en: "Cancelled" },
  send: { ko: "전달 실패", en: "Send failed" },
  send_check: { ko: "전달 확인 필요", en: "Check delivery" },
  provider_mcp_unsupported: { ko: "도구 연결 미지원", en: "MCP unsupported" },
  worker_permission: { ko: "작업자 권한 필요", en: "Worker permission required" },
  worker_not_attached: { ko: "작업자 연결 끊김", en: "Worker not attached" },
  provider_disabled: { ko: "프로바이더 비활성화", en: "Provider disabled" },
  unknown_provider: { ko: "알 수 없는 프로바이더", en: "Unknown provider" },
  unsupported_af_coding_provider: { ko: "코딩 실행기 미지원", en: "Coding runner unsupported" },
  provider_not_selected: { ko: "프로바이더 미선택", en: "Provider not selected" },
  withdrawn: { ko: "철회됨", en: "Withdrawn" },
};

export function agentStatusMeta(status: string, locale: "ko" | "en") {
  const entry = Object.hasOwn(AGENT_STATUS_META, status)
    ? AGENT_STATUS_META[status]
    : AGENT_STATUS_META.unconfirmed;
  const resolved = entry ?? { ko: "확인할 수 없음", en: "Unconfirmed", tone: "needs" as const };
  return {
    label: locale === "ko" ? resolved.ko : resolved.en,
    tone: resolved.tone,
  };
}

export function agentReasonLabel(
  reason: string | null | undefined,
  locale: "ko" | "en",
): string | null {
  if (!reason) return null;
  if (!Object.hasOwn(AGENT_REASON_LABELS, reason)) {
    return locale === "ko" ? "확인 필요" : "Needs review";
  }
  const entry = AGENT_REASON_LABELS[reason];
  return entry
    ? locale === "ko"
      ? entry.ko
      : entry.en
    : locale === "ko"
      ? "확인 필요"
      : "Needs review";
}

export function canNavigateAgentTarget(
  target: SessionAgentTarget | null | undefined,
  _projectId?: string | null | undefined,
): boolean {
  if (!target) return false;
  if (target.type === "session" && "sessionId" in target && typeof target.sessionId === "string") {
    return target.sessionId.length > 0;
  }
  if (
    target.type === "task" &&
    "sessionId" in target &&
    "taskId" in target &&
    typeof target.sessionId === "string" &&
    typeof target.taskId === "string"
  ) {
    return target.sessionId.length > 0 && target.taskId.length > 0;
  }
  if (
    target.type === "teammate" &&
    "sessionId" in target &&
    "threadId" in target &&
    typeof target.sessionId === "string" &&
    typeof target.threadId === "string"
  ) {
    return target.sessionId.length > 0 && target.threadId.length > 0;
  }
  return false;
}

export function navigateAgentTarget(
  target: SessionAgentTarget | null | undefined,
  ctx: {
    readonly currentSessionId: string;
    readonly openChildThread: (sessionId: string, threadId: string, focusItemId?: string) => void;
    readonly openWorkTaskDetail: (sessionId: string, taskId: string) => void;
    readonly navigateToSession: (sessionId: string) => void;
    readonly navigateToTeammate: (sessionId: string, threadId: string, itemId?: string) => void;
  },
): void {
  if (!target) return;
  if (target.type === "teammate" && "sessionId" in target && "threadId" in target) {
    const sid = typeof target.sessionId === "string" ? target.sessionId : "";
    const tid = typeof target.threadId === "string" ? target.threadId : "";
    const itemId =
      "itemId" in target && typeof target.itemId === "string" && target.itemId.length > 0
        ? target.itemId
        : undefined;
    if (!sid || !tid) return;
    if (itemId || sid !== ctx.currentSessionId) {
      ctx.navigateToTeammate(sid, tid, itemId);
    }
    ctx.openChildThread(sid, tid, itemId);
    return;
  }
  if (target.type === "session" && "sessionId" in target && typeof target.sessionId === "string") {
    if (target.sessionId) {
      ctx.navigateToSession(target.sessionId);
    }
    return;
  }
  if (
    target.type === "task" &&
    "sessionId" in target &&
    "taskId" in target &&
    typeof target.sessionId === "string" &&
    typeof target.taskId === "string"
  ) {
    if (!target.sessionId || !target.taskId) return;
    if (target.sessionId !== ctx.currentSessionId) {
      ctx.navigateToSession(target.sessionId);
    }
    ctx.openWorkTaskDetail(target.sessionId, target.taskId);
  }
}

export type SessionAgentsLoadMoreOutcome =
  | { readonly kind: "aborted" }
  | { readonly kind: "capability_unavailable" }
  | { readonly kind: "revision_changed" }
  | {
      readonly kind: "appended";
      readonly items: readonly SessionAgentItem[];
      readonly nextCursor: string | null;
    }
  | { readonly kind: "stale_reloaded"; readonly revision: string }
  | { readonly kind: "invalid_cursor" }
  | { readonly kind: "error"; readonly message: string };

export async function executeSessionAgentsLoadMore(params: {
  readonly sessionId: string;
  readonly scope: SessionAgentScope;
  readonly cursor: string;
  readonly expectedRevision: string;
  readonly signal?: AbortSignal;
  readonly isActive: () => boolean;
  readonly fetchPage: (
    sessionId: string,
    opts: {
      readonly scope: SessionAgentScope;
      readonly limit: number;
      readonly cursor: string;
    },
    signal?: AbortSignal,
  ) => Promise<SessionAgentsResponse | null>;
  readonly refetchFirstPage: () => Promise<{ readonly revision?: string } | null | undefined>;
}): Promise<SessionAgentsLoadMoreOutcome> {
  if (!params.isActive() || params.signal?.aborted) {
    return { kind: "aborted" };
  }
  try {
    const next = await params.fetchPage(
      params.sessionId,
      { scope: params.scope, limit: PAGE_LIMIT, cursor: params.cursor },
      params.signal,
    );
    if (!params.isActive() || params.signal?.aborted) {
      return { kind: "aborted" };
    }
    if (!next) {
      return { kind: "capability_unavailable" };
    }
    if (next.revision !== params.expectedRevision) {
      return { kind: "revision_changed" };
    }
    return { kind: "appended", items: next.items, nextCursor: next.nextCursor };
  } catch (error) {
    if (!params.isActive() || params.signal?.aborted) {
      return { kind: "aborted" };
    }
    if (error instanceof SessionAgentsApiError && error.code === "agents_cursor_stale") {
      const refreshed = await params.refetchFirstPage();
      if (!params.isActive() || params.signal?.aborted) {
        return { kind: "aborted" };
      }
      return { kind: "stale_reloaded", revision: refreshed?.revision ?? "" };
    }
    if (error instanceof SessionAgentsApiError && error.code === "invalid_cursor") {
      return { kind: "invalid_cursor" };
    }
    return {
      kind: "error",
      message: error instanceof Error ? error.message : "",
    };
  }
}

type SessionAgentTab = SessionAgentScope | "unobserved";

function agentBotCharacterState(status: string) {
  if (status === "running") return "WORKING" as const;
  if (status === "waiting" || status === "blocked" || status === "unconfirmed") {
    return "NEEDS_YOU" as const;
  }
  if (status === "failed") return "BLOCKED" as const;
  if (status === "done") return "READY_TO_MERGE" as const;
  return "IDLE" as const;
}

function SessionAgentLiveDetail({
  sessionId,
  item,
  locale,
  locked,
  onBack,
  onExpandExternal,
  onClose,
}: {
  readonly sessionId: string;
  readonly item: SessionAgentItem;
  readonly locale: "ko" | "en";
  readonly locked: boolean;
  readonly onBack: () => void;
  readonly onExpandExternal?: () => void;
  readonly onClose: () => void;
}) {
  const isKo = locale === "ko";
  const client = useClient();
  const queryClient = useQueryClient();
  const [expandedModal, setExpandedModal] = useState(false);
  const [instruction, setInstruction] = useState("");
  const [sending, setSending] = useState(false);
  const [stoppingTask, setStoppingTask] = useState(false);
  const [localCommands, setLocalCommands] = useState<
    readonly { readonly id: string; readonly text: string }[]
  >([]);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [openedAt] = useState(() => Date.now());
  const parsedStartedAt = item.startedAt ? Date.parse(item.startedAt) : Number.NaN;
  const elapsedOriginMs = Number.isFinite(parsedStartedAt) ? parsedStartedAt : openedAt;
  const isRunning = item.status === "running" || item.status === "waiting";
  const now = useSecondClock(isRunning);
  const elapsedLabel = formatWorkingElapsed(Math.max(0, now - elapsedOriginMs));
  const st = agentStatusMeta(item.status, locale);
  const reason = agentReasonLabel(item.reason, locale);

  const targetSessionId =
    item.target && "sessionId" in item.target && typeof item.target.sessionId === "string"
      ? item.target.sessionId
      : sessionId;
  const targetThreadId =
    item.target?.type === "teammate" &&
    "threadId" in item.target &&
    typeof item.target.threadId === "string"
      ? item.target.threadId
      : null;
  const targetTaskId =
    item.target?.type === "task" &&
    "taskId" in item.target &&
    typeof item.target.taskId === "string"
      ? item.target.taskId
      : null;

  const transcript = useTranscriptsStore((s) => s.byId[targetSessionId]);
  const childThread = targetThreadId ? transcript?.threads[targetThreadId] : undefined;
  const parentItem =
    childThread?.parentItemId && transcript
      ? transcript.items[childThread.parentItemId]?.item
      : undefined;
  const subagentItem = parentItem?.kind === "subagent" ? parentItem : undefined;
  const {
    canStop: canStopSubagent,
    stopPhase,
    requestStop,
  } = useSubagentStop(targetSessionId, subagentItem);

  const liveEntries = (() => {
    const out: { readonly id: string; readonly text: string }[] = [];
    if (item.detail) out.push({ id: "detail", text: item.detail });
    if (transcript && targetThreadId && childThread) {
      for (const entry of threadItems(transcript, targetThreadId)) {
        const cur = entry.item;
        if (cur.kind === "assistant_message" && cur.text.trim()) {
          out.push({ id: `item:${cur.id}`, text: cur.text.trim() });
        } else if (cur.kind === "tool_call") {
          const toolSummary =
            cur.toolKind === "command"
              ? cur.command
              : cur.toolKind === "file_read"
                ? cur.path
                : cur.toolName;
          if (toolSummary) out.push({ id: `item:${cur.id}`, text: toolSummary });
        } else if (cur.kind === "notice" && cur.message.trim()) {
          out.push({ id: `item:${cur.id}`, text: cur.message.trim() });
        }
      }
    }
    if (out.length === 0) {
      out.push({
        id: "empty-status",
        text: isRunning
          ? isKo
            ? "실시간 작업 상태를 지켜보고 있어요."
            : "Watching live agent activity."
          : isKo
            ? "기록된 작업 요약이 여기에 표시돼요."
            : "Recorded task activity appears here.",
      });
    }
    return out;
  })();

  const writable = isRunning && !locked;
  const canStopHere =
    writable && (canStopSubagent || Boolean(targetTaskId) || item.target?.type === "session");

  const handleStop = async () => {
    if (canStopSubagent) {
      await requestStop();
      setFeedback(isKo ? "중지를 요청했어요." : "Stop requested.");
      return;
    }
    if (targetTaskId) {
      setStoppingTask(true);
      try {
        await pausePmWorkTask(sessionId, targetTaskId);
        void queryClient.invalidateQueries({ queryKey: pmWorkTasksKeys.list(sessionId) });
        void queryClient.invalidateQueries({ queryKey: sessionAgentsKey(sessionId) });
        setFeedback(isKo ? "작업 중지를 요청했어요." : "Task stop requested.");
      } catch (err) {
        toast.error(
          err instanceof Error ? err.message : isKo ? "중지하지 못했어요." : "Failed to stop.",
        );
      } finally {
        setStoppingTask(false);
      }
      return;
    }
    if (item.target?.type === "session" && targetSessionId) {
      setStoppingTask(true);
      try {
        await client.interrupt(targetSessionId);
        void queryClient.invalidateQueries({ queryKey: sessionAgentsKey(sessionId) });
        setFeedback(isKo ? "중지를 요청했어요." : "Stop requested.");
      } catch (err) {
        toast.error(
          err instanceof Error ? err.message : isKo ? "중지하지 못했어요." : "Failed to stop.",
        );
      } finally {
        setStoppingTask(false);
      }
    }
  };

  const handleSendInstruction = async () => {
    const trimmed = instruction.trim();
    if (!trimmed || !writable || sending) return;
    setSending(true);
    setFeedback(null);
    try {
      await client.sendMessage(targetSessionId, { text: trimmed, attachments: [] }, "queue");
      setLocalCommands((prev) => [
        ...prev,
        { id: `cmd:${Date.now()}:${prev.length}`, text: trimmed },
      ]);
      setInstruction("");
      setFeedback(isKo ? "추가 지시를 보냈어요." : "Follow-up sent.");
    } catch (err) {
      const msg =
        err instanceof Error ? err.message : isKo ? "지시를 보내지 못했어요." : "Failed to send.";
      setFeedback(msg);
      toast.error(msg);
    } finally {
      setSending(false);
    }
  };

  const detailTitle = item.title || item.role || item.key;

  const detailSurface = (inModal: boolean) => (
    <section
      data-testid={inModal ? "session-agent-detail-modal-body" : "session-agent-live-detail"}
      aria-label={detailTitle}
      className="flex h-full min-h-0 flex-1 flex-col bg-[var(--s1)]"
    >
      <header className="flex shrink-0 items-center gap-2 border-b border-[var(--line)] px-3 py-2.5">
        <button
          type="button"
          data-testid="session-agent-detail-back"
          aria-label={isKo ? "에이전트 목록으로 돌아가기" : "Back to agent list"}
          title={isKo ? "에이전트 목록으로 돌아가기" : "Back to agent list"}
          onClick={inModal ? () => setExpandedModal(false) : onBack}
          className="nara-focus-inset grid size-8 shrink-0 place-items-center rounded-[var(--r-sm)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] pointer-coarse:size-11"
        >
          <ArrowLeft className="size-4" aria-hidden="true" />
        </button>
        <BotCharacter
          seed={item.key}
          state={agentBotCharacterState(item.status)}
          size={28}
          ground="s1"
          showPip={isRunning}
        />
        <div className="min-w-0 flex-1">
          <div className="truncate text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
            {detailTitle}
          </div>
          <div className="truncate text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
            {isRunning
              ? `${st.label}${reason ? ` · ${reason}` : ""} · ${elapsedLabel}`
              : `${st.label}${reason ? ` · ${reason}` : ""}`}
          </div>
        </div>
        {canStopHere ? (
          <button
            type="button"
            data-testid="session-agent-detail-stop"
            aria-label={isKo ? "중지" : "Stop"}
            title={isKo ? "중지" : "Stop"}
            disabled={stoppingTask || stopPhase === "stopping"}
            onClick={() => void handleStop()}
            className="nara-focus-inset grid size-8 shrink-0 place-items-center rounded-[var(--r-sm)] bg-[color-mix(in_srgb,var(--failed)_14%,transparent)] text-[var(--failed)] hover:bg-[color-mix(in_srgb,var(--failed)_22%,transparent)] disabled:opacity-45 pointer-coarse:size-11"
          >
            <Square className="size-3.5 fill-current" aria-hidden="true" />
          </button>
        ) : null}
        {!inModal ? (
          <button
            type="button"
            data-testid="session-agent-detail-expand"
            aria-label={isKo ? "전체 열기" : "Expand"}
            title={isKo ? "전체 열기" : "Expand"}
            onClick={() => {
              if (onExpandExternal) {
                onExpandExternal();
              } else {
                setExpandedModal(true);
              }
            }}
            className="nara-focus-inset grid size-8 shrink-0 place-items-center rounded-[var(--r-sm)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] pointer-coarse:size-11"
          >
            <ArrowUpRight className="size-4" aria-hidden="true" />
          </button>
        ) : null}
        <button
          type="button"
          data-testid="session-agent-detail-close"
          aria-label={isKo ? "닫기" : "Close"}
          title={isKo ? "닫기" : "Close"}
          onClick={() => {
            if (inModal) {
              setExpandedModal(false);
            } else {
              onBack();
              onClose();
            }
          }}
          className="nara-focus-inset grid size-8 shrink-0 place-items-center rounded-[var(--r-sm)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] pointer-coarse:size-11"
        >
          <X className="size-4" aria-hidden="true" />
        </button>
      </header>

      <div
        role="log"
        aria-label={isKo ? "실시간 작업 기록" : "Live agent log"}
        data-testid="session-agent-detail-log"
        className="min-h-0 flex-1 space-y-2.5 overflow-y-auto px-3 py-3 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg)] scroll-thin"
      >
        {liveEntries.map((entry) => (
          <p key={entry.id} className="whitespace-pre-wrap break-words">
            {entry.text}
          </p>
        ))}
        {localCommands.map((cmd) => (
          <p
            key={cmd.id}
            className="border-t border-[var(--line)] pt-2 font-medium text-[var(--fg2)]"
          >
            {isKo ? `추가 지시 · ${cmd.text}` : `Follow-up · ${cmd.text}`}
          </p>
        ))}
      </div>

      <div className="shrink-0 border-t border-[var(--line)] px-3 py-2.5">
        {feedback ? (
          <p role="status" className="mb-1.5 text-[length:var(--t-3xs)] text-[var(--fg2)]">
            {feedback}
          </p>
        ) : null}
        {writable ? (
          <form
            data-testid="session-agent-detail-composer"
            className="flex items-center gap-1.5"
            onSubmit={(event) => {
              event.preventDefault();
              void handleSendInstruction();
            }}
          >
            <input
              type="text"
              value={instruction}
              onChange={(e) => setInstruction(e.target.value)}
              placeholder={isKo ? "추가 지시 보내기" : "Send follow-up instruction"}
              aria-label={isKo ? "추가 지시" : "Follow-up instruction"}
              data-testid="session-agent-detail-input"
              disabled={sending}
              className="nara-focus-inset h-9 min-w-0 flex-1 rounded-[var(--r-md)] border border-[var(--line-2)] bg-[var(--bg)] px-2.5 text-xs text-[var(--fg)] placeholder:text-[var(--fg4)]"
            />
            <Button
              type="submit"
              size="sm"
              variant="action"
              data-testid="session-agent-detail-send"
              disabled={sending || !instruction.trim()}
            >
              <Send className="size-3.5" aria-hidden="true" />
              <span>{isKo ? "보내기" : "Send"}</span>
            </Button>
          </form>
        ) : (
          <p
            data-testid="session-agent-detail-readonly"
            className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
          >
            {isKo ? "관찰 전용 · 작업 기록만 볼 수 있어요." : "Read-only · live activity log only."}
          </p>
        )}
      </div>
    </section>
  );

  return (
    <>
      {detailSurface(false)}
      <Dialog open={expandedModal} onOpenChange={setExpandedModal}>
        <DialogContent className="h-[80dvh] max-w-2xl overflow-hidden p-0">
          <DialogHeader className="sr-only">
            <DialogTitle>{detailTitle}</DialogTitle>
            <DialogDescription>{st.label}</DialogDescription>
          </DialogHeader>
          {detailSurface(true)}
        </DialogContent>
      </Dialog>
    </>
  );
}

export function SessionAgentsPanel({
  sessionId,
  onClosePanel,
}: {
  readonly sessionId: string;
  readonly onClosePanel?: () => void;
}) {
  const { lang } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const session = useSession(sessionId);
  const capabilities = useCapabilities();
  const providers = useCachedProviders();
  const offline = useClientDisconnected();
  const openChildThread = useLayoutStore((s) => s.openChildThread);
  const openWorkTaskDetail = useLayoutStore((s) => s.openWorkTaskDetail);
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const agentsCapable = isCapabilityAvailable(capabilities, "sessions.agents");

  const [tab, setTab] = useState<SessionAgentTab>("active");
  const scope: SessionAgentScope = tab === "past" ? "past" : "active";
  const [selectedAgentKey, setSelectedAgentKey] = useState<string | null>(null);
  const [extraPages, setExtraPages] = useState<{
    readonly key: string;
    readonly items: readonly SessionAgentItem[];
    readonly nextCursor: string | null;
  } | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);
  const [cursorNotice, setCursorNotice] = useState<{
    readonly key: string;
    readonly tone: "info" | "error";
    readonly text: string;
  } | null>(null);

  const enabled = Boolean(
    sessionId && agentsCapable && client.kind === "http" && !hostOriginExpired,
  );
  const mountedRef = useRef(true);
  const enabledRef = useRef(enabled);
  enabledRef.current = enabled;
  const activeScopeKey = `${sessionId}:${scope}:${client.kind}`;
  const activeScopeKeyRef = useRef(activeScopeKey);
  activeScopeKeyRef.current = activeScopeKey;
  const loadMoreAbortRef = useRef<AbortController | null>(null);
  if (!enabled && loadMoreAbortRef.current) {
    loadMoreAbortRef.current.abort();
    loadMoreAbortRef.current = null;
  }
  const rootRef = useCallback((node: HTMLDivElement | null) => {
    mountedRef.current = node !== null;
    if (!node) {
      loadMoreAbortRef.current?.abort();
      loadMoreAbortRef.current = null;
    }
  }, []);

  const isAgentsCapableNow = useCallback(
    () =>
      isCapabilityAvailable(
        queryClient.getQueryData<Snapshot>(snapshotKey)?.capabilities,
        "sessions.agents",
      ),
    [queryClient],
  );

  const firstPageQuery = useQuery({
    queryKey: sessionAgentsKey(sessionId, scope),
    queryFn: async ({ signal }) => {
      if (!isAgentsCapableNow()) {
        return null;
      }
      const startGen = captureSessionAgentsGeneration(sessionId);
      const result = await fetchSessionAgents(
        sessionId,
        { scope, limit: PAGE_LIMIT },
        undefined,
        signal,
      );
      reconcileSessionAgentsRevision(queryClient, sessionId, startGen, result?.revision);
      return result;
    },
    enabled,
    staleTime: 10_000,
    retry: false,
  });

  const data: SessionAgentsResponse | null | undefined = firstPageQuery.data;
  const pageKey = `${sessionId}:${scope}:${data?.revision ?? ""}`;

  const activeExtra = extraPages?.key === pageKey ? extraPages : null;
  const visibleNotice = cursorNotice?.key === pageKey ? cursorNotice : null;

  const items: readonly SessionAgentItem[] = (() => {
    const base = data?.items ?? [];
    if (!activeExtra || activeExtra.items.length === 0) return base;
    const seen = new Set(base.map((entry) => entry.key));
    const merged = [...base];
    for (const entry of activeExtra.items) {
      if (seen.has(entry.key)) continue;
      seen.add(entry.key);
      merged.push(entry);
    }
    return merged;
  })();

  const nextCursor = activeExtra ? activeExtra.nextCursor : (data?.nextCursor ?? null);

  const handleLoadMore = useCallback(async () => {
    if (
      !enabledRef.current ||
      !isAgentsCapableNow() ||
      useConnectionStore.getState().hostOriginExpired ||
      !nextCursor ||
      loadingMore ||
      !data
    ) {
      return;
    }
    loadMoreAbortRef.current?.abort();
    const controller = new AbortController();
    loadMoreAbortRef.current = controller;
    const expectedScopeKey = activeScopeKeyRef.current;
    const currentKey = `${sessionId}:${scope}:${data.revision}`;
    const isStillActive = () =>
      mountedRef.current &&
      enabledRef.current &&
      isAgentsCapableNow() &&
      !useConnectionStore.getState().hostOriginExpired &&
      activeScopeKeyRef.current === expectedScopeKey &&
      loadMoreAbortRef.current === controller &&
      !controller.signal.aborted;
    setLoadingMore(true);
    setCursorNotice(null);
    try {
      const outcome = await executeSessionAgentsLoadMore({
        sessionId,
        scope,
        cursor: nextCursor,
        expectedRevision: data.revision,
        signal: controller.signal,
        isActive: isStillActive,
        fetchPage: (sid, opts, signal) => fetchSessionAgents(sid, opts, undefined, signal),
        refetchFirstPage: async () => (await firstPageQuery.refetch()).data,
      });
      if (!isStillActive() || outcome.kind === "aborted") {
        return;
      }
      if (outcome.kind === "capability_unavailable") {
        setExtraPages(null);
        setCursorNotice(null);
        queryClient.setQueryData(sessionAgentsKey(sessionId, scope), null);
        void queryClient.invalidateQueries({ queryKey: sessionAgentsKey(sessionId) });
        return;
      }
      if (outcome.kind === "revision_changed") {
        setExtraPages(null);
        await queryClient.invalidateQueries({ queryKey: sessionAgentsKey(sessionId) });
        return;
      }
      if (outcome.kind === "appended") {
        setExtraPages((prev) => ({
          key: currentKey,
          items: [...(prev?.key === currentKey ? prev.items : []), ...outcome.items],
          nextCursor: outcome.nextCursor,
        }));
        return;
      }
      if (outcome.kind === "stale_reloaded") {
        setExtraPages(null);
        setCursorNotice({
          key: `${sessionId}:${scope}:${outcome.revision}`,
          tone: "info",
          text:
            locale === "ko"
              ? "목록이 바뀌어 처음부터 다시 불러왔어요."
              : "The list changed and was reloaded from the start.",
        });
        return;
      }
      if (outcome.kind === "invalid_cursor") {
        setExtraPages(null);
        setCursorNotice({
          key: currentKey,
          tone: "error",
          text:
            locale === "ko"
              ? "페이지 위치가 유효하지 않아 처음부터 다시 확인해 주세요."
              : "This page cursor is no longer valid. Reload to view the latest list.",
        });
        return;
      }
      setCursorNotice({
        key: currentKey,
        tone: "error",
        text:
          outcome.message ||
          (locale === "ko"
            ? "에이전트 목록을 더 불러오지 못했어요."
            : "Could not load more agents."),
      });
    } finally {
      if (loadMoreAbortRef.current === controller) {
        loadMoreAbortRef.current = null;
      }
      if (mountedRef.current) {
        setLoadingMore(false);
      }
    }
  }, [
    data,
    firstPageQuery,
    isAgentsCapableNow,
    loadingMore,
    locale,
    nextCursor,
    queryClient,
    scope,
    sessionId,
  ]);

  const handleOpenTarget = useCallback(
    (item: SessionAgentItem) => {
      navigateAgentTarget(item.target, {
        currentSessionId: sessionId,
        openChildThread,
        openWorkTaskDetail,
        navigateToSession: (targetSessionId) => {
          void navigate({ to: "/sessions/$sessionId", params: { sessionId: targetSessionId } });
        },
        navigateToTeammate: (targetSessionId, threadId, itemId) => {
          void navigate({
            to: "/sessions/$sessionId",
            params: { sessionId: targetSessionId },
            search: itemId ? { item: itemId, thread: threadId, threadItem: itemId } : {},
          });
        },
      });
    },
    [navigate, openChildThread, openWorkTaskDetail, sessionId],
  );

  if (!agentsCapable) {
    return null;
  }

  const unobserved = data ? isSessionAgentsUnobserved(data) : false;
  const counts = data?.counts ?? null;
  const taskCounts = data?.taskCounts ?? null;
  const projectId = data?.projectId ?? session?.projectId ?? null;
  const selectedItem = selectedAgentKey
    ? (items.find((entry) => entry.key === selectedAgentKey) ?? null)
    : null;

  if (selectedItem) {
    const canExternal = canNavigateAgentTarget(selectedItem.target, projectId);
    return (
      <div
        ref={rootRef}
        data-panel-scroll="agents"
        data-testid="session-agents-panel"
        className="flex min-h-0 flex-1 flex-col"
      >
        <SessionAgentLiveDetail
          key={selectedItem.key}
          sessionId={sessionId}
          item={selectedItem}
          locale={locale}
          locked={offline || viewOnly}
          onBack={() => setSelectedAgentKey(null)}
          onExpandExternal={canExternal ? () => handleOpenTarget(selectedItem) : undefined}
          onClose={() => {
            setSelectedAgentKey(null);
            onClosePanel?.();
          }}
        />
      </div>
    );
  }

  return (
    <div
      ref={rootRef}
      data-panel-scroll="agents"
      data-testid="session-agents-panel"
      className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3 scroll-thin"
    >
      <div className="flex items-center justify-between gap-2">
        <div
          role="tablist"
          aria-label={locale === "ko" ? "작업 중인 에이전트" : "Active agents"}
          className="inline-flex min-w-0 items-center gap-1 rounded-[var(--r-md)] bg-[var(--s2)] p-0.5"
        >
          <button
            type="button"
            role="tab"
            aria-selected={tab === "active"}
            data-testid="session-agents-scope-active"
            onClick={() => {
              loadMoreAbortRef.current?.abort();
              loadMoreAbortRef.current = null;
              setTab("active");
              setExtraPages(null);
              setCursorNotice(null);
            }}
            className={cn(
              "nara-focus-inset rounded-[var(--r-sm)] px-2 py-1 text-[length:var(--t-2xs)] font-medium transition-colors",
              tab === "active"
                ? "bg-[var(--paper,var(--background))] text-[var(--fg)] shadow-xs"
                : "text-[var(--fg3)] hover:text-[var(--fg)]",
            )}
          >
            {locale === "ko" ? "활성" : "Active"}
            {counts !== null && !unobserved ? (
              <span className="ml-1 tabular-nums text-[var(--fg2)]">{counts.active}</span>
            ) : null}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "past"}
            data-testid="session-agents-scope-past"
            onClick={() => {
              loadMoreAbortRef.current?.abort();
              loadMoreAbortRef.current = null;
              setTab("past");
              setExtraPages(null);
              setCursorNotice(null);
            }}
            className={cn(
              "nara-focus-inset rounded-[var(--r-sm)] px-2 py-1 text-[length:var(--t-2xs)] font-medium transition-colors",
              tab === "past"
                ? "bg-[var(--paper,var(--background))] text-[var(--fg)] shadow-xs"
                : "text-[var(--fg3)] hover:text-[var(--fg)]",
            )}
          >
            {locale === "ko" ? "이전" : "Past"}
            {counts !== null && !unobserved ? (
              <span className="ml-1 tabular-nums text-[var(--fg2)]">{counts.past}</span>
            ) : null}
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "unobserved"}
            data-testid="session-agents-scope-unobserved"
            onClick={() => {
              loadMoreAbortRef.current?.abort();
              loadMoreAbortRef.current = null;
              setTab("unobserved");
              setExtraPages(null);
              setCursorNotice(null);
            }}
            className={cn(
              "nara-focus-inset rounded-[var(--r-sm)] px-2 py-1 text-[length:var(--t-2xs)] font-medium transition-colors",
              tab === "unobserved"
                ? "bg-[var(--paper,var(--background))] text-[var(--fg)] shadow-xs"
                : "text-[var(--fg3)] hover:text-[var(--fg)]",
            )}
          >
            {locale === "ko" ? "관측 불가" : "Unobserved"}
          </button>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="xs"
          data-testid="session-agents-refresh"
          onClick={() => {
            if (
              !enabledRef.current ||
              !isAgentsCapableNow() ||
              useConnectionStore.getState().hostOriginExpired
            ) {
              return;
            }
            loadMoreAbortRef.current?.abort();
            loadMoreAbortRef.current = null;
            setExtraPages(null);
            setCursorNotice(null);
            void firstPageQuery.refetch();
          }}
          disabled={!enabled || firstPageQuery.isFetching}
          aria-label={locale === "ko" ? "새로고침" : "Refresh"}
        >
          <RefreshCw
            className={cn("size-3.5", firstPageQuery.isFetching && "animate-spin")}
            aria-hidden="true"
          />
        </Button>
      </div>

      {data && unobserved ? (
        <div
          role="status"
          data-testid="session-agents-observation-unobserved"
          className="space-y-1 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-2.5 py-2 text-[length:var(--t-2xs)] text-[var(--fg2)]"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="font-medium text-[var(--fg)]">
              {locale === "ko" ? "확인할 수 없음" : "Unconfirmed"}
            </span>
            <Badge tone="needs">
              {data.observation === "unsupported"
                ? locale === "ko"
                  ? "제공자 미지원"
                  : "Unsupported"
                : locale === "ko"
                  ? "관측 불가"
                  : "Unobservable"}
            </Badge>
          </div>
          <p className="text-[var(--fg3)]">
            {data.observation === "unsupported"
              ? locale === "ko"
                ? "이 제공자는 팀원 목록을 알려 주지 않아 전체 수를 확인할 수 없어요."
                : "This provider does not report teammate activity, so the total cannot be confirmed."
              : locale === "ko"
                ? "지금은 일부 에이전트 기록을 읽을 수 없어 전체 수를 확인할 수 없어요."
                : "Some agent activity cannot be read right now, so the total cannot be confirmed."}
          </p>
          {taskCounts !== null ? (
            <p data-testid="session-agents-task-counts" className="tabular-nums text-[var(--fg2)]">
              {locale === "ko"
                ? `작업 기록 · 진행 ${taskCounts.active} · 이전 ${taskCounts.past}${taskCounts.failed > 0 ? ` · 실패 ${taskCounts.failed}` : ""}`
                : `Tasks · Active ${taskCounts.active} · Past ${taskCounts.past}${taskCounts.failed > 0 ? ` · Failed ${taskCounts.failed}` : ""}`}
            </p>
          ) : null}
        </div>
      ) : null}

      {data && !unobserved && counts !== null && counts.total > 0 ? (
        <div
          data-testid="session-agents-summary-counts"
          className="flex flex-wrap items-center gap-2 text-[length:var(--t-3xs)] tabular-nums text-[var(--fg2)]"
        >
          <span>{locale === "ko" ? `전체 ${counts.total}` : `Total ${counts.total}`}</span>
          {counts.running > 0 ? (
            <span className="text-[var(--running,var(--go))]">
              {locale === "ko" ? `진행 ${counts.running}` : `Running ${counts.running}`}
            </span>
          ) : null}
          {counts.waiting > 0 ? (
            <span>{locale === "ko" ? `대기 ${counts.waiting}` : `Waiting ${counts.waiting}`}</span>
          ) : null}
          {counts.blocked > 0 ? (
            <span className="text-[var(--needs)]">
              {locale === "ko" ? `막힘 ${counts.blocked}` : `Blocked ${counts.blocked}`}
            </span>
          ) : null}
          {counts.done > 0 ? (
            <span>{locale === "ko" ? `완료 ${counts.done}` : `Done ${counts.done}`}</span>
          ) : null}
          {counts.failed > 0 ? (
            <span className="text-[var(--failed)]">
              {locale === "ko" ? `실패 ${counts.failed}` : `Failed ${counts.failed}`}
            </span>
          ) : null}
          {counts.cancelled > 0 ? (
            <span>
              {locale === "ko" ? `취소됨 ${counts.cancelled}` : `Cancelled ${counts.cancelled}`}
            </span>
          ) : null}
          {counts.unconfirmed > 0 ? (
            <span className="text-[var(--needs)]">
              {locale === "ko"
                ? `확인할 수 없음 ${counts.unconfirmed}`
                : `Unconfirmed ${counts.unconfirmed}`}
            </span>
          ) : null}
        </div>
      ) : null}

      {visibleNotice ? (
        <div
          role={visibleNotice.tone === "error" ? "alert" : "status"}
          data-testid="session-agents-cursor-notice"
          className={cn(
            "flex items-center gap-1.5 rounded-[var(--r-md)] px-2.5 py-2 text-[length:var(--t-2xs)]",
            visibleNotice.tone === "error"
              ? "bg-[color-mix(in_srgb,var(--failed)_10%,transparent)] text-[var(--failed)]"
              : "bg-[var(--s2)] text-[var(--fg2)]",
          )}
        >
          <AlertCircle className="size-3.5 shrink-0" aria-hidden="true" />
          <span className="min-w-0 break-words">{visibleNotice.text}</span>
        </div>
      ) : null}

      {firstPageQuery.isError ? (
        <div
          role="alert"
          data-testid="session-agents-error"
          className="space-y-2 rounded-[var(--r-md)] border border-[color-mix(in_srgb,var(--failed)_30%,transparent)] bg-[color-mix(in_srgb,var(--failed)_8%,transparent)] p-3 text-[length:var(--t-2xs)] text-[var(--failed)]"
        >
          <p className="break-words">
            {firstPageQuery.error instanceof Error
              ? firstPageQuery.error.message
              : locale === "ko"
                ? "에이전트 목록을 불러오지 못했어요."
                : "Could not load the agent list."}
          </p>
          <Button
            type="button"
            variant="outline"
            size="xs"
            disabled={!enabled || firstPageQuery.isFetching}
            onClick={() => {
              if (
                !enabledRef.current ||
                !isAgentsCapableNow() ||
                useConnectionStore.getState().hostOriginExpired
              ) {
                return;
              }
              void firstPageQuery.refetch();
            }}
          >
            {locale === "ko" ? "다시 시도" : "Retry"}
          </Button>
        </div>
      ) : firstPageQuery.isPending && data === undefined ? (
        <p role="status" className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {locale === "ko" ? "에이전트 목록을 불러오고 있어요…" : "Loading agents…"}
        </p>
      ) : data === null ? (
        <p
          role="status"
          data-testid="session-agents-unavailable"
          className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-3 py-4 text-center text-[length:var(--t-2xs)] text-[var(--fg2)]"
        >
          {locale === "ko"
            ? "이 서버에서는 에이전트 목록을 지원하지 않아요."
            : "The agent list is unavailable on this server."}
        </p>
      ) : tab === "unobserved" && !unobserved ? (
        <div
          role="status"
          data-testid="session-agents-unobserved-tab-empty"
          className="space-y-2 border-t border-[var(--line)] py-4 text-center text-[length:var(--t-2xs)] text-[var(--fg3)]"
        >
          <p>
            {locale === "ko"
              ? "관측할 수 없는 에이전트 작업이 없어요."
              : "No unobservable agent activity right now."}
          </p>
          <Button
            type="button"
            variant="outline"
            size="xs"
            onClick={() => {
              setTab("active");
              void firstPageQuery.refetch();
            }}
          >
            {locale === "ko" ? "다시 확인" : "Recheck"}
          </Button>
        </div>
      ) : items.length === 0 ? (
        <p
          data-testid="session-agents-empty"
          className="border-t border-[var(--line)] px-3 py-4 text-center text-[length:var(--t-2xs)] text-[var(--fg3)]"
        >
          {unobserved
            ? locale === "ko"
              ? "표시할 수 있는 에이전트 기록이 없어요."
              : "No observable agent entries."
            : scope === "active"
              ? locale === "ko"
                ? "지금 일하는 에이전트가 없어요."
                : "No active agents right now."
              : locale === "ko"
                ? "이전 실행 기록이 없어요."
                : "No past agent runs."}
        </p>
      ) : (
        <ul data-testid="session-agents-list" className="divide-y divide-[var(--line)]">
          {items.map((item) => {
            const st = agentStatusMeta(item.status, locale);
            const reason = agentReasonLabel(item.reason, locale);
            const providerDisplay = item.provider
              ? (providers?.find((p) => p.id === item.provider)?.displayName ?? item.provider)
              : null;
            const accountBadge = item.accountLabel?.trim() || null;
            const hasUnobservedChildren = item.unobserved.includes("children");
            const subParts = [
              item.role ||
                (item.kind === "task"
                  ? locale === "ko"
                    ? "작업"
                    : "Task"
                  : locale === "ko"
                    ? "팀원"
                    : "Teammate"),
              st.label,
              item.model || providerDisplay,
              accountBadge,
              reason,
              hasUnobservedChildren
                ? locale === "ko"
                  ? "팀원 확인할 수 없음"
                  : "Teammates unconfirmed"
                : null,
            ].filter(Boolean);

            return (
              <li
                key={item.key}
                data-testid={`session-agent-row-${item.key}`}
                className={cn(item.parentKey && "pl-3")}
              >
                <button
                  type="button"
                  data-testid={`session-agent-open-${item.key}`}
                  data-status={item.status}
                  onClick={() => setSelectedAgentKey(item.key)}
                  className="nara-focus-inset flex w-full cursor-pointer items-center gap-2.5 px-1.5 py-2.5 text-left transition-colors hover:bg-[var(--hov)]"
                >
                  <BotCharacter
                    seed={item.key}
                    state={agentBotCharacterState(item.status)}
                    size={26}
                    ground="s1"
                    showPip={item.status === "running"}
                  />
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="flex min-w-0 items-center gap-1.5">
                      {item.provider ? (
                        <ProviderMark provider={item.provider} className="size-3.5 shrink-0" />
                      ) : null}
                      <span className="min-w-0 flex-1 truncate text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
                        {item.title || item.role || item.key}
                      </span>
                    </div>
                    <div className="truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {subParts.join(" · ")}
                    </div>
                  </div>
                  <ChevronRight className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                </button>
              </li>
            );
          })}
        </ul>
      )}

      {nextCursor && data !== null ? (
        <Button
          type="button"
          variant="outline"
          size="sm"
          data-testid="session-agents-load-more"
          onClick={() => void handleLoadMore()}
          disabled={!enabled || loadingMore}
          className="w-full"
        >
          {loadingMore
            ? locale === "ko"
              ? "불러오는 중…"
              : "Loading…"
            : locale === "ko"
              ? "더 보기"
              : "Load more"}
        </Button>
      ) : null}
    </div>
  );
}
