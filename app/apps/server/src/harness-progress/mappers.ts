import type {
  HarnessChildIdentityScope,
  HarnessChildStatus,
  HarnessPlanItem,
  HarnessPlanItemStatus,
  HarnessPlanPhase,
  HarnessProviderKind,
  HarnessSupportState,
  HarnessTransportAdapterKind,
} from "@codeden/contracts";
import { countSensitiveFields, sanitizeDisplayText } from "./sanitize";

export interface NormalizedPlanPatch {
  readonly kind: "replace_all" | "replace_plan_id" | "remove_plan_id" | "upsert_items";
  readonly planId: string | null;
  readonly turnId: string | null;
  readonly authoritativeEmpty: boolean;
  readonly phases: readonly HarnessPlanPhase[];
}

export interface NormalizedChildUpdate {
  readonly childId: string;
  readonly displayName?: string | null;
  readonly role?: string | null;
  readonly status?: HarnessChildStatus;
  readonly rawStatus?: string;
  readonly identityScope: HarnessChildIdentityScope;
  readonly parentId?: string | null;
  readonly depth?: number | null;
  readonly spawnRequestOnly?: boolean;
  readonly isAuthoritativeSnapshot?: boolean;
  readonly explicitRemoval?: boolean;
}

export interface NormalizedHarnessSignal {
  readonly planSupportOverride?: HarnessSupportState;
  readonly childrenSupportOverride?: HarnessSupportState;
  readonly planPatch?: NormalizedPlanPatch;
  readonly childUpdates?: readonly NormalizedChildUpdate[];
  readonly childSnapshotIds?: readonly string[];
  readonly demoteActiveChildrenToLastObserved?: boolean;
  readonly droppedSensitiveFields: number;
  readonly ignoredUnmapped: boolean;
}

export interface RawHarnessEventEnvelope {
  readonly runId: string;
  readonly provider: HarnessProviderKind;
  readonly adapter: HarnessTransportAdapterKind;
  readonly providerVersion?: string | null;
  readonly providerSessionId?: string | null;
  readonly epoch: number;
  readonly eventId?: string;
  readonly observedAt?: string;
  readonly eventType: string;
  readonly payload: Readonly<Record<string, unknown>>;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  return value as Record<string, unknown>;
}

function asString(value: unknown): string | null {
  return typeof value === "string" && value.trim().length > 0 ? value.trim() : null;
}

function asFiniteNonNegInt(value: unknown): number | null {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 ? value : null;
}

export function mapPlanStatusWord(raw: unknown): {
  status: HarnessPlanItemStatus;
  rawStatus?: string;
} {
  const token = typeof raw === "string" ? raw.trim().toLowerCase() : "";
  if (token === "pending" || token === "todo" || token === "not_started") {
    return { status: "pending" };
  }
  if (
    token === "in_progress" ||
    token === "inprogress" ||
    token === "active" ||
    token === "working"
  ) {
    return { status: "in_progress" };
  }
  if (token === "completed" || token === "done") {
    return { status: "completed" };
  }
  const safeRaw = sanitizeDisplayText(typeof raw === "string" ? raw : "unknown", 64, "unknown");
  return { status: "unknown", rawStatus: safeRaw };
}

export function mapChildStatusWord(raw: unknown): {
  status: HarnessChildStatus;
  rawStatus?: string;
} {
  const token = typeof raw === "string" ? raw.trim().toLowerCase() : "";
  if (token === "running" || token === "in_progress" || token === "started" || token === "active") {
    return { status: "running" };
  }
  if (token === "idle" || token === "waiting" || token === "paused") {
    return { status: "idle" };
  }
  if (token === "discovered" || token === "spawning" || token === "spawned") {
    return { status: "discovered" };
  }
  if (token === "completed" || token === "done" || token === "finished") {
    return { status: "completed" };
  }
  if (token === "failed" || token === "error" || token === "errored") {
    return { status: "failed" };
  }
  if (
    token === "interrupted" ||
    token === "cancelled" ||
    token === "canceled" ||
    token === "killed"
  ) {
    return { status: "interrupted" };
  }
  if (token === "last_observed") {
    return { status: "last_observed" };
  }
  const safeRaw = sanitizeDisplayText(typeof raw === "string" ? raw : "unknown", 64, "unknown");
  return { status: "unknown", rawStatus: safeRaw };
}

function buildPhaseFromItems(
  phaseId: string,
  title: string,
  items: readonly HarnessPlanItem[],
  activeOverride?: boolean,
): HarnessPlanPhase {
  const completedCount = items.filter((item) => item.status === "completed").length;
  const hasInProgress = items.some((item) => item.status === "in_progress");
  return {
    phaseId,
    title: sanitizeDisplayText(title, 200, "Plan"),
    completedCount,
    totalCount: items.length,
    active: activeOverride ?? hasInProgress,
    items: [...items],
  };
}

function mapCodexEnvelope(
  envelope: RawHarnessEventEnvelope,
  dropped: number,
): NormalizedHarnessSignal {
  const payload = envelope.payload;

  if (envelope.eventType === "turn/plan/updated") {
    const turnId = asString(payload.turnId);
    const rawPlan = Array.isArray(payload.plan) ? payload.plan : null;
    if (!rawPlan) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const items: HarnessPlanItem[] = [];
    for (const entry of rawPlan) {
      const rec = asRecord(entry);
      if (!rec) continue;
      const stepText = asString(rec.step) ?? asString(rec.text) ?? asString(rec.title);
      if (!stepText) continue;
      const mapped = mapPlanStatusWord(rec.status);
      items.push({
        itemId: null,
        label: sanitizeDisplayText(stepText, 280, "Step"),
        status: mapped.status,
        ...(mapped.rawStatus ? { rawStatus: mapped.rawStatus } : {}),
      });
    }
    const phases =
      items.length > 0
        ? [buildPhaseFromItems(turnId ? `turn:${turnId}` : "codex-plan", "Codex Plan", items, true)]
        : [];
    return {
      planPatch: {
        kind: "replace_all",
        planId: null,
        turnId,
        authoritativeEmpty: items.length === 0,
        phases,
      },
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  if (envelope.eventType === "collabAgentToolCall") {
    const receiverIds = Array.isArray(payload.receiverThreadIds) ? payload.receiverThreadIds : [];
    const agentsStates = asRecord(payload.agentsStates) ?? {};
    const updates: NormalizedChildUpdate[] = [];
    const seenIds = new Set<string>();

    for (const rawId of receiverIds) {
      const childId = asString(rawId);
      if (!childId || seenIds.has(childId)) continue;
      seenIds.add(childId);
      const stateRec = asRecord(agentsStates[childId]);
      const stateWord = stateRec ? (asString(stateRec.status) ?? asString(stateRec.state)) : null;
      const label = stateRec ? (asString(stateRec.title) ?? asString(stateRec.role)) : null;
      const role = stateRec ? asString(stateRec.role) : null;
      if (stateWord !== null) {
        const mapped = mapChildStatusWord(stateWord);
        const demotedStatus: HarnessChildStatus =
          mapped.status === "unknown" ? "unknown" : "last_observed";
        updates.push({
          childId,
          displayName: label ? sanitizeDisplayText(label, 200, childId) : undefined,
          role: role ? sanitizeDisplayText(role, 96, "subagent") : undefined,
          status: demotedStatus,
          ...(mapped.rawStatus ? { rawStatus: mapped.rawStatus } : {}),
          identityScope: "session_stable",
          spawnRequestOnly: true,
        });
      } else {
        updates.push({
          childId,
          displayName: label ? sanitizeDisplayText(label, 200, childId) : undefined,
          role: role ? sanitizeDisplayText(role, 96, "subagent") : undefined,
          status: "discovered",
          identityScope: "session_stable",
          spawnRequestOnly: true,
        });
      }
    }

    for (const [childId, rawState] of Object.entries(agentsStates)) {
      if (seenIds.has(childId)) continue;
      const stateRec = asRecord(rawState);
      if (!stateRec) continue;
      seenIds.add(childId);
      const stateWord = asString(stateRec.status) ?? asString(stateRec.state);
      const mapped = mapChildStatusWord(stateWord);
      const demotedStatus: HarnessChildStatus =
        mapped.status === "unknown" ? "unknown" : "last_observed";
      updates.push({
        childId,
        displayName: asString(stateRec.title) ?? undefined,
        role: asString(stateRec.role) ?? undefined,
        status: demotedStatus,
        ...(mapped.rawStatus ? { rawStatus: mapped.rawStatus } : {}),
        identityScope: "session_stable",
        spawnRequestOnly: true,
      });
    }

    return {
      childUpdates: updates,
      droppedSensitiveFields: dropped,
      ignoredUnmapped: updates.length === 0,
    };
  }

  if (
    envelope.eventType === "subAgentActivity.started" ||
    envelope.eventType === "subAgentActivity.completed" ||
    envelope.eventType === "subAgentActivity.interrupted" ||
    envelope.eventType === "subAgentActivity.failed"
  ) {
    const childId = asString(payload.agentThreadId);
    if (!childId) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const statusByEvent: Record<string, HarnessChildStatus> = {
      "subAgentActivity.started": "running",
      "subAgentActivity.completed": "completed",
      "subAgentActivity.interrupted": "interrupted",
      "subAgentActivity.failed": "failed",
    };
    const status = statusByEvent[envelope.eventType] ?? "unknown";
    return {
      childUpdates: [
        {
          childId,
          displayName: asString(payload.title) ?? asString(payload.description) ?? undefined,
          role: asString(payload.role) ?? asString(payload.agentType) ?? undefined,
          parentId: asString(payload.parentThreadId) ?? undefined,
          status,
          identityScope: "session_stable",
          spawnRequestOnly: false,
        },
      ],
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
}

function mapClaudeEnvelope(
  envelope: RawHarnessEventEnvelope,
  dropped: number,
): NormalizedHarnessSignal {
  const payload = envelope.payload;

  if (envelope.eventType === "capabilities") {
    if (payload.todoToolAvailable === false) {
      return {
        planSupportOverride: "unsupported",
        droppedSensitiveFields: dropped,
        ignoredUnmapped: false,
      };
    }
    return { droppedSensitiveFields: dropped, ignoredUnmapped: false };
  }

  if (
    envelope.eventType === "todo_tool_result" ||
    envelope.eventType === "TodoWrite" ||
    envelope.eventType === "TaskCreate" ||
    envelope.eventType === "TaskUpdate"
  ) {
    if (payload.succeeded !== true) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const rawTodos = Array.isArray(payload.todos)
      ? payload.todos
      : Array.isArray(payload.tasks)
        ? payload.tasks
        : null;
    if (!rawTodos) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const items: HarnessPlanItem[] = [];
    for (const entry of rawTodos) {
      const rec = asRecord(entry);
      if (!rec) continue;
      const text = asString(rec.content) ?? asString(rec.subject) ?? asString(rec.text);
      if (!text) continue;
      const mapped = mapPlanStatusWord(rec.status);
      const itemId = asString(rec.id) ?? asString(rec.taskId);
      items.push({
        itemId,
        label: sanitizeDisplayText(text, 280, "Task"),
        status: mapped.status,
        ...(mapped.rawStatus ? { rawStatus: mapped.rawStatus } : {}),
      });
    }
    const phases =
      items.length > 0 ? [buildPhaseFromItems("claude-tasks", "Claude Tasks", items, true)] : [];
    return {
      planPatch: {
        kind: envelope.eventType === "TodoWrite" ? "replace_all" : "upsert_items",
        planId: null,
        turnId: asString(payload.turnId),
        authoritativeEmpty: items.length === 0,
        phases,
      },
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  if (envelope.eventType === "background_task") {
    const taskKind = asString(payload.taskKind)?.toLowerCase();
    if (payload.isShellBackgroundTask === true || taskKind === "shell" || taskKind === "bash") {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
  }

  if (envelope.eventType === "agent_subagent" || envelope.eventType === "task_started") {
    if (
      payload.isShellBackgroundTask === true ||
      asString(payload.taskKind)?.toLowerCase() === "shell"
    ) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const childId = asString(payload.agent_id) ?? asString(payload.task_id);
    if (!childId) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const mapped = mapChildStatusWord(payload.status);
    return {
      childUpdates: [
        {
          childId,
          parentId: asString(payload.parent_tool_use_id) ?? undefined,
          displayName: asString(payload.description) ?? asString(payload.title) ?? undefined,
          role: asString(payload.subagent_type) ?? asString(payload.role) ?? undefined,
          status: mapped.status,
          ...(mapped.rawStatus ? { rawStatus: mapped.rawStatus } : {}),
          identityScope: "session_stable",
          spawnRequestOnly: false,
        },
      ],
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
}

function mapAcpStandardEnvelope(
  envelope: RawHarnessEventEnvelope,
  dropped: number,
  isOpenCodeVariant: boolean,
): NormalizedHarnessSignal {
  const payload = envelope.payload;

  if (envelope.eventType === "unverified_registry_agent") {
    return {
      planSupportOverride: "unverified_no_mapping",
      childrenSupportOverride: "unverified_no_mapping",
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  if (isOpenCodeVariant && envelope.eventType === "session/update") {
    const meta = asRecord(payload._meta);
    const childMeta = meta ? asRecord(meta["opencode/child-session"]) : null;
    if (!childMeta) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const childId = asString(childMeta.id);
    if (!childId) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const mapped = mapChildStatusWord(payload.status ?? "running");
    return {
      childUpdates: [
        {
          childId,
          parentId: asString(childMeta.parentID),
          depth: asFiniteNonNegInt(childMeta.depth),
          displayName: asString(childMeta.title) ?? undefined,
          status: mapped.status,
          ...(mapped.rawStatus ? { rawStatus: mapped.rawStatus } : {}),
          identityScope: "session_stable",
          spawnRequestOnly: false,
        },
      ],
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  if (isOpenCodeVariant && envelope.eventType === "parent_prompt_ended") {
    return {
      demoteActiveChildrenToLastObserved: true,
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  if (
    !isOpenCodeVariant &&
    (envelope.eventType === "plan" || envelope.eventType === "plan_update")
  ) {
    const planId = envelope.eventType === "plan_update" ? asString(payload.planId) : null;
    if (envelope.eventType === "plan_update" && !planId) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const rawEntries = Array.isArray(payload.entries)
      ? payload.entries
      : Array.isArray(payload.plan)
        ? payload.plan
        : null;
    if (!rawEntries) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const items: HarnessPlanItem[] = [];
    for (const entry of rawEntries) {
      const rec = asRecord(entry);
      if (!rec) continue;
      const content = asString(rec.content) ?? asString(rec.title) ?? asString(rec.step);
      if (!content) continue;
      const mapped = mapPlanStatusWord(rec.status);
      items.push({
        itemId: asString(rec.id),
        label: sanitizeDisplayText(content, 280, "Step"),
        status: mapped.status,
        ...(mapped.rawStatus ? { rawStatus: mapped.rawStatus } : {}),
      });
    }
    const phaseId = planId ? `plan:${planId}` : "acp-plan";
    const phaseTitle = asString(payload.title) ?? (planId ? `Plan ${planId}` : "Agent Plan");
    return {
      planPatch: {
        kind: envelope.eventType === "plan_update" ? "replace_plan_id" : "replace_all",
        planId,
        turnId: null,
        authoritativeEmpty: items.length === 0,
        phases: items.length > 0 ? [buildPhaseFromItems(phaseId, phaseTitle, items, true)] : [],
      },
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  if (!isOpenCodeVariant && envelope.eventType === "plan_removed") {
    const planId = asString(payload.planId);
    if (!planId) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    return {
      planPatch: {
        kind: "remove_plan_id",
        planId,
        turnId: null,
        authoritativeEmpty: false,
        phases: [],
      },
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  if (envelope.eventType === "subagent_update") {
    const childId = asString(payload.childSessionId) ?? asString(payload.sessionId);
    if (!childId) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const hasTitle = Object.hasOwn(payload, "title");
    const hasRole = Object.hasOwn(payload, "role");
    const hasStatus = Object.hasOwn(payload, "status");
    const statusMapped = hasStatus ? mapChildStatusWord(payload.status) : null;
    const identityScope: HarnessChildIdentityScope =
      payload.crossReconnectStable === true ? "session_stable" : "connection_scoped";

    return {
      childUpdates: [
        {
          childId,
          parentId: asString(payload.parentSessionId) ?? undefined,
          displayName: hasTitle
            ? payload.title === null
              ? null
              : (asString(payload.title) ?? undefined)
            : undefined,
          role: hasRole
            ? payload.role === null
              ? null
              : (asString(payload.role) ?? undefined)
            : undefined,
          status: statusMapped?.status,
          ...(statusMapped?.rawStatus ? { rawStatus: statusMapped.rawStatus } : {}),
          identityScope,
          spawnRequestOnly: false,
        },
      ],
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
}

function mapOmpEnvelope(
  envelope: RawHarnessEventEnvelope,
  dropped: number,
): NormalizedHarnessSignal {
  const payload = envelope.payload;

  if (envelope.eventType === "subscription_state") {
    const level = asString(payload.level)?.toLowerCase();
    if (level === "off" || !level) {
      return {
        childrenSupportOverride: "not_yet_received",
        droppedSensitiveFields: dropped,
        ignoredUnmapped: false,
      };
    }
    return { droppedSensitiveFields: dropped, ignoredUnmapped: false };
  }

  if (envelope.eventType === "get_state") {
    const rawPhases = Array.isArray(payload.todoPhases) ? payload.todoPhases : null;
    if (!rawPhases) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const phases: HarnessPlanPhase[] = [];
    for (let i = 0; i < rawPhases.length; i += 1) {
      const phaseRec = asRecord(rawPhases[i]);
      if (!phaseRec) continue;
      const phaseId = asString(phaseRec.id) ?? `phase-${i + 1}`;
      const title = asString(phaseRec.title) ?? asString(phaseRec.name) ?? `Phase ${i + 1}`;
      const rawTasks = Array.isArray(phaseRec.tasks)
        ? phaseRec.tasks
        : Array.isArray(phaseRec.todos)
          ? phaseRec.todos
          : [];
      const items: HarnessPlanItem[] = [];
      for (const taskEntry of rawTasks) {
        const taskRec = asRecord(taskEntry);
        if (!taskRec) continue;
        const label =
          asString(taskRec.title) ?? asString(taskRec.content) ?? asString(taskRec.text);
        if (!label) continue;
        const mapped = mapPlanStatusWord(taskRec.status);
        items.push({
          itemId: asString(taskRec.id),
          label: sanitizeDisplayText(label, 280, "Task"),
          status: mapped.status,
          ...(mapped.rawStatus ? { rawStatus: mapped.rawStatus } : {}),
        });
      }
      phases.push(
        buildPhaseFromItems(
          phaseId,
          title,
          items,
          typeof phaseRec.active === "boolean" ? phaseRec.active : undefined,
        ),
      );
    }
    return {
      planPatch: {
        kind: "replace_all",
        planId: null,
        turnId: null,
        authoritativeEmpty: phases.length === 0,
        phases,
      },
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  if (envelope.eventType === "get_subagents") {
    const rawSubagents = Array.isArray(payload.subagents) ? payload.subagents : null;
    if (!rawSubagents) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const updates: NormalizedChildUpdate[] = [];
    const snapshotIds: string[] = [];
    for (const entry of rawSubagents) {
      const rec = asRecord(entry);
      if (!rec) continue;
      const childId = asString(rec.id) ?? asString(rec.subagentId);
      if (!childId) continue;
      snapshotIds.push(childId);
      const mapped = mapChildStatusWord(rec.status);
      updates.push({
        childId,
        displayName: asString(rec.name) ?? asString(rec.title) ?? undefined,
        role: asString(rec.role) ?? asString(rec.task) ?? undefined,
        status: mapped.status,
        ...(mapped.rawStatus ? { rawStatus: mapped.rawStatus } : {}),
        identityScope: "session_stable",
        spawnRequestOnly: false,
        isAuthoritativeSnapshot: true,
      });
    }
    return {
      childUpdates: updates,
      childSnapshotIds: snapshotIds,
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  if (envelope.eventType === "subagent_lifecycle" || envelope.eventType === "subagent_progress") {
    const childId = asString(payload.id) ?? asString(payload.subagentId);
    if (!childId) {
      return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
    }
    const mapped = mapChildStatusWord(payload.status ?? payload.state);
    return {
      childUpdates: [
        {
          childId,
          displayName: asString(payload.name) ?? asString(payload.title) ?? undefined,
          role: asString(payload.role) ?? asString(payload.task) ?? undefined,
          status: mapped.status,
          ...(mapped.rawStatus ? { rawStatus: mapped.rawStatus } : {}),
          identityScope: "session_stable",
          spawnRequestOnly: false,
        },
      ],
      droppedSensitiveFields: dropped,
      ignoredUnmapped: false,
    };
  }

  return { droppedSensitiveFields: dropped, ignoredUnmapped: true };
}

export function mapHarnessEnvelope(envelope: RawHarnessEventEnvelope): NormalizedHarnessSignal {
  const dropped = countSensitiveFields(envelope.payload);

  if (envelope.provider === "agy" || envelope.adapter === "external_only") {
    return {
      planSupportOverride: "external_only_policy",
      childrenSupportOverride: "external_only_policy",
      droppedSensitiveFields: dropped,
      ignoredUnmapped: true,
    };
  }

  if (envelope.provider === "pi" || envelope.adapter === "pi_rpc") {
    if (envelope.payload.permittedExtensionMapping !== true) {
      return {
        planSupportOverride: "unsupported",
        childrenSupportOverride: "unsupported",
        droppedSensitiveFields: dropped,
        ignoredUnmapped: true,
      };
    }
    return mapOmpEnvelope(envelope, dropped);
  }

  if (envelope.adapter === "codex_app_server") {
    return mapCodexEnvelope(envelope, dropped);
  }
  if (envelope.adapter === "claude_agent_sdk") {
    return mapClaudeEnvelope(envelope, dropped);
  }
  if (envelope.adapter === "acp_v1_standard") {
    return mapAcpStandardEnvelope(envelope, dropped, false);
  }
  if (envelope.adapter === "acp_v1_opencode") {
    return mapAcpStandardEnvelope(envelope, dropped, true);
  }
  if (envelope.adapter === "omp_rpc") {
    return mapOmpEnvelope(envelope, dropped);
  }

  return {
    planSupportOverride: "unverified_no_mapping",
    childrenSupportOverride: "unverified_no_mapping",
    droppedSensitiveFields: dropped,
    ignoredUnmapped: true,
  };
}
