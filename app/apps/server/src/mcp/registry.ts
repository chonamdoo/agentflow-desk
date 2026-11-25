import { type McpTokenClaims, redactAndCount, redactSecrets } from "@codeden/contracts";
import { z } from "zod";
import { isMcpRedactionDisabledForTest, redactMcpError } from "../extensions/redact";
import { SsrfBlockedError } from "../security/ssrf-policy";
import type { AppServices } from "../services/container";
import { errorMessage, ServiceError } from "../services/errors";
import { APPROVE_WITH_CONCERNS } from "../services/factory/decisions";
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

const SENSITIVE_OUTPUT_KEYS = new Set(["requestState", "url", "signedUrl", "headers", "form"]);
const SAFE_SSRF_REASON_RE = /^[a-z][a-z0-9_]{1,48}$/;

const SAFE_SERVICE_ERROR_REASONS: Readonly<Record<string, string>> = Object.freeze({
  approval_required: "Commit approval required before executing mutating step",
  invalid_approval_token: "Invalid or already-consumed browser approval token",
  approval_expired: "Browser approval token expired",
  approval_capacity_exceeded: "Too many pending browser commit approvals",
  browser_target_changed:
    "Approved browser target (origin, url, or target_hash) changed before dispatch",
});

const SAFE_TOOL_ERROR_MESSAGES = new Set<string>([
  APPROVE_WITH_CONCERNS,
  "upstream failed with [vault-redacted]",
]);

const L9_STRICT_ERROR_TOOL_RE = /^(?:files|mcp_files|ext_|extension_|from_a_link)/i;
const L9_STRICT_METHOD_RE = /^(?:files\/|io\.modelcontextprotocol\/|skills\/|tasks\/)/i;

function isL9RedactedErrorPath(name: string, caller: ToolCaller): boolean {
  return (
    caller.requestState !== undefined ||
    (caller.mcpMethod !== undefined && L9_STRICT_METHOD_RE.test(caller.mcpMethod)) ||
    name.includes("/") ||
    L9_STRICT_ERROR_TOOL_RE.test(name)
  );
}

function scrubSecretPatterns(text: string, includeOpaque: boolean): string {
  if (isMcpRedactionDisabledForTest()) {
    return text;
  }
  const urlStripped = text.replace(
    /([a-z][a-z0-9+.-]{0,31}:\/\/)([^\s"'`<>?#]+)\?([^\s"'`<>#]+)/gi,
    "$1$2?[redacted]",
  );
  const stateStripped = urlStripped.replace(
    /\b(requestState|signedUrl|fileBytes|authJson)\s*([=:])\s*([^\s"'`,;}\]]+)/gi,
    "$1$2[redacted]",
  );
  return includeOpaque
    ? redactSecrets(stateStripped)
    : redactAndCount(stateStripped, { mask: "***", opaque: false }).text;
}

function stripSensitiveOutputValue(value: unknown, seen = new WeakSet<object>()): unknown {
  if (isMcpRedactionDisabledForTest()) {
    return value;
  }
  if (typeof value === "string") {
    return scrubSecretPatterns(value, false);
  }
  if (Array.isArray(value)) {
    return value.map((item) => stripSensitiveOutputValue(item, seen));
  }
  if (value !== null && typeof value === "object") {
    if (seen.has(value)) return undefined;
    seen.add(value);
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
      if (SENSITIVE_OUTPUT_KEYS.has(k)) continue;
      out[k] = stripSensitiveOutputValue(v, seen);
    }
    return out;
  }
  return value;
}

function sanitizePlainObjectOutput(obj: Record<string, unknown>): Record<string, unknown> {
  return stripSensitiveOutputValue(obj) as Record<string, unknown>;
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

  hasExtensionDispatcher(): boolean {
    return Boolean(this.extensionDispatcher);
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
        const cleanMeta =
          output._meta !== undefined
            ? (stripSensitiveOutputValue(output._meta) as Record<string, unknown>)
            : undefined;
        const cleanStructured =
          output.structuredContent !== undefined
            ? (stripSensitiveOutputValue(output.structuredContent) as Record<string, unknown>)
            : undefined;
        return {
          text: scrubSecretPatterns(output.text, true),
          isError: false,
          images: output.images,
          ...(cleanMeta !== undefined ? { _meta: cleanMeta } : {}),
          ...(cleanStructured !== undefined ? { structuredContent: cleanStructured } : {}),
        };
      }
      if (output !== null && typeof output === "object" && !Array.isArray(output)) {
        const rec = output as Record<string, unknown>;
        const meta =
          rec._meta !== null && typeof rec._meta === "object" && !Array.isArray(rec._meta)
            ? (stripSensitiveOutputValue(rec._meta) as Record<string, unknown>)
            : undefined;
        const structuredContent =
          rec.structuredContent !== null &&
          typeof rec.structuredContent === "object" &&
          !Array.isArray(rec.structuredContent)
            ? (stripSensitiveOutputValue(rec.structuredContent) as Record<string, unknown>)
            : undefined;
        const content = Array.isArray(rec.content)
          ? (stripSensitiveOutputValue(rec.content) as Array<Record<string, unknown>>)
          : undefined;
        const text =
          typeof rec.text === "string"
            ? scrubSecretPatterns(rec.text, true)
            : JSON.stringify(sanitizePlainObjectOutput(rec));
        return {
          text,
          isError: rec.isError === true,
          ...(content !== undefined ? { content } : {}),
          ...(structuredContent !== undefined ? { structuredContent } : {}),
          ...(meta !== undefined ? { _meta: meta } : {}),
        };
      }
      return {
        text:
          typeof output === "string"
            ? scrubSecretPatterns(output, true)
            : JSON.stringify(stripSensitiveOutputValue(output)),
        isError: false,
      };
    } catch (error) {
      if (isMcpRedactionDisabledForTest()) {
        if (error instanceof ToolError || error instanceof ServiceError) {
          return { text: error.message, isError: true };
        }
        this.log?.(
          `tool ${name} failed: ${error instanceof Error ? (error.stack ?? error.message) : String(error)}`,
        );
        return { text: `${name} failed: ${errorMessage(error)}`, isError: true };
      }
      const l9StrictPath = isL9RedactedErrorPath(name, caller);
      if (error instanceof ServiceError) {
        const redacted = redactMcpError(error, {
          event: "mcp_tool_call_error",
          capability: name,
          status: error.status,
          fallbackCode: error.code,
        });
        this.log?.(`tool: ${JSON.stringify(redacted)}`);
        if (error instanceof SsrfBlockedError && SAFE_SSRF_REASON_RE.test(error.reason)) {
          return {
            text: `Destination blocked by SSRF policy (${error.reason})`,
            isError: true,
          };
        }
        const safeReason = Object.hasOwn(SAFE_SERVICE_ERROR_REASONS, error.code)
          ? SAFE_SERVICE_ERROR_REASONS[error.code]
          : undefined;
        if (safeReason) {
          return { text: safeReason, isError: true };
        }
        if (l9StrictPath || error.status >= 500 || error.code === "upstream_error") {
          return { text: redacted.code ?? "internal_error", isError: true };
        }
        const scrubbed = scrubSecretPatterns(error.message, false);
        if (scrubbed !== error.message) {
          return { text: redacted.code ?? "internal_error", isError: true };
        }
        return { text: scrubbed, isError: true };
      }
      if (error instanceof ToolError) {
        const redacted = redactMcpError(error, {
          event: "mcp_tool_call_error",
          capability: name,
          fallbackCode: "tool_error",
        });
        this.log?.(`tool: ${JSON.stringify(redacted)}`);
        if (SAFE_TOOL_ERROR_MESSAGES.has(error.message)) {
          return { text: error.message, isError: true };
        }
        if (l9StrictPath) {
          return { text: redacted.code ?? "tool_error", isError: true };
        }
        const scrubbed = scrubSecretPatterns(error.message, false);
        if (scrubbed !== error.message) {
          return { text: redacted.code ?? "tool_error", isError: true };
        }
        return { text: scrubbed, isError: true };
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
