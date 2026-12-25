import {
  type ArchiveSessionResponse,
  describeUnpushedWork,
  type HandoffSessionRequest,
  isSideChatSession,
  isWorkTaskSession,
  type Session,
  type Snapshot,
  type UnpushedWork,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useRouter } from "@tanstack/react-router";
import { useRef } from "react";
import { toast } from "sonner";
import { useUiStore } from "@/stores/ui";
import { useClient } from "./api";
import { notStoppedCount } from "./api/work-tasks-api";
import { copyWithFeedback, notifyCopyFailed } from "./copy";
import { saveJson, saveMarkdown } from "./download";
import { t } from "./i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "./offline-guard";
import { findOpenWork, sessionWorkSources } from "./open-work";
import { platform } from "./platform";
import { snapshotKey, useProject, useSnapshotData } from "./queries";
import {
  canReview,
  canStop,
  forkBlocked,
  forkSupported,
  notARepoReason,
  useHandoffBlocked,
  useReviewBlocked,
} from "./session-availability";
import { withArchivedSession } from "./snapshot-reducer";
import { leftOpenWork, type OpenWork } from "./work-tasks";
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
      const name = providers.find((p) => p.id === req.provider)?.displayName ?? req.provider;
      toast.success(`Continued in a new ${name} session`, {
        id: context?.toastId,
        description:
          "It has this session's code and a brief of the work. This session is unchanged.",
      });
      void navigate({ to: "/sessions/$sessionId", params: { sessionId } });
    },
    onError: (error, _vars, context) => toast.error(message(error), { id: context?.toastId }),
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

export function announceArchive(
  result: ArchiveSessionResponse,
  actions: {
    undo: () => void;
    retry: () => void;
    requestRemoval: () => void;
    forceContainer: () => void;
    push: () => void;
  },
): void {
  const undo = { label: "Undo", onClick: actions.undo };
  const { status, reason, message: detail, unpushed } = result.worktree;
  if (status === "removed") {
    toast.success(
      unpushed
        ? "Session archived and its container deleted"
        : "Session archived and its worktree removed",
      { action: undo, description: brief(detail) },
    );
  } else if (status === "none") {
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
  } else {
    toast.warning("Session archived, but its worktree couldn't be removed yet", {
      description: brief(detail),
      action: { label: "Try again", onClick: actions.retry },
      cancel: undo,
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
  const client = useClient();
  const navigate = useNavigate();
  // Copying the conversation can take a moment (a provider may start a process for it).
  const fork = useMutation({
    mutationFn: (turnId: string | undefined) =>
      turnId ? client.forkSession(session.id, { turnId }) : client.forkSession(session.id),
    onMutate: () => ({ toastId: toast.loading("Forking the session…") }),
    onSuccess: ({ sessionId }, turnId, context) => {
      toast.success("Forked into a new session", {
        id: context?.toastId,
        description: turnId
          ? "It has the conversation and the code as they were after that turn. The original is unchanged."
          : "It has the conversation and the code so far. The original is unchanged.",
      });
      void navigate({ to: "/sessions/$sessionId", params: { sessionId } });
    },
    onError: (error, _vars, context) => toast.error(message(error), { id: context?.toastId }),
  });
  const provider = useSnapshotData(
    (s) => s.runner.providers.find((p) => p.id === session.provider),
    undefined,
  );
  const project = useProject(session.projectId);
  const canFork = forkSupported(session, provider);
  return {
    canFork,
    blocked: canFork ? (fork.isPending ? "Forking…" : forkBlocked(session, project)) : null,
    /** The project folder isn't a git repository, so no fork can be made there (§9). */
    notARepo: notARepoReason(project) !== null,
    /** A fork is under way (its "Forking the session…" toast is showing). */
    pending: fork.isPending,
    /** Fork at the latest moment, or through the end of `turnId`. */
    fork: (turnId?: string) => fork.mutate(turnId),
  };
}

/** The second line under Copy and Download as Markdown: the export hides secrets (§13). */

/**
 * What you can do to a session from its row menu, the thread header's ⋯ menu or the command
 * palette: open, rename, copy its link, copy or download it as Markdown, make an automation from
 * it, stop, fork, hand off, review with another agent, archive (with Undo) and unarchive. They
 * all use this, so they show the same toasts.
 */
function isViewingSession(pathname: string, sessionId: string): boolean {
  return (
    pathname === `/sessions/${sessionId}` ||
    pathname === `/sessions/${encodeURIComponent(sessionId)}`
  );
}

export function useSessionActions(session: Session) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const router = useRouter({ warn: false });
  const onError = (error: unknown) => toast.error(message(error));

  const stopInFlightRef = useRef(false);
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
  const unarchive = useMutation({
    mutationFn: () => client.unarchiveSession(session.id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      const where = isWorkTaskSession(session)
        ? t("thread.restoredWork")
        : isSideChatSession(session) || session.role === "pm" || session.role === "orchestrator"
          ? undefined
          : t("thread.restoredList");
      toast.success(t("thread.restored", { title: session.title ?? session.purpose }), {
        description: where,
      });
    },
    onError,
  });
  const announce = (result: ArchiveSessionResponse, stoppedWork = false) => {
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
    const { projectId } = session;
    const { status } = result.worktree;
    if (stoppedWork && projectId && (status === "removed" || status === "none")) {
      toast.success(t("work.sessionArchived"), {
        action: {
          label: t("work.openArchive"),
          onClick: () =>
            void navigate({
              to: "/projects/$projectId",
              params: { projectId },
              search: { tab: "work", archived: true },
            }),
        },
      });
      return;
    }
    announceArchive(result, {
      undo: () => unarchive.mutate(),
      retry: () => archive.mutate({ force: false }),
      requestRemoval: () => setWorktreeRemovalSessionId(session.id),
      forceContainer: () => archive.mutate({ force: true }),
      push: () => pushThenArchive.mutate(result.worktree?.unpushed?.current),
    });
  };
  const archive = useMutation({
    mutationFn: ({ force, stopping }: { force: boolean; stopping?: OpenWork }) =>
      client.archiveSession(session.id, stopping ? { force, workTasks: "stop" } : { force }),
    onSuccess: (result, { stopping }) => {
      if (stopping) setArchiveWork(null);
      announce(result, Boolean(stopping));
    },
    onError: (error, { stopping }) => {
      const left = notStoppedCount(error);
      if (!stopping || left === null) return onError(error);
      setArchiveWork({ session, work: leftOpenWork(stopping, left) });
    },
  });
  const lookUpWork = useMutation({
    mutationFn: () => findOpenWork(client.workTasks, sessionWorkSources(session)),
    onSuccess: (work) => {
      if (work) setArchiveWork({ session, work });
      else archive.mutate({ force: false });
    },
    onError,
  });
  // A container kept for unpushed commits (#337): push its branch (with the brokered GitHub
  // credential), then archive again, which removes the container when nothing else is left.
  const pushThenArchive = useMutation({
    mutationFn: async (branch: string | null | undefined) => {
      await client.gitPush(session.id, branch ? { branch } : {});
      return client.archiveSession(session.id, { force: false });
    },
    onSuccess: (result) => announce(result),
    onError: (error) => toast.error("Couldn't push the branch", { description: message(error) }),
  });
  const rename = useMutation({
    mutationFn: (title: string) => client.updateSession(session.id, { title }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
    },
    onError,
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
  const blocked = useHandoffBlocked(session);
  const setReview = useUiStore((s) => s.setReview);
  const setWorktreeRemovalSessionId = useUiStore((s) => s.setWorktreeRemovalSessionId);
  const setArchiveWork = useUiStore((s) => s.setArchiveWork);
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
    archive: () => lookUpWork.mutate(),
    archiving: lookUpWork.isPending || archive.isPending,
    keepAndArchive: () =>
      archive.mutate({ force: false }, { onSuccess: () => setArchiveWork(null) }),
    stopAndArchive: (work: OpenWork) => archive.mutate({ force: false, stopping: work }),
    unarchive: () => unarchive.mutate(),
    reviewWorktreeRemoval: () => setWorktreeRemovalSessionId(session.id),
    /** The provider can fork this session's conversation: show the Fork action. */
    canFork: fork.canFork,
    /** Why Fork is disabled right now (null when it can run). */
    forkBlocked: fork.blocked,
    fork: () => fork.fork(),
    /** Agent sessions can be handed off to any provider: show the Hand off action. */
    canHandoff: session.role === "agent",
    /** Why Hand off is disabled right now (null when it can run). */
    handoffBlocked: session.role === "agent" ? blocked : null,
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
