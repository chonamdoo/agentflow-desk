import {
  CodemodeSandbox,
  renderDeclarations,
  type CodemodeError,
  type CodemodeJsonSchema,
  type CodemodeOutputItem,
  type CodemodeTool,
} from "@earendil-works/pi-codemode";
import {
  DeskRoClient,
  READONLY_DESK_TOOL_NAMES,
  isReadOnlyDeskToolName,
  type DeskRoToolCallResult,
  type DeskRoToolDescriptor,
} from "./desk-ro-client.ts";

/** Hardened QuickJS-WASI memory cap (64 MiB) for Stage 2a sandbox executions. */
export const STAGE2_DEFAULT_MEMORY_LIMIT_BYTES = 64 * 1024 * 1024;

/** Hardened execution wall-clock timeout (15s) for Stage 2a sandbox executions. */
export const STAGE2_DEFAULT_TIMEOUT_MS = 15_000;

/** Maximum nested `afdesk_ro` sub-calls permitted per Stage 2a script execution. */
export const STAGE2_DEFAULT_MAX_SUB_CALLS = 6;

/** Per-subcall telemetry entry recorded in `<toolCallId>/<n>` format. */
export interface Stage2NestedCallRecord {
  id: string;
  name: string;
  status: "ok" | "error" | "cancelled";
  durationMs: number;
  error?: string;
}

/** Configuration options for {@link Stage2SandboxBridge}. */
export interface Stage2SandboxBridgeOptions {
  client: DeskRoClient;
  tools?: readonly DeskRoToolDescriptor[];
  memoryLimitBytes?: number;
  timeoutMs?: number;
  maxSubCalls?: number;
}

/** Execution options for a single {@link Stage2SandboxBridge.execute} run. */
export interface Stage2ExecuteOptions {
  toolCallId?: string;
  signal?: AbortSignal;
  timeoutMs?: number;
}

/** Result returned by {@link Stage2SandboxBridge.execute}. */
export interface Stage2ExecutionOutcome {
  ok: boolean;
  value?: unknown;
  error?: CodemodeError;
  output: CodemodeOutputItem[];
  calls: Stage2NestedCallRecord[];
  subtoolCallsReported: number;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function extractToolErrorMessage(result: DeskRoToolCallResult): string {
  for (const item of result.content) {
    if (item.type === "text" && typeof item.text === "string" && item.text.trim().length > 0) {
      return item.text;
    }
  }
  if (result.structuredContent !== undefined) {
    return JSON.stringify(result.structuredContent);
  }
  return "afdesk_ro tool call failed";
}

function extractToolTextFallback(result: DeskRoToolCallResult): string {
  const parts: string[] = [];
  for (const item of result.content) {
    if (item.type === "text" && typeof item.text === "string") {
      parts.push(item.text);
    }
  }
  return parts.join("\n");
}

function validateReadOnlyDescriptors(
  descriptors: readonly DeskRoToolDescriptor[],
): DeskRoToolDescriptor[] {
  const filtered: DeskRoToolDescriptor[] = [];
  const seen = new Set<string>();
  for (const descriptor of descriptors) {
    if (!isReadOnlyDeskToolName(descriptor.name)) {
      throw new Error(
        `Disallowed tool returned for Stage 2a sandbox: ${descriptor.name} (allowed: ${READONLY_DESK_TOOL_NAMES.join(", ")})`,
      );
    }
    if (!seen.has(descriptor.name)) {
      seen.add(descriptor.name);
      filtered.push(descriptor);
    }
  }
  return filtered;
}

/** Reference Stage 2a wrapper around `@earendil-works/pi-codemode` QuickJS-WASI sandbox with hardened read-only defaults. */
export class Stage2SandboxBridge {
  private readonly client: DeskRoClient;
  private readonly memoryLimitBytes: number;
  private readonly timeoutMs: number;
  private readonly maxSubCalls: number;
  private cachedDescriptors: DeskRoToolDescriptor[] | null;

  constructor(options: Stage2SandboxBridgeOptions) {
    const memoryLimitBytes = options.memoryLimitBytes ?? STAGE2_DEFAULT_MEMORY_LIMIT_BYTES;
    const timeoutMs = options.timeoutMs ?? STAGE2_DEFAULT_TIMEOUT_MS;
    const maxSubCalls = options.maxSubCalls ?? STAGE2_DEFAULT_MAX_SUB_CALLS;
    if (!Number.isInteger(memoryLimitBytes) || memoryLimitBytes <= 0) {
      throw new Error("memoryLimitBytes must be a positive integer");
    }
    if (!Number.isFinite(timeoutMs) || timeoutMs <= 0) {
      throw new Error("timeoutMs must be a positive number");
    }
    if (!Number.isInteger(maxSubCalls) || maxSubCalls <= 0) {
      throw new Error("maxSubCalls must be a positive integer");
    }
    this.client = options.client;
    this.memoryLimitBytes = Math.min(memoryLimitBytes, STAGE2_DEFAULT_MEMORY_LIMIT_BYTES);
    this.timeoutMs = Math.min(timeoutMs, STAGE2_DEFAULT_TIMEOUT_MS);
    this.maxSubCalls = Math.min(maxSubCalls, STAGE2_DEFAULT_MAX_SUB_CALLS);
    this.cachedDescriptors = options.tools ? validateReadOnlyDescriptors(options.tools) : null;
  }

  /** Effective memory limit enforced on the QuickJS-WASI sandbox after clamping to the security ceiling. */
  get effectiveMemoryLimitBytes(): number {
    return this.memoryLimitBytes;
  }

  /** Effective execution wall-clock timeout enforced on the QuickJS-WASI sandbox after clamping to the security ceiling. */
  get effectiveTimeoutMs(): number {
    return this.timeoutMs;
  }

  /** Effective maximum nested `afdesk_ro` sub-calls permitted per script after clamping to the security ceiling. */
  get effectiveMaxSubCalls(): number {
    return this.maxSubCalls;
  }

  /** Fetches and caches validated read-only tool descriptors from `afdesk_ro`. */
  async loadToolDescriptors(signal?: AbortSignal): Promise<readonly DeskRoToolDescriptor[]> {
    if (this.cachedDescriptors !== null) {
      return this.cachedDescriptors;
    }
    const discovered = await this.client.listTools(signal);
    this.cachedDescriptors = validateReadOnlyDescriptors(discovered);
    return this.cachedDescriptors;
  }

  /** Renders TypeScript declarations from `inputSchema` and `outputSchema` without exposing any globals. */
  renderToolDeclarations(descriptors: readonly DeskRoToolDescriptor[]): string {
    const validated = validateReadOnlyDescriptors(descriptors);
    const codemodeTools: CodemodeTool[] = validated.map((descriptor) => ({
      name: descriptor.name,
      description: descriptor.description,
      inputSchema: descriptor.inputSchema as CodemodeJsonSchema | undefined,
      outputSchema: descriptor.outputSchema as CodemodeJsonSchema | undefined,
      execute: () => {
        throw new Error("Declaration stub is not executable");
      },
    }));
    return renderDeclarations({ tools: codemodeTools });
  }

  /** Executes untrusted JavaScript inside an isolated QuickJS-WASI worker with empty ephemeral store and strict sub-call cap. */
  async execute(code: string, options: Stage2ExecuteOptions = {}): Promise<Stage2ExecutionOutcome> {
    const descriptors = await this.loadToolDescriptors(options.signal);
    const toolCallId = options.toolCallId ?? "stage2-codemode";
    const effectiveTimeoutMs =
      options.timeoutMs !== undefined ? Math.min(options.timeoutMs, this.timeoutMs) : this.timeoutMs;
    const calls: Stage2NestedCallRecord[] = [];
    let subCallCounter = 0;

    const wrappedTools: CodemodeTool[] = descriptors.map((descriptor) => ({
      name: descriptor.name,
      description: descriptor.description,
      inputSchema: descriptor.inputSchema as CodemodeJsonSchema | undefined,
      outputSchema: descriptor.outputSchema as CodemodeJsonSchema | undefined,
      execute: async (rawArgs, toolContext) => {
        if (!isReadOnlyDeskToolName(descriptor.name)) {
          throw new Error(`tool_not_allowed: ${descriptor.name}`);
        }
        const nextIndex = subCallCounter + 1;
        if (nextIndex > this.maxSubCalls) {
          throw new Error(`subtool_call_limit_exceeded: max ${this.maxSubCalls} calls per script`);
        }
        subCallCounter = nextIndex;
        const callId = `${toolCallId}/${nextIndex}`;
        const startedAt = Date.now();
        const record: Stage2NestedCallRecord = {
          id: callId,
          name: descriptor.name,
          status: "error",
          durationMs: 0,
        };
        calls.push(record);

        const argsObject = isRecord(rawArgs) ? rawArgs : {};
        try {
          const result = await this.client.callTool(descriptor.name, argsObject, toolContext.signal);
          record.durationMs = Date.now() - startedAt;
          if (result.isError) {
            const errorMessage = extractToolErrorMessage(result);
            record.status = "error";
            record.error = errorMessage;
            throw new Error(errorMessage);
          }
          record.status = "ok";
          if (result.structuredContent !== undefined) {
            return result.structuredContent;
          }
          return extractToolTextFallback(result);
        } catch (err) {
          record.durationMs = Date.now() - startedAt;
          if (toolContext.signal.aborted) {
            record.status = "cancelled";
          } else {
            record.status = "error";
          }
          const message = err instanceof Error ? err.message : String(err);
          record.error = message;
          throw err instanceof Error ? err : new Error(message);
        }
      },
    }));

    const sandbox = new CodemodeSandbox({
      tools: wrappedTools,
      memoryLimitBytes: this.memoryLimitBytes,
      timeoutMs: effectiveTimeoutMs,
    });

    try {
      const result = await sandbox.execute(code, {
        signal: options.signal,
        timeoutMs: effectiveTimeoutMs,
        store: {},
      });
      if (result.ok) {
        return {
          ok: true,
          value: result.value,
          output: result.output,
          calls,
          subtoolCallsReported: calls.length,
        };
      }
      return {
        ok: false,
        error: result.error,
        output: result.output,
        calls,
        subtoolCallsReported: calls.length,
      };
    } finally {
      await sandbox.close();
    }
  }
}
