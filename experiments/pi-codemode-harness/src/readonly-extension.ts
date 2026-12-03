import {
  DeskRoClient,
  READONLY_DESK_TOOL_NAMES,
  isReadOnlyDeskToolName,
  type DeskRoToolDescriptor,
} from "./desk-ro-client.ts";
import {
  Stage2SandboxBridge,
  type Stage2NestedCallRecord,
} from "./stage2-sandbox-bridge.ts";

/** Name of the codemode tool registered by the controlled P2 Pi profile. */
export const CODEMODE_TOOL_NAME = "codemode";

/** Sentinel stamped onto the hardened read-only codemode tool metadata to distinguish it from built-in codemode. */
export const READONLY_CODEMODE_SENTINEL = "[afdesk-ro-hardened:models=false]";

/** Complete 5-tool allowlist permitted in the controlled P2 Pi RPC profile. */
export const ALLOWED_PI_EXPERIMENT_TOOLS = [
  CODEMODE_TOOL_NAME,
  ...READONLY_DESK_TOOL_NAMES,
] as const;

/** Union of the five allowlisted tool names for the P2 Pi RPC experiment. */
export type AllowedPiExperimentToolName = (typeof ALLOWED_PI_EXPERIMENT_TOOLS)[number];

/** Deterministic error code returned when any shell execution is attempted. */
export const BASH_DISABLED_ERROR = "bash_disabled_in_readonly_experiment";

const ALLOWED_PI_EXPERIMENT_TOOL_SET: ReadonlySet<string> = new Set(ALLOWED_PI_EXPERIMENT_TOOLS);

/** Result returned by the `user_bash` guard handler blocking shell execution. */
export interface UserBashBlockResult {
  blocked: true;
  error: typeof BASH_DISABLED_ERROR;
}

/** Event payload passed to Pi's `user_bash` extension hook. */
export interface PiUserBashEvent {
  type: "user_bash";
  command: string;
  excludeFromContext?: boolean;
  cwd?: string;
}

/** Event payload passed to Pi's `tool_call` extension hook. */
export interface PiToolCallEvent {
  type: "tool_call";
  toolName: string;
  toolCallId?: string;
  input?: unknown;
}

/** Guard decision returned by the `tool_call` extension hook. */
export interface PiToolCallGuardResult {
  block: true;
  reason: string;
}

/** Tool execution result structure expected by Pi's tool pipeline. */
export interface PiToolExecutionResult {
  content: Array<{ type: "text"; text: string }>;
  structuredContent?: unknown;
  isError?: boolean;
  details?: {
    calls?: Stage2NestedCallRecord[];
  };
}

/** Tool definition registered on Pi's extension API. */
export interface PiRegisteredTool {
  name: string;
  label?: string;
  description: string;
  parameters?: Record<string, unknown>;
  outputSchema?: Record<string, unknown>;
  defaultActive?: boolean;
  execute(
    toolCallId: string,
    params: Record<string, unknown>,
    signal?: AbortSignal,
  ): Promise<PiToolExecutionResult>;
}

/** Minimal subset of Pi's `ExtensionAPI` required by {@link createReadOnlyDeskExtension}. */
export interface PiExtensionApi {
  registerTool(tool: PiRegisteredTool): void;
  on(
    event: "user_bash",
    handler: (event: PiUserBashEvent) => UserBashBlockResult,
  ): void;
  on(
    event: "tool_call",
    handler: (event: PiToolCallEvent) => PiToolCallGuardResult | undefined,
  ): void;
  appendEntry?(customType: string, data: unknown): void;
}

/** Options passed to an optional custom codemode tool factory. */
export interface ReadOnlyCodemodeFactoryInput {
  models: false;
  appendEntry: undefined;
  bridge: Stage2SandboxBridge;
  declarations: string;
}

/** Configuration options for {@link createReadOnlyDeskExtension}. */
export interface ReadOnlyExtensionOptions {
  client: DeskRoClient;
  tools: readonly DeskRoToolDescriptor[];
  sandboxLimits?: {
    memoryLimitBytes?: number;
    timeoutMs?: number;
    maxSubCalls?: number;
  };
  codemodeToolFactory?: (input: ReadOnlyCodemodeFactoryInput) => PiRegisteredTool;
}

/** Type guard checking whether a tool name is in the 5-tool P2 experiment allowlist. */
export function isAllowedExperimentToolName(name: string): name is AllowedPiExperimentToolName {
  return ALLOWED_PI_EXPERIMENT_TOOL_SET.has(name);
}

/** Throws if a tool name is outside the 5-tool P2 experiment allowlist. */
export function assertAllowedExperimentToolName(
  name: string,
): asserts name is AllowedPiExperimentToolName {
  if (!isAllowedExperimentToolName(name)) {
    throw new Error(
      `Disallowed tool '${name}' in read-only experiment (allowed: ${ALLOWED_PI_EXPERIMENT_TOOLS.join(", ")})`,
    );
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function formatSandboxOutcomeText(
  ok: boolean,
  value: unknown,
  output: ReadonlyArray<{ type: string; text?: string }>,
  errorMessage?: string,
): string {
  const lines: string[] = [ok ? "Script completed" : "Script failed"];
  for (const item of output) {
    if (item.type === "text" && typeof item.text === "string") {
      lines.push(item.text);
    }
  }
  if (value !== undefined) {
    lines.push(typeof value === "string" ? value : JSON.stringify(value));
  }
  if (!ok && errorMessage) {
    lines.push(`Script error: ${errorMessage}`);
  }
  return lines.join("\n");
}

function createDefaultReadOnlyCodemodeTool(
  input: ReadOnlyCodemodeFactoryInput,
): PiRegisteredTool {
  return {
    name: CODEMODE_TOOL_NAME,
    label: `Codemode (Read-Only) ${READONLY_CODEMODE_SENTINEL}`,
    description: [
      `${READONLY_CODEMODE_SENTINEL} Execute sandboxed read-only JavaScript against the four afdesk_ro Desk tools.`,
      "models is disabled and store() writes are not persisted.",
      "",
      input.declarations,
    ].join("\n"),
    parameters: {
      type: "object",
      additionalProperties: false,
      required: ["code"],
      properties: {
        code: {
          type: "string",
          description: "Raw JavaScript source executed in QuickJS-WASI.",
        },
      },
    },
    defaultActive: false,
    execute: async (toolCallId, params, signal) => {
      const code = typeof params.code === "string" ? params.code : "";
      if (code.trim().length === 0) {
        return {
          content: [{ type: "text", text: "Script failed\nScript error: code must be a non-empty string" }],
          isError: true,
          details: { calls: [] },
        };
      }
      const outcome = await input.bridge.execute(code, { toolCallId, signal });
      return {
        content: [
          {
            type: "text",
            text: formatSandboxOutcomeText(
              outcome.ok,
              outcome.value,
              outcome.output,
              outcome.error?.message,
            ),
          },
        ],
        structuredContent: outcome.ok ? outcome.value : undefined,
        isError: !outcome.ok,
        details: { calls: outcome.calls },
      };
    },
  };
}

/** Creates a controlled Pi extension factory exposing only the 4 read-only `afdesk_ro` tools and a hardened `codemode` tool while blocking `user_bash` and non-allowlisted tools. */
export function createReadOnlyDeskExtension(
  options: ReadOnlyExtensionOptions,
): (pi: PiExtensionApi) => void {
  const validatedDescriptors: DeskRoToolDescriptor[] = [];
  const seen = new Set<string>();
  for (const descriptor of options.tools) {
    if (!isReadOnlyDeskToolName(descriptor.name)) {
      throw new Error(
        `Refusing to register non-allowlisted tool '${descriptor.name}' (allowed read-only tools: ${READONLY_DESK_TOOL_NAMES.join(", ")})`,
      );
    }
    if (!seen.has(descriptor.name)) {
      seen.add(descriptor.name);
      validatedDescriptors.push(descriptor);
    }
  }

  const bridge = new Stage2SandboxBridge({
    client: options.client,
    tools: validatedDescriptors,
    memoryLimitBytes: options.sandboxLimits?.memoryLimitBytes,
    timeoutMs: options.sandboxLimits?.timeoutMs,
    maxSubCalls: options.sandboxLimits?.maxSubCalls,
  });
  const declarations = bridge.renderToolDeclarations(validatedDescriptors);

  return (pi: PiExtensionApi) => {
    pi.on("user_bash", () => ({
      blocked: true,
      error: BASH_DISABLED_ERROR,
    }));

    pi.on("tool_call", (event) => {
      if (!isAllowedExperimentToolName(event.toolName)) {
        return {
          block: true,
          reason: `tool_not_allowed_in_readonly_experiment: ${event.toolName}`,
        };
      }
      return undefined;
    });

    for (const descriptor of validatedDescriptors) {
      assertAllowedExperimentToolName(descriptor.name);
      pi.registerTool({
        name: descriptor.name,
        description: descriptor.description ?? `Read-only Desk MCP tool ${descriptor.name}`,
        parameters: descriptor.inputSchema,
        outputSchema: descriptor.outputSchema,
        defaultActive: false,
        execute: async (_toolCallId, params, signal) => {
          if (!isReadOnlyDeskToolName(descriptor.name)) {
            throw new Error(`tool_not_allowed_in_readonly_experiment: ${descriptor.name}`);
          }
          const args = isRecord(params) ? params : {};
          const callResult = await options.client.callTool(descriptor.name, args, signal);
          const textItems = callResult.content
            .filter((item): item is { type: "text"; text: string } => item.type === "text" && typeof item.text === "string");
          const fallbackText =
            textItems.length > 0
              ? textItems
              : [{ type: "text" as const, text: JSON.stringify(callResult.structuredContent ?? {}) }];
          return {
            content: fallbackText,
            structuredContent: callResult.structuredContent,
            isError: callResult.isError,
          };
        },
      });
    }

    const factoryInput: ReadOnlyCodemodeFactoryInput = {
      models: false,
      appendEntry: undefined,
      bridge,
      declarations,
    };
    const codemodeTool = options.codemodeToolFactory
      ? options.codemodeToolFactory(factoryInput)
      : createDefaultReadOnlyCodemodeTool(factoryInput);

    if (codemodeTool.name !== CODEMODE_TOOL_NAME) {
      throw new Error(`Custom codemode factory must register '${CODEMODE_TOOL_NAME}', got '${codemodeTool.name}'`);
    }
    const hasSentinel =
      (typeof codemodeTool.label === "string" &&
        codemodeTool.label.includes(READONLY_CODEMODE_SENTINEL)) ||
      codemodeTool.description.includes(READONLY_CODEMODE_SENTINEL);
    if (!hasSentinel) {
      throw new Error(
        `Custom codemode tool must include hardened sentinel '${READONLY_CODEMODE_SENTINEL}' in label or description`,
      );
    }
    pi.registerTool(codemodeTool);
  };
}

/** Discovers the 4 read-only tools from `afdesk_ro` and builds a {@link createReadOnlyDeskExtension} factory. */
export async function loadReadOnlyDeskExtension(
  client: DeskRoClient,
  options?: Omit<ReadOnlyExtensionOptions, "client" | "tools"> & { signal?: AbortSignal },
): Promise<(pi: PiExtensionApi) => void> {
  const discoveredTools = await client.listTools(options?.signal);
  return createReadOnlyDeskExtension({
    client,
    tools: discoveredTools,
    sandboxLimits: options?.sandboxLimits,
    codemodeToolFactory: options?.codemodeToolFactory,
  });
}
