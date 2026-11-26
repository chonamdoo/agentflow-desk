import {
  HARNESS_PROGRESS_SCHEMA_VERSION,
  type HarnessChildEntry,
  type HarnessChildrenProjection,
  type HarnessChildStatus,
  type HarnessCompositeModelMeta,
  type HarnessPlanPhase,
  type HarnessPlanProjection,
  type HarnessProgressListResponse,
  type HarnessProviderKind,
  type HarnessRunProgressSnapshot,
  type HarnessSupportState,
  type HarnessTransportAdapterKind,
  MAX_HARNESS_CHILDREN_PER_RUN,
  MAX_HARNESS_PLAN_PHASES,
  type ManagedRunAuthority,
} from "@codeden/contracts";
import type { AfBoardRunRow, ProjectionDb } from "../af/projection-db";
import {
  mapHarnessEnvelope,
  type NormalizedChildUpdate,
  type NormalizedPlanPatch,
  type RawHarnessEventEnvelope,
} from "./mappers";
import { buildShortIdTag, normalizeObservedAt, sanitizeDisplayText } from "./sanitize";

export interface RegisterHarnessRunInput {
  readonly managedRun: ManagedRunAuthority;
  readonly provider: HarnessProviderKind;
  readonly adapter: HarnessTransportAdapterKind;
  readonly providerVersion?: string | null;
  readonly providerSessionId?: string | null;
  readonly epoch?: number;
  readonly connected?: boolean;
  readonly requestedModel?: string | null;
  readonly isCompositeOrchestrator?: boolean;
  readonly unverifiedMapping?: boolean;
}

interface InternalRunState {
  managedRun: ManagedRunAuthority;
  provider: HarnessProviderKind;
  adapter: HarnessTransportAdapterKind;
  providerVersion: string | null;
  providerSessionId: string | null;
  epoch: number;
  connected: boolean;
  syncingAfterReconnect: boolean;
  planSupportState: HarnessSupportState;
  childrenSupportState: HarnessSupportState;
  planAuthoritativeEmpty: boolean;
  childrenAuthoritativeEmpty: boolean;
  planId: string | null;
  turnId: string | null;
  planReplacementMode: "whole_list" | "by_plan_id" | "item_delta";
  planPhases: HarnessPlanPhase[];
  planLastObservedAt: string | null;
  childrenByKey: Map<string, HarnessChildEntry>;
  childrenLastObservedAt: string | null;
  nextChildSeq: number;
  seenEventKeys: Set<string>;
  compositeModel: HarnessCompositeModelMeta | null;
  lastObservedAt: string | null;
  droppedSensitiveFieldCount: number;
}

const TERMINAL_CHILD_STATUSES = new Set<HarnessChildStatus>(["completed", "failed", "interrupted"]);

const UNCONFIRMED_CHILD_STATUSES = new Set<HarnessChildStatus>([
  "discovered",
  "idle",
  "last_observed",
  "order_uncertain",
  "unknown",
]);

function normalizeHarnessProvider(raw: string): HarnessProviderKind | null {
  switch (raw.trim().toLowerCase()) {
    case "codex":
      return "codex";
    case "claude":
      return "claude";
    case "opencode":
      return "opencode";
    case "acp":
      return "acp";
    case "omp":
      return "omp";
    case "pi":
      return "pi";
    case "agy":
      return "agy";
    default:
      return null;
  }
}

function defaultAdapterForProvider(provider: HarnessProviderKind): HarnessTransportAdapterKind {
  switch (provider) {
    case "codex":
      return "codex_app_server";
    case "claude":
      return "claude_agent_sdk";
    case "opencode":
      return "acp_v1_opencode";
    case "acp":
      return "acp_v1_standard";
    case "omp":
      return "omp_rpc";
    case "pi":
      return "pi_rpc";
    case "agy":
      return "acp_v1_standard";
  }
}

function initialSupportState(
  provider: HarnessProviderKind,
  adapter: HarnessTransportAdapterKind,
  unverifiedMapping?: boolean,
): HarnessSupportState {
  if (adapter === "external_only") return "external_only_policy";
  if (unverifiedMapping) return "unverified_no_mapping";
  if (provider === "pi" || adapter === "pi_rpc") return "unsupported";
  return "not_yet_received";
}

function makeChildKey(
  cardKey: string,
  adapter: HarnessTransportAdapterKind,
  providerSessionId: string | null,
  childId: string,
  identityScope: "session_stable" | "connection_scoped",
  epoch: number,
): string {
  const sessionPart = providerSessionId ?? "no-session";
  if (identityScope === "connection_scoped") {
    return `${cardKey}|${adapter}|${sessionPart}|conn:${epoch}|${childId}`;
  }
  return `${cardKey}|${adapter}|${sessionPart}|${childId}`;
}

function computeCombinedSupportState(state: InternalRunState): HarnessSupportState {
  if (
    state.planSupportState === "external_only_policy" ||
    state.childrenSupportState === "external_only_policy"
  ) {
    return "external_only_policy";
  }
  if (
    state.planSupportState === "unverified_no_mapping" &&
    state.childrenSupportState === "unverified_no_mapping"
  ) {
    return "unverified_no_mapping";
  }
  if (!state.connected) return "disconnected_last_observed";
  if (state.syncingAfterReconnect) return "syncing_last_observed";
  if (state.planSupportState === "supported" || state.childrenSupportState === "supported") {
    return "supported";
  }
  if (state.planSupportState === "unsupported" && state.childrenSupportState === "unsupported") {
    return "unsupported";
  }
  return "not_yet_received";
}

function buildPlanProjection(state: InternalRunState): HarnessPlanProjection {
  const supportState =
    state.planSupportState === "external_only_policy" ||
    state.planSupportState === "unsupported" ||
    state.planSupportState === "unverified_no_mapping"
      ? state.planSupportState
      : !state.connected
        ? "disconnected_last_observed"
        : state.syncingAfterReconnect
          ? "syncing_last_observed"
          : state.planSupportState;

  const hasAuthoritativeNumbers =
    supportState === "supported" && (state.planPhases.length > 0 || state.planAuthoritativeEmpty);

  let completedCount: number | null = null;
  let totalCount: number | null = null;
  if (hasAuthoritativeNumbers) {
    completedCount = state.planPhases.reduce((sum, phase) => sum + phase.completedCount, 0);
    totalCount = state.planPhases.reduce((sum, phase) => sum + phase.totalCount, 0);
  }

  return {
    supportState,
    authoritativeEmpty: state.planAuthoritativeEmpty && state.planPhases.length === 0,
    planId: state.planId,
    turnId: state.turnId,
    replacementMode: state.planReplacementMode,
    completedCount,
    totalCount,
    phases: state.planPhases.map((phase) => ({
      ...phase,
      items: phase.items.map((item) => ({ ...item })),
    })),
    lastObservedAt: state.planLastObservedAt,
  };
}

function buildChildrenProjection(state: InternalRunState): HarnessChildrenProjection {
  const supportState =
    state.childrenSupportState === "external_only_policy" ||
    state.childrenSupportState === "unsupported" ||
    state.childrenSupportState === "unverified_no_mapping"
      ? state.childrenSupportState
      : !state.connected
        ? "disconnected_last_observed"
        : state.syncingAfterReconnect
          ? "syncing_last_observed"
          : state.childrenSupportState;

  const entries = Array.from(state.childrenByKey.values()).sort((a, b) => {
    const aRunning = a.observedRunning ? 0 : 1;
    const bRunning = b.observedRunning ? 0 : 1;
    if (aRunning !== bRunning) return aRunning - bRunning;
    return a.firstObservedSeq - b.firstObservedSeq;
  });

  const runningEntries = entries.filter(
    (entry) => entry.observedRunning && entry.status === "running" && entry.epoch === state.epoch,
  );
  const unconfirmedCount = entries.filter(
    (entry) =>
      entry.status !== "previous_connection" && UNCONFIRMED_CHILD_STATUSES.has(entry.status),
  ).length;
  const previousConnectionCount = entries.filter(
    (entry) => entry.status === "previous_connection",
  ).length;

  const canReportExactRunningCount =
    supportState === "supported" && (entries.length > 0 || state.childrenAuthoritativeEmpty);

  return {
    supportState,
    authoritativeEmpty: state.childrenAuthoritativeEmpty && entries.length === 0,
    runningCount: canReportExactRunningCount ? runningEntries.length : null,
    unconfirmedCount,
    previousConnectionCount,
    entries: entries.map((entry) => ({ ...entry })),
    lastObservedAt: state.childrenLastObservedAt,
  };
}

function buildRunSnapshot(state: InternalRunState): HarnessRunProgressSnapshot {
  return {
    schema: HARNESS_PROGRESS_SCHEMA_VERSION,
    runId: state.managedRun.runId,
    projectId: state.managedRun.projectId,
    cardKey: state.managedRun.cardKey,
    provider: state.provider,
    adapter: state.adapter,
    providerVersion: state.providerVersion,
    providerSessionId: state.providerSessionId,
    epoch: state.epoch,
    connected: state.connected,
    supportState: computeCombinedSupportState(state),
    readOnly: true,
    managedRun: {
      ...state.managedRun,
      attempt: state.managedRun.attempt ? { ...state.managedRun.attempt } : null,
    },
    plan: buildPlanProjection(state),
    children: buildChildrenProjection(state),
    compositeModel: state.compositeModel ? { ...state.compositeModel } : null,
    lastObservedAt: state.lastObservedAt,
    droppedSensitiveFieldCount: state.droppedSensitiveFieldCount,
  };
}

function applyPlanPatch(
  state: InternalRunState,
  patch: NormalizedPlanPatch,
  observedAt: string,
): void {
  state.planSupportState = "supported";
  state.planLastObservedAt = observedAt;
  state.lastObservedAt = observedAt;

  if (patch.kind === "replace_all") {
    state.planReplacementMode = "whole_list";
    state.planId = patch.planId;
    state.turnId = patch.turnId;
    state.planPhases = patch.phases.slice(0, MAX_HARNESS_PLAN_PHASES);
    state.planAuthoritativeEmpty = patch.authoritativeEmpty && state.planPhases.length === 0;
    return;
  }

  if (patch.kind === "replace_plan_id" && patch.planId) {
    state.planReplacementMode = "by_plan_id";
    state.planId = patch.planId;
    const phaseId = `plan:${patch.planId}`;
    const remaining = state.planPhases.filter((phase) => phase.phaseId !== phaseId);
    state.planPhases = [...remaining, ...patch.phases].slice(0, MAX_HARNESS_PLAN_PHASES);
    state.planAuthoritativeEmpty = patch.authoritativeEmpty && state.planPhases.length === 0;
    return;
  }

  if (patch.kind === "remove_plan_id" && patch.planId) {
    state.planReplacementMode = "by_plan_id";
    const phaseId = `plan:${patch.planId}`;
    state.planPhases = state.planPhases.filter((phase) => phase.phaseId !== phaseId);
    if (state.planId === patch.planId) {
      state.planId = null;
    }
    state.planAuthoritativeEmpty = state.planPhases.length === 0;
    return;
  }

  if (patch.kind === "upsert_items") {
    state.planReplacementMode = "item_delta";
    state.turnId = patch.turnId ?? state.turnId;
    if (patch.phases.length === 0) {
      state.planPhases = [];
      state.planAuthoritativeEmpty = patch.authoritativeEmpty;
      return;
    }
    const incomingPhase = patch.phases[0];
    if (!incomingPhase) return;
    const existingPhase = state.planPhases.find((phase) => phase.phaseId === incomingPhase.phaseId);
    if (!existingPhase) {
      state.planPhases = [...state.planPhases, incomingPhase].slice(0, MAX_HARNESS_PLAN_PHASES);
      state.planAuthoritativeEmpty = false;
      return;
    }
    const mergedItems = [...existingPhase.items];
    for (const incomingItem of incomingPhase.items) {
      if (incomingItem.itemId !== null) {
        const idx = mergedItems.findIndex((item) => item.itemId === incomingItem.itemId);
        if (idx >= 0) {
          mergedItems[idx] = incomingItem;
          continue;
        }
      }
      mergedItems.push(incomingItem);
    }
    const completedCount = mergedItems.filter((item) => item.status === "completed").length;
    const updatedPhase: HarnessPlanPhase = {
      ...existingPhase,
      completedCount,
      totalCount: mergedItems.length,
      active: mergedItems.some((item) => item.status === "in_progress"),
      items: mergedItems,
    };
    state.planPhases = state.planPhases.map((phase) =>
      phase.phaseId === updatedPhase.phaseId ? updatedPhase : phase,
    );
    state.planAuthoritativeEmpty = false;
  }
}

function applyChildUpdate(
  state: InternalRunState,
  update: NormalizedChildUpdate,
  observedAt: string,
  providerVersion: string | null,
): void {
  const key = makeChildKey(
    state.managedRun.cardKey,
    state.adapter,
    state.providerSessionId,
    update.childId,
    update.identityScope,
    state.epoch,
  );
  const existing = state.childrenByKey.get(key);
  const nextStatusInput = update.status ?? existing?.status ?? "unknown";

  let resolvedStatus: HarnessChildStatus = nextStatusInput;
  if (
    existing &&
    TERMINAL_CHILD_STATUSES.has(existing.status) &&
    nextStatusInput === "running" &&
    !update.isAuthoritativeSnapshot
  ) {
    resolvedStatus = "order_uncertain";
  }

  if (existing) {
    const displayName =
      update.displayName === undefined
        ? existing.displayName
        : update.displayName === null
          ? buildShortIdTag(update.childId)
          : sanitizeDisplayText(update.displayName, 200, buildShortIdTag(update.childId));
    const role =
      update.role === undefined
        ? existing.role
        : update.role === null
          ? null
          : sanitizeDisplayText(update.role, 96, "subagent");
    const updatedEntry: HarnessChildEntry = {
      ...existing,
      displayName,
      role,
      status: resolvedStatus,
      ...(update.rawStatus ? { rawStatus: update.rawStatus } : {}),
      observedRunning:
        resolvedStatus === "running" && state.connected && !state.syncingAfterReconnect,
      epoch: state.epoch,
      lastObservedAt: observedAt,
      providerVersion: providerVersion ?? existing.providerVersion,
      parentId: update.parentId !== undefined ? update.parentId : existing.parentId,
      depth: update.depth !== undefined ? update.depth : existing.depth,
      spawnRequestOnly:
        update.spawnRequestOnly !== undefined ? update.spawnRequestOnly : existing.spawnRequestOnly,
    };
    state.childrenByKey.set(key, updatedEntry);
    return;
  }

  if (state.childrenByKey.size >= MAX_HARNESS_CHILDREN_PER_RUN) return;

  const shortIdTag = buildShortIdTag(update.childId);
  const displayName =
    update.displayName === undefined || update.displayName === null
      ? shortIdTag
      : sanitizeDisplayText(update.displayName, 200, shortIdTag);
  const role =
    update.role === undefined || update.role === null
      ? null
      : sanitizeDisplayText(update.role, 96, "subagent");

  const entry: HarnessChildEntry = {
    key,
    childId: update.childId,
    shortIdTag,
    displayName,
    role,
    status: resolvedStatus,
    ...(update.rawStatus ? { rawStatus: update.rawStatus } : {}),
    observedRunning:
      resolvedStatus === "running" && state.connected && !state.syncingAfterReconnect,
    identityScope: update.identityScope,
    epoch: state.epoch,
    firstObservedSeq: state.nextChildSeq,
    firstObservedAt: observedAt,
    lastObservedAt: observedAt,
    providerVersion: providerVersion ?? state.providerVersion,
    parentId: update.parentId ?? null,
    depth: update.depth ?? null,
    spawnRequestOnly: update.spawnRequestOnly ?? false,
  };
  state.nextChildSeq += 1;
  state.childrenByKey.set(key, entry);
}

function buildDedupeFingerprint(envelope: RawHarnessEventEnvelope): string {
  if (envelope.eventId) {
    return `id:${envelope.epoch}:${envelope.eventType}:${envelope.eventId}`;
  }
  return `body:${envelope.epoch}:${envelope.eventType}:${JSON.stringify(envelope.payload)}`;
}

export function managedRunAuthorityFromBoardRow(
  projectId: string,
  row: AfBoardRunRow,
  capacityCounted: number,
): ManagedRunAuthority {
  return {
    runId: row.run,
    projectId,
    cardKey: row.origin ?? `run:${row.run}`,
    cardState: row.card_state,
    desired: row.desired,
    runDoneVerified: row.desired === "done",
    capacityCounted,
    attempt: row.attempt ? { task: row.attempt.task, n: row.attempt.n } : null,
  };
}

export class HarnessProgressProjector {
  private readonly runs = new Map<string, InternalRunState>();
  private readonly maxRuns: number;

  constructor(options: { readonly maxRuns?: number } = {}) {
    this.maxRuns = options.maxRuns ?? 256;
  }

  registerRun(input: RegisterHarnessRunInput): HarnessRunProgressSnapshot {
    const existing = this.runs.get(input.managedRun.runId);
    if (existing) {
      existing.managedRun = {
        ...input.managedRun,
        attempt: input.managedRun.attempt ? { ...input.managedRun.attempt } : null,
      };
      if (input.providerVersion !== undefined) {
        existing.providerVersion = input.providerVersion;
      }
      if (input.providerSessionId !== undefined) {
        existing.providerSessionId = input.providerSessionId;
      }
      return buildRunSnapshot(existing);
    }

    if (this.runs.size >= this.maxRuns) {
      const oldestKey = this.runs.keys().next().value;
      if (oldestKey !== undefined) this.runs.delete(oldestKey);
    }

    const support = initialSupportState(input.provider, input.adapter, input.unverifiedMapping);
    const isComposite =
      input.isCompositeOrchestrator ??
      Boolean(input.requestedModel && /orchestrator/i.test(input.requestedModel));
    const compositeModel: HarnessCompositeModelMeta | null =
      input.requestedModel !== undefined || isComposite
        ? {
            requestedModel: input.requestedModel
              ? sanitizeDisplayText(input.requestedModel, 128, "unknown")
              : null,
            isCompositeOrchestrator: isComposite,
            independentReviewSlotsSatisfied: 0,
            effortEditable: !isComposite,
          }
        : null;

    const state: InternalRunState = {
      managedRun: {
        ...input.managedRun,
        attempt: input.managedRun.attempt ? { ...input.managedRun.attempt } : null,
      },
      provider: input.provider,
      adapter: input.adapter,
      providerVersion: input.providerVersion ?? null,
      providerSessionId: input.providerSessionId ?? null,
      epoch: input.epoch ?? 1,
      connected: input.connected ?? support !== "external_only_policy",
      syncingAfterReconnect: false,
      planSupportState: support,
      childrenSupportState: support,
      planAuthoritativeEmpty: false,
      childrenAuthoritativeEmpty: false,
      planId: null,
      turnId: null,
      planReplacementMode: "whole_list",
      planPhases: [],
      planLastObservedAt: null,
      childrenByKey: new Map(),
      childrenLastObservedAt: null,
      nextChildSeq: 0,
      seenEventKeys: new Set(),
      compositeModel,
      lastObservedAt: null,
      droppedSensitiveFieldCount: 0,
    };

    this.runs.set(input.managedRun.runId, state);
    return buildRunSnapshot(state);
  }

  syncManagedRunAuthority(authority: ManagedRunAuthority): HarnessRunProgressSnapshot | null {
    const state = this.runs.get(authority.runId);
    if (!state) return null;
    state.managedRun = {
      ...authority,
      attempt: authority.attempt ? { ...authority.attempt } : null,
    };
    return buildRunSnapshot(state);
  }

  syncFromProjectionDb(projectionDb: ProjectionDb | null | undefined): void {
    if (!projectionDb?.isInitialized()) return;
    const projects = projectionDb.getProjects();
    for (const project of projects) {
      const boardMeta = projectionDb.getBoardMeta(project.id);
      const capacityCounted = boardMeta?.capacity?.counted ?? 0;
      const runs = projectionDb.getRuns(project.id);
      const cards = projectionDb.getCards(project.id);
      const providerByRun = new Map<string, HarnessProviderKind>();
      for (const card of cards) {
        if (!card.run || !card.provider) continue;
        const normalized = normalizeHarnessProvider(card.provider);
        if (normalized) {
          providerByRun.set(card.run, normalized);
        }
      }
      for (const runRecord of runs) {
        const authority = managedRunAuthorityFromBoardRow(
          project.id,
          runRecord.row,
          capacityCounted,
        );
        const existing = this.runs.get(runRecord.run);
        if (existing) {
          existing.managedRun = authority;
          continue;
        }
        const rowProvider =
          typeof runRecord.row.provider === "string"
            ? normalizeHarnessProvider(runRecord.row.provider)
            : null;
        const provider = providerByRun.get(runRecord.run) ?? rowProvider;
        if (!provider) {
          this.registerRun({
            managedRun: authority,
            provider: "acp",
            adapter: "acp_v1_standard",
            unverifiedMapping: true,
          });
          continue;
        }
        this.registerRun({
          managedRun: authority,
          provider,
          adapter: defaultAdapterForProvider(provider),
        });
      }
    }
  }

  onDisconnect(runId: string, observedAtIso?: string): HarnessRunProgressSnapshot | null {
    const state = this.runs.get(runId);
    if (!state) return null;
    if (state.planSupportState === "external_only_policy") {
      return buildRunSnapshot(state);
    }
    const observedAt = normalizeObservedAt(observedAtIso, new Date().toISOString());
    state.connected = false;
    state.syncingAfterReconnect = false;
    for (const [key, entry] of state.childrenByKey.entries()) {
      if (entry.status === "running" || entry.observedRunning) {
        state.childrenByKey.set(key, {
          ...entry,
          status: "last_observed",
          observedRunning: false,
          lastObservedAt: observedAt,
        });
      }
    }
    state.lastObservedAt = observedAt;
    return buildRunSnapshot(state);
  }

  onReconnect(
    runId: string,
    nextEpoch: number,
    options: { readonly providerSessionId?: string | null; readonly observedAt?: string } = {},
  ): HarnessRunProgressSnapshot | null {
    const state = this.runs.get(runId);
    if (!state) return null;
    if (state.planSupportState === "external_only_policy") {
      return buildRunSnapshot(state);
    }
    if (nextEpoch <= state.epoch) {
      return buildRunSnapshot(state);
    }
    const observedAt = normalizeObservedAt(options.observedAt, new Date().toISOString());
    state.epoch = nextEpoch;
    state.connected = true;
    state.syncingAfterReconnect = true;
    if (options.providerSessionId !== undefined) {
      state.providerSessionId = options.providerSessionId;
    }

    for (const [key, entry] of state.childrenByKey.entries()) {
      if (entry.identityScope === "connection_scoped") {
        state.childrenByKey.set(key, {
          ...entry,
          status: "previous_connection",
          observedRunning: false,
          lastObservedAt: observedAt,
        });
      } else if (entry.status === "running" || entry.observedRunning) {
        state.childrenByKey.set(key, {
          ...entry,
          status: "last_observed",
          observedRunning: false,
          lastObservedAt: observedAt,
        });
      }
    }
    state.lastObservedAt = observedAt;
    return buildRunSnapshot(state);
  }

  ingest(envelope: RawHarnessEventEnvelope): HarnessRunProgressSnapshot | null {
    const state = this.runs.get(envelope.runId);
    if (!state) return null;

    if (envelope.epoch < state.epoch) {
      return buildRunSnapshot(state);
    }

    const fingerprint = buildDedupeFingerprint(envelope);
    if (state.seenEventKeys.has(fingerprint)) {
      return buildRunSnapshot(state);
    }
    if (state.seenEventKeys.size >= 2048) {
      const oldest = state.seenEventKeys.values().next().value;
      if (oldest !== undefined) state.seenEventKeys.delete(oldest);
    }
    state.seenEventKeys.add(fingerprint);

    const observedAt = normalizeObservedAt(envelope.observedAt, new Date().toISOString());
    const signal = mapHarnessEnvelope(envelope);
    state.droppedSensitiveFieldCount += signal.droppedSensitiveFields;

    if (envelope.providerVersion) {
      state.providerVersion = sanitizeDisplayText(
        envelope.providerVersion,
        64,
        state.providerVersion ?? "",
      );
    }
    if (envelope.providerSessionId) {
      state.providerSessionId = envelope.providerSessionId;
    }

    if (signal.planSupportOverride) {
      state.planSupportState = signal.planSupportOverride;
    }
    if (signal.childrenSupportOverride) {
      state.childrenSupportState = signal.childrenSupportOverride;
    }

    if (state.planSupportState === "external_only_policy") {
      return buildRunSnapshot(state);
    }

    if (envelope.epoch > state.epoch) {
      state.epoch = envelope.epoch;
    }
    state.connected = true;

    if (signal.planPatch) {
      state.syncingAfterReconnect = false;
      applyPlanPatch(state, signal.planPatch, observedAt);
    }

    if (signal.demoteActiveChildrenToLastObserved) {
      state.childrenLastObservedAt = observedAt;
      state.lastObservedAt = observedAt;
      for (const [key, entry] of state.childrenByKey.entries()) {
        if (entry.status === "running" || entry.observedRunning) {
          state.childrenByKey.set(key, {
            ...entry,
            status: "last_observed",
            observedRunning: false,
            lastObservedAt: observedAt,
          });
        }
      }
    }

    if (signal.childSnapshotIds !== undefined) {
      state.syncingAfterReconnect = false;
      state.childrenSupportState = "supported";
      state.childrenLastObservedAt = observedAt;
      state.lastObservedAt = observedAt;
      const presentIds = new Set(signal.childSnapshotIds);
      for (const [key, entry] of state.childrenByKey.entries()) {
        if (
          entry.status !== "previous_connection" &&
          !TERMINAL_CHILD_STATUSES.has(entry.status) &&
          !presentIds.has(entry.childId)
        ) {
          state.childrenByKey.set(key, {
            ...entry,
            status: "last_observed",
            observedRunning: false,
            lastObservedAt: observedAt,
          });
        }
      }
      if (signal.childSnapshotIds.length === 0) {
        state.childrenAuthoritativeEmpty = true;
      } else {
        state.childrenAuthoritativeEmpty = false;
      }
    }

    if (signal.childUpdates && signal.childUpdates.length > 0) {
      if (signal.childUpdates.some((u) => u.isAuthoritativeSnapshot)) {
        state.syncingAfterReconnect = false;
      }
      state.childrenSupportState = "supported";
      state.childrenAuthoritativeEmpty = false;
      state.childrenLastObservedAt = observedAt;
      state.lastObservedAt = observedAt;
      for (const update of signal.childUpdates) {
        applyChildUpdate(state, update, observedAt, state.providerVersion);
      }
    }

    return buildRunSnapshot(state);
  }

  getRun(runId: string): HarnessRunProgressSnapshot | null {
    const state = this.runs.get(runId);
    return state ? buildRunSnapshot(state) : null;
  }

  listRuns(
    filter: { readonly projectId?: string; readonly provider?: HarnessProviderKind } = {},
  ): HarnessRunProgressSnapshot[] {
    const results: HarnessRunProgressSnapshot[] = [];
    for (const state of this.runs.values()) {
      if (filter.projectId && state.managedRun.projectId !== filter.projectId) continue;
      if (filter.provider && state.provider !== filter.provider) continue;
      results.push(buildRunSnapshot(state));
    }
    return results;
  }

  getListResponse(
    filter: { readonly projectId?: string; readonly provider?: HarnessProviderKind } = {},
    generatedAtIso?: string,
  ): HarnessProgressListResponse {
    const runs = this.listRuns(filter);
    const capacityByProject = new Map<string, number>();
    let observedRunningChildren = 0;
    let unconfirmedChildren = 0;
    let externalOnlyRuns = 0;

    for (const run of runs) {
      const prevCap = capacityByProject.get(run.projectId) ?? 0;
      capacityByProject.set(run.projectId, Math.max(prevCap, run.managedRun.capacityCounted));
      if (run.children.runningCount !== null) {
        observedRunningChildren += run.children.runningCount;
      }
      unconfirmedChildren += run.children.unconfirmedCount;
      if (run.supportState === "external_only_policy") {
        externalOnlyRuns += 1;
      }
    }

    let managedCapacityCounted = 0;
    for (const value of capacityByProject.values()) {
      managedCapacityCounted += value;
    }

    return {
      schema: HARNESS_PROGRESS_SCHEMA_VERSION,
      generatedAt: normalizeObservedAt(generatedAtIso, new Date().toISOString()),
      runs,
      summary: {
        managedRunCount: runs.length,
        managedCapacityCounted,
        observedRunningChildren,
        unconfirmedChildren,
        externalOnlyRuns,
      },
    };
  }
}
