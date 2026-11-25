import { type McpProtocolVersion, McpProtocolVersionSchema } from "@codeden/contracts";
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

  constructor(code: string, message: string) {
    super(message);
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
}

export interface McpServerConfig {
  readonly serverId: string;
  readonly protocolVersion: McpProtocolVersion;
  readonly sessionId?: string;
  readonly capabilities?: McpServerDiscoverCapabilities;
}

export interface HttpMcpTransportOptions {
  readonly resolveEndpoint: (serverId: string) => {
    readonly url: string;
    readonly headers?: Readonly<Record<string, string>>;
  };
  readonly fetchFn?: typeof fetch;
}

export class HttpMcpTransport implements McpTransport {
  private readonly resolveEndpoint: HttpMcpTransportOptions["resolveEndpoint"];
  private readonly fetchFn: typeof fetch;
  private nextId = 1;

  constructor(opts: HttpMcpTransportOptions) {
    this.resolveEndpoint = opts.resolveEndpoint;
    this.fetchFn = opts.fetchFn ?? fetch;
  }

  async send(req: McpTransportRequest): Promise<unknown> {
    const target = this.resolveEndpoint(req.serverId);
    const id = this.nextId;
    this.nextId += 1;
    const headers: Record<string, string> = {
      ...(target.headers ?? {}),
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
    const response = await this.fetchFn(target.url, {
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
    if (response.status >= 300 && response.status < 400) {
      throw new McpClientError("redirect_blocked", "MCP server redirect blocked");
    }
    if (!response.ok) {
      throw new McpClientError(
        "mcp_http_error",
        `MCP transport returned status ${response.status}`,
      );
    }
    const payload = (await response.json()) as {
      result?: unknown;
      error?: { code?: number; message?: string };
    };
    if (payload.error) {
      throw new McpClientError(
        "mcp_rpc_error",
        typeof payload.error.message === "string" ? payload.error.message : "MCP RPC error",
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
    this.servers.set(config.serverId, {
      ...config,
      protocolVersion,
    });
  }

  getServerConfig(serverId: string): McpServerConfig {
    const cfg = this.servers.get(serverId);
    if (!cfg) {
      throw new McpClientError(
        "mcp_server_not_found",
        `MCP server '${serverId}' is not registered`,
      );
    }
    return cfg;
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
    })) as McpServerDiscoverCapabilities;
    const merged: McpServerDiscoverCapabilities = {
      protocolVersion: raw?.protocolVersion ?? cfg.protocolVersion,
      resources: raw?.resources,
      tools: raw?.tools,
      extensions: raw?.extensions,
    };
    this.servers.set(serverId, {
      ...cfg,
      protocolVersion: merged.protocolVersion ?? cfg.protocolVersion,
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
      mcpName: input.mcpName ?? input.taskId,
      params: { taskId: input.taskId },
      signal: input.signal,
    });
    return normalizeMcpTaskWire(cfg.protocolVersion, raw);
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
      mcpName: input.mcpName ?? input.taskId,
      params: { taskId: input.taskId },
      signal: input.signal,
    });
    if (cfg.protocolVersion === "2025-11-25") {
      return normalizeMcpTaskResult2025(input.taskId, raw);
    }
    return normalizeMcpTaskWire(cfg.protocolVersion, raw);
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
      mcpName: input.mcpName ?? input.taskId,
      params: {
        taskId: input.taskId,
        inputResponses: input.inputResponses,
      },
      signal: input.signal,
    });
    return normalizeMcpTaskWire(cfg.protocolVersion, raw);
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
      mcpName: input.mcpName ?? input.taskId,
      params: { taskId: input.taskId },
      signal: input.signal,
    });
    return normalizeMcpTaskWire(cfg.protocolVersion, raw);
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
      throw new McpClientError(
        "directory_read_not_supported",
        `Server '${input.serverId}' does not advertise io.modelcontextprotocol/skills directoryRead: true`,
      );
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
