import {
  Automation,
  Capabilities,
  DroppedModelsSummary,
  ExecutionDecision,
  InboxItem,
  ModelInfo,
  Project,
  ProviderCapabilities,
  ProviderInfo,
  RefreshModelsResponse,
  RunnerRecord,
  ScheduledRun,
  Session,
  Snapshot,
  SnapshotProviderDescriptor,
} from "@codeden/contracts";
import type { z } from "zod";
import type {
  DroppedModelNoticeItem,
  ProviderDroppedModelsInfo,
  SnapshotResilienceReport,
  UnreadableItemBreakdown,
} from "@/stores/snapshot-diagnostics";

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function parseResilientList<T>(
  raw: unknown,
  schema: z.ZodType<T>,
  label: string,
): { items: T[]; dropped: number } {
  if (!Array.isArray(raw)) return { items: [], dropped: 0 };
  const items: T[] = [];
  let dropped = 0;
  for (const entry of raw) {
    const parsed = schema.safeParse(entry);
    if (parsed.success) {
      items.push(parsed.data);
    } else {
      dropped += 1;
      const id = isPlainRecord(entry) && typeof entry.id === "string" ? entry.id : undefined;
      console.error(`[resilience] unreadable ${label} entry skipped`, {
        id,
        issues: parsed.error.issues,
      });
    }
  }
  return { items, dropped };
}

function sanitizeProviderCapabilitiesFailClosed(
  raw: unknown,
  providerId: string,
): { value: Record<string, unknown>; unreadable: number } {
  if (!isPlainRecord(raw)) {
    console.error("[resilience] unreadable provider capabilities coerced fail-closed", {
      providerId,
    });
    return { value: {}, unreadable: 1 };
  }
  const direct = ProviderCapabilities.safeParse(raw);
  if (direct.success) return { value: raw, unreadable: 0 };
  const cleaned: Record<string, unknown> = {};
  let unreadable = 0;
  for (const [key, val] of Object.entries(raw)) {
    if (key === "discoveryStatus") {
      if (val === "live" || val === "pending" || val === "failed") cleaned[key] = val;
      else unreadable += 1;
      continue;
    }
    if (key === "discoveryError") {
      if (typeof val === "string" || val === null) cleaned[key] = val;
      else unreadable += 1;
      continue;
    }
    if (typeof val === "boolean") {
      cleaned[key] = val;
    } else if (val !== undefined) {
      unreadable += 1;
      cleaned[key] = false;
    }
  }
  console.error("[resilience] unreadable provider capability fields coerced fail-closed", {
    providerId,
    unreadable,
    issues: direct.error.issues,
  });
  return { value: cleaned, unreadable: Math.max(1, unreadable) };
}

function inspectProviderModels(
  rawModels: unknown,
  rawDropped: unknown,
  providerId: string,
): {
  validModels: ModelInfo[];
  droppedInfo: ProviderDroppedModelsInfo | null;
  clientMalformedCount: number;
} {
  const validModels: ModelInfo[] = [];
  const clientItems: DroppedModelNoticeItem[] = [];
  let clientMalformedCount = 0;
  let defaultModelDropped = false;
  let droppedDefaultId: string | null = null;

  if (Array.isArray(rawModels)) {
    for (const entry of rawModels) {
      const parsed = ModelInfo.safeParse(entry);
      if (parsed.success) {
        validModels.push(parsed.data);
      } else {
        clientMalformedCount += 1;
        const id = isPlainRecord(entry) && typeof entry.id === "string" ? entry.id : null;
        if (isPlainRecord(entry) && entry.isDefault === true) {
          defaultModelDropped = true;
          if (droppedDefaultId === null) droppedDefaultId = id;
        }
        clientItems.push({ id, reason: null });
        console.error("[resilience] unreadable model entry skipped", {
          providerId,
          id,
          issues: parsed.error.issues,
        });
      }
    }
  }

  const parsedServerDropped =
    rawDropped !== undefined ? DroppedModelsSummary.safeParse(rawDropped) : null;
  const serverSummary = parsedServerDropped?.success ? parsedServerDropped.data : null;
  const serverCount = serverSummary?.count ?? 0;
  const serverItems: DroppedModelNoticeItem[] = (serverSummary?.items ?? []).map((item) => ({
    id: item.id ?? null,
    reason: item.reason?.trim() || null,
  }));
  const reasonSet = new Set<string>();
  for (const reason of serverSummary?.reasons ?? []) {
    const trimmed = reason.trim();
    if (trimmed.length > 0) reasonSet.add(trimmed);
  }
  for (const item of serverItems) {
    if (item.reason) reasonSet.add(item.reason);
  }
  const serverReasons = [...reasonSet];
  const totalCount = serverCount + clientMalformedCount;
  if (totalCount === 0) {
    return { validModels, droppedInfo: null, clientMalformedCount: 0 };
  }
  return {
    validModels,
    clientMalformedCount,
    droppedInfo: {
      count: totalCount,
      serverCount,
      clientMalformedCount,
      reasons: serverReasons,
      serverReasonMissing: serverCount > 0 && serverReasons.length === 0,
      items: [...serverItems, ...clientItems],
      defaultModelDropped,
      droppedDefaultId,
      allDropped: validModels.length === 0 && totalCount > 0,
    },
  };
}

function sanitizeRunnerProviders(
  rawProviders: unknown,
  droppedMap: Record<string, ProviderDroppedModelsInfo>,
): {
  providers: Record<string, unknown>[];
  droppedProviders: number;
  droppedModels: number;
  unreadableCaps: number;
} {
  if (!Array.isArray(rawProviders)) {
    return { providers: [], droppedProviders: 0, droppedModels: 0, unreadableCaps: 0 };
  }
  const providers: Record<string, unknown>[] = [];
  let droppedProviders = 0;
  let droppedModels = 0;
  let unreadableCaps = 0;
  for (const entry of rawProviders) {
    if (!isPlainRecord(entry) || typeof entry.id !== "string" || entry.id.trim().length === 0) {
      droppedProviders += 1;
      console.error("[resilience] unreadable runner provider entry skipped", { entry });
      continue;
    }
    const providerId = entry.id;
    const capCheck = sanitizeProviderCapabilitiesFailClosed(entry.capabilities, providerId);
    unreadableCaps += capCheck.unreadable;
    const inspected = inspectProviderModels(entry.models, entry.droppedModels, providerId);
    droppedModels += inspected.clientMalformedCount;
    const candidate = {
      ...entry,
      displayName: typeof entry.displayName === "string" ? entry.displayName : providerId,
      capabilities: capCheck.value,
      models: inspected.validModels,
    };
    const parsed = ProviderInfo.safeParse(candidate);
    if (!parsed.success) {
      droppedProviders += 1;
      console.error("[resilience] unreadable provider entry skipped", {
        providerId,
        issues: parsed.error.issues,
      });
      continue;
    }
    if (inspected.droppedInfo) {
      droppedMap[providerId] = inspected.droppedInfo;
    }
    providers.push(candidate);
  }
  return { providers, droppedProviders, droppedModels, unreadableCaps };
}

const FAIL_CLOSED_EXECUTION_DECISION = {
  allowed: false,
  code: "unreadable_policy",
  reason: "Policy response could not be read",
  effectiveAutonomy: null,
} as const;

function sanitizeExecutionMatrixFailClosed(raw: unknown): {
  value: unknown;
  unreadable: number;
} {
  if (raw === undefined) return { value: undefined, unreadable: 0 };
  if (!isPlainRecord(raw)) {
    console.error("[resilience] unreadable executionMatrix coerced fail-closed");
    return { value: undefined, unreadable: 1 };
  }
  const out: Record<string, Record<string, unknown>> = {};
  let unreadable = 0;
  for (const [providerId, surfaces] of Object.entries(raw)) {
    if (!isPlainRecord(surfaces)) {
      unreadable += 1;
      console.error("[resilience] unreadable executionMatrix provider entry coerced fail-closed", {
        providerId,
      });
      continue;
    }
    const surfaceMap: Record<string, unknown> = {};
    for (const [surface, decision] of Object.entries(surfaces)) {
      const parsed = ExecutionDecision.safeParse(decision);
      if (parsed.success) {
        surfaceMap[surface] = parsed.data;
      } else {
        unreadable += 1;
        surfaceMap[surface] = FAIL_CLOSED_EXECUTION_DECISION;
        console.error("[resilience] unreadable executionMatrix decision coerced fail-closed", {
          providerId,
          surface,
          issues: parsed.error.issues,
        });
      }
    }
    out[providerId] = surfaceMap;
  }
  return { value: out, unreadable };
}

export function parseResilientSnapshot(raw: unknown): {
  snapshot: Snapshot;
  report: SnapshotResilienceReport;
} {
  if (!isPlainRecord(raw)) {
    const snapshot = Snapshot.parse(raw);
    return {
      snapshot,
      report: {
        snapshotSeq: snapshot.seq,
        unreadableCount: 0,
        unreadableByKind: {
          sessions: 0,
          projects: 0,
          inbox: 0,
          automations: 0,
          scheduled: 0,
          providers: 0,
          models: 0,
          other: 0,
        },
        droppedModelsByProvider: {},
      },
    };
  }

  const projectsRes = parseResilientList(raw.projects, Project, "project");
  const sessionsRes = parseResilientList(raw.sessions, Session, "session");
  const inboxRes = parseResilientList(raw.inbox, InboxItem, "inbox");
  const automationsRes = parseResilientList(raw.automations, Automation, "automation");
  const scheduledRes =
    raw.scheduled !== undefined
      ? parseResilientList(raw.scheduled, ScheduledRun, "scheduled")
      : { items: undefined, dropped: 0 };
  const descriptorsRes =
    raw.providers !== undefined
      ? parseResilientList(raw.providers, SnapshotProviderDescriptor, "provider-descriptor")
      : { items: undefined, dropped: 0 };

  const droppedModelsByProvider: Record<string, ProviderDroppedModelsInfo> = {};
  let droppedRunnerProviders = 0;
  let droppedModels = 0;
  let unreadableOther = 0;

  let sanitizedRunner = raw.runner;
  if (isPlainRecord(raw.runner)) {
    const res = sanitizeRunnerProviders(raw.runner.providers, droppedModelsByProvider);
    droppedRunnerProviders += res.droppedProviders;
    droppedModels += res.droppedModels;
    unreadableOther += res.unreadableCaps;
    sanitizedRunner = { ...raw.runner, providers: res.providers };
  }

  let sanitizedRunners = raw.runners;
  if (Array.isArray(raw.runners)) {
    const validRunners: unknown[] = [];
    for (const runnerEntry of raw.runners) {
      if (isPlainRecord(runnerEntry)) {
        const scratchMap: Record<string, ProviderDroppedModelsInfo> = {};
        const res = sanitizeRunnerProviders(runnerEntry.providers, scratchMap);
        const candidate = { ...runnerEntry, providers: res.providers };
        const parsedRunner = RunnerRecord.safeParse(candidate);
        if (parsedRunner.success) {
          validRunners.push(parsedRunner.data);
          continue;
        }
      }
      unreadableOther += 1;
      console.error("[resilience] unreadable runner record skipped");
    }
    sanitizedRunners = validRunners;
  }

  let sanitizedCapabilities = raw.capabilities;
  if (raw.capabilities !== undefined && !Capabilities.safeParse(raw.capabilities).success) {
    sanitizedCapabilities = undefined;
    unreadableOther += 1;
    console.error("[resilience] unreadable capabilities payload coerced fail-closed");
  }

  const matrixRes = sanitizeExecutionMatrixFailClosed(raw.executionMatrix);
  unreadableOther += matrixRes.unreadable;

  const candidate: Record<string, unknown> = {
    ...raw,
    projects: projectsRes.items,
    sessions: sessionsRes.items,
    inbox: inboxRes.items,
    automations: automationsRes.items,
    ...(scheduledRes.items !== undefined ? { scheduled: scheduledRes.items } : {}),
    ...(descriptorsRes.items !== undefined ? { providers: descriptorsRes.items } : {}),
    runner: sanitizedRunner,
    ...(sanitizedRunners !== undefined ? { runners: sanitizedRunners } : {}),
    capabilities: sanitizedCapabilities,
    ...(raw.executionMatrix !== undefined ? { executionMatrix: matrixRes.value } : {}),
  };

  const snapshot = Snapshot.parse(candidate);
  const unreadableByKind: UnreadableItemBreakdown = {
    sessions: sessionsRes.dropped,
    projects: projectsRes.dropped,
    inbox: inboxRes.dropped,
    automations: automationsRes.dropped,
    scheduled: scheduledRes.dropped,
    providers: descriptorsRes.dropped + droppedRunnerProviders,
    models: droppedModels,
    other: unreadableOther,
  };
  const unreadableCount =
    unreadableByKind.sessions +
    unreadableByKind.projects +
    unreadableByKind.inbox +
    unreadableByKind.automations +
    unreadableByKind.scheduled +
    unreadableByKind.providers +
    unreadableByKind.models +
    unreadableByKind.other;

  return {
    snapshot,
    report: {
      snapshotSeq: snapshot.seq,
      unreadableCount,
      unreadableByKind,
      droppedModelsByProvider,
    },
  };
}

export function parseResilientRefreshModels(raw: unknown): {
  response: RefreshModelsResponse;
  droppedInfo: ProviderDroppedModelsInfo | null;
  unreadableModels: number;
} {
  if (!isPlainRecord(raw)) {
    return {
      response: RefreshModelsResponse.parse(raw),
      droppedInfo: null,
      unreadableModels: 0,
    };
  }
  const providerId = typeof raw.id === "string" ? raw.id : "unknown";
  const inspected = inspectProviderModels(raw.models, raw.droppedModels, providerId);
  const response = RefreshModelsResponse.parse({
    ...raw,
    models: inspected.validModels,
  });
  return {
    response,
    droppedInfo: inspected.droppedInfo,
    unreadableModels: inspected.clientMalformedCount,
  };
}
