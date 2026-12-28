import type {
  Session,
  TranscriptSearchHit,
  TranscriptSearchRole,
  UiLanguage,
} from "@codeden/contracts";
import { onlineManager, useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState, useSyncExternalStore } from "react";
import { useConnectionStore } from "@/stores/connection";
import { isSessionUnread, type PersistedReadState } from "@/stores/session-read";
import { useClient } from "./api";
import { snapshotKey } from "./snapshot-inbox";

/** `value`, once it has stopped changing for `ms`. */
export function useDebouncedValue<T>(value: T, ms: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    if (ms <= 0) {
      setSettled(value);
      return;
    }
    const t = setTimeout(() => setSettled(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return ms <= 0 ? value : settled;
}

/** Which sessions a transcript search looks in. */
export type TranscriptSearchStatusFilter = "running" | "waiting" | "unread";

export function sessionMatchesSearchStatus(
  session: Session | undefined,
  status: TranscriptSearchStatusFilter | undefined,
  waitingIds: ReadonlySet<string>,
  readState: PersistedReadState,
): boolean {
  if (!status) return true;
  if (!session) return false;
  if (status === "running") return session.status === "running" || session.status === "starting";
  if (status === "waiting") return session.status === "waiting" || waitingIds.has(session.id);
  return isSessionUnread(session, undefined, readState);
}

export interface TranscriptSearchFilters {
  projectId?: string;
  role?: TranscriptSearchRole;
  /** False leaves out archived sessions (they are included by default). */
  includeArchived?: boolean;
  speaker?: "owner";
  status?: TranscriptSearchStatusFilter;
  provider?: string;
}

const subscribeOnline = (notify: () => void) => onlineManager.subscribe(notify);
const isOnline = () => onlineManager.isOnline();

function useSearchRequest(q: string, opts: TranscriptSearchFilters & { limit?: number }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const online = useSyncExternalStore(subscribeOnline, isOnline, isOnline);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const unauthorized = useConnectionStore((s) => s.auth === "unauthorized");
  const offline = !unauthorized && (!online || disconnected);
  const enabled = !offline && !unauthorized && q !== "";
  const { limit, projectId, role, includeArchived } = opts;
  const request = { q, limit, projectId, role, includeArchived };
  const search = async (signal: AbortSignal, cursor?: string) => {
    if (!cursor) {
      void queryClient.refetchQueries(
        { queryKey: snapshotKey, type: "active" },
        { cancelRefetch: false },
      );
      void queryClient.refetchQueries(
        { queryKey: ["session-record"], type: "active" },
        { cancelRefetch: false },
      );
    }
    const result = await client.searchTranscripts({ ...request, cursor });
    signal.throwIfAborted();
    return result;
  };
  return { unauthorized, offline, enabled, key: enabled ? request : null, search };
}

const searchFreshness = {
  gcTime: 0,
  staleTime: 0,
  refetchOnWindowFocus: true,
  refetchOnReconnect: true,
};
export function useTranscriptSearch(
  q: string,
  opts: TranscriptSearchFilters & { limit?: number; debounceMs?: number } = {},
) {
  const settled = useDebouncedValue(q.trim(), opts.debounceMs ?? 200);
  const { offline, unauthorized, enabled, key, search } = useSearchRequest(
    q.trim() === settled ? settled : "",
    opts,
  );
  const query = useQuery({
    queryKey: ["search", "transcripts", key],
    queryFn: ({ signal }) => search(signal),
    enabled,
    ...searchFreshness,
  });
  return {
    data: enabled && query.isSuccess && query.isFetchedAfterMount ? query.data : undefined,
    offline,
    unauthorized,
    error: query.error,
    /** Typing hasn't settled, or a search is running. */
    searching: q.trim() !== "" && (q.trim() !== settled || query.isFetching),
  };
}

/**
 * Every match for `q`, newest first, a page at a time (the results page): `loadMore` fetches
 * the next page while `hasMore`.
 */
export function useTranscriptSearchPages(
  q: string,
  opts: TranscriptSearchFilters & { limit: number },
) {
  const settled = q.trim();
  const { offline, unauthorized, enabled, key, search } = useSearchRequest(settled, opts);
  const query = useInfiniteQuery({
    queryKey: ["search", "transcripts", "pages", key],
    queryFn: ({ pageParam, signal }) => search(signal, pageParam),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.nextCursor ?? undefined,
    enabled,
    ...searchFreshness,
  });
  const pages =
    enabled && query.isSuccess && query.isFetchedAfterMount ? query.data.pages : undefined;
  return {
    /** Undefined until the first page arrives. */
    hits: pages?.flatMap((p) => p.hits),
    query: pages?.[0]?.query ?? settled,
    offline,
    unauthorized,
    error: query.error,
    searching: query.isFetching && !query.isFetchingNextPage,
    hasMore: Boolean(query.hasNextPage),
    loadingMore: query.isFetchingNextPage,
    loadMore: () => void query.fetchNextPage(),
  };
}

/**
 * Where a hit opens in its session (§13): `item` is the root-thread item to scroll to. For an
 * item inside a subagent's thread that is the subagent card, and `thread` and `threadItem` open
 * that thread beside it at the item itself.
 */
export function hitLinkSearch(
  hit: Pick<TranscriptSearchHit, "itemId" | "threadId" | "anchorItemId">,
): { item: string; thread?: string; threadItem?: string } {
  if (hit.anchorItemId === hit.itemId) return { item: hit.itemId };
  return { item: hit.anchorItemId, thread: hit.threadId, threadItem: hit.itemId };
}

/** What kind of transcript entry matched, in a word. */
export function hitKindLabel(
  hit: Pick<TranscriptSearchHit, "kind" | "toolKind">,
  lang: UiLanguage = "en",
): string {
  if (lang === "ko") {
    switch (hit.kind) {
      case "user_message":
        return "요청";
      case "assistant_message":
        return "답변";
      case "plan":
        return "계획";
      case "subagent":
        return "서브에이전트";
      case "user_question":
        return "질문";
      case "approval_request":
        return "승인";
      case "notice":
        return "알림";
      case "hook_run":
        return "훅";
      case "error":
        return "오류";
      case "tool_call":
        return hit.toolKind && Object.hasOwn(KO_TOOL_LABELS, hit.toolKind)
          ? (KO_TOOL_LABELS[hit.toolKind] ?? "도구")
          : "도구";
      default:
        return "항목";
    }
  }
  switch (hit.kind) {
    case "user_message":
      return "Prompt";
    case "assistant_message":
      return "Reply";
    case "plan":
      return "Plan";
    case "subagent":
      return "Subagent";
    case "user_question":
      return "Question";
    case "approval_request":
      return "Approval";
    case "notice":
      return "Notice";
    case "hook_run":
      return "Hook";
    case "error":
      return "Error";
    case "tool_call":
      return hit.toolKind && Object.hasOwn(TOOL_LABELS, hit.toolKind)
        ? (TOOL_LABELS[hit.toolKind] ?? "Tool")
        : "Tool";
    default:
      return "Item";
  }
}

const KO_TOOL_LABELS: Record<string, string> = {
  command: "명령",
  bash: "명령",
  file_edit: "편집",
  file_read: "읽기",
  search: "검색",
  web: "웹",
  mcp: "도구",
  browser: "브라우저",
  other: "도구",
};

const TOOL_LABELS: Record<string, string> = {
  command: "Command",
  bash: "Command",
  file_edit: "Edit",
  file_read: "Read",
  search: "Search",
  web: "Web",
  mcp: "Tool",
  browser: "Browser",
  other: "Tool",
};

/** "PM" and "Orchestrator" for role sessions; null for ordinary agent sessions. */
export function roleBadge(role: Session["role"]): string | null {
  if (role === "pm") return "PM";
  if (role === "orchestrator") return "Orchestrator";
  if (role === "worker") return "Worker";
  return null;
}
