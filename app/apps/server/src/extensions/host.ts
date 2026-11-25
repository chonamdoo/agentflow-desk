import type { DatabaseSync } from "node:sqlite";
import type { CapabilityGateResult, ExtensionCapability } from "@codeden/contracts";
import type { OutboundMcpClient } from "../bots/mcp-client";
import type { McpTasksRuntime } from "../bots/mcp-tasks";
import type { BotRunRuntime } from "../bots/runtime/run-fsm";
import {
  type DiscoveredServerCapabilities,
  evaluateCapabilityGate,
  type LoadedExtensionDescriptor,
} from "./capability-gate";
import {
  type ExtensionScopedPorts,
  isClassBExtensionsDisabled,
  loadBuiltinExtensions,
} from "./loader";
import {
  isMcpRedactionDisabledForTest,
  type McpLogRedactedRecord,
  normalizeStructuredErrorCode,
} from "./redact";
import { formatUtcBucketDay, ShimRegistry } from "./shim-registry";
import { reconcileUnshippedExtensions, type UnshipReconcileResult } from "./unship-guard";

export interface ExtensionHostOptions {
  readonly extensionsDir?: string;
  readonly classBEnabled?: boolean;
  readonly env?: Readonly<Record<string, string | undefined>>;
  readonly ports?: ExtensionScopedPorts;
  readonly mcpClient?: OutboundMcpClient;
  readonly mcpTasksRuntime?: McpTasksRuntime;
  readonly nativeInvoke?: (
    capability: ExtensionCapability,
    request: Record<string, unknown>,
    discovered: DiscoveredServerCapabilities,
  ) => Promise<Record<string, unknown>>;
  readonly registry?: ShimRegistry;
  readonly now?: () => number;
  readonly nativeCallTimeoutMs?: number;
  readonly onLog?: (record: McpLogRedactedRecord) => void;
}

const DEFAULT_NATIVE_CALL_TIMEOUT_MS = 15_000;

function withNativeCallSignal(
  callerSignal: AbortSignal | undefined,
  timeoutMs = DEFAULT_NATIVE_CALL_TIMEOUT_MS,
): AbortSignal {
  const timeoutSignal = AbortSignal.timeout(timeoutMs);
  return callerSignal ? AbortSignal.any([callerSignal, timeoutSignal]) : timeoutSignal;
}

const DEFAULT_SHIM_BY_CAPABILITY: Readonly<Record<ExtensionCapability, string>> = Object.freeze({
  "io.modelcontextprotocol/tasks": "mcp_tasks_polyfill",
  "io.modelcontextprotocol/skills": "mcp_skills_polyfill",
  "io.modelcontextprotocol/files": "mcp_files_polyfill",
});

const SENSITIVE_FILE_RESULT_KEYS = new Set(["requestState", "url", "signedUrl", "headers", "form"]);

function stripSensitiveFields(value: unknown, seen = new WeakSet<object>()): unknown {
  if (isMcpRedactionDisabledForTest()) {
    return value;
  }
  if (Array.isArray(value)) {
    return value.map((item) => stripSensitiveFields(item, seen));
  }
  if (value !== null && typeof value === "object") {
    if (seen.has(value)) return undefined;
    seen.add(value);
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
      if (SENSITIVE_FILE_RESULT_KEYS.has(k)) continue;
      out[k] = stripSensitiveFields(v, seen);
    }
    return out;
  }
  return value;
}

function toWireTaskFromRecord(record: Record<string, unknown>): Record<string, unknown> {
  const status = typeof record.status === "string" ? record.status : "working";
  const isTerminal = status === "completed" || status === "failed" || status === "stopped";
  const createdMs = typeof record.createdAt === "number" ? record.createdAt : Date.now();
  const updatedMs = typeof record.updatedAt === "number" ? record.updatedAt : createdMs;
  return {
    resultType: isTerminal ? "complete" : "task",
    taskId: String(record.taskId ?? ""),
    status,
    statusMessage: typeof record.statusMessage === "string" ? record.statusMessage : undefined,
    createdAt: new Date(createdMs).toISOString(),
    lastUpdatedAt: new Date(updatedMs).toISOString(),
    ttlMs: typeof record.ttlMs === "number" ? record.ttlMs : null,
    ...(typeof record.remotePollIntervalMs === "number"
      ? { pollIntervalMs: record.remotePollIntervalMs }
      : typeof record.pollIntervalMs === "number"
        ? { pollIntervalMs: record.pollIntervalMs }
        : {}),
    isError: record.resultIsError === true || record.isError === true,
  };
}

async function dispatchGatedTaskUpdate(
  opts: ExtensionHostOptions,
  serverId: string,
  taskId: string,
  inputResponses: Record<string, unknown>,
  request: Record<string, unknown>,
): Promise<Record<string, unknown>> {
  if (opts.mcpTasksRuntime) {
    const res = await opts.mcpTasksRuntime.updateTaskGated({
      serverId,
      taskId,
      inputResponses,
      approvalId: typeof request.approvalId === "string" ? request.approvalId : undefined,
      botId: typeof request.botId === "string" ? request.botId : undefined,
      runId: typeof request.runId === "string" ? request.runId : undefined,
      stepId: typeof request.stepId === "string" ? request.stepId : undefined,
      needsYouCardId:
        typeof request.needsYouCardId === "string" ? request.needsYouCardId : undefined,
      policyEpoch: typeof request.policyEpoch === "number" ? request.policyEpoch : undefined,
      action: typeof request.action === "string" ? request.action : undefined,
      actionClass:
        request.actionClass === "bot_contact" || request.actionClass === "write_external"
          ? request.actionClass
          : undefined,
    });
    if (!res.ok) {
      return {
        ok: false,
        code: res.code,
        ...(res.sendIntentId ? { sendIntentId: res.sendIntentId } : {}),
      };
    }
    return { ok: true, sendIntentId: res.sendIntentId, task: res.task };
  }
  const ledger = opts.ports?.taskLedger;
  if (ledger) {
    const res = await ledger.updateTask(serverId, taskId, inputResponses, request);
    if (res && typeof res === "object" && (res as { ok?: unknown }).ok === false) {
      const denied = res as Record<string, unknown>;
      return {
        ok: false,
        code: typeof denied.code === "string" ? denied.code : "approval_required",
        ...(typeof denied.sendIntentId === "string" ? { sendIntentId: denied.sendIntentId } : {}),
      };
    }
    if (res && typeof res === "object" && "task" in res) {
      return { ok: true, ...(res as Record<string, unknown>) };
    }
    return { ok: true, task: res };
  }
  return { ok: false, code: "approval_required" };
}

async function dispatchNativeViaMcpClient(
  opts: ExtensionHostOptions,
  mcpClient: OutboundMcpClient,
  capability: ExtensionCapability,
  request: Record<string, unknown>,
): Promise<Record<string, unknown> | null> {
  const serverId = typeof request.serverId === "string" ? request.serverId : "";
  const op = typeof request.operation === "string" ? request.operation : "";
  if (!serverId || !op) return null;
  const callerSignal = request.signal instanceof AbortSignal ? request.signal : undefined;
  const signal = withNativeCallSignal(callerSignal, opts.nativeCallTimeoutMs);

  if (capability === "io.modelcontextprotocol/tasks") {
    if (op === "tasks/get" && typeof request.taskId === "string") {
      const task = await mcpClient.tasksGet({ serverId, taskId: request.taskId, signal });
      return { ok: true, mode: "native", capability, task };
    }
    if (op === "tasks/cancel" && typeof request.taskId === "string") {
      const task = await mcpClient.tasksCancel({ serverId, taskId: request.taskId, signal });
      return { ok: true, mode: "native", capability, task };
    }
    if (op === "tasks/result" && typeof request.taskId === "string") {
      const task = await mcpClient.tasksResult({ serverId, taskId: request.taskId, signal });
      return { ok: true, mode: "native", capability, task };
    }
    if (
      op === "tasks/update" &&
      typeof request.taskId === "string" &&
      request.inputResponses &&
      typeof request.inputResponses === "object"
    ) {
      const gated = await dispatchGatedTaskUpdate(
        opts,
        serverId,
        request.taskId,
        request.inputResponses as Record<string, unknown>,
        request,
      );
      if (gated.ok === false) {
        return {
          ...gated,
          ok: false,
          mode: "native",
          capability,
        };
      }
      return {
        ...gated,
        ok: true,
        mode: "native",
        capability,
      };
    }
    return null;
  }

  if (capability === "io.modelcontextprotocol/skills") {
    if (op === "skills/list") {
      const skills = await mcpClient.skillsList(serverId, { signal });
      return { ok: true, mode: "native", capability, skills };
    }
    if (op === "skills/get") {
      const res = await mcpClient.skillsGet({
        serverId,
        uri: typeof request.skillUri === "string" ? request.skillUri : undefined,
        name: typeof request.name === "string" ? request.name : undefined,
        signal,
      });
      return { ok: true, mode: "native", capability, skill: res.skill, isDynamic: res.isDynamic };
    }
    if (op === "resources/read" && typeof request.uri === "string") {
      const res = await mcpClient.resourcesRead({ serverId, uri: request.uri, signal });
      return { ok: true, mode: "native", capability, contents: res.contents };
    }
    return null;
  }

  if (capability === "io.modelcontextprotocol/files") {
    if (
      op === "tools/call" &&
      typeof request.toolName === "string" &&
      request.arguments &&
      typeof request.arguments === "object"
    ) {
      const res = await mcpClient.callTool({
        serverId,
        toolName: request.toolName,
        arguments: request.arguments as Record<string, unknown>,
        signal,
      });
      return {
        ok: true,
        mode: "native",
        capability,
        result: stripSensitiveFields(res) as Record<string, unknown>,
      };
    }
    return null;
  }

  return null;
}

export class ExtensionHost {
  readonly registry: ShimRegistry;
  private extensions = new Map<ExtensionCapability, LoadedExtensionDescriptor>();
  private bOff = false;
  private extensionsDir: string | null = null;
  private readonly now: () => number;
  private readonly opts: ExtensionHostOptions;

  constructor(opts: ExtensionHostOptions = {}) {
    this.opts = opts;
    this.registry = opts.registry ?? new ShimRegistry();
    this.now = opts.now ?? Date.now;
  }

  async init(): Promise<void> {
    const env = this.opts.env ?? process.env;
    const classBEnabled = this.opts.classBEnabled ?? !isClassBExtensionsDisabled(env);
    const loaded = await loadBuiltinExtensions({
      extensionsDir: this.opts.extensionsDir,
      classBEnabled,
      env,
      ports: this.opts.ports,
      onShimInvoked: (shimId) => {
        const ts = this.now();
        this.registry.recordFiring(shimId, formatUtcBucketDay(ts), ts);
      },
      onLog: (record) => {
        this.opts.onLog?.(record);
      },
    });
    this.extensions = loaded.extensions;
    this.bOff = loaded.bOff;
    this.extensionsDir = loaded.extensionsDir;
  }

  get isClassBDisabled(): boolean {
    return this.bOff;
  }

  get loadedDir(): string | null {
    return this.extensionsDir;
  }

  listLoaded(): readonly LoadedExtensionDescriptor[] {
    return [...this.extensions.values()];
  }

  getExtension(capability: ExtensionCapability): LoadedExtensionDescriptor | undefined {
    return this.extensions.get(capability);
  }

  isShimLoaded(shimId: string): boolean {
    const entry = this.registry.get(shimId);
    if (!entry) return false;
    const loaded = this.extensions.get(entry.capability as ExtensionCapability);
    return Boolean(loaded?.manifest.shims.includes(shimId));
  }

  flushShimTelemetry(db: DatabaseSync): number {
    const hasTable = Boolean(
      db
        .prepare(
          "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'shim_firings'",
        )
        .get(),
    );
    if (!hasTable) return 0;
    const nowMs = this.now();
    return this.registry.flushAndSealBefore(db, formatUtcBucketDay(nowMs), nowMs).flushed;
  }

  hasTaskPort(): boolean {
    return Boolean(this.opts.mcpTasksRuntime || this.opts.ports?.taskLedger || this.opts.mcpClient);
  }

  hasSkillPort(): boolean {
    return Boolean(this.opts.ports?.skillGate || this.opts.mcpClient);
  }

  async dispatchPortMethod(
    method: string,
    params: Readonly<Record<string, unknown>>,
    caller: {
      readonly mcpName?: string;
      readonly signal?: AbortSignal;
      readonly sessionId?: string;
    },
  ): Promise<Record<string, unknown> | undefined> {
    const serverId = typeof params.serverId === "string" ? params.serverId : "";
    const taskId =
      typeof params.taskId === "string"
        ? params.taskId
        : typeof caller.mcpName === "string"
          ? caller.mcpName
          : "";
    const nativeSignal = withNativeCallSignal(caller.signal, this.opts.nativeCallTimeoutMs);

    if (method === "tasks/get") {
      if (this.opts.mcpTasksRuntime && taskId) {
        const task = serverId
          ? this.opts.mcpTasksRuntime.store.getTask(serverId, taskId)
          : this.opts.mcpTasksRuntime.store.findTaskByTaskId(taskId);
        return task
          ? toWireTaskFromRecord(task as unknown as Record<string, unknown>)
          : { ok: false, code: "task_not_found" };
      }
      if (this.opts.ports?.taskLedger && taskId) {
        const task = await this.opts.ports.taskLedger.getTask(serverId, taskId);
        if (!task || typeof task !== "object") {
          return { ok: false, code: "task_not_found" };
        }
        return toWireTaskFromRecord(task as Record<string, unknown>);
      }
      if (this.opts.mcpClient && serverId && taskId) {
        const task = await this.opts.mcpClient.tasksGet({ serverId, taskId, signal: nativeSignal });
        return task as unknown as Record<string, unknown>;
      }
      return undefined;
    }

    if (method === "tasks/list") {
      if (this.opts.ports?.taskLedger?.listTasks) {
        const tasks = await this.opts.ports.taskLedger.listTasks(serverId || undefined);
        return { tasks };
      }
      if (this.opts.mcpTasksRuntime && typeof params.runId === "string") {
        const tasks = this.opts.mcpTasksRuntime.store.listTasksForRun(params.runId);
        return {
          tasks: tasks.map((t) => toWireTaskFromRecord(t as unknown as Record<string, unknown>)),
        };
      }
      if (this.opts.mcpTasksRuntime) {
        const tasks = this.opts.mcpTasksRuntime.store.listAllTasks(serverId || undefined);
        return {
          tasks: tasks.map((t) => toWireTaskFromRecord(t as unknown as Record<string, unknown>)),
        };
      }
      if (this.hasTaskPort()) {
        return { tasks: [] };
      }
      return undefined;
    }

    if (method === "tasks/update") {
      if (!taskId || !params.inputResponses || typeof params.inputResponses !== "object") {
        return { ok: false, code: "bad_request" };
      }
      if (!this.opts.mcpTasksRuntime && !this.opts.ports?.taskLedger) {
        return undefined;
      }
      const effectiveServerId =
        serverId || (this.opts.mcpTasksRuntime?.store.findTaskByTaskId(taskId)?.serverId ?? "");
      return dispatchGatedTaskUpdate(
        this.opts,
        effectiveServerId,
        taskId,
        params.inputResponses as Record<string, unknown>,
        params as Record<string, unknown>,
      );
    }

    if (method === "tasks/cancel") {
      if (this.opts.mcpTasksRuntime && taskId) {
        const cancelled = await this.opts.mcpTasksRuntime.cancelTask({
          serverId: serverId || undefined,
          taskId,
        });
        if (!cancelled) {
          return { ok: false, code: "task_not_found" };
        }
        return toWireTaskFromRecord(cancelled as unknown as Record<string, unknown>);
      }
      if (this.opts.ports?.taskLedger && taskId) {
        const task = await this.opts.ports.taskLedger.cancelTask(serverId, taskId);
        if (!task || typeof task !== "object") {
          return { ok: false, code: "task_not_found" };
        }
        return toWireTaskFromRecord(task as Record<string, unknown>);
      }
      if (this.opts.mcpClient && serverId && taskId) {
        const task = await this.opts.mcpClient.tasksCancel({
          serverId,
          taskId,
          signal: nativeSignal,
        });
        return task as unknown as Record<string, unknown>;
      }
      return undefined;
    }

    if (method === "tasks/result") {
      if (this.opts.mcpTasksRuntime && taskId) {
        const task = serverId
          ? this.opts.mcpTasksRuntime.store.getTask(serverId, taskId)
          : this.opts.mcpTasksRuntime.store.findTaskByTaskId(taskId);
        return task
          ? toWireTaskFromRecord(task as unknown as Record<string, unknown>)
          : { ok: false, code: "task_not_found" };
      }
      if (this.opts.mcpClient && serverId && taskId) {
        const task = await this.opts.mcpClient.tasksResult({
          serverId,
          taskId,
          signal: nativeSignal,
        });
        return task as unknown as Record<string, unknown>;
      }
      if (this.opts.ports?.taskLedger && taskId) {
        const task = await this.opts.ports.taskLedger.getTask(serverId, taskId);
        if (!task || typeof task !== "object") {
          return { ok: false, code: "task_not_found" };
        }
        return toWireTaskFromRecord(task as Record<string, unknown>);
      }
      return undefined;
    }

    if (method === "skills/list") {
      if (this.opts.ports?.skillGate?.listSkills) {
        const skills = await this.opts.ports.skillGate.listSkills(serverId, {
          ...params,
          operation: "skills/list",
        });
        if (skills && typeof skills === "object" && "skills" in skills) {
          return skills as Record<string, unknown>;
        }
        return { skills: Array.isArray(skills) ? skills : [] };
      }
      if (this.opts.mcpClient && serverId) {
        const skills = await this.opts.mcpClient.skillsList(serverId, { signal: nativeSignal });
        return { skills };
      }
      return undefined;
    }

    if (method === "skills/get") {
      if (this.opts.mcpClient && serverId) {
        const res = await this.opts.mcpClient.skillsGet({
          serverId,
          uri: typeof params.uri === "string" ? params.uri : undefined,
          name: typeof params.name === "string" ? params.name : undefined,
          signal: nativeSignal,
        });
        return res as unknown as Record<string, unknown>;
      }
      if (this.opts.ports?.skillGate?.stageSkillManifest) {
        const res = await this.opts.ports.skillGate.stageSkillManifest({ ...params });
        return (res && typeof res === "object" ? res : { skill: res }) as Record<string, unknown>;
      }
      return undefined;
    }

    if (method === "resources/read") {
      if (this.opts.ports?.skillGate?.readSkillResource && typeof params.uri === "string") {
        const res = await this.opts.ports.skillGate.readSkillResource({ ...params });
        if (res && typeof res === "object" && "contents" in res) {
          return res as Record<string, unknown>;
        }
        return { contents: Array.isArray(res) ? res : [] };
      }
      if (this.opts.mcpClient && serverId && typeof params.uri === "string") {
        const res = await this.opts.mcpClient.resourcesRead({
          serverId,
          uri: params.uri,
          signal: nativeSignal,
        });
        return res as unknown as Record<string, unknown>;
      }
      return undefined;
    }

    if (method === "resources/directory/read") {
      if (this.opts.mcpClient && serverId && typeof params.uri === "string") {
        const res = await this.opts.mcpClient.resourcesDirectoryRead({
          serverId,
          uri: params.uri,
          signal: nativeSignal,
        });
        return res as unknown as Record<string, unknown>;
      }
      if (this.opts.ports?.skillGate?.listResources) {
        const res = await this.opts.ports.skillGate.listResources(serverId);
        return (res && typeof res === "object" ? res : { contents: [] }) as Record<string, unknown>;
      }
      return undefined;
    }

    return undefined;
  }

  evaluateCapability(
    capability: ExtensionCapability,
    discovered: DiscoveredServerCapabilities,
  ): CapabilityGateResult {
    const result = evaluateCapabilityGate({
      capability,
      discovered,
      extensions: this.extensions,
      classBEnabled: !this.bOff,
      ...(this.opts.env ? { env: this.opts.env } : {}),
    });
    const shimId =
      result.mode === "extension" ? result.shimId : DEFAULT_SHIM_BY_CAPABILITY[capability];
    if (this.registry.has(shimId)) {
      this.registry.recordEvaluation(shimId, result.mode, formatUtcBucketDay(this.now()));
    }
    return result;
  }

  async invokeExtension(
    capability: ExtensionCapability,
    discovered: DiscoveredServerCapabilities,
    request: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    const decision = this.evaluateCapability(capability, discovered);
    if (decision.mode === "native") {
      if (
        capability === "io.modelcontextprotocol/tasks" &&
        request.operation === "tasks/update" &&
        typeof request.taskId === "string" &&
        request.inputResponses &&
        typeof request.inputResponses === "object" &&
        (this.opts.mcpTasksRuntime || this.opts.ports?.taskLedger)
      ) {
        const gated = await dispatchGatedTaskUpdate(
          this.opts,
          typeof request.serverId === "string" ? request.serverId : "",
          request.taskId,
          request.inputResponses as Record<string, unknown>,
          request,
        );
        return {
          ...gated,
          mode: "native",
          capability,
        };
      }
      if (this.opts.nativeInvoke) {
        try {
          const nativeRes = await this.opts.nativeInvoke(capability, request, discovered);
          const sanitizedNative =
            capability === "io.modelcontextprotocol/files"
              ? (stripSensitiveFields(nativeRes) as Record<string, unknown>)
              : nativeRes;
          if (
            sanitizedNative &&
            typeof sanitizedNative === "object" &&
            sanitizedNative.ok === false
          ) {
            return {
              mode: "native",
              capability,
              ...sanitizedNative,
              ok: false,
            };
          }
          return { ok: true, mode: "native", capability, ...sanitizedNative };
        } catch (err) {
          return {
            ok: false,
            mode: "native",
            capability,
            code: normalizeStructuredErrorCode(err, "upstream_error"),
          };
        }
      }
      if (this.opts.mcpClient) {
        try {
          const clientRes = await dispatchNativeViaMcpClient(
            this.opts,
            this.opts.mcpClient,
            capability,
            request,
          );
          if (clientRes) return clientRes;
        } catch (err) {
          return {
            ok: false,
            mode: "native",
            capability,
            code: normalizeStructuredErrorCode(err, "upstream_error"),
          };
        }
      }
      return { ok: false, mode: "unavailable", capability, code: "capability_unavailable" };
    }
    if (decision.mode === "unavailable") {
      return { ok: false, mode: "unavailable", capability, code: "capability_unavailable" };
    }
    const ext = this.extensions.get(capability);
    if (!ext) {
      return { ok: false, mode: "unavailable", capability, code: "capability_unavailable" };
    }
    const shimRes = await ext.invoke({
      ...request,
      capabilities: request.capabilities ?? discovered.capabilities,
    });
    return stripSensitiveFields(shimRes) as Record<string, unknown>;
  }

  reconcileUnshipped(
    db: DatabaseSync,
    opts?: {
      readonly runtime?: BotRunRuntime;
      readonly nativeSkillServerIds?: ReadonlySet<string>;
    },
  ): UnshipReconcileResult {
    return reconcileUnshippedExtensions({
      db,
      loadedExtensions: this.extensions,
      registry: this.registry,
      runtime: opts?.runtime,
      nativeSkillServerIds: opts?.nativeSkillServerIds,
      now: this.now,
      log: this.opts.onLog,
    });
  }
}
