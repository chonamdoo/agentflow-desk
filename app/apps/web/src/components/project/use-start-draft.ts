import type {
  ConflictDecision,
  ConflictRecord,
  GitHubIssueRef,
  NewTaskHeadroomSelection,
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
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { canSendDraft, draftInput } from "@/components/composer/composer-box";
import { ApiRequestError, type CodeDenClient, useClient } from "@/lib/api";
import { classifyStartSessionError, type StartSessionErrorKind } from "@/lib/api/http-client";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { t } from "@/lib/i18n";
import {
  buildStartRequest,
  draftPurpose,
  isHeadroomSelectionExpired,
  LOCAL_CONFLICT_PREFIX,
  localConflict,
  type ResolvedDraft,
  type StartRecall,
} from "@/lib/new-session";
import {
  getStarterCopy,
  resolveStarterBlockKind,
  type StarterIssueSendBlockReason,
  starterIssueFailure,
  toGitHubIssueRef,
} from "@/lib/new-session-starters";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import {
  type BlockedMaterialSend,
  classifyMaterialApiError,
  toMaterialDraftRef,
  toWireMaterialRef,
} from "@/lib/project-materials";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import {
  getRecallCopy,
  invalidateRecallQueries,
  isRecallSendError,
  type RecallBlockReason,
  recallErrorReason,
  type SentRecall,
} from "@/lib/recall";
import {
  captureNewSessionDraft,
  completeNewSessionDraft,
  draftActionAllowed,
  getDraft,
  type NewSessionSubmission,
  newSessionDraftKey,
  useComposerStore,
} from "@/stores/composer";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import {
  getNewSessionDraft,
  type NewSessionDraft,
  type StarterIssueDraftRef,
  useNewSessionStore,
} from "@/stores/new-session";
import { type ConflictOutcome, StaleConflictAttemptError } from "./conflict-card";

export interface BlockedStarterIssueSend {
  readonly projectId: string;
  readonly reason: StarterIssueSendBlockReason;
  readonly issue: StarterIssueDraftRef;
}

function lockIfUnauthorized(error: unknown, epoch: number) {
  if (!(error instanceof ApiRequestError) || error.status !== 401) return false;
  if (epoch === getComposerDraftAuthEpoch()) useConnectionStore.getState().setAuth("unauthorized");
  return true;
}

async function ensureInSnapshot(
  client: CodeDenClient,
  queryClient: QueryClient,
  id: string,
  epoch: number,
) {
  if (!draftActionAllowed(epoch) || isClientDisconnected()) return;
  const has = (s: Snapshot | undefined) => Boolean(s?.sessions.some((x) => x.id === id));
  if (has(queryClient.getQueryData<Snapshot>(snapshotKey))) return;
  try {
    const { session } = await client.getSessionDetail(id);
    if (!draftActionAllowed(epoch)) return;
    queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
      s && !has(s) ? { ...s, sessions: [...s.sessions, session] } : s,
    );
  } catch (error) {
    if (lockIfUnauthorized(error, epoch) || !draftActionAllowed(epoch)) return;
    console.debug("ensureInSnapshot deferred to realtime event", error);
  }
}

const isPersisted = (record: ConflictRecord) => !record.id.startsWith(LOCAL_CONFLICT_PREFIX);

export interface StartDraftHeadroom {
  readonly selection: NewTaskHeadroomSelection | null;
  readonly onInvalidated?: () => void;
}

export interface StartDraftNotice {
  readonly projectId: string;
  readonly epoch: number;
  readonly kind: StartSessionErrorKind;
  readonly message: string;
}

export function useStartDraft(
  projectId: string,
  resolved: ResolvedDraft,
  workKey: string,
  policy: { message: string | null; refresh: () => void },
  recall: StartRecall = {},
  headroom: StartDraftHeadroom = { selection: null },
) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const project = useSnapshotData(
    (s) => s.projects.find((item) => item.id === projectId),
    undefined,
  );
  const hasStarterIssuesCap = useSnapshotData(
    (s) => isCapabilityAvailable(s.capabilities, "sessions.starter_issues"),
    false,
  );
  const starterIssuesSupported = !!client.starterIssues && hasStarterIssuesCap;
  const draftKey = newSessionDraftKey(projectId);
  const draft = useComposerStore((s) => getDraft(s, draftKey));
  const options = useNewSessionStore((s) => getNewSessionDraft(s, projectId));
  const epoch = useComposerDraftAuthEpoch();
  const auth = useConnectionStore((s) => s.auth);
  const checkingDrafts = useConnectionStore((s) => s.checkingDrafts);
  const scope = useConnectionStore((s) => s.draftScope);
  const hostMode = useConnectionStore((s) => s.hostMode);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const language = useLocaleStore((s) => s.language);
  const blockKind = resolveStarterBlockKind({
    policyMessage: policy.message,
    authLocked: auth === "unauthorized" || checkingDrafts,
    killSwitch: !project || !!project.killSwitch,
    archived: !!project?.archivedAt,
    hostHeld: hostMode !== "normal",
    hasProvider: !!resolved.provider,
  });
  const blocked = blockKind !== null;
  const visit = useMemo(
    () => ({
      projectId,
      createdAt: project?.createdAt,
      epoch,
      auth,
      checkingDrafts,
      scope,
      hostMode,
      hostInstanceId,
      disconnected,
      blocked,
      starterIssuesSupported,
      provider: resolved.provider?.id,
      model: resolved.model,
      accountId: resolved.accountId,
      autonomy: resolved.autonomy,
      planMode: resolved.planMode,
      effort: resolved.effort,
      headroomSelection: headroom.selection,
    }),
    [
      projectId,
      project?.createdAt,
      epoch,
      auth,
      checkingDrafts,
      scope,
      hostMode,
      hostInstanceId,
      disconnected,
      blocked,
      starterIssuesSupported,
      resolved.provider?.id,
      resolved.model,
      resolved.accountId,
      resolved.autonomy,
      resolved.planMode,
      resolved.effort,
      headroom.selection,
    ],
  );
  const active = useRef<typeof visit | null>(null);
  useLayoutEffect(() => {
    active.current = visit;
    return () => {
      active.current = null;
    };
  }, [visit]);

  type Attempt = { submitted: NewSessionSubmission; origin: typeof visit };
  const isCurrent = useCallback((origin: typeof visit) => {
    const connection = useConnectionStore.getState();
    return (
      active.current === origin &&
      draftActionAllowed(origin.epoch) &&
      connection.auth === origin.auth &&
      connection.draftScope === origin.scope &&
      connection.hostInstanceId === origin.hostInstanceId
    );
  }, []);
  const stillAllowed = ({ origin, submitted }: Attempt) => {
    if (!isCurrent(origin) || origin.blocked) return false;
    const live = queryClient.getQueryData<Snapshot>(snapshotKey);
    const target = live?.projects.find((item) => item.id === submitted.projectId);
    return (
      !!target &&
      target.createdAt === origin.createdAt &&
      !target.archivedAt &&
      !target.killSwitch &&
      getNewSessionDraft(useNewSessionStore.getState(), submitted.projectId) ===
        submitted.options &&
      (!submitted.options.starterIssue ||
        origin.starterIssuesSupported ===
          (!!client.starterIssues &&
            isCapabilityAvailable(live?.capabilities, "sessions.starter_issues")))
    );
  };

  const [rawIssueBlocked, setRawIssueBlocked] = useState<
    (BlockedStarterIssueSend & { origin: typeof visit }) | null
  >(null);
  const [rawMaterialBlocked, setRawMaterialBlocked] = useState<
    (BlockedMaterialSend & { origin: typeof visit }) | null
  >(null);
  const [rawStartNotice, setRawStartNotice] = useState<StartDraftNotice | null>(null);
  const [refreshingMaterial, setRefreshingMaterial] = useState(false);
  const materialRefreshSeqRef = useRef(0);
  const issueBlocked =
    rawIssueBlocked?.origin === visit && rawIssueBlocked.issue === options.starterIssue
      ? rawIssueBlocked
      : null;
  const materialBlocked =
    rawMaterialBlocked?.origin === visit && rawMaterialBlocked.material === options.materialRef
      ? rawMaterialBlocked
      : null;
  const startNotice =
    rawStartNotice && rawStartNotice.projectId === projectId && rawStartNotice.epoch === epoch
      ? rawStartNotice
      : null;
  const clearIssueBlocked = useCallback(() => {
    if (active.current === visit && draftActionAllowed(visit.epoch)) setRawIssueBlocked(null);
  }, [visit]);
  const clearMaterialBlocked = useCallback(() => {
    if (active.current === visit && draftActionAllowed(visit.epoch)) setRawMaterialBlocked(null);
  }, [visit]);
  const clearStartNotice = useCallback(() => {
    setRawStartNotice(null);
  }, []);
  const unlinkStarterIssue = () => {
    if (!isCurrent(visit) || !options.starterIssue) return;
    const sessions = useNewSessionStore.getState();
    if (getNewSessionDraft(sessions, projectId).starterIssue !== options.starterIssue) return;
    sessions.setStarterIssue(projectId, null);
    setRawIssueBlocked(null);
  };
  const unlinkMaterial = useCallback(() => {
    if (!isCurrent(visit) || !options.materialRef) return;
    const sessions = useNewSessionStore.getState();
    if (getNewSessionDraft(sessions, projectId).materialRef !== options.materialRef) return;
    materialRefreshSeqRef.current += 1;
    sessions.setMaterialRef(projectId, null);
    setRawMaterialBlocked(null);
    setRefreshingMaterial(false);
  }, [isCurrent, options.materialRef, projectId, visit]);
  const refreshMaterial = useCallback(async () => {
    const linked = getNewSessionDraft(useNewSessionStore.getState(), projectId).materialRef ?? null;
    if (!linked || !client.projectMaterials || !isCurrent(visit)) return;
    const origin = visit;
    const refreshSeq = ++materialRefreshSeqRef.current;
    setRefreshingMaterial(true);
    try {
      const fresh = await client.projectMaterials.preview(projectId, linked.id, { forSend: false });
      const liveMaterial =
        getNewSessionDraft(useNewSessionStore.getState(), projectId).materialRef ?? null;
      if (
        !isCurrent(origin) ||
        materialRefreshSeqRef.current !== refreshSeq ||
        liveMaterial !== linked
      ) {
        return;
      }
      useNewSessionStore.getState().setMaterialRef(projectId, toMaterialDraftRef(fresh));
      setRawMaterialBlocked(null);
    } catch (error) {
      const liveMaterial =
        getNewSessionDraft(useNewSessionStore.getState(), projectId).materialRef ?? null;
      if (
        lockIfUnauthorized(error, origin.epoch) ||
        !isCurrent(origin) ||
        materialRefreshSeqRef.current !== refreshSeq ||
        liveMaterial !== linked
      ) {
        return;
      }
      const reason = classifyMaterialApiError(error) ?? "request_failed";
      setRawMaterialBlocked({
        projectId,
        reason,
        material: linked,
        serverMessage: error instanceof Error ? error.message : undefined,
        origin,
      });
    } finally {
      if (active.current === origin && materialRefreshSeqRef.current === refreshSeq) {
        setRefreshingMaterial(false);
      }
    }
  }, [client.projectMaterials, isCurrent, projectId, visit]);
  const showIssueBlocked = (issue: StarterIssueDraftRef, reason: StarterIssueSendBlockReason) => {
    setRawIssueBlocked({ projectId, reason, issue, origin: visit });
    if (reason !== "offline" && reason !== "unsupported") {
      void queryClient.invalidateQueries({ queryKey: ["starter-issues", projectId] });
    }
  };
  type PendingConflict = { record: ConflictRecord; request: StartSessionRequestInit };
  const conflictKey = ["draft-conflict", projectId, epoch];
  const { data: conflict } = useQuery<PendingConflict | null>({
    queryKey: conflictKey,
    queryFn: skipToken,
  });
  const setConflict = (value: PendingConflict | null) =>
    queryClient.setQueryData(conflictKey, value);
  const mutationKey = ["new-session", projectId];
  const sending = useIsMutating({ mutationKey }) > 0;
  const sendInFlight = useRef<NewSessionSubmission | null>(null);
  const [rawRecallBlocked, setRecallBlocked] = useState<{
    reason: RecallBlockReason;
    options: NewSessionDraft;
  } | null>(null);
  const recallBlocked =
    rawRecallBlocked && rawRecallBlocked.options === options ? rawRecallBlocked.reason : null;
  const [sentRecall] = useState(() => new WeakMap<NewSessionSubmission, SentRecall>());
  const recallSent = (
    submitted: NewSessionSubmission,
    { projectId, quoteRefs, excludeMemoryIds }: SentRecall,
  ) => {
    sentRecall.set(submitted, { projectId, quoteRefs, excludeMemoryIds });
  };
  const isCurrentDraft = (attempt: Attempt) =>
    stillAllowed(attempt) &&
    getDraft(useComposerStore.getState(), draftKey) === attempt.submitted.draft;
  const recallRefused = (error: unknown, attempt: Attempt) => {
    const sent = sentRecall.get(attempt.submitted);
    if (!sent || !isRecallSendError(error, sent)) return false;
    invalidateRecallQueries(queryClient, sent);
    if (!isCurrentDraft(attempt)) return "stale";
    setRecallBlocked({ reason: recallErrorReason(error), options: attempt.submitted.options });
    return "shown";
  };
  const [decisions] = useState(
    () => new WeakMap<ConflictOutcome, Attempt & { input: UserInputInit | undefined }>(),
  );
  const complete = ({ submitted, origin }: Attempt, sessionId: string, input?: UserInputInit) => {
    if (submitted.epoch !== getComposerDraftAuthEpoch()) return;
    const unchanged = completeNewSessionDraft(submitted, sessionId, input);
    setConflict(null);
    if (!draftActionAllowed(submitted.epoch)) return;
    if (!unchanged || !isCurrent(origin) || isClientDisconnected()) {
      const open = () => {
        if (!draftActionAllowed(submitted.epoch)) return;
        void navigate({ to: "/sessions/$sessionId", params: { sessionId } });
      };
      toast.success(t("session.created"), { action: { label: t("stopAll.open"), onClick: open } });
      return;
    }
    void navigate({ to: "/sessions/$sessionId", params: { sessionId }, replace: true });
  };
  const skipped = ({ submitted, origin }: Attempt) => {
    setConflict(null);
    if (
      isCurrent(origin) &&
      !isClientDisconnected() &&
      getDraft(useComposerStore.getState(), draftKey) === submitted.draft &&
      getNewSessionDraft(useNewSessionStore.getState(), projectId) === submitted.options
    ) {
      void navigate({ to: "/projects/$projectId", params: { projectId } });
    }
  };

  const revalidateStarterIssueForSend = async (
    linkedIssue: StarterIssueDraftRef,
  ): Promise<
    | { readonly ok: true; readonly issue: GitHubIssueRef }
    | { readonly ok: false; readonly reason: StarterIssueSendBlockReason }
  > => {
    if (isClientDisconnected()) return { ok: false, reason: "offline" };
    if (!starterIssuesSupported || !client.starterIssues) {
      return { ok: false, reason: "unsupported" };
    }
    try {
      const reval = await client.starterIssues.revalidate(projectId, linkedIssue.number, {
        repo: linkedIssue.repo,
        forSend: true,
      });
      const reason = starterIssueFailure(linkedIssue, reval);
      if (reason) return { ok: false, reason };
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
      if (lockIfUnauthorized(error, epoch)) return { ok: false, reason: "permission_denied" };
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
    mutationFn: async (attempt: Attempt & { input: UserInputInit }) => {
      if (!stillAllowed(attempt)) return { kind: "aborted" as const };
      const { input, submitted } = attempt;
      const linkedIssue = submitted.options.starterIssue;
      let verifiedIssue: GitHubIssueRef | null = null;
      if (linkedIssue) {
        const checked = await revalidateStarterIssueForSend(linkedIssue);
        if (!stillAllowed(attempt)) return { kind: "aborted" as const };
        if (!checked.ok) {
          return { kind: "issue_blocked" as const, issue: linkedIssue, reason: checked.reason };
        }
        verifiedIssue = checked.issue;
      }
      const recallBlock = recall.verify ? await recall.verify() : null;
      if (!stillAllowed(attempt)) return { kind: "aborted" as const };
      if (recallBlock) return { kind: "recall_blocked" as const, reason: recallBlock };
      if (isClientDisconnected()) throw createOfflineApiError();
      const replaced = conflict && isPersisted(conflict.record) ? conflict.record.id : undefined;
      const linkedMaterial = submitted.options.materialRef ?? null;
      const request = buildStartRequest(
        projectId,
        input,
        resolved,
        workKey,
        verifiedIssue,
        linkedMaterial ? toWireMaterialRef(linkedMaterial) : null,
        recall,
        replaced ? null : attempt.origin.headroomSelection,
        queryClient.getQueryData<Snapshot>(snapshotKey)?.providers,
        submitted.options.pinnedSkills,
      );
      recallSent(submitted, request);
      const result = await client.startSession(
        replaced ? { ...request, replacesConflict: replaced } : request,
      );
      if (submitted.epoch !== getComposerDraftAuthEpoch()) return { kind: "aborted" as const };
      if (result.status === "conflict") {
        const canFetch = draftActionAllowed(submitted.epoch) && !isClientDisconnected();
        const persisted =
          result.conflictId && canFetch
            ? (await client.listConflicts({ projectId })).find((c) => c.id === result.conflictId)
            : undefined;
        const record = persisted ?? localConflict(request, result);
        if (!canFetch && result.conflictId) record.id = result.conflictId;
        return { kind: "started" as const, request, result, record };
      }
      if (result.status === "started" || result.status === "queued") {
        await ensureInSnapshot(client, queryClient, result.sessionId, submitted.epoch);
      }
      return { kind: "started" as const, request, result, record: null };
    },
    onSuccess: (outcome, attempt) => {
      const { submitted, origin } = attempt;
      if (submitted.epoch !== getComposerDraftAuthEpoch() || outcome.kind === "aborted") return;
      if (outcome.kind === "recall_blocked") {
        if (stillAllowed(attempt)) {
          setRecallBlocked({ reason: outcome.reason, options: attempt.submitted.options });
        }
        return;
      }
      if (outcome.kind === "issue_blocked") {
        if (stillAllowed(attempt)) showIssueBlocked(outcome.issue, outcome.reason);
        return;
      }
      setRawIssueBlocked(null);
      setRawMaterialBlocked(null);
      setRawStartNotice(null);
      const { request, result, record } = outcome;
      if (draftActionAllowed(submitted.epoch) && !isClientDisconnected()) {
        void queryClient.invalidateQueries({ queryKey: ["conflicts"] });
      }
      switch (result.status) {
        case "conflict":
          setConflict(record ? { record, request } : null);
          return;
        case "skipped":
          skipped(attempt);
          return;
        case "queued":
        case "started":
        case "joined":
          if (result.status === "queued" && isCurrent(origin)) toast("Queued behind running work");
          complete(
            attempt,
            result.sessionId,
            result.status === "joined" ? undefined : request.input,
          );
          return;
      }
    },
    onError: (error, { submitted, origin }) => {
      if (lockIfUnauthorized(error, submitted.epoch) || !isCurrent(origin)) return;
      if (recallRefused(error, { submitted, origin })) return;
      const linkedMaterial = submitted.options.materialRef ?? null;
      const materialReason = linkedMaterial ? classifyMaterialApiError(error) : null;
      if (linkedMaterial && materialReason) {
        setRawMaterialBlocked({
          projectId,
          reason: materialReason,
          material: linkedMaterial,
          serverMessage: error.message,
          origin,
        });
        return;
      }
      const startErrorKind = classifyStartSessionError(error);
      if (
        startErrorKind === "headroom_changed" ||
        startErrorKind === "invalid_headroom_selection"
      ) {
        headroom.onInvalidated?.();
        setRawStartNotice({
          projectId,
          epoch: submitted.epoch,
          kind: startErrorKind,
          message: error.message,
        });
        return;
      }
      if (startErrorKind === "account_selection_required") {
        setRawStartNotice({
          projectId,
          epoch: submitted.epoch,
          kind: startErrorKind,
          message: error.message,
        });
        if (!isClientDisconnected()) {
          policy.refresh();
        }
        return;
      }
      if (!isClientDisconnected() && !(error instanceof ApiRequestError && error.status === 0)) {
        policy.refresh();
      }
      toast.error("Couldn't start the session", { description: error.message });
    },
    onSettled: (_result, _error, { submitted }) => {
      if (sendInFlight.current === submitted) sendInFlight.current = null;
    },
  });

  const keyChanged = Boolean(conflict) && (conflict?.request.workKey ?? "") !== workKey.trim();

  const decide = async (decision: ConflictDecision): Promise<StartSessionResponse> => {
    if (!conflict) throw new Error("No conflict to resolve");
    if (!isCurrent(visit) || isClientDisconnected()) throw createOfflineApiError();
    const { record } = conflict;
    const skip = decision.resolution === "skip";
    const submitted = captureNewSessionDraft(projectId);
    const attempt = { submitted, origin: visit };
    let request = conflict.request;
    if (!skip) {
      if (keyChanged) throw new Error("The work key changed: send the draft again");
      if (policy.message) throw new Error(policy.message);
      if (!canSendDraft(submitted.draft)) throw new Error("Write the task in the composer first");
      if (!stillAllowed(attempt) || submitted.options !== options) {
        throw new StaleConflictAttemptError();
      }
      let verifiedIssue: GitHubIssueRef | null = null;
      const linkedIssue = submitted.options.starterIssue;
      if (linkedIssue) {
        const checked = await revalidateStarterIssueForSend(linkedIssue);
        if (!isCurrentDraft(attempt)) throw new StaleConflictAttemptError();
        if (!checked.ok) {
          showIssueBlocked(linkedIssue, checked.reason);
          throw new Error(checked.reason);
        }
        setRawIssueBlocked(null);
        verifiedIssue = checked.issue;
      }
      const recallBlock = recall.verify ? await recall.verify() : null;
      if (!isCurrentDraft(attempt)) throw new StaleConflictAttemptError();
      if (recallBlock) {
        setRecallBlocked({ reason: recallBlock, options: submitted.options });
        throw new Error(getRecallCopy(language).reasons[recallBlock]);
      }
      const linkedMaterial = submitted.options.materialRef ?? null;
      request = buildStartRequest(
        projectId,
        draftInput(submitted.draft),
        resolved,
        record.request.workKey,
        verifiedIssue,
        linkedMaterial ? toWireMaterialRef(linkedMaterial) : null,
        recall,
        null,
        queryClient.getQueryData<Snapshot>(snapshotKey)?.providers,
        submitted.options.pinnedSkills,
      );
    }
    if (isClientDisconnected()) throw createOfflineApiError();
    if (!skip) recallSent(submitted, request);
    try {
      const result = isPersisted(record)
        ? (
            await client.resolveConflict(record.id, {
              ...decision,
              ...(skip ? {} : { start: request }),
            })
          ).result
        : await client.startSession({ ...request, conflict: decision });
      decisions.set(result, { ...attempt, input: request.input });
      return result;
    } catch (error) {
      const unauthorized = lockIfUnauthorized(error, submitted.epoch);
      if (!isCurrent(visit) || !isCurrentDraft(attempt)) throw new StaleConflictAttemptError();
      if (!skip) {
        const refusal = recallRefused(error, attempt);
        if (refusal === "stale") throw new StaleConflictAttemptError();
        if (refusal === "shown")
          throw new Error(getRecallCopy(language).reasons[recallErrorReason(error)]);
        const startErrorKind = classifyStartSessionError(error);
        if (
          startErrorKind === "headroom_changed" ||
          startErrorKind === "invalid_headroom_selection"
        ) {
          headroom.onInvalidated?.();
          setRawStartNotice({
            projectId,
            epoch: submitted.epoch,
            kind: startErrorKind,
            message: error instanceof Error ? error.message : String(error),
          });
        } else if (startErrorKind === "account_selection_required") {
          setRawStartNotice({
            projectId,
            epoch: submitted.epoch,
            kind: startErrorKind,
            message: error instanceof Error ? error.message : String(error),
          });
        }
      }
      if (
        !unauthorized &&
        !skip &&
        !isClientDisconnected() &&
        !(error instanceof ApiRequestError && error.status === 0)
      ) {
        policy.refresh();
      }
      throw error;
    }
  };

  const onConflictResolved = (outcome: ConflictOutcome) => {
    const attempt = decisions.get(outcome);
    if (!attempt) return;
    decisions.delete(outcome);
    if (attempt.submitted.epoch !== getComposerDraftAuthEpoch()) return;
    if (outcome.sessionId && ["started", "queued", "joined"].includes(outcome.status)) {
      const startedHere = outcome.status !== "joined";
      if (startedHere) {
        void ensureInSnapshot(client, queryClient, outcome.sessionId, attempt.submitted.epoch);
      }
      complete(attempt, outcome.sessionId, startedHere ? attempt.input : undefined);
      return;
    }
    if (outcome.status === "skipped") skipped(attempt);
    else setConflict(null);
  };

  const canStart = canSendDraft(draft);
  const shown = conflict &&
    !checkingDrafts &&
    auth !== "unauthorized" && {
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
      setRecallBlocked(null);
      if (
        !isCurrent(visit) ||
        blocked ||
        !canStart ||
        sendInFlight.current?.projectId === projectId ||
        queryClient.isMutating({ mutationKey })
      ) {
        return;
      }
      if (isClientDisconnected()) {
        toast.error("Couldn't start the session", { description: offlineActionErrorMessage() });
        return;
      }
      if (
        visit.headroomSelection &&
        isHeadroomSelectionExpired(
          visit.headroomSelection,
          undefined,
          queryClient.getQueryData<Snapshot>(snapshotKey)?.providers,
        )
      ) {
        headroom.onInvalidated?.();
        setRawStartNotice({
          projectId,
          epoch,
          kind: "headroom_changed",
          message: "",
        });
        return;
      }
      const submitted = captureNewSessionDraft(projectId);
      if (submitted.draft !== draft || submitted.options !== options) return;
      setRawIssueBlocked(null);
      setRawMaterialBlocked(null);
      setRawStartNotice(null);
      sendInFlight.current = submitted;
      start.mutate({ input, submitted, origin: visit });
    },
    sending,
    conflict: shown,
    issueBlocked,
    clearIssueBlocked,
    unlinkStarterIssue,
    materialBlocked,
    startNotice,
    clearStartNotice,
    recallBlocked,
    refreshingMaterial,
    clearMaterialBlocked,
    refreshMaterial,
    unlinkMaterial,
    startBlocked:
      policy.message ??
      (disconnected
        ? offlineActionErrorMessage(language)
        : blockKind
          ? getStarterCopy(language).blockNotices[blockKind]
          : !canStart
            ? "The composer is empty: write the task to start it, or skip"
            : keyChanged
              ? "The work key changed: send the draft again to check it"
              : null),
    decide,
    onConflictResolved,
  };
}
