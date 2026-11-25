import { type McpProtocolVersion, McpProtocolVersionSchema } from "@codeden/contracts";
import { isMcpRedactionDisabledForTest } from "../../extensions/redact";
import {
  type McpServerDiscoverCapabilities,
  type NormalizedMcpResourceReadResult,
  type NormalizedMcpSkillGetResult,
  type NormalizedMcpSkillSummary,
  type NormalizedMcpTask,
  type NormalizedMcpToolResult,
  normalizeMcpResourcesReadWire,
  normalizeMcpSkillGetWire,
  normalizeMcpSkillsListWire,
  normalizeMcpTaskResult2025,
  normalizeMcpTaskWire,
  normalizeMcpToolCallResponse,
  supportsSkillsDirectoryRead,
} from "./wire-normalize";

export class McpClientError extends Error {
  readonly code: string;

  constructor(code: string, message?: string) {
    super(isMcpRedactionDisabledForTest() && message ? message : code);
    this.name = "McpClientError";
    this.code = code;
  }
}

export interface McpTransportRequest {
  readonly serverId: string;
  readonly protocolVersion: McpProtocolVersion;
  readonly sessionId?: string;
  readonly method: string;
  readonly mcpName?: string;
  readonly params: Readonly<Record<string, unknown>>;
  readonly signal?: AbortSignal;
}

export interface McpTransport {
  send(req: McpTransportRequest): Promise<unknown>;
  registerEndpoint?(
    serverId: string,
    endpoint: {
      readonly url: string;
      readonly headers?: Readonly<Record<string, string>>;
    },
  ): void;
}

export interface McpServerConfig {
  readonly serverId: string;
  readonly protocolVersion: McpProtocolVersion;
  readonly sessionId?: string;
  readonly capabilities?: McpServerDiscoverCapabilities;
  readonly url?: string;
  readonly headers?: Readonly<Record<string, string>>;
}

export interface HttpMcpTransportOptions {
  readonly resolveEndpoint?: (serverId: string) => {
    readonly url: string;
    readonly headers?: Readonly<Record<string, string>>;
  };
  readonly fetchFn?: typeof fetch;
}

interface JsonRpcPayload {
  id?: number | string | null;
  result?: unknown;
  error?: { code?: number; message?: string };
}

function parseSseJsonRpcResponse(rawText: string, expectedId: number): JsonRpcPayload | null {
  const normalized = rawText.replace(/\r\n/g, "\n");
  const blocks = normalized.split("\n\n");
  let fallback: JsonRpcPayload | null = null;

  for (const block of blocks) {
    if (!block.trim()) continue;
    const dataLines: string[] = [];
    for (const line of block.split("\n")) {
      if (line.startsWith("data:")) {
        dataLines.push(line.slice(5).trimStart());
      }
    }
    if (dataLines.length === 0) continue;
    const jsonText = dataLines.join("\n").trim();
    if (!jsonText || jsonText === "[DONE]") continue;
    let parsed: JsonRpcPayload;
    try {
      parsed = JSON.parse(jsonText) as JsonRpcPayload;
    } catch {
      continue;
    }
    if (parsed.id === expectedId) {
      return parsed;
    }
    if (!fallback && ("result" in parsed || "error" in parsed)) {
      fallback = parsed;
    }
  }

  for (const line of normalized.split("\n")) {
    if (!line.startsWith("data:")) continue;
    const jsonText = line.slice(5).trim();
    if (!jsonText || jsonText === "[DONE]") continue;
    let parsed: JsonRpcPayload | null = null;
    try {
      parsed = JSON.parse(jsonText) as JsonRpcPayload;
    } catch {
      parsed = null;
    }
    if (!parsed || typeof parsed !== "object") continue;
    if (parsed.id === expectedId) return parsed;
    if (!fallback && ("result" in parsed || "error" in parsed)) fallback = parsed;
  }

  return fallback;
}

export class HttpMcpTransport implements McpTransport {
  private readonly resolveEndpoint?: HttpMcpTransportOptions["resolveEndpoint"];
  private readonly endpoints = new Map<
    string,
    { readonly url: string; readonly headers?: Readonly<Record<string, string>> }
  >();
  private readonly fetchFn: typeof fetch;
  private nextId = 1;

  constructor(opts: HttpMcpTransportOptions = {}) {
    this.resolveEndpoint = opts.resolveEndpoint;
    this.fetchFn = opts.fetchFn ?? fetch;
  }

  registerEndpoint(
    serverId: string,
    endpoint: {
      readonly url: string;
      readonly headers?: Readonly<Record<string, string>>;
    },
  ): void {
    this.endpoints.set(serverId, endpoint);
  }

  private getEndpoint(serverId: string): {
    readonly url: string;
    readonly headers?: Readonly<Record<string, string>>;
  } {
    const registered = this.endpoints.get(serverId);
    if (registered) return registered;
    if (this.resolveEndpoint) {
      try {
        return this.resolveEndpoint(serverId);
      } catch (err) {
        throw new McpClientError(
          "mcp_server_not_found",
          err instanceof Error ? err.message : "mcp_server_not_found",
        );
      }
    }
    throw new McpClientError("mcp_server_not_found", "mcp_server_not_found");
  }

  async send(req: McpTransportRequest): Promise<unknown> {
    const target = this.getEndpoint(req.serverId);
    const id = this.nextId;
    this.nextId += 1;
    const headers: Record<string, string> = {
      ...(target.headers ?? {}),
      accept: "application/json, text/event-stream",
      "content-type": "application/json",
      "mcp-protocol-version": req.protocolVersion,
      "mcp-method": req.method,
    };
    if (req.sessionId) {
      headers["mcp-session-id"] = req.sessionId;
    }
    if (req.mcpName) {
      headers["mcp-name"] = req.mcpName;
    }

    let response: Response;
    try {
      response = await this.fetchFn(target.url, {
        method: "POST",
        headers,
        body: JSON.stringify({
          jsonrpc: "2.0",
          id,
          method: req.method,
          params: req.params,
        }),
        redirect: "manual",
        signal: req.signal,
      });
    } catch (err) {
      if (err instanceof McpClientError) throw err;
      throw new McpClientError(
        "upstream_unreachable",
        err instanceof Error ? err.message : "upstream_unreachable",
      );
    }

    if (response.status >= 300 && response.status < 400) {
      throw new McpClientError("redirect_blocked", "redirect_blocked");
    }
    if (!response.ok) {
      const statusCode =
        response.status === 401 || response.status === 403
          ? "unauthorized"
          : response.status >= 500
            ? "upstream_error"
            : "mcp_http_error";
      throw new McpClientError(statusCode, `${statusCode}:${response.status}`);
    }

    const contentType = (response.headers.get("content-type") ?? "").toLowerCase();
    let payload: JsonRpcPayload;
    try {
      if (contentType.includes("text/event-stream")) {
        const sseText = await response.text();
        const parsed = parseSseJsonRpcResponse(sseText, id);
        if (!parsed) {
          throw new McpClientError("upstream_error", "empty_sse_response");
        }
        payload = parsed;
      } else {
        payload = (await response.json()) as JsonRpcPayload;
      }
    } catch (err) {
      if (err instanceof McpClientError) throw err;
      throw new McpClientError(
        "upstream_error",
        err instanceof Error ? err.message : "invalid_response_payload",
      );
    }

    if (payload.error) {
      throw new McpClientError(
        "mcp_rpc_error",
        typeof payload.error.message === "string" ? payload.error.message : "mcp_rpc_error",
      );
    }
    return payload.result;
  }
}

export class OutboundMcpClient {
  private readonly transport: McpTransport;
  private readonly servers = new Map<string, McpServerConfig>();

  constructor(transport: McpTransport, servers: readonly McpServerConfig[] = []) {
    this.transport = transport;
    for (const srv of servers) {
      this.registerServer(srv);
    }
  }

  registerServer(config: McpServerConfig): void {
    const protocolVersion = McpProtocolVersionSchema.parse(config.protocolVersion);
    if (config.url && this.transport.registerEndpoint) {
      this.transport.registerEndpoint(config.serverId, {
        url: config.url,
        headers: config.headers,
      });
    }
    this.servers.set(config.serverId, {
      ...config,
      protocolVersion,
    });
  }

  getServerConfig(serverId: string): McpServerConfig {
    const cfg = this.servers.get(serverId);
    if (!cfg) {
      throw new McpClientError("mcp_server_not_found", "mcp_server_not_found");
    }
    return cfg;
  }

  getServerCapabilities(serverId: string): McpServerDiscoverCapabilities | undefined {
    return this.servers.get(serverId)?.capabilities;
  }

  async discover(
    serverId: string,
    opts: { readonly signal?: AbortSignal } = {},
  ): Promise<McpServerDiscoverCapabilities> {
    const cfg = this.getServerConfig(serverId);
    const raw = (await this.transport.send({
      serverId,
      protocolVersion: cfg.protocolVersion,
      sessionId: cfg.sessionId,
      method: "server/discover",
      params: {},
      signal: opts.signal,
    })) as McpServerDiscoverCapabilities & { readonly sessionId?: string };
    const merged: McpServerDiscoverCapabilities = {
      protocolVersion: raw?.protocolVersion ?? cfg.protocolVersion,
      resources: raw?.resources,
      tools: raw?.tools,
      tasks: raw?.tasks,
      skills: raw?.skills,
      files: raw?.files,
      extensions: raw?.extensions,
    };
    this.servers.set(serverId, {
      ...cfg,
      protocolVersion: merged.protocolVersion ?? cfg.protocolVersion,
      sessionId: typeof raw?.sessionId === "string" ? raw.sessionId : cfg.sessionId,
      capabilities: merged,
    });
    return merged;
  }

  async callTool(input: {
    readonly serverId: string;
    readonly toolName: string;
    readonly arguments: Readonly<Record<string, unknown>>;
    readonly requestState?: string;
    readonly taskMeta?: Readonly<Record<string, unknown>>;
    readonly signal?: AbortSignal;
  }): Promise<NormalizedMcpToolResult> {
    const cfg = this.getServerConfig(input.serverId);
    const params: Record<string, unknown> = {
      name: input.toolName,
      arguments: input.arguments,
    };
    if (input.requestState !== undefined) {
      params.requestState = input.requestState;
    }
    if (input.taskMeta !== undefined) {
      params._meta = input.taskMeta;
    }
    const raw = await this.transport.send({
      serverId: input.serverId,
      protocolVersion: cfg.protocolVersion,
      sessionId: cfg.sessionId,
      method: "tools/call",
      mcpName: input.toolName,
      params,
      signal: input.signal,
    });
    return normalizeMcpToolCallResponse(cfg.protocolVersion, raw);
  }

  async tasksGet(input: {
    readonly serverId: string;
    readonly taskId: string;
    readonly mcpName?: string;
    readonly signal?: AbortSignal;
  }): Promise<NormalizedMcpTask> {
    const cfg = this.getServerConfig(input.serverId);
    const raw = await this.transport.send({
      serverId: input.serverId,
      protocolVersion: cfg.protocolVersion,
      sessionId: cfg.sessionId,
      method: "tasks/get",
      mcpName: input.taskId,
      params: { taskId: input.taskId },
      signal: input.signal,
    });
    return normalizeMcpTaskWire(cfg.protocolVersion, raw, "get");
  }

  async tasksResult(input: {
    readonly serverId: string;
    readonly taskId: string;
    readonly mcpName?: string;
    readonly signal?: AbortSignal;
  }): Promise<NormalizedMcpTask> {
    const cfg = this.getServerConfig(input.serverId);
    const method = cfg.protocolVersion === "2025-11-25" ? "tasks/result" : "tasks/get";
    const raw = await this.transport.send({
      serverId: input.serverId,
      protocolVersion: cfg.protocolVersion,
      sessionId: cfg.sessionId,
      method,
      mcpName: input.taskId,
      params: { taskId: input.taskId },
      signal: input.signal,
    });
    if (cfg.protocolVersion === "2025-11-25") {
      return normalizeMcpTaskResult2025(input.taskId, raw);
    }
    return normalizeMcpTaskWire(cfg.protocolVersion, raw, "get");
  }

  async tasksUpdate(input: {
    readonly serverId: string;
    readonly taskId: string;
    readonly inputResponses: Readonly<Record<string, unknown>>;
    readonly mcpName?: string;
    readonly signal?: AbortSignal;
  }): Promise<NormalizedMcpTask> {
    const cfg = this.getServerConfig(input.serverId);
    const raw = await this.transport.send({
      serverId: input.serverId,
      protocolVersion: cfg.protocolVersion,
      sessionId: cfg.sessionId,
      method: "tasks/update",
      mcpName: input.taskId,
      params: {
        taskId: input.taskId,
        inputResponses: input.inputResponses,
      },
      signal: input.signal,
    });
    return normalizeMcpTaskWire(cfg.protocolVersion, raw, "update");
  }

  async tasksCancel(input: {
    readonly serverId: string;
    readonly taskId: string;
    readonly mcpName?: string;
    readonly signal?: AbortSignal;
  }): Promise<NormalizedMcpTask> {
    const cfg = this.getServerConfig(input.serverId);
    const raw = await this.transport.send({
      serverId: input.serverId,
      protocolVersion: cfg.protocolVersion,
      sessionId: cfg.sessionId,
      method: "tasks/cancel",
      mcpName: input.taskId,
      params: { taskId: input.taskId },
      signal: input.signal,
    });
    return normalizeMcpTaskWire(cfg.protocolVersion, raw, "cancel");
  }

  async skillsList(
    serverId: string,
    opts: { readonly signal?: AbortSignal } = {},
  ): Promise<readonly NormalizedMcpSkillSummary[]> {
    const cfg = this.getServerConfig(serverId);
    const raw = await this.transport.send({
      serverId,
      protocolVersion: cfg.protocolVersion,
      sessionId: cfg.sessionId,
      method: "skills/list",
      params: {},
      signal: opts.signal,
    });
    return normalizeMcpSkillsListWire(raw);
  }

  async skillsGet(input: {
    readonly serverId: string;
    readonly uri?: string;
    readonly name?: string;
    readonly signal?: AbortSignal;
  }): Promise<NormalizedMcpSkillGetResult> {
    const cfg = this.getServerConfig(input.serverId);
    const params: Record<string, unknown> = {};
    if (input.uri !== undefined) params.uri = input.uri;
    if (input.name !== undefined) params.name = input.name;
    const raw = await this.transport.send({
      serverId: input.serverId,
      protocolVersion: cfg.protocolVersion,
      sessionId: cfg.sessionId,
      method: "skills/get",
      params,
      signal: input.signal,
    });
    return normalizeMcpSkillGetWire(raw);
  }

  async resourcesRead(input: {
    readonly serverId: string;
    readonly uri: string;
    readonly meta?: Readonly<Record<string, unknown>>;
    readonly signal?: AbortSignal;
  }): Promise<NormalizedMcpResourceReadResult> {
    const cfg = this.getServerConfig(input.serverId);
    const params: Record<string, unknown> =
      cfg.protocolVersion === "2026-07-28"
        ? { _meta: input.meta ?? {}, uri: input.uri }
        : { uri: input.uri };
    const raw = await this.transport.send({
      serverId: input.serverId,
      protocolVersion: cfg.protocolVersion,
      sessionId: cfg.sessionId,
      method: "resources/read",
      params,
      signal: input.signal,
    });
    return normalizeMcpResourcesReadWire(raw);
  }

  async resourcesDirectoryRead(input: {
    readonly serverId: string;
    readonly uri: string;
    readonly signal?: AbortSignal;
  }): Promise<NormalizedMcpResourceReadResult> {
    const cfg = this.getServerConfig(input.serverId);
    if (!supportsSkillsDirectoryRead(cfg.capabilities)) {
      throw new McpClientError("directory_read_not_supported", "directory_read_not_supported");
    }
    const raw = await this.transport.send({
      serverId: input.serverId,
      protocolVersion: cfg.protocolVersion,
      sessionId: cfg.sessionId,
      method: "resources/directory/read",
      params: { uri: input.uri },
      signal: input.signal,
    });
    return normalizeMcpResourcesReadWire(raw);
  }
}
