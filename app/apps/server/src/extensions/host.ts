import type { DatabaseSync } from "node:sqlite";
import type { CapabilityGateResult, ExtensionCapability } from "@codeden/contracts";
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
import type { McpLogRedactedRecord } from "./redact";
import { formatUtcBucketDay, ShimRegistry } from "./shim-registry";
import { reconcileUnshippedExtensions, type UnshipReconcileResult } from "./unship-guard";

export interface ExtensionHostOptions {
  readonly extensionsDir?: string;
  readonly classBEnabled?: boolean;
  readonly env?: Readonly<Record<string, string | undefined>>;
  readonly ports?: ExtensionScopedPorts;
  readonly registry?: ShimRegistry;
  readonly now?: () => number;
  readonly onLog?: (record: McpLogRedactedRecord) => void;
}

const DEFAULT_SHIM_BY_CAPABILITY: Readonly<Record<ExtensionCapability, string>> = Object.freeze({
  "io.modelcontextprotocol/tasks": "mcp_tasks_polyfill",
  "io.modelcontextprotocol/skills": "mcp_skills_polyfill",
  "io.modelcontextprotocol/files": "mcp_files_polyfill",
});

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
    this.registry.markCompletedBucketsBefore(db, formatUtcBucketDay(this.now()));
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
      return { ok: true, mode: "native", capability };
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
