import { CODEDEN_VERSION, type McpTokenClaims } from "@codeden/contracts";
import { Server } from "@modelcontextprotocol/sdk/server/index.js";
import { WebStandardStreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/webStandardStreamableHttp.js";
import { CallToolRequestSchema, ListToolsRequestSchema } from "@modelcontextprotocol/sdk/types.js";
import type { ExtensionHost } from "../extensions/host";
import { redactMcpError } from "../extensions/redact";
import type { ToolCaller, ToolCallResult, ToolRegistry } from "./registry";
import type { McpTokenStore } from "./tokens";

export interface McpEndpointDeps {
  tokens: McpTokenStore;
  registry: ToolRegistry;
  extensionHost?: ExtensionHost;
  log?: (message: string) => void;
}

const DUAL_MCP_2026 = "2026-07-28";
const SDK_LATEST_MCP = "2025-11-25";

type ExtendedToolCallResult = ToolCallResult & {
  _meta?: Record<string, unknown>;
  structuredContent?: Record<string, unknown>;
  content?: Array<Record<string, unknown>>;
};

type ExtendedToolCaller = ToolCaller & {
  mcpMethod?: string;
  mcpName?: string;
  mcpSessionId?: string;
  mcpProtocolVersion?: string;
  requestMeta?: Record<string, unknown>;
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

function detectInitProtocolVersion(rawBody: string | undefined): string | undefined {
  if (!rawBody) return undefined;
  try {
    const parsed = JSON.parse(rawBody) as unknown;
    const messages = Array.isArray(parsed) ? parsed : [parsed];
    for (const msg of messages) {
      if (
        msg &&
        typeof msg === "object" &&
        (msg as { method?: unknown }).method === "initialize" &&
        typeof (msg as { params?: { protocolVersion?: unknown } }).params?.protocolVersion ===
          "string"
      ) {
        return (msg as { params: { protocolVersion: string } }).params.protocolVersion;
      }
    }
  } catch {
    return undefined;
  }
  return undefined;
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
  /**
   * Whether this caller may use a live token's claims. A refused token is answered exactly as
   * an invalid one, so the caller learns nothing about it (a runner using a token of a session
   * that isn't routed to it, `docs/remote-runners.md` §11).
   */
  accept?: (claims: McpTokenClaims) => boolean;
}

/** Answers one MCP HTTP request: `/mcp`, or one that came over a runner link. */
export type McpHandler = (request: Request, opts?: McpRequestOptions) => Promise<Response>;

/**
 * The internal MCP endpoint (`/mcp`, §4.4, §8.3): Streamable HTTP in stateless mode, one MCP
 * server and transport per request. Every request needs a live per-session bearer token,
 * whose role decides which tools are listed and callable. Responses stream as SSE, so a
 * long-running tool (`ask_user`) keeps the connection alive while it waits. Requests from a
 * remote runner's proxy arrive over its link and are answered here too (`runner/mcp-link.ts`).
 */
export function createMcpHandler(deps: McpEndpointDeps): McpHandler {
  return async (request, opts = {}) => {
    const verified = deps.tokens.verify(bearerOf(request));
    const claims = verified && (opts.accept?.(verified) ?? true) ? verified : undefined;
    if (!claims) {
      return jsonRpcError(401, "Missing or invalid CodeDen session token", {
        "www-authenticate": 'Bearer realm="codeden"',
      });
    }
    if (request.method !== "POST") {
      return jsonRpcError(405, "Method not allowed (stateless endpoint)", { allow: "POST" });
    }

    const rawBody = await request.text();
    const headerProtocol = request.headers.get("mcp-protocol-version") ?? undefined;
    const initProtocol = detectInitProtocolVersion(rawBody);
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
      { name: "codeden", version: CODEDEN_VERSION },
      {
        capabilities: { tools: { listChanged: false } },
        instructions:
          "CodeDen tools: report progress, ask the user, share images, drive the session browser, generate images, suggest follow-ups and finish.",
      },
    );
    server.setRequestHandler(ListToolsRequestSchema, async () => ({
      tools: await deps.registry.listNow(claims.role, {
        projectId: claims.projectId,
        sessionId: claims.sessionId,
      }),
    }));
    server.setRequestHandler(CallToolRequestSchema, async (req, extra) => {
      const caller: ExtendedToolCaller = {
        role: claims.role,
        sessionId: claims.sessionId,
        projectId: claims.projectId,
        caller: "mcp",
        signal: extra.signal,
        ...(mcpMethod ? { mcpMethod } : {}),
        ...(mcpName ? { mcpName } : {}),
        ...(mcpSessionId ? { mcpSessionId } : {}),
        ...(negotiatedProtocol ? { mcpProtocolVersion: negotiatedProtocol } : {}),
        ...(req.params._meta ? { requestMeta: req.params._meta as Record<string, unknown> } : {}),
        ...(deps.extensionHost ? { extensionHost: deps.extensionHost } : {}),
      };
      let result: ExtendedToolCallResult;
      try {
        result = (await deps.registry.call(
          req.params.name,
          req.params.arguments,
          caller,
        )) as ExtendedToolCallResult;
      } catch (error) {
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
