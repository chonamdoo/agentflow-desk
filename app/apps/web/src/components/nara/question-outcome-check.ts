import type { SessionSnapshot, Snapshot, UiLanguage } from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import type { CodeDenClient } from "@/lib/api";
import { isClientDisconnected, offlineActionErrorMessage } from "@/lib/offline-guard";
import { snapshotKey, TRANSCRIPT_PAGE_TURNS } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import {
  evaluateExpressReplyInSnapshots,
  findUserQuestionInSnapshots,
  matchesA2UiExpressReply,
  QUESTION_CHECK_FAILED_NOTICE,
  type QuestionCheckFirstState,
  type QuestionDockPayload,
  type QuestionOutcomeCheckResult,
} from "./question-dock-model";

export interface QuestionOutcomeEntry {
  readonly state: QuestionCheckFirstState;
  readonly message: string | null;
  readonly generation: number;
}

export interface ExpressRetryRecord {
  readonly text: string;
  readonly clientMessageId: string;
}

const MAX_OUTCOME_ENTRIES = 128;

const outcomeEntries = new Map<string, QuestionOutcomeEntry>();
const outcomeGenerations = new Map<string, number>();
const inFlightChecks = new Set<string>();
const inFlightSubmissions = new Set<string>();
const expressRetryIds = new Map<string, ExpressRetryRecord>();
const outcomeListeners = new Set<() => void>();

function notifyOutcomeListeners(): void {
  for (const listener of outcomeListeners) {
    listener();
  }
}

function subscribeOutcomeStore(listener: () => void): () => void {
  outcomeListeners.add(listener);
  return () => {
    outcomeListeners.delete(listener);
  };
}

function touchAndTrimMap<V>(map: Map<string, V>, key: string, value: V, limit: number): void {
  if (map.has(key)) map.delete(key);
  map.set(key, value);
  while (map.size > limit) {
    const oldest = map.keys().next().value;
    if (oldest === undefined) break;
    map.delete(oldest);
  }
}

function nextGeneration(scopeKey: string): number {
  const next = (outcomeGenerations.get(scopeKey) ?? 0) + 1;
  touchAndTrimMap(outcomeGenerations, scopeKey, next, MAX_OUTCOME_ENTRIES);
  return next;
}

export function questionOutcomeKey(sessionId: string, dockKey: string): string {
  return `${sessionId}\u0000${dockKey}`;
}

export function getQuestionOutcomeEntry(scopeKey: string | null): QuestionOutcomeEntry | null {
  if (!scopeKey) return null;
  return outcomeEntries.get(scopeKey) ?? null;
}

export function useQuestionOutcomeEntry(scopeKey: string | null): QuestionOutcomeEntry | null {
  return useSyncExternalStore(
    subscribeOutcomeStore,
    () => getQuestionOutcomeEntry(scopeKey),
    () => null,
  );
}

export function isQuestionSubmissionPending(scopeKey: string | null): boolean {
  if (!scopeKey) return false;
  return inFlightSubmissions.has(scopeKey);
}

export function useQuestionSubmissionPending(scopeKey: string | null): boolean {
  return useSyncExternalStore(
    subscribeOutcomeStore,
    () => isQuestionSubmissionPending(scopeKey),
    () => false,
  );
}

export function beginQuestionSubmission(scopeKey: string): boolean {
  if (inFlightSubmissions.has(scopeKey)) return false;
  inFlightSubmissions.add(scopeKey);
  notifyOutcomeListeners();
  return true;
}

export function endQuestionSubmission(scopeKey: string): void {
  if (inFlightSubmissions.delete(scopeKey)) {
    notifyOutcomeListeners();
  }
}

export function getQuestionExpressRetryId(scopeKey: string): ExpressRetryRecord | undefined {
  return expressRetryIds.get(scopeKey);
}

export function setQuestionExpressRetryId(scopeKey: string, record: ExpressRetryRecord): void {
  touchAndTrimMap(expressRetryIds, scopeKey, record, MAX_OUTCOME_ENTRIES);
}

export function clearQuestionExpressRetryId(scopeKey: string): void {
  expressRetryIds.delete(scopeKey);
}

export function markQuestionOutcomeUncertain(scopeKey: string): number {
  const generation = nextGeneration(scopeKey);
  touchAndTrimMap(
    outcomeEntries,
    scopeKey,
    { state: "idle", message: null, generation },
    MAX_OUTCOME_ENTRIES,
  );
  notifyOutcomeListeners();
  return generation;
}

export function beginQuestionOutcomeCheck(scopeKey: string): number | null {
  if (inFlightChecks.has(scopeKey)) return null;
  inFlightChecks.add(scopeKey);
  const generation = nextGeneration(scopeKey);
  touchAndTrimMap(
    outcomeEntries,
    scopeKey,
    { state: "checking", message: null, generation },
    MAX_OUTCOME_ENTRIES,
  );
  notifyOutcomeListeners();
  return generation;
}

export function endQuestionOutcomeCheck(scopeKey: string): void {
  inFlightChecks.delete(scopeKey);
}

export function updateQuestionOutcomeEntry(
  scopeKey: string,
  expectedGeneration: number,
  next: Omit<QuestionOutcomeEntry, "generation">,
): boolean {
  if ((outcomeGenerations.get(scopeKey) ?? 0) !== expectedGeneration) return false;
  if (!outcomeEntries.has(scopeKey)) return false;
  touchAndTrimMap(
    outcomeEntries,
    scopeKey,
    { ...next, generation: expectedGeneration },
    MAX_OUTCOME_ENTRIES,
  );
  notifyOutcomeListeners();
  return true;
}

export function clearQuestionOutcome(scopeKey: string, expectedGeneration?: number): boolean {
  if (
    expectedGeneration !== undefined &&
    (outcomeGenerations.get(scopeKey) ?? 0) !== expectedGeneration
  ) {
    return false;
  }
  const hadEntry = outcomeEntries.delete(scopeKey);
  nextGeneration(scopeKey);
  if (hadEntry) notifyOutcomeListeners();
  return hadEntry;
}

export function resetQuestionOutcomeStoreForTests(): void {
  outcomeEntries.clear();
  outcomeGenerations.clear();
  inFlightChecks.clear();
  inFlightSubmissions.clear();
  expressRetryIds.clear();
  notifyOutcomeListeners();
}

export function patchInboxRequestStatus(
  queryClient: QueryClient,
  sessionId: string,
  requestId: string,
  nextStatus: "resolved" | "dismissed",
): void {
  queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
    s
      ? {
          ...s,
          inbox: s.inbox.map((entry) =>
            entry.sessionId === sessionId &&
            entry.requestId === requestId &&
            entry.status === "open"
              ? { ...entry, status: nextStatus }
              : entry,
          ),
        }
      : s,
  );
}

function reflectSnapshotInTranscriptStore(
  sessionId: string,
  snapshot: SessionSnapshot,
  hostInstanceId: string | null,
): void {
  if (useConnectionStore.getState().hostInstanceId !== hostInstanceId) return;
  const store = useTranscriptsStore.getState();
  if (!store.byId[sessionId]) return;
  store.load(snapshot, { hostInstanceId });
}

async function fetchActiveSessionSnapshots(
  queryClient: QueryClient,
  sessionId: string,
): Promise<SessionSnapshot[]> {
  const activeQueries = queryClient.getQueryCache().findAll({
    queryKey: ["session", sessionId],
    type: "active",
  });
  if (activeQueries.length === 0) return [];
  await queryClient.refetchQueries(
    { queryKey: ["session", sessionId], type: "active" },
    { throwOnError: true },
  );
  const snapshots: SessionSnapshot[] = [];
  for (const query of activeQueries) {
    if (query.state.status === "error") {
      throw query.state.error ?? new Error(QUESTION_CHECK_FAILED_NOTICE);
    }
    const data = queryClient.getQueryData<SessionSnapshot>(query.queryKey);
    if (data) snapshots.push(data);
  }
  return snapshots;
}

async function fetchTargetedSessionSnapshot(
  client: CodeDenClient,
  sessionId: string,
  itemId: string,
): Promise<SessionSnapshot> {
  const hostInstanceId = useConnectionStore.getState().hostInstanceId;
  const targeted = await client.getSessionSnapshot(sessionId, {
    turns: TRANSCRIPT_PAGE_TURNS,
    countEarlier: false,
    item: itemId,
  });
  reflectSnapshotInTranscriptStore(sessionId, targeted, hostInstanceId);
  return targeted;
}

function hasExpressReplyInSnapshots(
  snapshots: readonly SessionSnapshot[],
  payload: QuestionDockPayload,
): boolean {
  for (const snapshot of snapshots) {
    for (const entry of snapshot.items) {
      if (
        entry.item.kind === "user_message" &&
        entry.item.input.text &&
        matchesA2UiExpressReply(payload, entry.item.input.text)
      ) {
        return true;
      }
    }
  }
  return false;
}

function toCheckErrorMessage(error: unknown): string {
  if (error instanceof Error && error.message.trim().length > 0) {
    return `${QUESTION_CHECK_FAILED_NOTICE} (${error.message})`;
  }
  return QUESTION_CHECK_FAILED_NOTICE;
}

export async function recheckRespondQuestionOutcome({
  client,
  queryClient,
  sessionId,
  itemId,
  requestId,
  lang,
}: {
  readonly client: CodeDenClient;
  readonly queryClient: QueryClient;
  readonly sessionId: string;
  readonly itemId: string;
  readonly requestId: string;
  readonly lang: UiLanguage;
}): Promise<QuestionOutcomeCheckResult> {
  if (isClientDisconnected()) {
    return { kind: "error", message: offlineActionErrorMessage(lang) };
  }
  try {
    const activeSnapshots = await fetchActiveSessionSnapshots(queryClient, sessionId);
    let matched = findUserQuestionInSnapshots(activeSnapshots, itemId, requestId);
    if (!matched) {
      const targeted = await fetchTargetedSessionSnapshot(client, sessionId, itemId);
      matched = findUserQuestionInSnapshots([targeted], itemId, requestId);
    }
    void queryClient.refetchQueries({ queryKey: snapshotKey, type: "active" }).catch(() => {});
    if (!matched) {
      return { kind: "missing" };
    }
    if (matched.status !== "in_progress") {
      patchInboxRequestStatus(
        queryClient,
        sessionId,
        requestId,
        matched.status === "declined" ? "dismissed" : "resolved",
      );
      return { kind: "settled", item: matched };
    }
    return { kind: "open" };
  } catch (error) {
    return { kind: "error", message: toCheckErrorMessage(error) };
  }
}

export async function recheckExpressQuestionOutcome({
  client,
  queryClient,
  sessionId,
  messageId,
  payload,
  lang,
}: {
  readonly client: CodeDenClient;
  readonly queryClient: QueryClient;
  readonly sessionId: string;
  readonly messageId: string;
  readonly payload: QuestionDockPayload;
  readonly lang: UiLanguage;
}): Promise<QuestionOutcomeCheckResult> {
  if (isClientDisconnected()) {
    return { kind: "error", message: offlineActionErrorMessage(lang) };
  }
  try {
    const activeSnapshots = await fetchActiveSessionSnapshots(queryClient, sessionId);
    let status = evaluateExpressReplyInSnapshots(activeSnapshots, messageId, payload);
    if (status === "missing") {
      const targeted = await fetchTargetedSessionSnapshot(client, sessionId, messageId);
      status = evaluateExpressReplyInSnapshots([targeted], messageId, payload);
      if (status === "open" && hasExpressReplyInSnapshots(activeSnapshots, payload)) {
        status = "settled";
      }
    }
    if (status === "settled") return { kind: "settled" };
    if (status === "missing") return { kind: "missing" };
    return { kind: "open" };
  } catch (error) {
    return { kind: "error", message: toCheckErrorMessage(error) };
  }
}
