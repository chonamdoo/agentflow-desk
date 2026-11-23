import { existsSync } from "node:fs";
import type { InboxCounts, InboxItem, JsonValue, ListInboxQuery } from "@codeden/contracts";
import type { AppServices } from "../services/container";
import { type AfAttachLoop, getAttachFailedInboxItems } from "./attach-loop";
import { type AfPrObserver, getPrUnreachableInboxItems } from "./pr-observer";
import {
  type AfBoardAction,
  type ProjectionCardRecord,
  ProjectionDb,
  projectionDbPath,
} from "./projection-db";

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
  if (state) {
    return state;
  }
  if (!db) {
    return DEFAULT_INBOX_STATE;
  }
  let existing = DB_INBOX_STATES.get(db);
  if (existing) {
    return existing;
  }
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

export interface AfInboxComputeOptions {
  readonly state?: AfInboxState;
  readonly now?: number | (() => number);
  readonly abortThresholdSec?: number;
  readonly attachLoop?: AfAttachLoop;
  readonly prObserver?: AfPrObserver;
}

export function isAfInboxId(id: string): boolean {
  return id.startsWith("af:");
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

function buildActionResolution(
  card: ProjectionCardRecord,
  action: AfBoardAction,
  actionIdx: number,
): JsonValue {
  const rawAction = action as unknown as Record<string, unknown>;
  const payloadAction: Record<string, JsonValue> = {
    op: action.op,
  };
  if (typeof rawAction.label === "string") payloadAction.label = rawAction.label;
  if (Array.isArray(action.argv)) payloadAction.argv = action.argv;
  if (Array.isArray(rawAction.choices)) {
    payloadAction.choices = rawAction.choices as unknown as JsonValue;
  }
  if (typeof rawAction.decision === "string") payloadAction.decision = rawAction.decision;
  if (typeof rawAction.question === "string") payloadAction.question = rawAction.question;
  if (typeof rawAction.rev === "number") payloadAction.rev = rawAction.rev;
  if (typeof rawAction.delta === "string") payloadAction.delta = rawAction.delta;

  const body: JsonValue | null = card.run
    ? {
        project: card.project,
        run: card.run,
        op: action.op,
        index: actionIdx,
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

export function computeAfInboxItems(
  db?: ProjectionDb | null,
  query?: ListInboxQuery,
  options?: AfInboxComputeOptions,
): InboxItem[] {
  if (!db) return [];
  if (query?.status !== undefined && query.status !== "open") return [];
  if (query?.sessionId) return [];

  const state = getOrCreateInboxState(db, options?.state);
  const nowMs = typeof options?.now === "function" ? options.now() : (options?.now ?? Date.now());
  const nowIso = new Date(nowMs).toISOString();
  const cards = db.getCards(query?.projectId);
  const items = options?.attachLoop
    ? getAttachFailedInboxItems(options.attachLoop, db, undefined, nowMs, query)
    : [];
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

          activeItemIds.add(id);
          let seen = state.itemFirstSeenAt.get(id);
          if (!seen) {
            seen = { project: card.project, firstSeenAt: nowIso };
            state.itemFirstSeenAt.set(id, seen);
          }
          const createdAt = seen.firstSeenAt;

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
        activeItemIds.add(id);
        let seen = state.itemFirstSeenAt.get(id);
        if (!seen) {
          seen = { project: card.project, firstSeenAt: nowIso };
          state.itemFirstSeenAt.set(id, seen);
        }
        const createdAt = seen.firstSeenAt;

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
        resBody = {
          project: card.project,
          card: originCardId,
        };
      } else if (card.run) {
        op = "abort-run";
        endpoint = "/api/af/abort-run";
        resBody = {
          project: card.project,
          run: card.run,
        };
      }

      const id = `af:${card.project}:${card.key}:run_failed`;
      activeItemIds.add(id);
      let seen = state.itemFirstSeenAt.get(id);
      if (!seen) {
        seen = { project: card.project, firstSeenAt: nowIso };
        state.itemFirstSeenAt.set(id, seen);
      }
      const createdAt = seen.firstSeenAt;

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
      activeItemIds.add(id);
      let seen = state.itemFirstSeenAt.get(id);
      if (!seen) {
        seen = { project: card.project, firstSeenAt: nowIso };
        state.itemFirstSeenAt.set(id, seen);
      }
      const createdAt = seen.firstSeenAt;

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
      const abortThresholdSec = options?.abortThresholdSec ?? 30;
      if (nowMs - entry.firstSeenAt <= abortThresholdSec * 1000) {
        continue;
      }

      const runRecord = card.run ? db.getRun(card.project, card.run) : null;
      const recoveryList = runRecord?.row?.cleanup?.recovery;
      const body =
        recoveryList && recoveryList.length > 0 ? recoveryList.join("\n") : "다음 조작이 정리한다";

      const id = `af:${card.project}:${card.key}:cleanup_failed`;
      activeItemIds.add(id);
      let seen = state.itemFirstSeenAt.get(id);
      if (!seen) {
        seen = { project: card.project, firstSeenAt: nowIso };
        state.itemFirstSeenAt.set(id, seen);
      }
      const createdAt = seen.firstSeenAt;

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

  for (const [key, entry] of state.abortingSince) {
    if (query?.projectId && entry.project !== query.projectId) {
      continue;
    }
    if (!activeAbortingKeys.has(key) && db.canReadProjectSnapshot(entry.project)) {
      state.abortingSince.delete(key);
    }
  }
  for (const [id, seen] of state.itemFirstSeenAt) {
    if (query?.projectId && seen.project !== query.projectId) {
      continue;
    }
    if (!activeItemIds.has(id) && db.canReadProjectSnapshot(seen.project)) {
      state.itemFirstSeenAt.delete(id);
    }
  }

  if (options?.prObserver) {
    const unreachableItems = getPrUnreachableInboxItems(
      options.prObserver,
      db,
      options.now === undefined ? undefined : nowMs,
      query,
    );
    items.push(...unreachableItems);
  }

  const confirmedItems = new Map(
    items
      .filter(({ projectId }) => projectId && db.canReadProjectSnapshot(projectId))
      .map((item) => [item.id, item]),
  );
  for (const [id, item] of state.confirmedItems) {
    if (query?.projectId && query.projectId !== item.projectId) continue;
    if (item.projectId && db.canReadProjectSnapshot(item.projectId) && !confirmedItems.has(id)) {
      state.confirmedItems.delete(id);
    }
  }
  for (const [id, item] of confirmedItems) state.confirmedItems.set(id, item);
  return [...state.confirmedItems.values()].filter(
    (item) => !query?.projectId || query.projectId === item.projectId,
  );
}

export function withProjectionDb<T>(
  s: AppServices,
  projectionDb: ProjectionDb | (() => ProjectionDb | null | undefined) | null | undefined,
  fn: (db: ProjectionDb | null) => T,
): T {
  if (typeof projectionDb === "function") {
    const db = projectionDb();
    return fn(db ?? null);
  }
  if (projectionDb) {
    return fn(projectionDb);
  }
  if (s.projectionDb) return fn(s.projectionDb);
  const home = s.paths?.home;
  if (!home) {
    return fn(null);
  }
  const dbPath = projectionDbPath(home);
  if (!existsSync(dbPath)) {
    return fn(null);
  }
  const db = new ProjectionDb(dbPath);
  try {
    return fn(db);
  } finally {
    db.close();
  }
}

export function computeMergedAfInbox(
  s: AppServices,
  query: ListInboxQuery,
  projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined),
  options?: AfInboxComputeOptions,
): InboxItem[] {
  return withProjectionDb(s, projectionDb, (db) =>
    computeAfInboxItems(db, query, {
      attachLoop: s.afRuntime?.attachLoop,
      prObserver: s.prObserver,
      ...options,
    }),
  );
}

export function listMergedInbox(
  s: AppServices,
  query: ListInboxQuery = {},
  projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined),
  options?: AfInboxComputeOptions,
): InboxItem[] {
  const cdItems = s.inbox.list(query);
  const afItems = computeMergedAfInbox(s, query, projectionDb, options);
  return mergeInboxItems(cdItems, afItems);
}

export function mergeInboxItems(cdItems: InboxItem[], afItems: InboxItem[]): InboxItem[] {
  if (afItems.length === 0) return cdItems;

  const combined = [...cdItems, ...afItems];
  combined.sort((a, b) => {
    const timeDiff = new Date(b.createdAt).getTime() - new Date(a.createdAt).getTime();
    if (timeDiff !== 0) return timeDiff;
    return a.id.localeCompare(b.id);
  });
  return combined;
}

export function getMergedInboxCounts(
  s: AppServices,
  projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined),
  options?: AfInboxComputeOptions,
): InboxCounts {
  const base = s.inbox.counts();
  const afItems = computeMergedAfInbox(s, { status: "open" }, projectionDb, options);
  if (afItems.length === 0) return base;

  const byProject: Record<string, number> = { ...base.byProject };
  const byKind: InboxCounts["byKind"] = { ...base.byKind };
  for (const item of afItems) {
    if (item.projectId) {
      byProject[item.projectId] = (byProject[item.projectId] ?? 0) + 1;
    }
    byKind[item.kind] = (byKind[item.kind] ?? 0) + 1;
  }
  return { open: base.open + afItems.length, byProject, byKind };
}

export function getMergedInboxItem(
  s: AppServices,
  id: string,
  projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined),
  options?: AfInboxComputeOptions,
): InboxItem | undefined {
  if (isAfInboxId(id)) {
    const afItems = computeMergedAfInbox(s, { status: "open" }, projectionDb, options);
    return afItems.find((item) => item.id === id);
  }
  return s.inbox.find(id);
}
