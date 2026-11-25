import type { DatabaseSync } from "node:sqlite";
import type { CapabilityGateResult, ExtensionCapability } from "@codeden/contracts";
import type { OutboundMcpClient } from "../bots/mcp-client";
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
import { type McpLogRedactedRecord, normalizeStructuredErrorCode } from "./redact";
import { formatUtcBucketDay, ShimRegistry } from "./shim-registry";
import { reconcileUnshippedExtensions, type UnshipReconcileResult } from "./unship-guard";

export interface ExtensionHostOptions {
  readonly extensionsDir?: string;
  readonly classBEnabled?: boolean;
  readonly env?: Readonly<Record<string, string | undefined>>;
  readonly ports?: ExtensionScopedPorts;
  readonly mcpClient?: OutboundMcpClient;
  readonly nativeInvoke?: (
    capability: ExtensionCapability,
    request: Record<string, unknown>,
    discovered: DiscoveredServerCapabilities,
  ) => Promise<Record<string, unknown>>;
  readonly registry?: ShimRegistry;
  readonly now?: () => number;
  readonly onLog?: (record: McpLogRedactedRecord) => void;
}

const DEFAULT_SHIM_BY_CAPABILITY: Readonly<Record<ExtensionCapability, string>> = Object.freeze({
  "io.modelcontextprotocol/tasks": "mcp_tasks_polyfill",
  "io.modelcontextprotocol/skills": "mcp_skills_polyfill",
  "io.modelcontextprotocol/files": "mcp_files_polyfill",
});

async function dispatchNativeViaMcpClient(
  mcpClient: OutboundMcpClient,
  capability: ExtensionCapability,
  request: Record<string, unknown>,
): Promise<Record<string, unknown> | null> {
  const serverId = typeof request.serverId === "string" ? request.serverId : "";
  const op = typeof request.operation === "string" ? request.operation : "";
  if (!serverId || !op) return null;

  if (capability === "io.modelcontextprotocol/tasks") {
    if (op === "tasks/get" && typeof request.taskId === "string") {
      const task = await mcpClient.tasksGet({ serverId, taskId: request.taskId });
      return { ok: true, mode: "native", capability, task };
    }
    if (op === "tasks/cancel" && typeof request.taskId === "string") {
      const task = await mcpClient.tasksCancel({ serverId, taskId: request.taskId });
      return { ok: true, mode: "native", capability, task };
    }
    if (op === "tasks/result" && typeof request.taskId === "string") {
      const task = await mcpClient.tasksResult({ serverId, taskId: request.taskId });
      return { ok: true, mode: "native", capability, task };
    }
    if (
      op === "tasks/update" &&
      typeof request.taskId === "string" &&
      request.inputResponses &&
      typeof request.inputResponses === "object"
    ) {
      const task = await mcpClient.tasksUpdate({
        serverId,
        taskId: request.taskId,
        inputResponses: request.inputResponses as Record<string, unknown>,
      });
      return { ok: true, mode: "native", capability, task };
    }
    return null;
  }

  if (capability === "io.modelcontextprotocol/skills") {
    if (op === "skills/list") {
      const skills = await mcpClient.skillsList(serverId);
      return { ok: true, mode: "native", capability, skills };
    }
    if (op === "skills/get") {
      const res = await mcpClient.skillsGet({
        serverId,
        uri: typeof request.skillUri === "string" ? request.skillUri : undefined,
        name: typeof request.name === "string" ? request.name : undefined,
      });
      return { ok: true, mode: "native", capability, skill: res.skill, isDynamic: res.isDynamic };
    }
    if (op === "resources/read" && typeof request.uri === "string") {
      const res = await mcpClient.resourcesRead({ serverId, uri: request.uri });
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
      });
      return { ok: true, mode: "native", capability, result: res };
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
    this.registry.markCompletedBucketsBefore(db, formatUtcBucketDay(nowMs), nowMs);
    return this.registry.flushToDb(db);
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
      if (this.opts.nativeInvoke) {
        try {
          const nativeRes = await this.opts.nativeInvoke(capability, request, discovered);
          return { ok: true, mode: "native", capability, ...nativeRes };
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
    return ext.invoke(request);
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
