import {
  type Capabilities,
  type CapabilityId,
  CapabilityUnavailableReason,
  capabilityState,
  type OwnerItemSource,
  type QuoteRef,
  RecallErrorCode,
  type RecallMemory,
  type RecallMemoryStatus,
  type StartSessionRequestInit,
  type UiLanguage,
} from "@codeden/contracts";
import {
  onlineManager,
  type QueryClient,
  skipToken,
  useInfiniteQuery,
  useQueries,
  useQuery,
} from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { useConnectionStore } from "@/stores/connection";
import { type CodeDenClient, useClient } from "./api";
import { ApiRequestError } from "./api/http";
import { useOptionalSnapshotData } from "./queries";

export const QUOTE_CAPABILITY: CapabilityId = "sessions.conversation_quote";
export const MEMORY_CAPABILITY: CapabilityId = "sessions.approved_recall";

export type RecallBlockReason =
  | "checking"
  | "offline"
  | "unauthorized"
  | "old_server"
  | "disabled"
  | "not_built"
  | "unsupported_platform"
  | "missing_dependency"
  | "readonly"
  | "revision_changed"
  | "request_failed"
  | Exclude<RecallErrorCode, "capability_unavailable" | "forbidden" | "unauthorized">;

export type RecallGate =
  | { ok: true; capability: CapabilityId }
  | { ok: false; reason: RecallBlockReason };

export interface RecallConnection {
  offline: boolean;
  unauthorized: boolean;
}

export function recallGate(
  capabilities: Capabilities | undefined,
  id: CapabilityId,
  connection: RecallConnection,
): RecallGate {
  if (connection.unauthorized) return { ok: false, reason: "unauthorized" };
  if (connection.offline) return { ok: false, reason: "offline" };
  if (capabilities === undefined) return { ok: false, reason: "old_server" };
  const state = capabilityState(capabilities, id);
  if (state.state === "available") return { ok: true, capability: id };
  return { ok: false, reason: state.reason };
}

export function recallErrorReason(error: unknown): RecallBlockReason {
  if (!(error instanceof ApiRequestError)) return "request_failed";
  if (error.status === 0) return "offline";
  if (error.status === 401 || error.code === "unauthorized") return "unauthorized";
  if (error.code === "capability_unavailable") {
    const reason = CapabilityUnavailableReason.safeParse(error.capabilityReason);
    return reason.success ? reason.data : "disabled";
  }
  if (error.code === "forbidden") return "readonly";
  const parsed = RecallSendErrorCode.safeParse(error.code);
  return parsed.success ? parsed.data : "request_failed";
}

const RecallSendErrorCode = RecallErrorCode.exclude([
  "capability_unavailable",
  "forbidden",
  "unauthorized",
]);

export type SentRecall = Pick<
  StartSessionRequestInit,
  "projectId" | "quoteRefs" | "excludeMemoryIds"
>;

export function isRecallSendError(error: unknown, sent: SentRecall): boolean {
  if (!(error instanceof ApiRequestError) || error.status === 0) return false;
  const quotes = Boolean(sent.quoteRefs?.length);
  const excludes = Boolean(sent.excludeMemoryIds?.length);
  if (!quotes && !excludes) return false;
  if (error.code === "capability_unavailable") {
    return (
      (quotes && error.capability === QUOTE_CAPABILITY) ||
      (excludes && error.capability === MEMORY_CAPABILITY)
    );
  }
  return RecallSendErrorCode.safeParse(error.code).success;
}

export interface RecallSendCheck {
  refs: readonly QuoteRef[];
  quoteGate: RecallGate;
  excludes: readonly string[];
  memoryGate: RecallGate;
  memoryState: "ready" | "loading" | "error";
}

export function recallSendBlock(check: RecallSendCheck): RecallBlockReason | null {
  if (check.excludes.length > 0 && check.memoryGate.ok) {
    if (check.memoryState === "loading") return "checking";
    if (check.memoryState === "error") return "request_failed";
  }
  return check.refs.length > 0 && !check.quoteGate.ok ? check.quoteGate.reason : null;
}

export async function verifyRecallForSend(
  client: CodeDenClient,
  queryClient: QueryClient,
  check: RecallSendCheck,
): Promise<RecallBlockReason | null> {
  const blocked = recallSendBlock(check);
  if (blocked || check.refs.length === 0) return blocked;
  const recall = client.recall;
  if (!recall) return "old_server";
  if (!onlineManager.isOnline() || useConnectionStore.getState().disconnected) return "offline";
  const results = check.refs.map(async (ref): Promise<RecallBlockReason | null> => {
    try {
      const source = await recall.source(ref.sessionId, ref.itemId);
      return sameRevision(ref, source) ? null : "revision_changed";
    } catch (error) {
      return recallErrorReason(error);
    }
  });
  for (const [index, ref] of check.refs.entries()) {
    const reason = await results[index];
    if (reason) {
      invalidateRecallSource(queryClient, ref);
      return reason;
    }
  }
  return null;
}

function invalidateRecallSource(queryClient: QueryClient, ref: QuoteRef): void {
  void queryClient.invalidateQueries({
    queryKey: ["recall", "source", ref.sessionId, ref.itemId],
    exact: true,
  });
}

export function invalidateRecallQueries(queryClient: QueryClient, sent: SentRecall): void {
  for (const ref of sent.quoteRefs ?? []) invalidateRecallSource(queryClient, ref);
  if (sent.projectId) {
    void queryClient.invalidateQueries({
      queryKey: ["recall", "memories", sent.projectId],
      exact: true,
    });
  }
}

export function sameMemoryRevision(memory: RecallMemory, source: OwnerItemSource): boolean {
  return (
    memory.sourceSessionId === source.sessionId &&
    memory.sourceItemId === source.itemId &&
    memory.contentRevision === source.contentRevision &&
    memory.contentSha256 === source.contentSha256
  );
}

function sameRevision(ref: QuoteRef, source: OwnerItemSource): boolean {
  return (
    ref.sessionId === source.sessionId &&
    ref.itemId === source.itemId &&
    ref.contentRevision === source.contentRevision &&
    ref.contentSha256 === source.contentSha256
  );
}

export function sendableExcludes(
  excluded: readonly string[] | undefined,
  planned: readonly string[] | undefined,
): string[] {
  if (!excluded?.length || !planned?.length) return [];
  const keep = new Set(planned);
  return [...new Set(excluded)].filter((id) => keep.has(id)).sort();
}

const subscribeOnline = (notify: () => void) => onlineManager.subscribe(notify);
const isOnline = () => onlineManager.isOnline();

function useRecallConnection(): RecallConnection {
  const online = useSyncExternalStore(subscribeOnline, isOnline, isOnline);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const unauthorized = useConnectionStore((s) => s.auth === "unauthorized");
  return { offline: !unauthorized && (!online || disconnected), unauthorized };
}

export function useRecallGate(id: CapabilityId): RecallGate {
  const snapshot = useOptionalSnapshotData(
    (s) => ({ loaded: true, capabilities: s.capabilities }),
    { loaded: false, capabilities: undefined },
  );
  const connection = useRecallConnection();
  const gate = recallGate(snapshot.capabilities, id, connection);
  if (!snapshot.loaded && !gate.ok && gate.reason === "old_server") {
    return { ok: false, reason: "checking" };
  }
  return gate;
}

export interface OwnerSearchFilters {
  projectId?: string;
  includeArchived?: boolean;
}

export function useOwnerSearchPages(q: string, filters: OwnerSearchFilters, enabled: boolean) {
  const client = useClient();
  const query = q.trim();
  const on = enabled && query !== "" && client.recall !== undefined;
  const key = { q: query, projectId: filters.projectId, includeArchived: filters.includeArchived };
  const result = useInfiniteQuery({
    queryKey: ["recall", "owner-search", on ? key : null],
    queryFn: async ({ pageParam }) => {
      if (!client.recall) throw new ApiRequestError(404, "not_found", "recall unsupported");
      return client.recall.searchOwner({
        q: query,
        projectId: filters.projectId,
        includeArchived: filters.includeArchived,
        cursor: pageParam,
        limit: 50,
      });
    },
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.nextCursor ?? undefined,
    enabled: on,
    gcTime: 0,
    staleTime: 0,
    retry: false,
  });
  const pages = on && result.isSuccess ? result.data.pages : undefined;
  return {
    hits: pages?.flatMap((p) => p.hits),
    error: on ? result.error : null,
    hasMore: Boolean(result.hasNextPage),
    loadingMore: result.isFetchingNextPage,
    loadMore: () => void result.fetchNextPage(),
  };
}

export function useOwnerSource(sessionId: string, itemId: string) {
  const client = useClient();
  const quoteGate = useRecallGate("sessions.conversation_quote");
  const on = quoteGate.ok && client.recall !== undefined;
  const source = useQuery({
    queryKey: ["recall", "source", sessionId, itemId],
    queryFn: on
      ? () => {
          if (!client.recall) throw new ApiRequestError(404, "not_found", "recall unsupported");
          return client.recall.source(sessionId, itemId);
        }
      : skipToken,
    enabled: on,
    gcTime: 0,
    staleTime: 0,
    retry: false,
  });
  return { quoteGate, source };
}

export type QuoteCheck =
  | { ref: QuoteRef; state: "loading" }
  | { ref: QuoteRef; state: "ok"; source: OwnerItemSource }
  | { ref: QuoteRef; state: "blocked"; reason: RecallBlockReason };

export function useQuoteChecks(refs: readonly QuoteRef[]): QuoteCheck[] {
  const client = useClient();
  const gate = useRecallGate("sessions.conversation_quote");
  const on = gate.ok && client.recall !== undefined;
  const results = useQueries({
    queries: refs.map((ref) => ({
      queryKey: ["recall", "source", ref.sessionId, ref.itemId],
      queryFn: on
        ? () => {
            if (!client.recall) throw new ApiRequestError(404, "not_found", "recall unsupported");
            return client.recall.source(ref.sessionId, ref.itemId);
          }
        : skipToken,
      enabled: on,
      gcTime: 0,
      staleTime: 0,
      retry: false,
    })),
  });
  return refs.map((ref, i): QuoteCheck => {
    if (!gate.ok) return { ref, state: "blocked", reason: gate.reason };
    const result = results[i];
    if (!result || result.isPending) return { ref, state: "loading" };
    if (result.isError) return { ref, state: "blocked", reason: recallErrorReason(result.error) };
    if (!sameRevision(ref, result.data)) {
      return { ref, state: "blocked", reason: "revision_changed" };
    }
    return { ref, state: "ok", source: result.data };
  });
}

export function useRecallMemories(projectId?: string) {
  const client = useClient();
  const gate = useRecallGate("sessions.approved_recall");
  const on = gate.ok && client.recall !== undefined;
  const memories = useQuery({
    queryKey: ["recall", "memories", projectId ?? null],
    queryFn: on
      ? () => {
          if (!client.recall) throw new ApiRequestError(404, "not_found", "recall unsupported");
          return client.recall.listMemories(projectId ? { projectId } : {});
        }
      : skipToken,
    enabled: on,
    gcTime: 0,
    staleTime: 0,
    retry: false,
  });
  return { gate, memories };
}

export interface RecallCopy {
  ownerOnly: string;
  ownerOnlyHint: string;
  author: string;
  showSource: string;
  hideSource: string;
  sourceLoading: string;
  revision: (n: number) => string;
  quoteOnce: string;
  quoteOnceHint: string;
  remember: string;
  rememberConfirmTitle: string;
  rememberConfirmBody: string;
  rememberConfirm: string;
  cancel: string;
  remembered: string;
  rememberedDuplicate: string;
  quoteBannerTitle: string;
  quoteBannerNote: string;
  removeQuote: string;
  sendBlocked: string;
  memoriesTitle: string;
  memoriesHint: string;
  memoriesEmpty: string;
  excludeOnce: string;
  includeAgain: string;
  excludedOnce: string;
  excludedChecking: string;
  excludedUnchecked: string;
  skipped: string;
  manage: string;
  settingsTitle: string;
  settingsHint: string;
  settingsEmpty: string;
  revoke: string;
  revokeConfirm: string;
  revoked: string;
  revokedNote: string;
  approvedAt: string;
  status: Record<RecallMemoryStatus, string>;
  unavailable: string;
  reasons: Record<RecallBlockReason, string>;
}

const KO: RecallCopy = {
  ownerOnly: "내 지시만",
  ownerOnlyHint: "내가 직접 보낸 메시지만 찾습니다",
  author: "나(소유자)",
  showSource: "원문 확인",
  hideSource: "원문 닫기",
  sourceLoading: "원문을 서버에서 다시 읽는 중",
  revision: (n) => `판 ${n}`,
  quoteOnce: "이번만 인용",
  quoteOnceHint: "새 대화의 이번 요청에만 참고 자료로 넣습니다. 기억으로 저장하지 않습니다.",
  remember: "다음 대화에서도 사용",
  rememberConfirmTitle: "이 문장을 다음 새 대화에서도 사용할까요?",
  rememberConfirmBody:
    "이 프로젝트에서 새로 시작하는 대화의 첫 요청에 한 번 참고 자료로 들어갑니다. 설정 → 기억에서 언제든 철회할 수 있습니다.",
  rememberConfirm: "승인",
  cancel: "취소",
  remembered: "다음 대화에서도 사용하도록 승인했습니다",
  rememberedDuplicate: "이미 승인한 문장입니다",
  quoteBannerTitle: "이번만 인용",
  quoteBannerNote: "이 요청에만 참고 자료로 들어가고 기억으로 저장되지 않습니다.",
  removeQuote: "인용 빼기",
  sendBlocked: "새 대화를 시작할 수 없습니다",
  memoriesTitle: "이번 새 대화에 들어갈 기억",
  memoriesHint: "승인한 기억이 첫 요청에 한 번 참고 자료로 들어갑니다.",
  memoriesEmpty: "들어갈 기억이 없습니다",
  excludeOnce: "이번에는 빼기",
  includeAgain: "다시 넣기",
  excludedOnce: "이번에는 뺌",
  excludedChecking: "뺀 기억을 확인하는 중입니다. 확인이 끝나면 보낼 수 있습니다.",
  excludedUnchecked: "뺀 기억을 확인하지 못해 전송을 막았습니다. 다시 시도해 주세요.",
  skipped: "제외됨",
  manage: "기억 관리",
  settingsTitle: "승인한 기억",
  settingsHint:
    "다음 대화에서도 사용하도록 승인한 문장입니다. 철회하면 원래 대화는 남고 이후 새 대화에는 들어가지 않습니다.",
  settingsEmpty: "승인한 기억이 없습니다",
  revoke: "철회",
  revokeConfirm: "철회 확인",
  revoked: "철회했습니다",
  revokedNote: "이미 보낸 요청에서는 회수되지 않습니다.",
  approvedAt: "승인",
  status: {
    active: "사용 중",
    revoked: "철회됨",
    superseded: "대체됨",
    invalidated: "무효",
  },
  unavailable: "사용할 수 없음",
  reasons: {
    checking: "서버 기능을 확인하는 중입니다",
    offline: "서버와 연결이 끊겨 확인할 수 없습니다",
    unauthorized: "다시 로그인해야 합니다",
    old_server: "이 서버는 이 기능을 지원하지 않습니다(구형 서버)",
    disabled: "서버에서 이 기능이 꺼져 있습니다",
    not_built: "이 서버에는 이 기능이 없습니다",
    unsupported_platform: "이 플랫폼에서는 지원하지 않습니다",
    missing_dependency: "서버에 필요한 구성 요소가 없습니다",
    readonly: "읽기 전용 연결에서는 바꿀 수 없습니다",
    revision_changed: "원문이 바뀌었습니다. 다시 선택하세요",
    request_failed: "요청을 처리하지 못했습니다",
    source_revision_mismatch: "원문이 바뀌었습니다. 다시 선택하세요",
    source_item_not_found: "원문이 삭제됐거나 찾을 수 없습니다",
    approval_revoked: "승인이 철회됐습니다",
    idempotency_key_conflict: "같은 요청 키로 다른 내용을 보냈습니다",
    cross_scope_recall_forbidden: "다른 프로젝트나 공개 범위로는 가져갈 수 없습니다",
    recall_budget_exceeded: "인용 한도를 넘었습니다. 줄여서 다시 선택하세요",
    recall_permission_denied: "이 원문을 쓸 권한이 없습니다",
    recall_memory_not_found: "기억을 찾을 수 없습니다",
  },
};

const EN: RecallCopy = {
  ownerOnly: "My instructions",
  ownerOnlyHint: "Only messages you sent yourself",
  author: "You (owner)",
  showSource: "Check original",
  hideSource: "Close original",
  sourceLoading: "Reading the original from the server",
  revision: (n) => `rev ${n}`,
  quoteOnce: "Quote this time only",
  quoteOnceHint: "Added as reference to this request of a new chat only. Not saved as memory.",
  remember: "Use in next chats too",
  rememberConfirmTitle: "Use this exact sentence in next new chats?",
  rememberConfirmBody:
    "It goes once into the first request of each new chat in this project. Revoke it any time in Settings → Memory.",
  rememberConfirm: "Approve",
  cancel: "Cancel",
  remembered: "Approved for next chats",
  rememberedDuplicate: "Already approved",
  quoteBannerTitle: "Quoted this time only",
  quoteBannerNote: "Reference for this request only; not saved as memory.",
  removeQuote: "Remove quote",
  sendBlocked: "This chat can't start yet",
  memoriesTitle: "Memory for this new chat",
  memoriesHint: "Approved memory goes once into the first request as reference.",
  memoriesEmpty: "No memory will be added",
  excludeOnce: "Leave out this time",
  includeAgain: "Include again",
  excludedOnce: "Left out this time",
  excludedChecking: "Checking the memory you left out. You can send once that finishes.",
  excludedUnchecked:
    "Sending is paused because the memory you left out couldn't be checked. Try again.",
  skipped: "Skipped",
  manage: "Manage memory",
  settingsTitle: "Approved memory",
  settingsHint:
    "Sentences you approved for next chats. Revoking keeps the original chat and keeps it out of later new chats.",
  settingsEmpty: "No approved memory",
  revoke: "Revoke",
  revokeConfirm: "Confirm revoke",
  revoked: "Revoked",
  revokedNote: "Requests already sent are not recalled.",
  approvedAt: "Approved",
  status: {
    active: "Active",
    revoked: "Revoked",
    superseded: "Superseded",
    invalidated: "Invalid",
  },
  unavailable: "Unavailable",
  reasons: {
    checking: "Checking what the server supports",
    offline: "Disconnected from the server",
    unauthorized: "Sign in again",
    old_server: "This server doesn't support it (older server)",
    disabled: "Turned off on the server",
    not_built: "This server doesn't include it",
    unsupported_platform: "Not supported on this platform",
    missing_dependency: "The server is missing a dependency",
    readonly: "Read-only connections can't change it",
    revision_changed: "The original changed. Select it again",
    request_failed: "The request failed",
    source_revision_mismatch: "The original changed. Select it again",
    source_item_not_found: "The original was deleted or can't be found",
    approval_revoked: "The approval was revoked",
    idempotency_key_conflict: "Different content was sent with the same request key",
    cross_scope_recall_forbidden: "Can't be taken to another project or visibility scope",
    recall_budget_exceeded: "Over the quote budget. Select less",
    recall_permission_denied: "You can't use this original",
    recall_memory_not_found: "Memory not found",
  },
};

export function getRecallCopy(lang: UiLanguage): RecallCopy {
  return lang === "ko" ? KO : EN;
}
