import {
  type ContextHandoffRequest,
  describeUnpushedWork,
  type HandoffSessionRequest,
  isEverydaySession,
  type Session,
  type Snapshot,
  type UnpushedWork,
} from "@codeden/contracts";
import { type QueryClient, useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useRouter } from "@tanstack/react-router";
import { useRef } from "react";
import { toast } from "sonner";
import { applySession } from "@/components/composer/session-account";
import { usageKeys } from "@/components/usage/api";
import { useConnectionStore } from "@/stores/connection";
import { useFailoverNoticesStore } from "@/stores/failover-notices";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useTurnBookmarksStore } from "@/stores/turn-bookmarks";
import { useUiStore } from "@/stores/ui";
import {
  type ArchiveSessionResult,
  type ArchiveWorktreeCleanupOutcome,
  type CodeDenClient,
  useClient,
} from "./api";
import { ApiRequestError } from "./api/http";
import {
  type ArchiveConnectionGuard,
  captureArchiveConnectionGuard,
  hasArchiveAuthContextChanged,
  hasArchiveServerSwitched,
  isArchiveServerIdentityCertain,
} from "./api/http-orchestration";
import { isCapabilityAvailable, useCapabilities } from "./capabilities";
import { copyWithFeedback, notifyCopyFailed } from "./copy";
import { saveJson, saveMarkdown } from "./download";
import { isReadOnlyChat } from "./fork-origin";
import { isActive } from "./format";
import { t, useI18n } from "./i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
  useClientDisconnected,
} from "./offline-guard";
import { platform } from "./platform";
import {
  sessionRecordKey,
  snapshotKey,
  useProject,
  useProjectArchived,
  useSnapshotData,
} from "./queries";
import {
  canReview,
  canStop,
  forkBlocked,
  forkSupported,
  notARepoReason,
  useHandoffBlocked,
  useReviewBlocked,
} from "./session-availability";
import { isActiveConversation } from "./session-filter";
import { clearSnapshotCoalesce } from "./snapshot-coalesce";
import { withArchivedSession, withDeletedSession } from "./snapshot-reducer";
import { useWriteBlockedReason, VIEW_ONLY_CHANGE_REASON } from "./view-only";
import {
  canReviewPreservedWorktree,
  describeWorktreePreservationReason,
} from "./worktree-preservation";

export {
  canReview,
  canStop,
  forkBlocked,
  forkSupported,
  handoffBlocked,
  NOT_A_REPO_ACTION_REASON,
  reviewBlocked,
  useHandoffBlocked,
  useReviewBlocked,
  useTurnCount,
} from "./session-availability";

/**
 * Hand a session off (§9): a new session on the chosen provider with this one's code and a
 * brief of its work, then open it. Writing the brief can take a moment (the utility model
 * summarises the work), so a loading toast shows meanwhile.
 */
export function useHandoffSession(session: Session) {
  const client = useClient();
  const navigate = useNavigate();
  const providers = useSnapshotData((s) => s.runner.providers, []);
  return useMutation({
    mutationFn: (req: HandoffSessionRequest) => client.handoffSession(session.id, req),
    onMutate: () => ({ toastId: toast.loading("Writing the handoff brief…") }),
    onSuccess: ({ sessionId }, req, context) => {
      useFailoverNoticesStore.getState().clearFailedHandoff(session.id);
      const name = providers.find((p) => p.id === req.provider)?.displayName ?? req.provider;
      toast.success(`Continued in a new ${name} session`, {
        id: context?.toastId,
        description:
          "It has this session's code and a brief of the work. This session is unchanged.",
      });
      void navigate({ to: "/sessions/$sessionId", params: { sessionId } });
    },
    onError: (error, req, context) => {
      const errMsg = message(error);
      useFailoverNoticesStore.getState().setFailedHandoff(session.id, req, errMsg);
      toast.error(errMsg, { id: context?.toastId });
    },
  });
}

const CONTEXT_HANDOFF_ERROR_MESSAGES_KO: Record<string, string> = {
  handoff_no_change: "현재 대화의 제공자·모델·계정과 같아 바꿀 내용이 없어요.",
  secret_detected:
    "메모에 비밀 값이나 인증 정보가 들어 있어 전달할 수 없어요. 민감한 내용을 지우고 다시 시도하세요.",
  readonly_forbidden: "읽기 전용 기기에서는 컨텍스트를 인계할 수 없어요.",
  forbidden: "이 기기에서는 컨텍스트를 인계할 권한이 없어요.",
  account_provider_mismatch: "고른 계정이 선택한 제공자와 맞지 않아요. 계정을 다시 골라 주세요.",
  mobile_account_switch_forbidden:
    "모바일·원격 기기에서는 이 대화의 제공자나 계정을 바꿀 수 없도록 잠겨 있어요.",
  session_archived: "보관된 대화에서는 컨텍스트를 인계할 수 없어요.",
  project_archived: "보관된 프로젝트에서는 컨텍스트를 인계할 수 없어요.",
  turn_running: "진행 중인 작업이 끝난 뒤 컨텍스트를 인계해 주세요.",
  session_read_only: "읽기 전용 대화에서는 컨텍스트를 인계할 수 없어요.",
  af_session_unsupported: "개발 작업 실행 세션은 같은 대화 인계를 지원하지 않아요.",
  provider_disabled: "선택한 제공자가 꺼져 있어요. 설정 → 프로바이더와 계정에서 먼저 켜 주세요.",
  provider_update_in_progress: "선택한 제공자가 업데이트 중이에요. 잠시 뒤 다시 시도해 주세요.",
  unknown_provider: "지원하지 않는 제공자예요.",
  invalid_request: "인계 요청 값이 올바르지 않아요. 입력을 확인해 주세요.",
  provider_account_not_found: "고른 계정을 찾지 못했어요. 계정 목록을 새로고침해 주세요.",
  account_unavailable: "고른 계정이 비활성화되었거나 보관되어 사용할 수 없어요.",
  account_selection_required:
    "이 제공자에 활성 계정이 여러 개 있어요. 사용할 계정을 직접 선택해 주세요.",
  account_identity_unverified:
    "선택한 계정의 신원이 아직 확인되지 않았어요. 계정 설정에서 확인을 마쳐 주세요.",
  account_login_required: "선택한 계정에 다시 로그인해야 해요.",
  account_multi_login_unsupported: "이 제공자는 복수 계정 분리를 지원하지 않아요.",
  model_not_allowed: "현재 정책에서 허용되지 않은 모델이에요. 다른 모델을 선택해 주세요.",
  provider_not_allowed: "현재 정책에서 허용되지 않은 제공자예요.",
  policy_denied: "현재 정책에서 허용되지 않은 제공자·모델·계정 조합이에요.",
  capability_unavailable: "이 서버에서는 컨텍스트 인계 기능을 사용할 수 없어요.",
};

function inThreadContextHandoffBlocked(
  session: Session,
  locale: "ko" | "en" = "ko",
): string | null {
  if (session.archivedAt) {
    return locale === "ko"
      ? "보관된 대화에서는 컨텍스트를 인계할 수 없어요."
      : "Archived sessions cannot perform context handoff.";
  }
  if (isActive(session.status)) {
    return locale === "ko"
      ? "진행 중인 작업이 끝난 뒤 컨텍스트를 인계해 주세요."
      : "Wait for the running turn to finish before handing off context.";
  }
  if (isReadOnlyChat(session)) {
    return locale === "ko"
      ? "읽기 전용 대화에서는 컨텍스트를 인계할 수 없어요."
      : "Read-only sessions cannot perform context handoff.";
  }
  if (session.af_run) {
    return locale === "ko"
      ? "개발 작업 실행 세션은 같은 대화 인계를 지원하지 않아요."
      : "Managed coding runs do not support in-thread context handoff.";
  }
  return null;
}

export function contextHandoffErrorMessage(error: unknown, locale: "ko" | "en" = "ko"): string {
  if (locale === "ko" && error instanceof ApiRequestError && error.code) {
    if (Object.hasOwn(CONTEXT_HANDOFF_ERROR_MESSAGES_KO, error.code)) {
      return CONTEXT_HANDOFF_ERROR_MESSAGES_KO[error.code] ?? error.message;
    }
  }
  return error instanceof Error
    ? error.message
    : locale === "ko"
      ? "컨텍스트를 인계하지 못했어요."
      : "Could not hand off context.";
}

export function useSessionHandoffState(session: Session) {
  const { lang } = useI18n();
  const locale: "ko" | "en" = lang === "ko" ? "ko" : "en";
  const capabilities = useCapabilities();
  const projectArchived = useProjectArchived(session.projectId);
  const writeBlocked = useWriteBlockedReason();
  const rawForkBlocked = useHandoffBlocked(session);
  const forkSupportedForSession = session.role === "agent" && !isEverydaySession(session);
  const canHandoff =
    isCapabilityAvailable(capabilities, "sessions.handoff") &&
    (session.role === "agent" || session.role === "pm" || session.role === "orchestrator");
  const commonBlocked =
    writeBlocked ??
    (projectArchived
      ? locale === "ko"
        ? "보관된 프로젝트에서는 컨텍스트를 인계할 수 없어요."
        : "Archived projects cannot perform context handoff."
      : session.archivedAt
        ? locale === "ko"
          ? "보관된 대화에서는 컨텍스트를 인계할 수 없어요."
          : "Archived sessions cannot perform context handoff."
        : session.af_run
          ? locale === "ko"
            ? "개발 작업 실행 세션은 컨텍스트를 인계할 수 없어요."
            : "Managed coding runs cannot perform context handoff."
          : null);
  const inThreadBlocked = commonBlocked ?? inThreadContextHandoffBlocked(session, locale);
  const forkBlocked = forkSupportedForSession ? (commonBlocked ?? rawForkBlocked) : inThreadBlocked;
  const entryBlocked =
    inThreadBlocked === null
      ? null
      : forkSupportedForSession && forkBlocked === null
        ? null
        : inThreadBlocked;
  return {
    canHandoff,
    forkSupported: forkSupportedForSession,
    inThreadBlocked,
    forkBlocked,
    entryBlocked,
  };
}

export function useContextHandoffSession(session: Session) {
  const client = useClient();
  const queryClient = useQueryClient();
  const providers = useSnapshotData((s) => s.runner.providers, []);
  return useMutation({
    mutationFn: (req: ContextHandoffRequest) => client.contextHandoffSession(session.id, req),
    onSuccess: (res, req) => {
      applySession(queryClient, res.session);
      void queryClient.invalidateQueries({ queryKey: ["session", session.id] });
      void queryClient.invalidateQueries({ queryKey: sessionRecordKey(session.id) });
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      const name = providers.find((p) => p.id === req.provider)?.displayName ?? req.provider;
      toast.success(`${name}로 컨텍스트를 인계했어요`, {
        description: "같은 대화에서 다음 차례부터 새 설정으로 이어집니다.",
      });
    },
  });
}

/**
 * Sessions that can be turned into an automation ("Make an automation…"): agent sessions in a
 * project. PM and orchestrator sessions are conversations, not repeatable tasks.
 */
export const canMakeAutomation = (session: Pick<Session, "role" | "projectId">) =>
  session.role === "agent" && session.projectId !== null;

/** A link to the session in this CodeDen (no token: the browser's cookie signs it in). */
export const sessionLink = (sessionId: string, origin = window.location.origin) =>
  `${origin}/sessions/${encodeURIComponent(sessionId)}`;

const message = (error: unknown) => (error instanceof Error ? error.message : String(error));

const brief = (text: string | null) =>
  text && text.length > 160 ? `${text.slice(0, 159).trimEnd()}…` : (text ?? undefined);

/**
 * Whether pushing the session's branch would save work a container was kept for: its checked-out
 * branch has commits no remote has (#337).
 */
export const canPushFirst = (unpushed: UnpushedWork | null | undefined) =>
  unpushed?.current != null && unpushed.branches.some((b) => b.name === unpushed.current);

/**
 * A toast whose text takes the full width, with its buttons on a row of their own below (two
 * long labels beside the text squeeze it into a narrow column). Important: sonner's own rule for
 * the content outranks a utility.
 */
const WIDE_ACTIONS = {
  toast: "flex-wrap",
  content: "basis-[calc(100%-2rem)]!",
  actionButton: "ml-1.5!",
};

export type ArchiveErrorClass = "server_switched" | "uncertain" | "rejected";

export type ArchiveExecutionOutcome =
  | { readonly kind: "archived"; readonly result: ArchiveSessionResult }
  | { readonly kind: "recovered_archived"; readonly result: ArchiveSessionResult }
  | { readonly kind: "recovered_unarchived"; readonly error: unknown }
  | { readonly kind: "status_unknown"; readonly error: unknown }
  | { readonly kind: "server_switched" }
  | { readonly kind: "rejected"; readonly error: unknown };

function isZodError(error: unknown): boolean {
  return error instanceof Error && error.name === "ZodError";
}

function hasNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function hasErrorName(error: unknown, names: readonly string[]): boolean {
  return (
    typeof error === "object" &&
    error !== null &&
    "name" in error &&
    typeof (error as { name?: unknown }).name === "string" &&
    names.includes((error as { name: string }).name)
  );
}

function isArchiveServerContextLost(guard: ArchiveConnectionGuard): boolean {
  const conn = useConnectionStore.getState();
  return hasArchiveServerSwitched(guard) || conn.auth === "unauthorized" || conn.hostOriginExpired;
}

export function classifyArchiveError(
  error: unknown,
  guard: ArchiveConnectionGuard,
): ArchiveErrorClass {
  if (error instanceof ApiRequestError && error.code === "archive_server_switched") {
    return "server_switched";
  }
  if (error instanceof ApiRequestError && (error.status === 401 || error.status === 403)) {
    return hasArchiveAuthContextChanged(guard, error.status) ? "server_switched" : "rejected";
  }
  if (isArchiveServerContextLost(guard)) {
    return "server_switched";
  }
  if (
    isZodError(error) ||
    error instanceof SyntaxError ||
    error instanceof TypeError ||
    hasErrorName(error, ["AbortError", "TimeoutError"])
  ) {
    return "uncertain";
  }
  if (error instanceof ApiRequestError) {
    if (error.code === "capability_unavailable") {
      return "rejected";
    }
    if (
      error.status === 0 ||
      error.code === "network" ||
      error.code === "archive_response_interrupted" ||
      error.code === "archive_response_invalid"
    ) {
      return "uncertain";
    }
    if (error.status === 408 || (error.status >= 500 && error.status < 600)) {
      return "uncertain";
    }
    return "rejected";
  }
  return "rejected";
}

export function formatArchiveErrorMessage(error: unknown): string {
  if (
    isZodError(error) ||
    error instanceof SyntaxError ||
    error instanceof TypeError ||
    hasErrorName(error, ["AbortError", "TimeoutError"])
  ) {
    return t("sidebar.archiveChatStatusUnknownDetail");
  }
  if (error instanceof ApiRequestError) {
    if (error.code === "archive_server_switched") {
      return t("sidebar.archiveChatServerSwitched");
    }
    if (
      error.code === "archive_response_interrupted" ||
      error.code === "archive_response_invalid"
    ) {
      return t("sidebar.archiveChatStatusUnknownDetail");
    }
    if (error.status === 0 && error.code === "network") {
      return t("request.offline");
    }
    return error.message;
  }
  return message(error);
}

type ArchiveRecheckRead =
  | { readonly kind: "found"; readonly session: Session | null }
  | { readonly kind: "server_switched" }
  | { readonly kind: "uncertain" };

async function readSessionForArchiveRecheck(
  client: CodeDenClient,
  sessionId: string,
  guard: ArchiveConnectionGuard,
): Promise<ArchiveRecheckRead> {
  if (isArchiveServerContextLost(guard)) {
    return { kind: "server_switched" };
  }
  if (!isArchiveServerIdentityCertain(guard)) {
    return { kind: "uncertain" };
  }
  let sawSuccess = false;
  try {
    const sessions = await client.getSessions([sessionId]);
    if (isArchiveServerContextLost(guard)) {
      return { kind: "server_switched" };
    }
    if (!isArchiveServerIdentityCertain(guard)) {
      return { kind: "uncertain" };
    }
    sawSuccess = true;
    const matched = sessions.find((item) => item.id === sessionId);
    if (matched) {
      return { kind: "found", session: matched };
    }
  } catch {
    if (isArchiveServerContextLost(guard)) {
      return { kind: "server_switched" };
    }
    if (!isArchiveServerIdentityCertain(guard)) {
      return { kind: "uncertain" };
    }
  }
  try {
    clearSnapshotCoalesce(client);
    const snap = await client.getSnapshot();
    if (isArchiveServerContextLost(guard)) {
      return { kind: "server_switched" };
    }
    if (!isArchiveServerIdentityCertain(guard)) {
      return { kind: "uncertain" };
    }
    sawSuccess = true;
    const matched = snap.sessions.find((item) => item.id === sessionId) ?? null;
    return { kind: "found", session: matched };
  } catch {
    if (isArchiveServerContextLost(guard)) {
      return { kind: "server_switched" };
    }
    if (!isArchiveServerIdentityCertain(guard)) {
      return { kind: "uncertain" };
    }
    return sawSuccess ? { kind: "found", session: null } : { kind: "uncertain" };
  }
}

export async function recheckArchivedSession({
  client,
  queryClient,
  sessionId,
  guard,
  wasArchived,
  error,
}: {
  readonly client: CodeDenClient;
  readonly queryClient: QueryClient;
  readonly sessionId: string;
  readonly guard: ArchiveConnectionGuard;
  readonly wasArchived: boolean;
  readonly error?: unknown;
}): Promise<Exclude<ArchiveExecutionOutcome, { readonly kind: "archived" | "rejected" }>> {
  if (isArchiveServerContextLost(guard)) {
    return { kind: "server_switched" };
  }
  if (!isArchiveServerIdentityCertain(guard)) {
    return { kind: "status_unknown", error };
  }
  const read = await readSessionForArchiveRecheck(client, sessionId, guard);
  if (read.kind === "server_switched" || isArchiveServerContextLost(guard)) {
    return { kind: "server_switched" };
  }
  if (read.kind === "uncertain" || !isArchiveServerIdentityCertain(guard)) {
    return { kind: "status_unknown", error };
  }
  if (!read.session) {
    clearSnapshotCoalesce(client);
    void queryClient.invalidateQueries({ queryKey: snapshotKey });
    return { kind: "status_unknown", error };
  }
  const found = read.session;
  queryClient.setQueryData<Session>(sessionRecordKey(sessionId), found);
  const archivedAt = hasNonEmptyString(found.archivedAt) ? found.archivedAt : null;
  if (archivedAt) {
    queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
      s ? withArchivedSession(s, sessionId, { ...found, archivedAt }) : s,
    );
    clearSnapshotCoalesce(client);
    void queryClient.invalidateQueries({ queryKey: snapshotKey });
    const hasWorktreeRemovedAt = hasNonEmptyString(found.worktreeRemovedAt);
    const worktree: ArchiveWorktreeCleanupOutcome = hasWorktreeRemovedAt
      ? { status: "removed", reason: null, message: null, unpushed: null }
      : !wasArchived && !found.worktreePath
        ? { status: "none", reason: null, message: null, unpushed: null }
        : { status: "unknown", reason: null, message: null, unpushed: null };
    return {
      kind: "recovered_archived",
      result: {
        session: found,
        worktree,
      },
    };
  }
  queryClient.setQueryData<Snapshot>(snapshotKey, (s) => {
    if (!s) return s;
    return {
      ...s,
      sessions: s.sessions.map((item) => (item.id === found.id ? found : item)),
    };
  });
  clearSnapshotCoalesce(client);
  void queryClient.invalidateQueries({ queryKey: snapshotKey });
  return { kind: "recovered_unarchived", error };
}

export async function runArchiveWithRecovery({
  client,
  queryClient,
  sessionId,
  opts,
  guard,
  wasArchived,
}: {
  readonly client: CodeDenClient;
  readonly queryClient: QueryClient;
  readonly sessionId: string;
  readonly opts?: { force?: boolean; workTasks?: "stop" };
  readonly guard: ArchiveConnectionGuard;
  readonly wasArchived: boolean;
}): Promise<ArchiveExecutionOutcome> {
  try {
    const result = await client.archiveSession(sessionId, opts);
    if (isArchiveServerContextLost(guard)) {
      return { kind: "server_switched" };
    }
    if (!isArchiveServerIdentityCertain(guard)) {
      return {
        kind: "status_unknown",
        error: new ApiRequestError(
          0,
          "archive_response_interrupted",
          "Archive response could not be verified while reconnecting",
        ),
      };
    }
    const missingConfirmedArchive =
      result?.worktree?.status === "unknown" && !hasNonEmptyString(result.session?.archivedAt);
    if ((result?.session && result.session.id !== sessionId) || missingConfirmedArchive) {
      return recheckArchivedSession({
        client,
        queryClient,
        sessionId,
        guard,
        wasArchived,
        error: new ApiRequestError(
          200,
          "archive_response_invalid",
          "Archive response could not be verified",
        ),
      });
    }
    return { kind: "archived", result };
  } catch (error) {
    const classification = classifyArchiveError(error, guard);
    if (classification === "server_switched") {
      return { kind: "server_switched" };
    }
    if (classification === "rejected") {
      return { kind: "rejected", error };
    }
    return recheckArchivedSession({
      client,
      queryClient,
      sessionId,
      guard,
      wasArchived,
      error,
    });
  }
}

export function announceArchiveStatusUnknown(onRecheck: () => void): void {
  let checking = false;
  toast.warning(t("sidebar.archiveChatStatusUnknown"), {
    description: t("sidebar.archiveChatStatusUnknownDetail"),
    action: {
      label: t("sidebar.archiveChatRecheck"),
      onClick: (event?: { preventDefault?: () => void }) => {
        if (checking) return;
        if (isClientDisconnected()) {
          event?.preventDefault?.();
          toast.error(offlineActionErrorMessage());
          return;
        }
        checking = true;
        onRecheck();
      },
    },
    duration: 10_000,
  });
}

export function announceArchive(
  result: ArchiveSessionResult,
  actions: {
    undo: (event?: { preventDefault?: () => void }) => void;
    retry: () => void;
    requestRemoval: () => void;
    forceContainer: () => void;
    push: () => void;
    archiveDone?: {
      title: string;
      openArchive?: () => void;
    };
  },
): void {
  const undo = { label: "Undo", onClick: actions.undo };
  const archiveDone = actions.archiveDone;
  const openArchive = archiveDone?.openArchive
    ? { label: t("sidebar.openArchive"), onClick: archiveDone.openArchive }
    : undefined;
  const { status, reason, message: detail, unpushed } = result.worktree;
  if (status === "removed") {
    const cleanup = unpushed
      ? "Session archived and its container deleted"
      : "Session archived and its worktree removed";
    if (archiveDone) {
      toast.success(archiveDone.title, {
        description: [cleanup, brief(detail)].filter(Boolean).join(" · "),
        action: openArchive ?? undo,
        ...(openArchive ? { cancel: undo } : {}),
      });
      return;
    }
    toast.success(cleanup, { action: undo, description: brief(detail) });
  } else if (status === "none") {
    if (archiveDone) {
      toast.success(archiveDone.title, {
        action: openArchive ?? undo,
        ...(openArchive ? { cancel: undo } : {}),
      });
      return;
    }
    toast.success("Session archived", { action: undo });
  } else if (status === "kept_changes" && unpushed) {
    const work = describeUnpushedWork(unpushed);
    const remove = { label: "Delete anyway", onClick: actions.forceContainer };
    const push = { label: "Push the branch first", onClick: actions.push };
    toast.warning("Session archived. Its container was kept: it holds work that isn't pushed.", {
      description: `${work.charAt(0).toUpperCase()}${work.slice(1)}. Delete anyway deletes this work for good.`,
      action: canPushFirst(unpushed) ? push : remove,
      cancel: canPushFirst(unpushed) ? remove : undo,
      duration: 20_000,
      classNames: WIDE_ACTIONS,
    });
  } else if (status === "skipped_external" || status === "kept_changes") {
    const title = describeWorktreePreservationReason(status, reason, t);
    if (!canReviewPreservedWorktree(reason)) {
      toast(title, {
        description: brief(detail),
        action: undo,
        duration: 10_000,
      });
      return;
    }
    toast(title, {
      description: brief(detail),
      action: { label: t("worktree.removal.review"), onClick: actions.requestRemoval },
      cancel: undo,
      duration: 10_000,
    });
  } else if (status === "failed") {
    toast.warning("Session archived, but its worktree couldn't be removed yet", {
      description: brief(detail),
      action: { label: "Try again", onClick: actions.retry },
      cancel: undo,
      duration: 10_000,
    });
  } else {
    toast.warning(t("worktree.removal.outcomeUnknown"), {
      description: brief(detail),
      action: undo,
      duration: 10_000,
    });
  }
}

/**
 * Fork a session (§9): at its latest moment, or from a finished turn of its own ("Fork from
 * here"), then open the fork. `canFork` says whether the provider can fork at all, `blocked`
 * why it can't right now (null when it can), `notARepo` that it never can in this project.
 */
export function useForkSession(session: Session) {
  const setForkConfirm = useUiStore((s) => s.setForkConfirm);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const provider = useSnapshotData(
    (s) => s.runner.providers.find((p) => p.id === session.provider),
    undefined,
  );
  const project = useProject(session.projectId);
  const canFork = forkSupported(session, provider);
  const blocked = canFork
    ? viewOnly
      ? VIEW_ONLY_CHANGE_REASON
      : disconnected
        ? offlineActionErrorMessage()
        : forkBlocked(session, project)
    : null;
  return {
    canFork,
    blocked,
    notARepo: notARepoReason(project) !== null,
    pending: false,
    fork: (turnId?: string) => {
      if (!canFork) return;
      if (useConnectionStore.getState().viewOnly) {
        toast.error(VIEW_ONLY_CHANGE_REASON, { id: `fork-blocked:${session.id}` });
        return;
      }
      if (isClientDisconnected()) {
        toast.error(offlineActionErrorMessage(), { id: `fork-blocked:${session.id}` });
        return;
      }
      if (blocked !== null) {
        toast(blocked, { id: `fork-blocked:${session.id}` });
        return;
      }
      setForkConfirm({ sessionId: session.id, turnId: turnId ?? null });
    },
  };
}

/** The second line under Copy and Download as Markdown: the export hides secrets (§13). */
export const EXPORT_HINT = "Secrets redacted";

/**
 * What you can do to a session from its row menu, the thread header's ⋯ menu or the command
 * palette: open, rename, copy its link, copy or download it as Markdown, make an automation from
 * it, stop, fork, hand off, review with another agent, archive (with Undo) and unarchive. They
 * all use this, so they show the same toasts.
 */
export function isViewingSession(pathname: string, sessionId: string): boolean {
  return (
    pathname === `/sessions/${sessionId}` ||
    pathname === `/sessions/${encodeURIComponent(sessionId)}`
  );
}

const deletingSessionIds = new Set<string>();

interface PinFlightState {
  latestGen: number;
  pendingCount: number;
  hasSettledPinnedAt: boolean;
  settledPinnedAt: string | null;
  chain: Promise<void>;
}

const pinFlights = new Map<string, PinFlightState>();

function getOrCreatePinFlight(sessionId: string): PinFlightState {
  const existing = pinFlights.get(sessionId);
  if (existing) return existing;
  const created: PinFlightState = {
    latestGen: 0,
    pendingCount: 0,
    hasSettledPinnedAt: false,
    settledPinnedAt: null,
    chain: Promise.resolve(),
  };
  pinFlights.set(sessionId, created);
  return created;
}

function patchSessionPinnedAt(
  queryClient: ReturnType<typeof useQueryClient>,
  sessionId: string,
  pinnedAt: string | null,
): void {
  queryClient.setQueryData<Snapshot>(snapshotKey, (snap) => {
    if (!snap) return snap;
    return {
      ...snap,
      sessions: snap.sessions.map((item) => (item.id === sessionId ? { ...item, pinnedAt } : item)),
    };
  });
  queryClient.setQueryData<Session>(sessionRecordKey(sessionId), (rec) =>
    rec ? { ...rec, pinnedAt } : rec,
  );
}

export function isDeletingSessionLocally(sessionId: string): boolean {
  return deletingSessionIds.has(sessionId);
}

export function useSessionActions(session: Session) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const router = useRouter({ warn: false });
  const onError = (error: unknown) => toast.error(message(error));

  const stopInFlightRef = useRef(false);
  const deletePromiseRef = useRef<Promise<string | null> | null>(null);
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const stop = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: () => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError());
      }
      return client.stopSession(session.id);
    },
    onSuccess: (result) => {
      if (result === "pending") {
        clearSnapshotCoalesce(client);
        void queryClient.refetchQueries({ queryKey: snapshotKey });
        toast.info("Stop requested. Cleanup is pending.");
        return;
      }
      toast("Session stopped");
    },
    onError,
    onSettled: () => {
      stopInFlightRef.current = false;
    },
  });
  const unarchiveBlockedReason = useWriteBlockedReason();
  const unarchiveInFlightRef = useRef(false);
  const unarchive = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: () => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError());
      }
      if (useConnectionStore.getState().viewOnly) {
        return Promise.reject(
          new ApiRequestError(403, "readonly_forbidden", t("connection.viewOnlyReadonly")),
        );
      }
      return client.unarchiveSession(session.id);
    },
    onSuccess: (restored) => {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", session.id] });
      toast.success(
        t("sessionMenu.unarchiveDone"),
        restored?.worktreeRemovedAt || session.worktreeRemovedAt
          ? { description: t("sessionMenu.unarchiveRemovedWorktreeNote") }
          : undefined,
      );
    },
    onError,
    onSettled: () => {
      unarchiveInFlightRef.current = false;
    },
  });
  const announce = (result: ArchiveSessionResult) => {
    if (result?.session) {
      const archivedAt = result.session.archivedAt ?? new Date().toISOString();
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
        s ? withArchivedSession(s, session.id, { ...result.session, archivedAt }) : s,
      );
    }
    void queryClient.invalidateQueries({ queryKey: snapshotKey });
    const pathname = router?.state.location.pathname;
    if (pathname && isViewingSession(pathname, session.id)) {
      if (session.projectId) {
        void navigate({ to: "/projects/$projectId", params: { projectId: session.projectId } });
      } else {
        void navigate({ to: "/" });
      }
    }
    announceArchive(result, {
      undo: (event) => {
        if (isClientDisconnected()) {
          event?.preventDefault?.();
          toast.error(offlineActionErrorMessage());
          return;
        }
        unarchive.mutate();
      },
      retry: () => archive.mutate(false),
      requestRemoval: () => setWorktreeRemovalSessionId(session.id),
      forceContainer: () => archive.mutate(true),
      push: () => pushThenArchive.mutate(result.worktree?.unpushed?.current),
    });
  };
  const handleArchiveOutcome = (
    outcome: ArchiveExecutionOutcome,
    guard: ArchiveConnectionGuard,
    wasArchived: boolean,
  ) => {
    switch (outcome.kind) {
      case "archived":
      case "recovered_archived":
        announce(outcome.result);
        return;
      case "server_switched":
        toast.warning(t("sidebar.archiveChatServerSwitched"));
        return;
      case "status_unknown":
        announceArchiveStatusUnknown(() => {
          void recheckArchivedSession({
            client,
            queryClient,
            sessionId: session.id,
            guard,
            wasArchived,
            error: outcome.error,
          }).then((rechecked) => {
            if (rechecked.kind === "recovered_unarchived") {
              toast(t("sidebar.archiveChatNotArchived"));
              return;
            }
            handleArchiveOutcome(rechecked, guard, wasArchived);
          });
        });
        return;
      case "recovered_unarchived":
        toast.error(t("sidebar.archiveChatFailed"), {
          description: formatArchiveErrorMessage(outcome.error),
        });
        return;
      case "rejected":
        toast.error(formatArchiveErrorMessage(outcome.error));
        return;
    }
  };
  const archive = useMutation({
    retry: false,
    mutationFn: async (force: boolean) => {
      const guard = captureArchiveConnectionGuard();
      const cachedSession =
        queryClient
          .getQueryData<Snapshot>(snapshotKey)
          ?.sessions.find((item) => item.id === session.id) ??
        queryClient.getQueryData<Session>(sessionRecordKey(session.id));
      const wasArchived = Boolean(cachedSession?.archivedAt ?? session.archivedAt);
      const outcome = await runArchiveWithRecovery({
        client,
        queryClient,
        sessionId: session.id,
        opts: { force },
        guard,
        wasArchived,
      });
      return { outcome, guard, wasArchived };
    },
    onSuccess: ({ outcome, guard, wasArchived }) => {
      handleArchiveOutcome(outcome, guard, wasArchived);
    },
    onError: (error) => toast.error(formatArchiveErrorMessage(error)),
  });
  const deleteMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: (opts?: { cascadeSchedules?: boolean; expectedSchedulesRevision?: string }) => {
      if (useConnectionStore.getState().viewOnly) {
        return Promise.reject(new Error(VIEW_ONLY_CHANGE_REASON));
      }
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError());
      }
      return client.deleteSession(session.id, opts);
    },
    onSuccess: (deleted) => {
      const snapshotSession = queryClient
        .getQueryData<Snapshot>(snapshotKey)
        ?.sessions.find((item) => item.id === session.id);
      const recordSession = queryClient.getQueryData<Session>(sessionRecordKey(session.id));
      const worktreeAlreadyRemoved =
        hasNonEmptyString(snapshotSession?.worktreeRemovedAt) ||
        hasNonEmptyString(recordSession?.worktreeRemovedAt) ||
        hasNonEmptyString(session.worktreeRemovedAt) ||
        deleted?.worktree?.reason === "already_removed";
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
        s ? withDeletedSession(s, session.id) : s,
      );
      useTranscriptsStore.getState().removeSession(session.id);
      useTurnBookmarksStore.getState().deleteSession(session.id);
      queryClient.removeQueries({ queryKey: sessionRecordKey(session.id) });
      queryClient.removeQueries({ queryKey: ["session", session.id] });
      queryClient.removeQueries({ queryKey: ["session-detail", session.id] });
      queryClient.removeQueries({ queryKey: usageKeys.session(session.id) });
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.resetQueries({ queryKey: ["search", "transcripts"] });
      const worktreeNote = hasNonEmptyString(deleted?.worktree?.path)
        ? deleted?.worktree?.removed
          ? t("sessionMenu.deleteWorktreeRemoved")
          : worktreeAlreadyRemoved
            ? undefined
            : t("sessionMenu.deleteWorktreeKept")
        : undefined;
      toast.success(
        t("sessionMenu.deleteDone"),
        worktreeNote ? { description: worktreeNote } : undefined,
      );
      const pathname = router?.state.location.pathname;
      if (pathname && isViewingSession(pathname, session.id)) {
        if (session.projectId) {
          void navigate({
            to: "/projects/$projectId",
            params: { projectId: session.projectId },
            replace: true,
          });
        } else {
          void navigate({ to: "/", replace: true });
        }
      }
    },
    onError: (error) => {
      toast.error(t("sessionMenu.deleteFailed"), { description: message(error) });
    },
  });
  // A container kept for unpushed commits (#337): push its branch (with the brokered GitHub
  // credential), then archive again, which removes the container when nothing else is left.
  const pushThenArchive = useMutation({
    retry: false,
    mutationFn: async (branch: string | null | undefined) => {
      await client.gitPush(session.id, branch ? { branch } : {});
      const guard = captureArchiveConnectionGuard();
      const wasArchived = true;
      const outcome = await runArchiveWithRecovery({
        client,
        queryClient,
        sessionId: session.id,
        opts: { force: false },
        guard,
        wasArchived,
      });
      return { outcome, guard, wasArchived };
    },
    onSuccess: ({ outcome, guard, wasArchived }) => {
      handleArchiveOutcome(outcome, guard, wasArchived);
    },
    onError: (error) =>
      toast.error("Couldn't push the branch", {
        description: formatArchiveErrorMessage(error),
      }),
  });
  const rename = useMutation({
    mutationFn: (title: string) => client.updateSession(session.id, { title }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
    },
    onError,
  });
  const pinned = Boolean(session.pinnedAt) && !session.archivedAt;
  const canPin = isActiveConversation(session);
  const pinMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: (nextPinned: boolean) => {
      const flight = getOrCreatePinFlight(session.id);
      const execute = () => {
        if (isClientDisconnected()) {
          return Promise.reject(createOfflineApiError());
        }
        if (useConnectionStore.getState().viewOnly) {
          return Promise.reject(
            new ApiRequestError(403, "readonly_forbidden", t("connection.viewOnlyReadonly")),
          );
        }
        return client.updateSession(session.id, { pinned: nextPinned });
      };
      const request = flight.chain.then(execute, execute);
      flight.chain = request.then(
        () => undefined,
        () => undefined,
      );
      return request;
    },
    onMutate: async (nextPinned) => {
      const flight = getOrCreatePinFlight(session.id);
      flight.latestGen += 1;
      const gen = flight.latestGen;
      flight.pendingCount += 1;
      const snapshotSession = queryClient
        .getQueryData<Snapshot>(snapshotKey)
        ?.sessions.find((item) => item.id === session.id);
      const recordSession = queryClient.getQueryData<Session>(sessionRecordKey(session.id));
      if (!flight.hasSettledPinnedAt) {
        flight.settledPinnedAt =
          snapshotSession?.pinnedAt ?? recordSession?.pinnedAt ?? session.pinnedAt ?? null;
        flight.hasSettledPinnedAt = true;
      }
      const previousPinnedAt = flight.settledPinnedAt;
      const optimisticPinnedAt = nextPinned ? (previousPinnedAt ?? new Date().toISOString()) : null;
      await Promise.all([
        queryClient.cancelQueries({ queryKey: snapshotKey }),
        queryClient.cancelQueries({ queryKey: sessionRecordKey(session.id) }),
      ]);
      if (pinFlights.get(session.id)?.latestGen === gen) {
        patchSessionPinnedAt(queryClient, session.id, optimisticPinnedAt);
      }
      return { gen, previousPinnedAt };
    },
    onSuccess: (updated, _nextPinned, context) => {
      const flight = pinFlights.get(session.id);
      if (flight) {
        flight.settledPinnedAt = updated.pinnedAt ?? null;
        flight.hasSettledPinnedAt = true;
      }
      if (!flight || context?.gen !== flight.latestGen) return;
      queryClient.setQueryData<Snapshot>(snapshotKey, (snap) => {
        if (!snap) return snap;
        return {
          ...snap,
          sessions: snap.sessions.map((item) => (item.id === updated.id ? updated : item)),
        };
      });
      queryClient.setQueryData<Session>(sessionRecordKey(session.id), updated);
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
    },
    onError: (error, nextPinned, context) => {
      const flight = pinFlights.get(session.id);
      if (!flight || context?.gen !== flight.latestGen) return;
      const rollbackPinnedAt = flight.hasSettledPinnedAt
        ? flight.settledPinnedAt
        : (context?.previousPinnedAt ?? null);
      patchSessionPinnedAt(queryClient, session.id, rollbackPinnedAt);
      toast.error(t("sessionMenu.pinFailed"), {
        description: message(error),
        action: {
          label: t("sessionMenu.retry"),
          onClick: () => pinMutation.mutate(nextPinned),
        },
      });
    },
    onSettled: () => {
      const flight = pinFlights.get(session.id);
      if (!flight) return;
      flight.pendingCount = Math.max(0, flight.pendingCount - 1);
      if (flight.pendingCount === 0) {
        pinFlights.delete(session.id);
      }
    },
  });
  const exportTranscript = useMutation({
    mutationFn: async ({
      format,
      how,
    }: {
      format: "markdown" | "json";
      how: "copy" | "download";
    }) => {
      const file = await client.exportSession(session.id);
      if (format === "json") {
        const jsonFileName =
          file.jsonFileName ??
          (file.fileName.endsWith(".md")
            ? `${file.fileName.slice(0, -3)}.json`
            : `${file.fileName}.json`);
        const jsonPayload = file.json ?? {
          schemaVersion: 1,
          sessionId: session.id,
          title: session.title ?? session.purpose,
          markdown: file.markdown,
        };
        const jsonText = JSON.stringify(jsonPayload, null, 2);
        if (how === "download") {
          saveJson(jsonFileName, jsonText);
          return { format, how, fileName: jsonFileName, copied: false };
        }
        const copied = await platform.writeClipboard(jsonText);
        if (!copied) notifyCopyFailed();
        return { format, how, fileName: jsonFileName, copied };
      }
      if (how === "download") {
        saveMarkdown(file.fileName, file.markdown);
        return { format, how, fileName: file.fileName, copied: false };
      }
      const copied = await platform.writeClipboard(file.markdown);
      if (!copied) notifyCopyFailed();
      return { format, how, fileName: file.fileName, copied };
    },
    onSuccess: ({ format, how, fileName, copied }) => {
      if (how === "download") toast.success(`Downloaded ${fileName}`);
      else if (copied) toast.success(format === "json" ? "Copied as JSON" : "Copied as Markdown");
    },
    onError: (error) => toast.error("Couldn't export the session", { description: message(error) }),
  });
  const fork = useForkSession(session);
  const setHandoff = useUiStore((s) => s.setHandoff);
  const handoffState = useSessionHandoffState(session);
  const setReview = useUiStore((s) => s.setReview);
  const setWorktreeRemovalSessionId = useUiStore((s) => s.setWorktreeRemovalSessionId);
  const reviewable = canReview(session);
  const notReviewable = useReviewBlocked(session);

  return {
    open: () => void navigate({ to: "/sessions/$sessionId", params: { sessionId: session.id } }),
    /** Save a new title; blank or unchanged titles are ignored. */
    rename: (title: string) => {
      const next = title.trim().slice(0, 200);
      if (next && next !== (session.title ?? session.purpose)) rename.mutate(next);
    },
    copyLink: async () => {
      await copyWithFeedback(sessionLink(session.id), "Link copied");
    },
    /** Copy the transcript as Markdown, to paste into an issue, a PR or a write-up. */
    copyMarkdown: () => exportTranscript.mutate({ format: "markdown", how: "copy" }),
    /** Download the transcript as a `.md` file. */
    downloadMarkdown: () => exportTranscript.mutate({ format: "markdown", how: "download" }),
    copyJson: () => exportTranscript.mutate({ format: "json", how: "copy" }),
    downloadJson: () => exportTranscript.mutate({ format: "json", how: "download" }),
    canMakeAutomation: canMakeAutomation(session),
    /** Open the New automation editor prefilled from this session; nothing is saved yet. */
    makeAutomation: () => {
      if (!session.projectId) return;
      void navigate({
        to: "/projects/$projectId/automations/new",
        params: { projectId: session.projectId },
        search: { session: session.id },
      });
    },
    canStop: canStop(session),
    stop: () => {
      if (stopInFlightRef.current || stop.isPending) return;
      if (isClientDisconnected()) {
        toast.error(offlineActionErrorMessage());
        return;
      }
      stopInFlightRef.current = true;
      stop.mutate();
    },
    archived: Boolean(session.archivedAt),
    pinned,
    canPin,
    pinPending: pinMutation.isPending,
    togglePin: () => {
      if (!canPin || pinMutation.isPending) return;
      pinMutation.mutate(!pinned);
    },
    archive: () => archive.mutate(false),
    unarchiveBlockedReason,
    unarchivePending: unarchive.isPending,
    unarchive: () => {
      if (unarchiveInFlightRef.current || unarchive.isPending) return;
      if (isClientDisconnected()) {
        toast.error(offlineActionErrorMessage());
        return;
      }
      if (useConnectionStore.getState().viewOnly) {
        toast.error(t("connection.viewOnlyReadonly"));
        return;
      }
      unarchiveInFlightRef.current = true;
      unarchive.mutate();
    },
    canDelete: isCapabilityAvailable(capabilities, "sessions.delete"),
    deleteBlocked: viewOnly
      ? VIEW_ONLY_CHANGE_REASON
      : disconnected
        ? offlineActionErrorMessage()
        : isActive(session.status)
          ? t("sessionMenu.deleteBusy")
          : deleteMutation.isPending
            ? t("sessionMenu.deleting")
            : null,
    deleting: deleteMutation.isPending,
    deleteSession: (opts?: {
      cascadeSchedules?: boolean;
      expectedSchedulesRevision?: string;
    }): Promise<string | null> => {
      if (deletePromiseRef.current) return deletePromiseRef.current;
      if (useConnectionStore.getState().viewOnly) return Promise.resolve(VIEW_ONLY_CHANGE_REASON);
      if (isClientDisconnected()) return Promise.resolve(offlineActionErrorMessage());
      if (isActive(session.status)) return Promise.resolve(t("sessionMenu.deleteBusy"));
      deletingSessionIds.add(session.id);
      const pending = deleteMutation.mutateAsync(opts).then(
        () => null,
        (error) => {
          if (
            error instanceof ApiRequestError &&
            (error.code === "session_has_active_schedules" ||
              error.code === "schedule_revision_conflict")
          ) {
            return `${error.code}:${message(error)}`;
          }
          return message(error);
        },
      );
      deletePromiseRef.current = pending;
      void pending.finally(() => {
        if (deletePromiseRef.current === pending) {
          deletePromiseRef.current = null;
        }
        deletingSessionIds.delete(session.id);
      });
      return pending;
    },
    reviewWorktreeRemoval: () => setWorktreeRemovalSessionId(session.id),
    /** The provider can fork this session's conversation: show the Fork action. */
    canFork: fork.canFork,
    /** Why Fork is disabled right now (null when it can run). */
    forkBlocked: fork.blocked,
    fork: () => fork.fork(),
    /** Agent sessions can be handed off to any provider: show the Hand off action. */
    canHandoff: handoffState.canHandoff,
    handoffForkSupported: handoffState.forkSupported,
    /** Why Hand off is disabled right now (null when it can run). */
    handoffBlocked: handoffState.entryBlocked,
    /** Open the handoff dialog, with `provider` chosen when given. */
    handoff: (provider?: string) =>
      setHandoff({ sessionId: session.id, provider: provider ?? null }),
    /** Agent sessions other than reviews can be reviewed: show "Review with another agent". */
    canReview: reviewable,
    /** Why the review can't start right now (null when it can). */
    reviewBlocked: reviewable ? notReviewable : null,
    /** Open the review dialog, with `provider` chosen when given. */
    review: (provider?: string) => setReview({ sessionId: session.id, provider: provider ?? null }),
  };
}

export type SessionActions = ReturnType<typeof useSessionActions>;
