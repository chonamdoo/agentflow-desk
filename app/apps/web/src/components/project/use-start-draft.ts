import type {
  ConflictDecision,
  ConflictRecord,
  GitHubIssueRef,
  Snapshot,
  StartSessionRequestInit,
  StartSessionResponse,
  UserInputInit,
} from "@codeden/contracts";
import {
  type QueryClient,
  skipToken,
  useIsMutating,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { canSendDraft, draftInput } from "@/components/composer/composer-box";
import { ApiRequestError, type CodeDenClient, useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import {
  buildStartRequest,
  draftPurpose,
  LOCAL_CONFLICT_PREFIX,
  localConflict,
  type ResolvedDraft,
} from "@/lib/new-session";
import { type StarterIssueSendBlockReason, toGitHubIssueRef } from "@/lib/new-session-starters";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import {
  getNewSessionDraft,
  type StarterIssueDraftRef,
  useNewSessionStore,
} from "@/stores/new-session";
import type { ConflictOutcome } from "./conflict-card";

export interface BlockedStarterIssueSend {
  readonly projectId: string;
  readonly reason: StarterIssueSendBlockReason;
  readonly issue: StarterIssueDraftRef;
}

/**
 * Put a session that was just started into the snapshot if the realtime event hasn't brought it
 * yet, so its view opens on it rather than on "Session not found".
 */
async function ensureInSnapshot(client: CodeDenClient, queryClient: QueryClient, id: string) {
  const has = (s: Snapshot | undefined) => Boolean(s?.sessions.some((x) => x.id === id));
  if (has(queryClient.getQueryData<Snapshot>(snapshotKey))) return;
  try {
    const { session } = await client.getSessionDetail(id);
    queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
      s && !has(s) ? { ...s, sessions: [...s.sessions, session] } : s,
    );
  } catch (error) {
    console.debug("ensureInSnapshot deferred to realtime event", error);
  }
}

/** A conflict the server persisted (an inbox item), as opposed to one shown from the reply. */
const isPersisted = (record: ConflictRecord) => !record.id.startsWith(LOCAL_CONFLICT_PREFIX);

/**
 * The New session draft's first send: `POST /api/sessions` with the draft's options. On a start
 * the draft becomes the session (its first message shows at once, the URL moves to the session);
 * on a duplicate-work conflict the card shows above the composer; on a failure the draft stays.
 *
 * The composer stays usable under the card, so the card follows the draft: Wait, Join and Force
 * start the draft as it is when clicked, under the conflict's work key, and wait while it is
 * empty or its typed work key changed (`startBlocked`). Sending again checks the new draft; the
 * server closes the conflict it replaces (`replacesConflict`).
 */
export function useStartDraft(
  projectId: string,
  resolved: ResolvedDraft,
  workKey: string,
  policy: { message: string | null; refresh: () => void },
) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const starterIssuesSupported =
    Boolean(client.starterIssues) && isCapabilityAvailable(capabilities, "sessions.starter_issues");
  const draftKey = newSessionDraftKey(projectId);
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const [rawIssueBlocked, setRawIssueBlocked] = useState<BlockedStarterIssueSend | null>(null);
  const issueBlocked =
    rawIssueBlocked && rawIssueBlocked.projectId === projectId ? rawIssueBlocked : null;
  const clearIssueBlocked = useCallback(() => setRawIssueBlocked(null), []);
  const unlinkStarterIssue = useCallback(() => {
    useNewSessionStore.getState().setStarterIssue(projectId, null);
    setRawIssueBlocked(null);
  }, [projectId]);
  type PendingConflict = { record: ConflictRecord; request: StartSessionRequestInit };
  const conflictKey = ["draft-conflict", projectId];
  const { data: conflict } = useQuery<PendingConflict | null>({
    queryKey: conflictKey,
    queryFn: skipToken,
  });
  const setConflict = (value: PendingConflict | null) =>
    queryClient.setQueryData(conflictKey, value);
  const auth = useConnectionStore((s) => s.auth);
  const hostMode = useConnectionStore((s) => s.hostMode);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const visitKey = `${projectId}|${auth}|${hostMode}|${hostInstanceId ?? ""}`;
  const active = useRef<string | null>(null);
  const visitKeyRef = useRef<string | null>(null);
  const visitGenerationRef = useRef(0);
  useLayoutEffect(() => {
    active.current = projectId;
    visitKeyRef.current = visitKey;
    visitGenerationRef.current += 1;
    return () => {
      active.current = null;
      visitKeyRef.current = null;
      visitGenerationRef.current += 1;
    };
  }, [projectId, visitKey]);
  const decidedInput = useRef<UserInputInit | undefined>(undefined);
  const decidedGenerationRef = useRef<number | null>(null);
  const mutationKey = ["new-session", projectId];
  const sending = useIsMutating({ mutationKey }) > 0;
  const capture = () => ({
    draft: getDraft(useComposerStore.getState(), draftKey),
    options: getNewSessionDraft(useNewSessionStore.getState(), projectId),
  });
  const decided = useRef<ReturnType<typeof capture> | null>(null);
  const sendInFlightRef = useRef(false);
  const complete = (
    submitted: ReturnType<typeof capture>,
    sessionId: string,
    expectedGeneration: number | null = null,
  ) => {
    const sameGeneration =
      expectedGeneration === null || visitGenerationRef.current === expectedGeneration;
    const current = capture();
    const unchanged =
      sameGeneration && current.draft === submitted.draft && current.options === submitted.options;
    if (unchanged) {
      useComposerStore.getState().clear(draftKey);
      useNewSessionStore.getState().reset(projectId);
    }
    setConflict(null);
    const open = () => void navigate({ to: "/sessions/$sessionId", params: { sessionId } });
    if (!sameGeneration || active.current !== projectId || !unchanged) {
      toast.success("Session created", { action: { label: "Open", onClick: open } });
      return;
    }
    void navigate({ to: "/sessions/$sessionId", params: { sessionId }, replace: true });
  };
  const toProject = () => void navigate({ to: "/projects/$projectId", params: { projectId } });

  const currentRequest = (): StartSessionRequestInit => {
    const now = getDraft(useComposerStore.getState(), draftKey);
    if (!canSendDraft(now)) throw new Error("Write the task in the composer first");
    const linked =
      getNewSessionDraft(useNewSessionStore.getState(), projectId).starterIssue ?? null;
    return buildStartRequest(
      projectId,
      draftInput(now),
      resolved,
      workKey,
      linked ? toGitHubIssueRef(linked) : null,
    );
  };

  const revalidateStarterIssueForSend = async (
    linkedIssue: StarterIssueDraftRef,
  ): Promise<
    | { readonly ok: true; readonly issue: GitHubIssueRef }
    | { readonly ok: false; readonly reason: StarterIssueSendBlockReason }
  > => {
    if (
      isClientDisconnected() ||
      (typeof navigator !== "undefined" && navigator.onLine === false)
    ) {
      return { ok: false, reason: "offline" };
    }
    if (!starterIssuesSupported || !client.starterIssues) {
      return { ok: false, reason: "unsupported" };
    }
    try {
      const reval = await client.starterIssues.revalidate(projectId, linkedIssue.number, {
        repo: linkedIssue.repo,
        forSend: true,
      });
      if (!reval.valid || reval.status !== "ok") {
        return { ok: false, reason: reval.status };
      }
      const verifiedRepo = reval.item?.repo ?? reval.repo ?? linkedIssue.repo;
      const verifiedTitle = reval.item?.title ?? linkedIssue.title;
      return {
        ok: true,
        issue: toGitHubIssueRef({
          repo: verifiedRepo,
          number: reval.number,
          title: verifiedTitle,
          syncedAt: reval.syncedAt ?? linkedIssue.syncedAt,
        }),
      };
    } catch (error) {
      if (error instanceof ApiRequestError) {
        if (error.status === 403) return { ok: false, reason: "permission_denied" };
        if (
          error.status === 404 ||
          error.status === 501 ||
          error.code === "capability_unavailable"
        ) {
          return { ok: false, reason: "unsupported" };
        }
        if (error.status === 0) return { ok: false, reason: "offline" };
      }
      return { ok: false, reason: "request_failed" };
    }
  };

  const start = useMutation({
    mutationKey,
    networkMode: "always",
    retry: false,
    mutationFn: async ({
      input,
      submitted,
    }: {
      input: UserInputInit;
      submitted: ReturnType<typeof capture>;
    }) => {
      const sendGeneration = visitGenerationRef.current;
      const linkedIssue = submitted.options.starterIssue ?? null;
      let verifiedIssue: GitHubIssueRef | null = null;
      if (linkedIssue) {
        const checked = await revalidateStarterIssueForSend(linkedIssue);
        if (visitGenerationRef.current !== sendGeneration || active.current !== projectId) {
          return {
            kind: "aborted" as const,
          };
        }
        if (!checked.ok) {
          return {
            kind: "issue_blocked" as const,
            blocked: { projectId, reason: checked.reason, issue: linkedIssue },
          };
        }
        verifiedIssue = checked.issue;
      }
      if (visitGenerationRef.current !== sendGeneration || active.current !== projectId) {
        return {
          kind: "aborted" as const,
        };
      }
      if (isClientDisconnected()) {
        throw createOfflineApiError();
      }
      const replaced = conflict && isPersisted(conflict.record) ? conflict.record.id : undefined;
      const request = buildStartRequest(projectId, input, resolved, workKey, verifiedIssue);
      const result = await client.startSession(
        replaced ? { ...request, replacesConflict: replaced } : request,
      );
      if (result.status === "conflict") {
        const persisted = result.conflictId
          ? (await client.listConflicts({ projectId })).find((c) => c.id === result.conflictId)
          : undefined;
        return {
          kind: "started" as const,
          sendGeneration,
          request,
          result,
          record: persisted ?? localConflict(request, result),
        };
      }
      if (result.status === "started" || result.status === "queued") {
        await ensureInSnapshot(client, queryClient, result.sessionId);
      }
      return { kind: "started" as const, sendGeneration, request, result, record: null };
    },
    onSuccess: (outcome, { submitted }) => {
      if (outcome.kind === "aborted") return;
      if (outcome.kind === "issue_blocked") {
        if (active.current === projectId) {
          setRawIssueBlocked(outcome.blocked);
          void queryClient.invalidateQueries({ queryKey: ["starter-issues", projectId] });
        }
        return;
      }
      setRawIssueBlocked(null);
      const { sendGeneration, request, result, record } = outcome;
      void queryClient.invalidateQueries({ queryKey: ["conflicts"] });
      switch (result.status) {
        case "conflict":
          setConflict(record ? { record, request } : null);
          return;
        case "skipped":
          if (visitGenerationRef.current === sendGeneration && active.current === projectId) {
            toProject();
          }
          return;
        case "queued":
        case "started":
        case "joined":
          if (result.status !== "joined" && request.input)
            useNewSessionStore.getState().setFirstMessage(result.sessionId, request.input);
          if (result.status === "queued") toast("Queued behind running work");
          complete(submitted, result.sessionId, sendGeneration);
          return;
      }
    },
    onError: (e) => {
      policy.refresh();
      toast.error("Couldn't start the session", { description: e.message });
    },
    onSettled: () => {
      sendInFlightRef.current = false;
    },
  });

  /**
   * The work key field changed since the send that conflicted: the decision was about other
   * work, so the draft has to be sent again to check the new key.
   */
  const keyChanged = Boolean(conflict) && (conflict?.request.workKey ?? "") !== workKey.trim();

  /**
   * The card's decision, applied to the draft as it is now, under the work key that conflicted
   * (edited text without a typed key would derive another one): a persisted conflict is resolved
   * with that request in place of the saved one, a local one retries the start with it.
   */
  const decide = async (decision: ConflictDecision): Promise<StartSessionResponse> => {
    if (!conflict) throw new Error("No conflict to resolve");
    const decideGeneration = visitGenerationRef.current;
    const { record } = conflict;
    const skip = decision.resolution === "skip";
    if (!skip && keyChanged) throw new Error("The work key changed: send the draft again");
    if (!skip && policy.message) throw new Error(policy.message);
    let verifiedIssue: GitHubIssueRef | null = null;
    if (!skip) {
      const linkedIssue =
        getNewSessionDraft(useNewSessionStore.getState(), projectId).starterIssue ?? null;
      if (linkedIssue) {
        const checked = await revalidateStarterIssueForSend(linkedIssue);
        if (visitGenerationRef.current !== decideGeneration || active.current !== projectId) {
          throw new Error("stale_request_aborted");
        }
        if (!checked.ok) {
          setRawIssueBlocked({ projectId, reason: checked.reason, issue: linkedIssue });
          void queryClient.invalidateQueries({ queryKey: ["starter-issues", projectId] });
          throw new Error(checked.reason);
        }
        verifiedIssue = checked.issue;
      }
    }
    if (visitGenerationRef.current !== decideGeneration || active.current !== projectId) {
      throw new Error("stale_request_aborted");
    }
    const request = skip
      ? conflict.request
      : {
          ...currentRequest(),
          ...(verifiedIssue ? { issue: verifiedIssue } : {}),
          workKey: record.request.workKey,
        };
    decided.current = capture();
    decidedInput.current = request.input;
    decidedGenerationRef.current = decideGeneration;
    try {
      if (!isPersisted(record))
        return await client.startSession({ ...request, conflict: decision });
      const replacement = skip ? {} : { start: request };
      return (await client.resolveConflict(record.id, { ...decision, ...replacement })).result;
    } catch (error) {
      if (!skip && visitGenerationRef.current === decideGeneration) policy.refresh();
      throw error;
    }
  };

  const onConflictResolved = (outcome: ConflictOutcome) => {
    const input = decidedInput.current;
    const expectedGeneration = decidedGenerationRef.current;
    if (outcome.sessionId && ["started", "queued", "joined"].includes(outcome.status)) {
      const startedHere = outcome.status !== "joined";
      if (startedHere) void ensureInSnapshot(client, queryClient, outcome.sessionId);
      if (startedHere && input)
        useNewSessionStore.getState().setFirstMessage(outcome.sessionId, input);
      if (decided.current) complete(decided.current, outcome.sessionId, expectedGeneration);
      return;
    }
    setConflict(null);
    if (
      outcome.status === "skipped" &&
      active.current === projectId &&
      (expectedGeneration === null || visitGenerationRef.current === expectedGeneration)
    ) {
      toProject();
    }
  };

  // The card names what Wait or Force would start: the draft as it is now (the server's purpose
  // for a draft with only attachments). An empty draft starts nothing until it has a task again.
  const canStart = canSendDraft(draft);
  const shown = conflict && {
    ...conflict.record,
    request: {
      ...conflict.record.request,
      purpose: canStart
        ? (draftPurpose(draft.text) ?? "New session")
        : conflict.record.request.purpose,
    },
  };

  return {
    send: (input: UserInputInit) => {
      if (policy.message || sendInFlightRef.current || queryClient.isMutating({ mutationKey })) {
        return;
      }
      const submitted = capture();
      const linkedIssue = submitted.options.starterIssue ?? null;
      if (
        isClientDisconnected() ||
        (typeof navigator !== "undefined" && navigator.onLine === false)
      ) {
        if (linkedIssue) {
          setRawIssueBlocked({ projectId, reason: "offline", issue: linkedIssue });
          return;
        }
        toast.error("Couldn't start the session", { description: offlineActionErrorMessage() });
        return;
      }
      setRawIssueBlocked(null);
      sendInFlightRef.current = true;
      start.mutate({ input, submitted });
    },
    sending,
    conflict: shown,
    issueBlocked,
    clearIssueBlocked,
    unlinkStarterIssue,
    startBlocked:
      policy.message ??
      (!canStart
        ? "The composer is empty: write the task to start it, or skip"
        : keyChanged
          ? "The work key changed: send the draft again to check it"
          : null),
    decide,
    onConflictResolved,
  };
}
