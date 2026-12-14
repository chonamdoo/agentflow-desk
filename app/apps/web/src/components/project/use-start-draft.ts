import type {
  ConflictDecision,
  ConflictRecord,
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
import { useLayoutEffect, useRef } from "react";
import { toast } from "sonner";
import { canSendDraft, draftInput } from "@/components/composer/composer-box";
import { type CodeDenClient, useClient } from "@/lib/api";
import {
  buildStartRequest,
  draftPurpose,
  LOCAL_CONFLICT_PREFIX,
  localConflict,
  type ResolvedDraft,
} from "@/lib/new-session";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import { snapshotKey } from "@/lib/queries";
import {
  type Draft,
  draftActionAllowed,
  getDraft,
  newSessionDraftKey,
  useComposerStore,
} from "@/stores/composer";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { getNewSessionDraft, type NewSessionDraft, useNewSessionStore } from "@/stores/new-session";
import type { ConflictOutcome } from "./conflict-card";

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
  const draftKey = newSessionDraftKey(projectId);
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  type PendingConflict = { record: ConflictRecord; request: StartSessionRequestInit };
  const epoch = useComposerStore(getComposerDraftAuthEpoch);
  const conflictKey = ["draft-conflict", projectId, epoch];
  const { data: conflict } = useQuery<PendingConflict | null>({
    queryKey: conflictKey,
    queryFn: skipToken,
  });
  const setConflict = (value: PendingConflict | null) =>
    queryClient.setQueryData(conflictKey, value);
  const active = useRef<string | null>(null);
  useLayoutEffect(() => {
    active.current = projectId;
    return () => {
      active.current = null;
    };
  }, [projectId]);
  /** The input the conflict's decision started with: the session's first message. */
  const decidedInput = useRef<UserInputInit | undefined>(undefined);
  const mutationKey = ["new-session", projectId];
  const sending = useIsMutating({ mutationKey }) > 0;
  type SubmittedDraft = { epoch: number; draft: Draft; options: NewSessionDraft };
  const capture = (): SubmittedDraft => ({
    epoch,
    draft: getDraft(useComposerStore.getState(), draftKey),
    options: getNewSessionDraft(useNewSessionStore.getState(), projectId),
  });
  const decided = useRef<SubmittedDraft | null>(null);
  const sendInFlightRef = useRef(false);
  const complete = (submitted: SubmittedDraft, sessionId: string) => {
    const current = capture();
    const unchanged = current.draft === submitted.draft && current.options === submitted.options;
    if (unchanged) {
      useComposerStore.getState().clear(draftKey);
      useNewSessionStore.getState().reset(projectId);
    }
    setConflict(null);
    const open = () => void navigate({ to: "/sessions/$sessionId", params: { sessionId } });
    if (active.current !== projectId || !unchanged) {
      toast.success("Session created", { action: { label: "Open", onClick: open } });
      return;
    }
    void navigate({ to: "/sessions/$sessionId", params: { sessionId }, replace: true });
  };
  const toProject = () => void navigate({ to: "/projects/$projectId", params: { projectId } });

  /** The start request for the draft as it is now. An empty draft starts nothing. */
  const currentRequest = (): StartSessionRequestInit => {
    const now = getDraft(useComposerStore.getState(), draftKey);
    if (!canSendDraft(now)) throw new Error("Write the task in the composer first");
    return buildStartRequest(projectId, draftInput(now), resolved, workKey);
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
      submitted: SubmittedDraft;
    }) => {
      if (!draftActionAllowed(submitted.epoch) || isClientDisconnected()) {
        throw createOfflineApiError();
      }
      const replaced = conflict && isPersisted(conflict.record) ? conflict.record.id : undefined;
      const request = buildStartRequest(projectId, input, resolved, workKey);
      const result = await client.startSession(
        replaced ? { ...request, replacesConflict: replaced } : request,
      );
      if (submitted.epoch !== getComposerDraftAuthEpoch()) throw createOfflineApiError();
      if (result.status === "conflict") {
        const persisted = result.conflictId
          ? (await client.listConflicts({ projectId })).find((c) => c.id === result.conflictId)
          : undefined;
        return { request, result, record: persisted ?? localConflict(request, result) };
      }
      if (result.status === "started" || result.status === "queued") {
        await ensureInSnapshot(client, queryClient, result.sessionId);
      }
      return { request, result, record: null };
    },
    onSuccess: ({ request, result, record }, { submitted }) => {
      if (submitted.epoch !== getComposerDraftAuthEpoch()) return;
      void queryClient.invalidateQueries({ queryKey: ["conflicts"] });
      switch (result.status) {
        case "conflict":
          setConflict(record ? { record, request } : null);
          return;
        case "skipped":
          if (active.current === projectId) toProject();
          return;
        case "queued":
        case "started":
        case "joined":
          if (result.status !== "joined" && request.input)
            useNewSessionStore.getState().setFirstMessage(result.sessionId, request.input);
          if (result.status === "queued") toast("Queued behind running work");
          complete(submitted, result.sessionId);
          return;
      }
    },
    onError: (e, { submitted }) => {
      if (submitted.epoch !== getComposerDraftAuthEpoch()) return;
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
    if (!draftActionAllowed(epoch) || isClientDisconnected()) throw createOfflineApiError();
    const { record } = conflict;
    const skip = decision.resolution === "skip";
    if (!skip && keyChanged) throw new Error("The work key changed: send the draft again");
    if (!skip && policy.message) throw new Error(policy.message);
    // Skip starts nothing, so the saved request is all it needs.
    const request = skip
      ? conflict.request
      : { ...currentRequest(), workKey: record.request.workKey };
    decided.current = capture();
    decidedInput.current = request.input;
    try {
      if (!isPersisted(record))
        return await client.startSession({ ...request, conflict: decision });
      const replacement = skip ? {} : { start: request };
      return (await client.resolveConflict(record.id, { ...decision, ...replacement })).result;
    } catch (error) {
      if (!skip) policy.refresh();
      throw error;
    }
  };

  const onConflictResolved = (outcome: ConflictOutcome) => {
    if (decided.current?.epoch !== getComposerDraftAuthEpoch()) return;
    const input = decidedInput.current;
    if (outcome.sessionId && ["started", "queued", "joined"].includes(outcome.status)) {
      const startedHere = outcome.status !== "joined";
      if (startedHere) void ensureInSnapshot(client, queryClient, outcome.sessionId);
      if (startedHere && input)
        useNewSessionStore.getState().setFirstMessage(outcome.sessionId, input);
      if (decided.current) complete(decided.current, outcome.sessionId);
      return;
    }
    setConflict(null);
    if (outcome.status === "skipped" && active.current === projectId) toProject();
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
      if (!draftActionAllowed(epoch)) return;
      if (policy.message || sendInFlightRef.current || queryClient.isMutating({ mutationKey })) {
        return;
      }
      if (isClientDisconnected()) {
        toast.error("Couldn't start the session", { description: offlineActionErrorMessage() });
        return;
      }
      sendInFlightRef.current = true;
      start.mutate({ input, submitted: capture() });
    },
    sending,
    conflict: shown,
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
