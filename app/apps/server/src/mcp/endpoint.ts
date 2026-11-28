import { CODEDEN_VERSION, type McpTokenClaims } from "@codeden/contracts";
import { Server } from "@modelcontextprotocol/sdk/server/index.js";
import { WebStandardStreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/webStandardStreamableHttp.js";
import {
  CallToolRequestSchema,
  ErrorCode,
  ListToolsRequestSchema,
  McpError,
  SUPPORTED_PROTOCOL_VERSIONS,
} from "@modelcontextprotocol/sdk/types.js";
import { z } from "zod";
import type { ExtensionHost } from "../extensions/host";
import { isMcpRedactionDisabledForTest, redactMcpError } from "../extensions/redact";
import { MCP_SERVER_NAME } from "./prompt";
import type { ToolCaller, ToolCallResult, ToolRegistry } from "./registry";
import type { McpTokenStore } from "./tokens";

export type McpExtensionMethodDispatch = (
  method: string,
  params: Readonly<Record<string, unknown>>,
  caller: ExtendedToolCaller,
) => Promise<Record<string, unknown>>;

export interface McpEndpointDeps {
  tokens: McpTokenStore;
  registry: ToolRegistry;
  botRegistry?: ToolRegistry;
  extensionHost?: ExtensionHost;
  extensionMethods?: McpExtensionMethodDispatch;
  log?: (message: string) => void;
}

const DUAL_MCP_2026 = "2026-07-28";
const SDK_LATEST_MCP = "2025-11-25";
const ALLOWED_MCP_VERSIONS = new Set<string>([...SUPPORTED_PROTOCOL_VERSIONS, DUAL_MCP_2026]);

const EXTENSION_METHODS = [
  "server/discover",
  "tasks/get",
  "tasks/result",
  "tasks/update",
  "tasks/cancel",
  "tasks/list",
  "skills/list",
  "skills/get",
  "resources/read",
  "resources/directory/read",
] as const;

type ExtendedToolCallResult = ToolCallResult & {
  _meta?: Record<string, unknown>;
  structuredContent?: Record<string, unknown>;
  content?: Array<Record<string, unknown>>;
};

export type ExtendedToolCaller = ToolCaller & {
  mcpMethod?: string;
  mcpName?: string;
  mcpSessionId?: string;
  mcpProtocolVersion?: string;
  requestMeta?: Record<string, unknown>;
  requestState?: string;
  extensionHost?: ExtensionHost;
};

function jsonRpcError(status: number, message: string, headers: Record<string, string> = {}) {
  return new Response(
    JSON.stringify({ jsonrpc: "2.0", id: null, error: { code: -32000, message } }),
    { status, headers: { "content-type": "application/json", ...headers } },
  );
}

function bearerOf(request: Request): string | undefined {
  const auth = request.headers.get("authorization") ?? "";
  return /^Bearer\s+/i.test(auth) ? auth.replace(/^Bearer\s+/i, "").trim() : undefined;
}

function parseBodyMeta(rawBody: string | undefined): {
  readonly initProtocolVersion?: string;
  readonly requestState?: string;
} {
  if (!rawBody) return {};
  try {
    const parsed = JSON.parse(rawBody) as unknown;
    const messages = Array.isArray(parsed) ? parsed : [parsed];
    let initProtocolVersion: string | undefined;
    let requestState: string | undefined;
    for (const msg of messages) {
      if (!msg || typeof msg !== "object") continue;
      const obj = msg as {
        method?: unknown;
        params?: { protocolVersion?: unknown; requestState?: unknown };
      };
      if (obj.method === "initialize" && typeof obj.params?.protocolVersion === "string") {
        initProtocolVersion = obj.params.protocolVersion;
      }
      if (typeof obj.params?.requestState === "string") {
        requestState = obj.params.requestState;
      }
    }
    return { initProtocolVersion, requestState };
  } catch {
    return {};
  }
}

function rewriteInitializeProtocolJson(payload: string, targetVersion: string): string {
  try {
    const parsed = JSON.parse(payload) as unknown;
    const patch = (item: unknown) => {
      if (
        item &&
        typeof item === "object" &&
        (item as { result?: { protocolVersion?: unknown } }).result &&
        typeof (item as { result: { protocolVersion?: unknown } }).result.protocolVersion ===
          "string"
      ) {
        (item as { result: { protocolVersion: string } }).result.protocolVersion = targetVersion;
      }
    };
    if (Array.isArray(parsed)) {
      for (const item of parsed) patch(item);
    } else {
      patch(parsed);
    }
    return JSON.stringify(parsed);
  } catch {
    return payload;
  }
}

function adaptSseProtocolVersion(
  body: ReadableStream<Uint8Array>,
  targetVersion: string,
): ReadableStream<Uint8Array> {
  const decoder = new TextDecoder();
  const encoder = new TextEncoder();
  let buffer = "";
  const reader = body.getReader();
  return new ReadableStream<Uint8Array>({
    async pull(controller) {
      const { done, value } = await reader.read();
      if (done) {
        if (buffer.length > 0) {
          const line = buffer.startsWith("data: ")
            ? `data: ${rewriteInitializeProtocolJson(buffer.slice(6), targetVersion)}`
            : buffer;
          controller.enqueue(encoder.encode(line));
          buffer = "";
        }
        controller.close();
        return;
      }
      buffer += decoder.decode(value, { stream: true });
      const lines = buffer.split("\n");
      buffer = lines.pop() ?? "";
      if (lines.length > 0) {
        const out = lines
          .map((line) =>
            line.startsWith("data: ")
              ? `data: ${rewriteInitializeProtocolJson(line.slice(6), targetVersion)}`
              : line,
          )
          .join("\n");
        controller.enqueue(encoder.encode(`${out}\n`));
      }
    },
    async cancel(reason) {
      await reader.cancel(reason);
    },
  });
}

export interface McpRequestOptions {
  accept?: (claims: McpTokenClaims) => boolean;
}

export type McpHandler = (request: Request, opts?: McpRequestOptions) => Promise<Response>;

export function createMcpHandler(deps: McpEndpointDeps): McpHandler {
  return async (request, opts = {}) => {
    const verified = deps.tokens.verify(bearerOf(request));
    const claims = verified && (opts.accept?.(verified) ?? true) ? verified : undefined;
    if (!claims) {
      return jsonRpcError(401, "Missing or invalid AgentFlow session token", {
        "www-authenticate": 'Bearer realm="agentflow"',
      });
    }
    if (request.method !== "POST") {
      return jsonRpcError(405, "Method not allowed (stateless endpoint)", { allow: "POST" });
    }

    const rawBody = await request.text();
    const headerProtocol = request.headers.get("mcp-protocol-version") ?? undefined;
    if (headerProtocol && !ALLOWED_MCP_VERSIONS.has(headerProtocol)) {
      return jsonRpcError(400, "Unsupported protocol version");
    }
    const bodyMeta = parseBodyMeta(rawBody);
    const initProtocol = bodyMeta.initProtocolVersion;
    const negotiatedProtocol =
      headerProtocol === DUAL_MCP_2026 || initProtocol === DUAL_MCP_2026
        ? DUAL_MCP_2026
        : (headerProtocol ?? initProtocol);
    const mcpMethod = request.headers.get("mcp-method") ?? undefined;
    const mcpName = request.headers.get("mcp-name") ?? undefined;
    const mcpSessionId = request.headers.get("mcp-session-id") ?? undefined;

    const adaptedHeaders = new Headers(request.headers);
    if (headerProtocol === DUAL_MCP_2026) {
      adaptedHeaders.set("mcp-protocol-version", SDK_LATEST_MCP);
    }
    const adaptedRequest = new Request(request.url, {
      method: request.method,
      headers: adaptedHeaders,
      body: rawBody,
      signal: request.signal,
    });

    const server = new Server(
      { name: MCP_SERVER_NAME, version: CODEDEN_VERSION },
      {
        capabilities: {
          tools: { listChanged: false },
          resources: {},
          tasks: {
            list: {},
            cancel: {},
          },
        },
        instructions:
          "AgentFlow tools: report progress, ask the user, share images, drive the session browser, generate images, suggest follow-ups and finish.",
      },
    );

    const buildCaller = (
      signal: AbortSignal,
      methodOverride?: string,
      requestMeta?: Record<string, unknown>,
    ): ExtendedToolCaller => ({
      role: claims.role,
      sessionId: claims.sessionId,
      projectId: claims.projectId,
      caller: "mcp",
      signal,
      ...(mcpMethod || methodOverride ? { mcpMethod: mcpMethod ?? methodOverride } : {}),
      ...(mcpName ? { mcpName } : {}),
      ...(mcpSessionId ? { mcpSessionId } : {}),
      ...(negotiatedProtocol ? { mcpProtocolVersion: negotiatedProtocol } : {}),
      ...(requestMeta ? { requestMeta } : {}),
      ...(bodyMeta.requestState ? { requestState: bodyMeta.requestState } : {}),
      ...(deps.extensionHost ? { extensionHost: deps.extensionHost } : {}),
    });

    const activeRegistry =
      claims.sessionId.startsWith("bot:") && deps.botRegistry ? deps.botRegistry : deps.registry;

    server.setRequestHandler(ListToolsRequestSchema, async () => {
      const primary = await activeRegistry.listNow(claims.role, {
        projectId: claims.projectId,
        sessionId: claims.sessionId,
      });
      if (
        claims.sessionId.startsWith("bot:") &&
        deps.botRegistry &&
        deps.registry !== deps.botRegistry
      ) {
        const extra = (
          await deps.registry.listNow(claims.role, {
            projectId: claims.projectId,
            sessionId: claims.sessionId,
          })
        ).filter((t) => t.name === "list_bots" || t.name === "dispatch_bot");
        const seen = new Set(primary.map((t) => t.name));
        return { tools: [...primary, ...extra.filter((t) => !seen.has(t.name))] };
      }
      return { tools: primary };
    });

    server.setRequestHandler(CallToolRequestSchema, async (req, extra) => {
      const caller = buildCaller(
        extra.signal,
        "tools/call",
        req.params._meta as Record<string, unknown> | undefined,
      );
      let result: ExtendedToolCallResult;
      try {
        const targetRegistry =
          claims.sessionId.startsWith("bot:") &&
          deps.botRegistry &&
          deps.registry !== deps.botRegistry &&
          (req.params.name === "list_bots" || req.params.name === "dispatch_bot") &&
          !activeRegistry
            .forRole(claims.role, { projectId: claims.projectId, sessionId: claims.sessionId })
            .some((t) => t.name === req.params.name)
            ? deps.registry
            : activeRegistry;
        result = (await targetRegistry.call(
          req.params.name,
          req.params.arguments,
          caller,
        )) as ExtendedToolCallResult;
      } catch (error) {
        if (isMcpRedactionDisabledForTest()) {
          const msg = error instanceof Error ? error.message : String(error);
          deps.log?.(`mcp: ${msg}`);
          return { content: [{ type: "text" as const, text: msg }], isError: true };
        }
        const redacted = redactMcpError(error, {
          event: "mcp_tool_call_error",
          status: 500,
          fallbackCode: "internal_error",
        });
        deps.log?.(`mcp: ${JSON.stringify(redacted)}`);
        return {
          content: [{ type: "text" as const, text: redacted.code ?? "internal_error" }],
          isError: true,
        };
      }
      const images = (result.images ?? []).map((image) => ({
        type: "image" as const,
        data: image.data,
        mimeType: image.mediaType,
      }));
      const content = Array.isArray(result.content)
        ? result.content
        : [{ type: "text" as const, text: result.text }, ...images];
      return {
        content,
        isError: result.isError,
        ...(result.structuredContent !== undefined
          ? { structuredContent: result.structuredContent }
          : {}),
        ...(result._meta !== undefined ? { _meta: result._meta } : {}),
      };
    });

    for (const extMethod of EXTENSION_METHODS) {
      const reqSchema = z.object({
        method: z.literal(extMethod),
        params: z.record(z.string(), z.unknown()).optional(),
      });
      server.setRequestHandler(reqSchema, async (req, extra) => {
        if (extMethod !== "server/discover" && claims.role !== "agent") {
          throw new McpError(-32003, "forbidden");
        }
        const params = (req.params ?? {}) as Readonly<Record<string, unknown>>;
        const caller = buildCaller(
          extra.signal,
          extMethod,
          params._meta as Record<string, unknown> | undefined,
        );
        try {
          if (deps.extensionMethods) {
            return await deps.extensionMethods(extMethod, params, caller);
          }
          if (typeof deps.registry.dispatchExtensionMethod === "function") {
            const dispatched = await deps.registry.dispatchExtensionMethod(
              extMethod,
              params,
              caller,
            );
            if (dispatched !== undefined) {
              return dispatched;
            }
          }
          if (extMethod === "server/discover") {
            const hasTaskDispatch = Boolean(
              deps.extensionMethods ||
                deps.registry.hasExtensionDispatcher?.() ||
                deps.extensionHost?.hasTaskPort(),
            );
            return {
              protocolVersion: negotiatedProtocol ?? DUAL_MCP_2026,
              resources: {},
              tools: { listChanged: false },
              ...(hasTaskDispatch ? { tasks: { list: {}, cancel: {} } } : {}),
              extensions: {},
            };
          }
          if (deps.extensionHost) {
            const hostDispatched = await deps.extensionHost.dispatchPortMethod(
              extMethod,
              params,
              caller,
            );
            if (hostDispatched !== undefined) {
              return hostDispatched;
            }
          }
          throw new McpError(ErrorCode.MethodNotFound, "capability_unavailable");
        } catch (error) {
          if (error instanceof McpError) {
            throw error;
          }
          if (
            error &&
            typeof error === "object" &&
            (error as { code?: unknown }).code === "forbidden"
          ) {
            throw new McpError(-32003, "forbidden");
          }
          if (isMcpRedactionDisabledForTest()) {
            const msg = error instanceof Error ? error.message : String(error);
            deps.log?.(`mcp: ${msg}`);
            throw error;
          }
          const redacted = redactMcpError(error, {
            event: "mcp_extension_method_error",
            capability: extMethod,
            status: 500,
            fallbackCode: "internal_error",
          });
          deps.log?.(`mcp: ${JSON.stringify(redacted)}`);
          throw new McpError(ErrorCode.InternalError, redacted.code ?? "internal_error");
        }
      });
    }

    const transport = new WebStandardStreamableHTTPServerTransport({
      sessionIdGenerator: undefined,
    });
    await server.connect(transport);
    request.signal.addEventListener("abort", () => void server.close(), { once: true });
    try {
      const response = await transport.handleRequest(adaptedRequest);
      const responseHeaders = new Headers(response.headers);
      if (negotiatedProtocol === DUAL_MCP_2026 || negotiatedProtocol === SDK_LATEST_MCP) {
        responseHeaders.set("mcp-protocol-version", negotiatedProtocol);
      }
      if (mcpSessionId && !responseHeaders.has("mcp-session-id")) {
        responseHeaders.set("mcp-session-id", mcpSessionId);
      }
      if (initProtocol === DUAL_MCP_2026 && response.body) {
        const contentType = response.headers.get("content-type") ?? "";
        if (contentType.includes("application/json")) {
          const rewritten = rewriteInitializeProtocolJson(await response.text(), DUAL_MCP_2026);
          return new Response(rewritten, {
            status: response.status,
            statusText: response.statusText,
            headers: responseHeaders,
          });
        }
        if (contentType.includes("text/event-stream")) {
          return new Response(adaptSseProtocolVersion(response.body, DUAL_MCP_2026), {
            status: response.status,
            statusText: response.statusText,
            headers: responseHeaders,
          });
        }
      }
      return new Response(response.body, {
        status: response.status,
        statusText: response.statusText,
        headers: responseHeaders,
      });
    } catch (error) {
      if (isMcpRedactionDisabledForTest()) {
        const msg = error instanceof Error ? error.message : String(error);
        deps.log?.(`mcp: ${msg}`);
        return jsonRpcError(500, msg);
      }
      const redacted = redactMcpError(error, {
        event: "mcp_endpoint_error",
        status: 500,
        fallbackCode: "internal_error",
      });
      deps.log?.(`mcp: ${JSON.stringify(redacted)}`);
      return jsonRpcError(500, "Internal error");
    }
  };
}
