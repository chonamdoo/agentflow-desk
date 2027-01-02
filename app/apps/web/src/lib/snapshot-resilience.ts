import {
  Automation,
  Capabilities,
  ExecutionDecision,
  InboxItem,
  ModelInfo,
  OmittedModelReasonSummary,
  PolicySurface,
  Project,
  ProviderCapabilities,
  ProviderId,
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

const NON_PROVIDER_SENTINELS = new Set(["auto", "none", "off", "disabled"]);

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isValidProviderMatrixKey(key: string): boolean {
  return (
    key !== "__proto__" &&
    key !== "constructor" &&
    key !== "prototype" &&
    !NON_PROVIDER_SENTINELS.has(key) &&
    ProviderId.safeParse(key).success
  );
}

function parseResilientList<T>(
  raw: unknown,
  schema: z.ZodType<T>,
  label: string,
): { items: T[]; dropped: number } {
  if (!Array.isArray(raw)) {
    console.error(`[resilience] non-array ${label} list`, {
      receivedType: raw === null ? "null" : typeof raw,
    });
    return { items: [], dropped: 1 };
  }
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

export function parseResilientSessionsFetch(
  raw: unknown,
  requestedIds: readonly string[],
): {
  items: Session[];
  failedIds: string[];
  resolvedIds: string[];
  dropped: number;
} {
  const uniqueRequested = [...new Set(requestedIds.filter((id) => id.trim().length > 0))];
  if (!Array.isArray(raw)) {
    console.error("[resilience] non-array session list", {
      receivedType: raw === null ? "null" : typeof raw,
    });
    return {
      items: [],
      failedIds: uniqueRequested.length > 0 ? uniqueRequested : ["__non_array__"],
      resolvedIds: [],
      dropped: 1,
    };
  }
  const items: Session[] = [];
  const returnedIds = new Set<string>();
  const failedSet = new Set<string>();
  let dropped = 0;
  let unattributedDropped = 0;
  for (const entry of raw) {
    const parsed = Session.safeParse(entry);
    if (parsed.success) {
      items.push(parsed.data);
      returnedIds.add(parsed.data.id);
    } else {
      dropped += 1;
      const id =
        isPlainRecord(entry) && typeof entry.id === "string" && entry.id.trim().length > 0
          ? entry.id
          : undefined;
      if (id) {
        failedSet.add(id);
      } else {
        unattributedDropped += 1;
      }
      console.error("[resilience] unreadable session entry skipped", {
        id,
        issues: parsed.error.issues,
      });
    }
  }
  if (dropped === 0) {
    return {
      items,
      failedIds: [],
      resolvedIds: [...new Set([...uniqueRequested, ...returnedIds])],
      dropped: 0,
    };
  }
  let remaining = unattributedDropped;
  for (const id of uniqueRequested) {
    if (remaining <= 0) break;
    if (!returnedIds.has(id) && !failedSet.has(id)) {
      failedSet.add(id);
      remaining -= 1;
    }
  }
  for (let i = 0; i < remaining; i += 1) {
    failedSet.add(`__unattributed_${i}__`);
  }
  return {
    items,
    failedIds: [...failedSet],
    resolvedIds: [...returnedIds],
    dropped,
  };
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
    if (key === "discoveryFailureKind") {
      if ((typeof val === "string" && val.length > 0) || val === null) cleaned[key] = val;
      else unreadable += 1;
      continue;
    }
    if (key === "omittedModelCount") {
      if (typeof val === "number" && Number.isInteger(val) && val >= 0) cleaned[key] = val;
      else unreadable += 1;
      continue;
    }
    if (key === "omittedModelReasons") {
      if (Array.isArray(val)) {
        const validReasons = val
          .map((item) => OmittedModelReasonSummary.safeParse(item))
          .filter((parsed) => parsed.success)
          .map((parsed) => parsed.data);
        if (validReasons.length === val.length) {
          cleaned[key] = validReasons;
        } else {
          if (validReasons.length > 0) cleaned[key] = validReasons;
          unreadable += val.length - validReasons.length;
        }
      } else {
        unreadable += 1;
      }
      continue;
    }
    if (key === "fetchedAt") {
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
  providerId: string,
): {
  validModels: ModelInfo[];
  droppedInfo: ProviderDroppedModelsInfo | null;
  clientMalformedCount: number;
} {
  if (!Array.isArray(rawModels)) {
    console.error("[resilience] non-array provider models list", {
      providerId,
      receivedType: rawModels === null ? "null" : typeof rawModels,
    });
    return {
      validModels: [],
      clientMalformedCount: 1,
      droppedInfo: {
        count: 1,
        items: [{ id: null }],
        defaultModelDropped: false,
        droppedDefaultId: null,
        allDropped: true,
      },
    };
  }

  const validModels: ModelInfo[] = [];
  const clientItems: DroppedModelNoticeItem[] = [];
  let clientMalformedCount = 0;
  let defaultModelDropped = false;
  let droppedDefaultId: string | null = null;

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
      clientItems.push({ id });
      console.error("[resilience] unreadable model entry skipped", {
        providerId,
        id,
        issues: parsed.error.issues,
      });
    }
  }

  if (clientMalformedCount === 0) {
    return { validModels, droppedInfo: null, clientMalformedCount: 0 };
  }
  return {
    validModels,
    clientMalformedCount,
    droppedInfo: {
      count: clientMalformedCount,
      items: clientItems,
      defaultModelDropped,
      droppedDefaultId,
      allDropped: validModels.length === 0 && clientMalformedCount > 0,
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
    console.error("[resilience] non-array runner providers list", {
      receivedType: rawProviders === null ? "null" : typeof rawProviders,
    });
    return { providers: [], droppedProviders: 1, droppedModels: 0, unreadableCaps: 0 };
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
    const inspected = inspectProviderModels(entry.models, providerId);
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
    unreadableCaps += capCheck.unreadable;
    droppedModels += inspected.clientMalformedCount;
    if (inspected.droppedInfo) {
      droppedMap[providerId] = inspected.droppedInfo;
    }
    providers.push(candidate);
  }
  return { providers, droppedProviders, droppedModels, unreadableCaps };
}

const FAIL_CLOSED_EXECUTION_DECISION: ExecutionDecision = {
  allowed: false,
  code: "unreadable_policy",
  reason: "Policy response could not be read",
  effectiveAutonomy: null,
};

function buildFailClosedSurfaceMap(): Record<PolicySurface, ExecutionDecision> {
  const row = {} as Record<PolicySurface, ExecutionDecision>;
  for (const surface of PolicySurface.options) {
    row[surface] = FAIL_CLOSED_EXECUTION_DECISION;
  }
  return row;
}

function collectRegisteredProviderIds(
  descriptors: readonly SnapshotProviderDescriptor[] | undefined,
  runnerProviders: readonly Record<string, unknown>[],
): string[] {
  const seen = new Set<string>();
  const add = (candidate: unknown) => {
    if (typeof candidate === "string" && isValidProviderMatrixKey(candidate)) {
      seen.add(candidate);
    }
  };
  for (const item of descriptors ?? []) add(item.id);
  for (const item of runnerProviders) add(item.id);
  return [...seen];
}

function collectFallbackProviderIds(
  raw: Record<string, unknown>,
  registeredProviderIds: readonly string[],
): string[] {
  const seen = new Set<string>(registeredProviderIds);
  const add = (candidate: unknown) => {
    if (typeof candidate === "string" && isValidProviderMatrixKey(candidate)) {
      seen.add(candidate);
    }
  };
  if (Array.isArray(raw.providers)) {
    for (const item of raw.providers) {
      if (isPlainRecord(item)) add(item.id);
    }
  }
  if (isPlainRecord(raw.runner) && Array.isArray(raw.runner.providers)) {
    for (const item of raw.runner.providers) {
      if (isPlainRecord(item)) add(item.id);
    }
  }
  if (isPlainRecord(raw.settings) && isPlainRecord(raw.settings.providers)) {
    const provSettings = raw.settings.providers;
    for (const roleKey of ["agent", "pm", "orchestrator"]) {
      const roleEntry = provSettings[roleKey];
      if (isPlainRecord(roleEntry)) add(roleEntry.provider);
    }
    if (Array.isArray(provSettings.disabled)) {
      for (const entry of provSettings.disabled) add(entry);
    }
    if (isPlainRecord(provSettings.defaultModels)) {
      for (const key of Object.keys(provSettings.defaultModels)) add(key);
    }
    if (Array.isArray(provSettings.allowlist)) {
      for (const entry of provSettings.allowlist) {
        if (isPlainRecord(entry)) add(entry.provider);
      }
    }
  }
  return [...seen];
}

function sanitizeExecutionMatrixFailClosed(
  raw: unknown,
  registeredProviderIds: readonly string[],
  fallbackProviderIds: readonly string[],
): {
  value: Record<string, Record<PolicySurface, ExecutionDecision>> | undefined;
  unreadable: number;
} {
  if (raw === undefined) return { value: undefined, unreadable: 0 };
  if (!isPlainRecord(raw)) {
    console.error("[resilience] unreadable executionMatrix coerced fail-closed", {
      receivedType: raw === null ? "null" : typeof raw,
    });
    const out: Record<string, Record<PolicySurface, ExecutionDecision>> = {};
    for (const providerId of fallbackProviderIds) {
      if (isValidProviderMatrixKey(providerId)) {
        out[providerId] = buildFailClosedSurfaceMap();
      }
    }
    return { value: out, unreadable: 1 };
  }
  const out: Record<string, Record<PolicySurface, ExecutionDecision>> = {};
  let unreadable = 0;
  for (const [providerId, surfaces] of Object.entries(raw)) {
    if (!isValidProviderMatrixKey(providerId)) {
      unreadable += 1;
      console.error("[resilience] invalid executionMatrix provider key dropped", {
        providerId,
      });
      continue;
    }
    if (!isPlainRecord(surfaces)) {
      unreadable += 1;
      out[providerId] = buildFailClosedSurfaceMap();
      console.error("[resilience] unreadable executionMatrix provider entry coerced fail-closed", {
        providerId,
      });
      continue;
    }
    const surfaceMap = {} as Record<PolicySurface, ExecutionDecision>;
    for (const surface of PolicySurface.options) {
      if (!Object.hasOwn(surfaces, surface)) {
        unreadable += 1;
        surfaceMap[surface] = FAIL_CLOSED_EXECUTION_DECISION;
        console.error("[resilience] missing executionMatrix surface coerced fail-closed", {
          providerId,
          surface,
        });
        continue;
      }
      const parsed = ExecutionDecision.safeParse(surfaces[surface]);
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
  for (const providerId of registeredProviderIds) {
    if (!isValidProviderMatrixKey(providerId) || Object.hasOwn(out, providerId)) continue;
    unreadable += 1;
    out[providerId] = buildFailClosedSurfaceMap();
    console.error("[resilience] missing executionMatrix provider row coerced fail-closed", {
      providerId,
    });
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
        snapshotGeneratedAt: snapshot.generatedAt,
        runnerProviderIds: snapshot.runner.providers.map((p) => p.id),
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
  const runnersRes =
    raw.runners !== undefined
      ? parseResilientList(raw.runners, RunnerRecord, "runner")
      : { items: undefined, dropped: 0 };

  const droppedModelsByProvider: Record<string, ProviderDroppedModelsInfo> = {};
  let droppedRunnerProviders = 0;
  let droppedModels = 0;
  let unreadableOther = runnersRes.dropped;
  let runnerProvidersList: Record<string, unknown>[] = [];

  let sanitizedRunner = raw.runner;
  if (isPlainRecord(raw.runner)) {
    const res = sanitizeRunnerProviders(raw.runner.providers, droppedModelsByProvider);
    droppedRunnerProviders += res.droppedProviders;
    droppedModels += res.droppedModels;
    unreadableOther += res.unreadableCaps;
    runnerProvidersList = res.providers;
    sanitizedRunner = { ...raw.runner, providers: res.providers };
  }

  let sanitizedCapabilities = raw.capabilities;
  if (raw.capabilities !== undefined && !Capabilities.safeParse(raw.capabilities).success) {
    sanitizedCapabilities = undefined;
    unreadableOther += 1;
    console.error("[resilience] unreadable capabilities payload coerced fail-closed");
  }

  const registeredProviderIds = collectRegisteredProviderIds(
    descriptorsRes.items,
    runnerProvidersList,
  );
  const fallbackProviderIds = collectFallbackProviderIds(raw, registeredProviderIds);
  const matrixRes = sanitizeExecutionMatrixFailClosed(
    raw.executionMatrix,
    registeredProviderIds,
    fallbackProviderIds,
  );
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
    ...(runnersRes.items !== undefined ? { runners: runnersRes.items } : {}),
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
      snapshotGeneratedAt: snapshot.generatedAt,
      runnerProviderIds: snapshot.runner.providers.map((p) => p.id),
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
  const inspected = inspectProviderModels(raw.models, providerId);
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
