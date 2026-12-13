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
  useIsMutating,
  useMutation,
  useQueryClient,
} from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useRef, useState } from "react";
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
import { snapshotKey } from "@/lib/queries";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { getNewSessionDraft, useNewSessionStore } from "@/stores/new-session";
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
  } catch {
    // The realtime event brings it; the view shows the first message meanwhile.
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
  const [conflict, setConflict] = useState<{
    record: ConflictRecord;
    request: StartSessionRequestInit;
  } | null>(null);
  /** The input the conflict's decision started with: the session's first message. */
  const decidedInput = useRef<UserInputInit | undefined>(undefined);
  const mutationKey = ["new-session", projectId];
  const sending = useIsMutating({ mutationKey }) > 0;
  const capture = () => ({
    draft: getDraft(useComposerStore.getState(), draftKey),
    options: getNewSessionDraft(useNewSessionStore.getState(), projectId),
  });
  const submitted = useRef<ReturnType<typeof capture> | null>(null);
  const clearSubmitted = () => {
    const current = capture();
    if (current.draft === submitted.current?.draft) {
      useComposerStore.getState().clear(draftKey);
      if (current.options === submitted.current.options)
        useNewSessionStore.getState().reset(projectId);
    }
    setConflict(null);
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
    mutationFn: async (input: UserInputInit) => {
      // Sent again while the card is up: the server closes the conflict this replaces.
      const replaced = conflict && isPersisted(conflict.record) ? conflict.record.id : undefined;
      const request = buildStartRequest(projectId, input, resolved, workKey);
      const result = await client.startSession(
        replaced ? { ...request, replacesConflict: replaced } : request,
      );
      if (result.status === "conflict") {
        // The server persisted the conflict (409 with `conflictId`); show that record.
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
    onSuccess: ({ request, result, record }) => {
      void queryClient.invalidateQueries({ queryKey: ["conflicts"] });
      switch (result.status) {
        case "conflict":
          setConflict(record ? { record, request } : null);
          return;
        case "skipped":
          return;
        case "queued":
        case "started":
        case "joined":
          if (result.status !== "joined" && request.input)
            useNewSessionStore.getState().setFirstMessage(result.sessionId, request.input);
          clearSubmitted();
          return;
      }
    },
    onError: (e) => {
      policy.refresh();
      toast.error("Couldn't start the session", { description: e.message });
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
    const { record } = conflict;
    const skip = decision.resolution === "skip";
    if (!skip && keyChanged) throw new Error("The work key changed: send the draft again");
    if (!skip && policy.message) throw new Error(policy.message);
    // Skip starts nothing, so the saved request is all it needs.
    const request = skip
      ? conflict.request
      : { ...currentRequest(), workKey: record.request.workKey };
    submitted.current = capture();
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

  /**
   * After the conflict card's decision. The card shows its toast and opens the session in place
   * of the draft (it is rendered with `replace`), as a direct start does.
   */
  const onConflictResolved = (outcome: ConflictOutcome) => {
    const input = decidedInput.current;
    if (outcome.sessionId && ["started", "queued", "joined"].includes(outcome.status)) {
      const startedHere = outcome.status !== "joined";
      if (startedHere) void ensureInSnapshot(client, queryClient, outcome.sessionId);
      if (startedHere && input)
        useNewSessionStore.getState().setFirstMessage(outcome.sessionId, input);
      clearSubmitted();
      return;
    }
    setConflict(null);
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
      if (policy.message || queryClient.isMutating({ mutationKey })) return;
      submitted.current = capture();
      start.mutate(input, {
        onSuccess: ({ result }) => {
          if (result.status === "skipped") return toProject();
          if (result.status === "conflict") return;
          if (result.status === "queued") toast("Queued behind running work");
          void navigate({
            to: "/sessions/$sessionId",
            params: { sessionId: result.sessionId },
            replace: true,
          });
        },
      });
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
