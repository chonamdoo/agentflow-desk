import type { McpTokenClaims } from "@codeden/contracts";
import { z } from "zod";
import { isMcpRedactionDisabledForTest, redactMcpError } from "../extensions/redact";
import type { AppServices } from "../services/container";
import { errorMessage, ServiceError } from "../services/errors";
import {
  type AnyServerTool,
  type ToolAvailabilityContext,
  ToolError,
  type ToolImage,
  ToolOutput,
} from "./define";

export interface ListedTool {
  name: string;
  description: string;
  inputSchema: { type: "object"; [key: string]: unknown };
  _meta?: Record<string, unknown>;
}

export interface ToolCallResult {
  text: string;
  isError: boolean;
  images?: ToolImage[];
  _meta?: Record<string, unknown>;
  structuredContent?: Record<string, unknown>;
  content?: Array<Record<string, unknown>>;
}

export interface ToolCaller extends Omit<McpTokenClaims, "jti"> {
  caller: "mcp" | "ui";
  signal: AbortSignal;
  mcpMethod?: string;
  mcpName?: string;
  mcpSessionId?: string;
  mcpProtocolVersion?: string;
  requestMeta?: Record<string, unknown>;
  requestState?: string;
  extensionHost?: unknown;
}

export type McpExtensionMethodHandler = (
  method: string,
  params: Readonly<Record<string, unknown>>,
  caller: ToolCaller,
) => Promise<Record<string, unknown> | undefined>;

function sanitizePlainObjectOutput(obj: Record<string, unknown>): Record<string, unknown> {
  if (!("requestState" in obj)) return obj;
  const copy: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(obj)) {
    if (k === "requestState") continue;
    copy[k] = v;
  }
  return copy;
}

export class ToolRegistry {
  private readonly byName = new Map<string, AnyServerTool>();

  constructor(
    tools: AnyServerTool[],
    private readonly services: AppServices,
    private readonly log?: (message: string) => void,
    private readonly extensionDispatcher?: McpExtensionMethodHandler,
  ) {
    for (const tool of tools) {
      if (this.byName.has(tool.name)) throw new Error(`Duplicate tool ${tool.name}`);
      this.byName.set(tool.name, tool);
    }
  }

  forRole(role: McpTokenClaims["role"], caller?: ToolAvailabilityContext): AnyServerTool[] {
    return [...this.byName.values()].filter(
      (t) => t.roles.includes(role) && (t.isAvailable?.(this.services, caller, role) ?? true),
    );
  }

  list(role: McpTokenClaims["role"], caller?: ToolAvailabilityContext): ListedTool[] {
    return this.forRole(role, caller).map((tool) => describeTool(tool));
  }

  listNow(role: McpTokenClaims["role"], caller?: ToolAvailabilityContext): Promise<ListedTool[]> {
    return Promise.all(
      this.forRole(role, caller).map(async (tool) => {
        const listed = describeTool(tool);
        if (!tool.describeInput) return listed;
        try {
          return withParamDescriptions(listed, await tool.describeInput(this.services, caller));
        } catch (error) {
          if (isMcpRedactionDisabledForTest()) {
            this.log?.(`tool ${tool.name}: describing its input failed: ${errorMessage(error)}`);
          } else {
            const redacted = redactMcpError(error, {
              event: "mcp_tool_describe_error",
              capability: tool.name,
              fallbackCode: "internal_error",
            });
            this.log?.(`tool: ${JSON.stringify(redacted)}`);
          }
          return listed;
        }
      }),
    );
  }

  async dispatchExtensionMethod(
    method: string,
    params: Readonly<Record<string, unknown>>,
    caller: ToolCaller,
  ): Promise<Record<string, unknown> | undefined> {
    if (!this.extensionDispatcher) return undefined;
    return this.extensionDispatcher(method, params, caller);
  }

  async call(name: string, args: unknown, caller: ToolCaller): Promise<ToolCallResult> {
    const tool = this.forRole(caller.role, caller).find((t) => t.name === name);
    if (!tool) return { text: `Unknown tool: ${name}`, isError: true };
    const parsed = tool.input.safeParse(args ?? {});
    if (!parsed.success) {
      return { text: invalidInputMessage(name, parsed.error, args ?? {}), isError: true };
    }
    if (tool.scope === "session" && !caller.sessionId) {
      return { text: `${name} needs a session`, isError: true };
    }
    if (tool.scope === "project" && !caller.projectId) {
      return { text: `${name} needs a project`, isError: true };
    }
    try {
      const output = await tool.handler(parsed.data, {
        role: caller.role,
        caller: caller.caller,
        signal: caller.signal,
        sessionId: caller.sessionId,
        projectId: caller.projectId,
        services: this.services,
        ...(caller.mcpMethod ? { mcpMethod: caller.mcpMethod } : {}),
        ...(caller.mcpName ? { mcpName: caller.mcpName } : {}),
        ...(caller.mcpSessionId ? { mcpSessionId: caller.mcpSessionId } : {}),
        ...(caller.mcpProtocolVersion ? { mcpProtocolVersion: caller.mcpProtocolVersion } : {}),
        ...(caller.requestMeta ? { requestMeta: caller.requestMeta } : {}),
        ...(caller.requestState ? { requestState: caller.requestState } : {}),
        ...(caller.extensionHost ? { extensionHost: caller.extensionHost } : {}),
      } as never);
      if (output instanceof ToolOutput) {
        return {
          text: output.text,
          isError: false,
          images: output.images,
          ...(output._meta !== undefined ? { _meta: output._meta } : {}),
          ...(output.structuredContent !== undefined
            ? { structuredContent: output.structuredContent }
            : {}),
        };
      }
      if (output !== null && typeof output === "object" && !Array.isArray(output)) {
        const rec = output as Record<string, unknown>;
        const meta =
          rec._meta !== null && typeof rec._meta === "object" && !Array.isArray(rec._meta)
            ? (rec._meta as Record<string, unknown>)
            : undefined;
        const structuredContent =
          rec.structuredContent !== null &&
          typeof rec.structuredContent === "object" &&
          !Array.isArray(rec.structuredContent)
            ? (rec.structuredContent as Record<string, unknown>)
            : undefined;
        const content = Array.isArray(rec.content)
          ? (rec.content as Array<Record<string, unknown>>)
          : undefined;
        const text =
          typeof rec.text === "string" ? rec.text : JSON.stringify(sanitizePlainObjectOutput(rec));
        return {
          text,
          isError: rec.isError === true,
          ...(content !== undefined ? { content } : {}),
          ...(structuredContent !== undefined ? { structuredContent } : {}),
          ...(meta !== undefined ? { _meta: meta } : {}),
        };
      }
      return { text: typeof output === "string" ? output : JSON.stringify(output), isError: false };
    } catch (error) {
      if (error instanceof ToolError || error instanceof ServiceError) {
        return { text: error.message, isError: true };
      }
      if (isMcpRedactionDisabledForTest()) {
        this.log?.(
          `tool ${name} failed: ${error instanceof Error ? (error.stack ?? error.message) : String(error)}`,
        );
        return { text: `${name} failed: ${errorMessage(error)}`, isError: true };
      }
      const redacted = redactMcpError(error, {
        event: "mcp_tool_call_error",
        capability: name,
        fallbackCode: "internal_error",
      });
      this.log?.(`tool: ${JSON.stringify(redacted)}`);
      return { text: redacted.code ?? "internal_error", isError: true };
    }
  }
}

function pathLabel(path: readonly PropertyKey[]): string {
  const label = path.reduce<string>((acc, key) => {
    if (typeof key === "number") return `${acc}[${key}]`;
    return acc ? `${acc}.${String(key)}` : String(key);
  }, "");
  return label || "input";
}

function valueAt(args: unknown, path: readonly PropertyKey[]): unknown {
  let value = args;
  for (const key of path) {
    if (value === null || typeof value !== "object") return undefined;
    value = (value as Record<PropertyKey, unknown>)[key];
  }
  return value;
}

const count = (n: number) => n.toLocaleString("en-US");

export function invalidInputMessage(name: string, error: z.ZodError, args: unknown): string {
  const problems = error.issues.map((issue) => {
    const at = pathLabel(issue.path);
    const value = valueAt(args, issue.path);
    if (issue.code === "too_big" && issue.origin === "string" && typeof value === "string") {
      return `- ${at} is ${count(value.length)} characters; the limit is ${count(Number(issue.maximum))}. Shorten it.`;
    }
    return `- ${at}: ${issue.message}`;
  });
  return [
    `Invalid input for ${name}, nothing was done:`,
    ...problems,
    `Fix the arguments and call \`${name}\` again.`,
  ].join("\n");
}

function withParamDescriptions(tool: ListedTool, descriptions: Record<string, string>): ListedTool {
  const properties = { ...(tool.inputSchema.properties as Record<string, object> | undefined) };
  for (const [name, description] of Object.entries(descriptions)) {
    if (properties[name]) properties[name] = { ...properties[name], description };
  }
  return { ...tool, inputSchema: { ...tool.inputSchema, properties } };
}

export function describeTool(tool: AnyServerTool): ListedTool {
  const { $schema: _ignored, ...schema } = z.toJSONSchema(tool.input, { io: "input" }) as Record<
    string,
    unknown
  >;
  return {
    name: tool.name,
    description: tool.description,
    inputSchema: { ...schema, type: "object" },
    ...(tool.alwaysLoad ? { _meta: { "anthropic/alwaysLoad": true } } : {}),
  };
}
