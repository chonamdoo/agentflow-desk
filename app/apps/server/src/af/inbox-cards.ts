import { afActionKey, type InboxItem, type JsonValue } from "@codeden/contracts";
import type { AfBoardAction, ProjectionCardRecord, ProjectionDb } from "./projection-db";

export interface AfAbortingEntry {
  readonly project: string;
  readonly firstSeenAt: number;
}

export interface AfItemSeenEntry {
  readonly project: string;
  readonly firstSeenAt: string;
}

export interface AfInboxState {
  readonly abortingSince: Map<string, AfAbortingEntry>;
  readonly itemFirstSeenAt: Map<string, AfItemSeenEntry>;
  readonly confirmedItems: Map<string, InboxItem>;
}

export function createAfInboxState(): AfInboxState {
  return {
    abortingSince: new Map<string, AfAbortingEntry>(),
    itemFirstSeenAt: new Map<string, AfItemSeenEntry>(),
    confirmedItems: new Map<string, InboxItem>(),
  };
}

const DB_INBOX_STATES = new WeakMap<ProjectionDb, AfInboxState>();
const PATH_INBOX_STATES = new Map<string, AfInboxState>();
const DEFAULT_INBOX_STATE = createAfInboxState();

export function getOrCreateInboxState(
  db?: ProjectionDb | null,
  state?: AfInboxState,
): AfInboxState {
  if (state) return state;
  if (!db) return DEFAULT_INBOX_STATE;
  let existing = DB_INBOX_STATES.get(db);
  if (existing) return existing;
  if (db.dbPath && db.dbPath !== ":memory:") {
    existing = PATH_INBOX_STATES.get(db.dbPath);
    if (!existing) {
      existing = createAfInboxState();
      PATH_INBOX_STATES.set(db.dbPath, existing);
    }
    DB_INBOX_STATES.set(db, existing);
    return existing;
  }
  existing = createAfInboxState();
  DB_INBOX_STATES.set(db, existing);
  return existing;
}

export function resetAfInboxState(): void {
  PATH_INBOX_STATES.clear();
  DEFAULT_INBOX_STATE.abortingSince.clear();
  DEFAULT_INBOX_STATE.itemFirstSeenAt.clear();
  DEFAULT_INBOX_STATE.confirmedItems.clear();
}

const WAITING_ON_KIND: Readonly<Record<string, "approval" | "question" | "spec_approval">> =
  Object.freeze({
    human_approval: "approval",
    human_decision: "question",
    spec: "spec_approval",
  });

function mapActionKind(op: string): "approval" | "question" | "spec_approval" | null {
  if (op === "approve") return "approval";
  if (op === "decide") return "question";
  if (op === "spec_approve" || op === "spec_confirm") return "spec_approval";
  return null;
}

function recordFirstSeen(
  state: AfInboxState,
  activeItemIds: Set<string>,
  id: string,
  project: string,
  nowIso: string,
): string {
  activeItemIds.add(id);
  let seen = state.itemFirstSeenAt.get(id);
  if (!seen) {
    seen = { project, firstSeenAt: nowIso };
    state.itemFirstSeenAt.set(id, seen);
  }
  return seen.firstSeenAt;
}

function buildActionResolution(
  card: ProjectionCardRecord,
  action: AfBoardAction,
  actionIdx: number,
): JsonValue {
  const rawAction = action as unknown as Record<string, unknown>;
  const payloadAction: Record<string, JsonValue> = { op: action.op };
  if (typeof rawAction.label === "string") payloadAction.label = rawAction.label;
  if (Array.isArray(action.argv)) payloadAction.argv = action.argv;
  if (Array.isArray(rawAction.choices)) {
    payloadAction.choices = rawAction.choices as unknown as JsonValue;
  }
  if (typeof rawAction.decision === "string") payloadAction.decision = rawAction.decision;
  if (typeof rawAction.question === "string") payloadAction.question = rawAction.question;
  if (rawAction.input === "text") payloadAction.input = rawAction.input;
  if (typeof rawAction.rev === "number") payloadAction.rev = rawAction.rev;
  if (typeof rawAction.delta === "string") payloadAction.delta = rawAction.delta;

  const actionKey = afActionKey(action);
  const body: JsonValue | null =
    card.run && actionKey
      ? {
          project: card.project,
          run: card.run,
          op: action.op,
          index: actionIdx,
          action_key: actionKey,
        }
      : null;
  const afPayload: Record<string, JsonValue> = {
    op: "act",
    endpoint: "/api/af/act",
    body,
    project: card.project,
    cardKey: card.key,
    action: payloadAction,
  };
  if (card.run) afPayload.run = card.run;
  if (Array.isArray(action.argv)) afPayload.argv = action.argv;
  return { af: afPayload };
}

export function collectCardInboxItems(
  db: ProjectionDb,
  cards: ProjectionCardRecord[],
  state: AfInboxState,
  nowMs: number,
  abortThresholdSec: number,
  items: InboxItem[],
): { activeAbortingKeys: Set<string>; activeItemIds: Set<string> } {
  const nowIso = new Date(nowMs).toISOString();
  const activeAbortingKeys = new Set<string>();
  const activeItemIds = new Set<string>();

  for (const card of cards) {
    if (!db.canReadProjectSnapshot(card.project)) continue;
    if (card.card_state === "NEEDS_YOU") {
      const runRecord = card.run ? db.getRun(card.project, card.run) : null;
      const actions = runRecord?.row?.actions;
      if (Array.isArray(actions) && actions.length > 0) {
        for (let idx = 0; idx < actions.length; idx += 1) {
          const action = actions[idx];
          if (!action) continue;
          const kind = mapActionKind(action.op);
          if (!kind) continue;
          const rawAction = action as unknown as Record<string, unknown>;
          const actionLabel = typeof rawAction.label === "string" ? rawAction.label : undefined;
          const actionQuestion =
            typeof rawAction.question === "string" ? rawAction.question : undefined;
          const actionDelta = typeof rawAction.delta === "string" ? rawAction.delta : undefined;
          const title =
            actionLabel ||
            (card.title ? `Action needed: ${card.title}` : `Action needed: ${card.key}`);
          const body =
            actionQuestion ||
            actionDelta ||
            (card.title ? `Action required for ${card.title}` : null);
          const id = `af:${card.project}:${card.key}:${kind}:${idx}`;
          const createdAt = recordFirstSeen(state, activeItemIds, id, card.project, nowIso);
          items.push({
            id,
            kind,
            status: "open",
            priority: "high",
            notify: "needs_you",
            title,
            body,
            projectId: card.project,
            sessionId: null,
            threadId: null,
            itemId: null,
            requestId: card.request_id ?? null,
            issue: null,
            pr: null,
            automationRunId: null,
            attempts: 1,
            createdAt,
            updatedAt: createdAt,
            resolvedAt: null,
            resolution: buildActionResolution(card, action, idx),
          });
        }
      } else {
        const waitingOn = runRecord?.row?.waiting_on;
        const kind: "approval" | "question" | "spec_approval" =
          waitingOn && Object.hasOwn(WAITING_ON_KIND, waitingOn)
            ? (WAITING_ON_KIND[waitingOn] ?? "approval")
            : "approval";
        const id = `af:${card.project}:${card.key}:${kind}`;
        const createdAt = recordFirstSeen(state, activeItemIds, id, card.project, nowIso);
        items.push({
          id,
          kind,
          status: "open",
          priority: "high",
          notify: "needs_you",
          title: card.title ? `Action needed: ${card.title}` : `Action needed: ${card.key}`,
          body: null,
          projectId: card.project,
          sessionId: null,
          threadId: null,
          itemId: null,
          requestId: card.request_id ?? null,
          issue: null,
          pr: null,
          automationRunId: null,
          attempts: 1,
          createdAt,
          updatedAt: createdAt,
          resolvedAt: null,
          resolution: {
            af: {
              op: "act",
              endpoint: "/api/af/act",
              body: null,
              project: card.project,
              cardKey: card.key,
              ...(card.run ? { run: card.run } : {}),
              waitingOn: waitingOn ?? "human_approval",
            },
          } as JsonValue,
        });
      }
      continue;
    }

    if (card.card_state === "BLOCKED") {
      const runRecord = card.run ? db.getRun(card.project, card.run) : null;
      if (runRecord?.row?.desired === "aborted" || runRecord?.row?.intent_pending === true) {
        continue;
      }
      const recoveryList = runRecord?.row?.cleanup?.recovery;
      const recoveryBody =
        recoveryList && recoveryList.length > 0 ? recoveryList.join("\n") : undefined;
      const waitingOn = runRecord?.row?.waiting_on;
      const waitingOnBody = waitingOn && waitingOn !== "none" ? waitingOn : undefined;
      const body = recoveryBody || waitingOnBody || card.title || "Execution blocked";
      const originCardId =
        typeof card.origin === "string" && card.origin.startsWith("card:")
          ? card.origin.slice("card:".length)
          : undefined;
      let op: "abort" | "abort-run" = "abort";
      let endpoint = "/api/af/abort";
      let resBody: JsonValue | null = null;
      if (originCardId && /^[A-Za-z0-9_-]{1,64}$/.test(originCardId)) {
        op = "abort";
        endpoint = "/api/af/abort";
        resBody = { project: card.project, card: originCardId };
      } else if (card.run) {
        op = "abort-run";
        endpoint = "/api/af/abort-run";
        resBody = { project: card.project, run: card.run };
      }
      const id = `af:${card.project}:${card.key}:run_failed`;
      const createdAt = recordFirstSeen(state, activeItemIds, id, card.project, nowIso);
      items.push({
        id,
        kind: "run_failed",
        status: "open",
        priority: "high",
        notify: "failure",
        title: card.title ? `Run failed: ${card.title}` : `Run failed: ${card.key}`,
        body,
        projectId: card.project,
        sessionId: null,
        threadId: null,
        itemId: null,
        requestId: card.request_id ?? null,
        issue: null,
        pr: null,
        automationRunId: null,
        attempts: 1,
        createdAt,
        updatedAt: createdAt,
        resolvedAt: null,
        resolution: {
          af: {
            op,
            endpoint,
            body: resBody,
            project: card.project,
            cardKey: card.key,
            ...(card.run ? { run: card.run } : {}),
          },
        } as JsonValue,
      });
      continue;
    }

    if (card.card_state === "READY_TO_MERGE") {
      const id = `af:${card.project}:${card.key}:pr_review`;
      const createdAt = recordFirstSeen(state, activeItemIds, id, card.project, nowIso);
      items.push({
        id,
        kind: "pr_review",
        status: "open",
        priority: "normal",
        notify: "needs_you",
        title: card.title ? `Ready to merge: ${card.title}` : `Ready to merge: ${card.key}`,
        body: card.title ?? null,
        projectId: card.project,
        sessionId: null,
        threadId: null,
        itemId: null,
        requestId: card.request_id ?? null,
        issue: null,
        pr: null,
        automationRunId: null,
        attempts: 1,
        createdAt,
        updatedAt: createdAt,
        resolvedAt: null,
        resolution: {
          af: {
            op: "publish",
            endpoint: "/api/af/publish",
            body: card.run ? { project: card.project, run: card.run } : null,
            project: card.project,
            cardKey: card.key,
            ...(card.run ? { run: card.run } : {}),
          },
        } as JsonValue,
      });
      continue;
    }

    if (card.card_state === "ABORTING") {
      const abortKey = `${card.project}:${card.key}`;
      activeAbortingKeys.add(abortKey);
      let entry = state.abortingSince.get(abortKey);
      if (!entry) {
        entry = { project: card.project, firstSeenAt: nowMs };
        state.abortingSince.set(abortKey, entry);
      }
      if (nowMs - entry.firstSeenAt <= abortThresholdSec * 1000) continue;
      const runRecord = card.run ? db.getRun(card.project, card.run) : null;
      const recoveryList = runRecord?.row?.cleanup?.recovery;
      const body =
        recoveryList && recoveryList.length > 0 ? recoveryList.join("\n") : "다음 조작이 정리한다";
      const id = `af:${card.project}:${card.key}:cleanup_failed`;
      const createdAt = recordFirstSeen(state, activeItemIds, id, card.project, nowIso);
      items.push({
        id,
        kind: "cleanup_failed",
        status: "open",
        priority: "high",
        notify: "failure",
        title: card.title ? `Cleanup failed: ${card.title}` : `Cleanup failed: ${card.key}`,
        body,
        projectId: card.project,
        sessionId: null,
        threadId: null,
        itemId: null,
        requestId: card.request_id ?? null,
        issue: null,
        pr: null,
        automationRunId: null,
        attempts: 1,
        createdAt,
        updatedAt: createdAt,
        resolvedAt: null,
        resolution: {
          af: {
            op: "reconcile",
            endpoint: "/api/af/reconcile",
            body: card.run ? { project: card.project, run: card.run } : null,
            project: card.project,
            cardKey: card.key,
            ...(card.run ? { run: card.run } : {}),
          },
        } as JsonValue,
      });
    }
  }

  return { activeAbortingKeys, activeItemIds };
}
