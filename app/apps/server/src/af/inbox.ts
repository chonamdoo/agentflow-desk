import { existsSync } from "node:fs";
import type { InboxCounts, InboxItem, ListInboxQuery } from "@codeden/contracts";
import type { AppServices } from "../services/container";
import type { AfAttachLoop } from "./attach-loop";
import { getAttachFailedInboxItems } from "./attach-loop";
import { type AfInboxState, collectCardInboxItems, getOrCreateInboxState } from "./inbox-cards";
import { type AfPrObserver, getPrUnreachableInboxItems } from "./pr-observer";
import { ProjectionDb, projectionDbPath } from "./projection-db";

export {
  type AfAbortingEntry,
  type AfInboxState,
  type AfItemSeenEntry,
  createAfInboxState,
  getOrCreateInboxState,
  resetAfInboxState,
} from "./inbox-cards";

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

export function computeAfInboxItems(
  db?: ProjectionDb | null,
  query?: ListInboxQuery,
  options?: AfInboxComputeOptions,
): InboxItem[] {
  if (!db) return [];
  if (query?.status !== undefined && query.status !== "open") return [];
  if (query?.sessionId) return [];

  const state = getOrCreateInboxState(db, options?.state);
  if (
    typeof db.isInitialized === "function" &&
    !db.isInitialized() &&
    !db.needsRebuildSnapshot() &&
    state.confirmedItems.size === 0
  ) {
    return [];
  }
  const nowMs = typeof options?.now === "function" ? options.now() : (options?.now ?? Date.now());
  const cards = db.getCards(query?.projectId);
  const items = options?.attachLoop
    ? getAttachFailedInboxItems(options.attachLoop, db, undefined, nowMs, query)
    : [];
  const { activeAbortingKeys, activeItemIds } = collectCardInboxItems(
    db,
    cards,
    state,
    nowMs,
    options?.abortThresholdSec ?? 30,
    items,
  );

  for (const [key, entry] of state.abortingSince) {
    if (query?.projectId && entry.project !== query.projectId) continue;
    if (!activeAbortingKeys.has(key) && db.hasAuthoritativeProject(entry.project)) {
      state.abortingSince.delete(key);
    }
  }
  for (const [id, seen] of state.itemFirstSeenAt) {
    if (query?.projectId && seen.project !== query.projectId) continue;
    if (!activeItemIds.has(id) && db.hasAuthoritativeProject(seen.project)) {
      state.itemFirstSeenAt.delete(id);
    }
  }

  const prDiagnostics = options?.prObserver
    ? getPrUnreachableInboxItems(
        options.prObserver,
        db,
        options.now === undefined ? undefined : nowMs,
        query,
      )
    : [];

  const confirmedItems = new Map(
    items
      .filter(({ projectId }) => projectId && db.canReadProjectSnapshot(projectId))
      .map((item) => [item.id, item]),
  );
  for (const [id, item] of state.confirmedItems) {
    if (query?.projectId && query.projectId !== item.projectId) continue;
    if (item.projectId && db.hasAuthoritativeProject(item.projectId) && !confirmedItems.has(id)) {
      state.confirmedItems.delete(id);
    }
  }
  for (const [id, item] of confirmedItems) state.confirmedItems.set(id, item);
  return [...state.confirmedItems.values(), ...prDiagnostics].filter(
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
  if (projectionDb) return fn(projectionDb);
  if (s.projectionDb) return fn(s.projectionDb);
  const home = s.paths?.home;
  if (!home) return fn(null);
  const dbPath = projectionDbPath(home);
  if (!existsSync(dbPath)) return fn(null);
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
    if (item.projectId) byProject[item.projectId] = (byProject[item.projectId] ?? 0) + 1;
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
