import type { Readable, Writable } from "node:stream";
import {
  type JSONRPCErrorResponse,
  type JSONRPCMessage,
  type JSONRPCRequest,
  type JSONRPCResultResponse,
  ProtocolError,
  ProtocolErrorCode,
} from "@modelcontextprotocol/server";
import { SKILLS_GET_METHOD, SKILLS_LIST_METHOD } from "@modelcontextprotocol/server/ext/skills";
import { StdioServerTransport } from "@modelcontextprotocol/server/stdio";
import type { SkillsWireHandlers } from "../wire/skills-wire";

export const MODERN_PROTOCOL_VERSION = "2026-07-28";
export const LEGACY_PROTOCOL_VERSIONS = [
  "2025-11-25",
  "2025-06-18",
  "2025-03-26",
  "2024-11-05",
] as const;

const SERVER_INFO = {
  name: "desk-skills",
  version: "0.1.0",
} as const;

const PROTOCOL_VERSION_META_KEY = "io.modelcontextprotocol/protocolVersion";
const CLIENT_CAPABILITIES_META_KEY = "io.modelcontextprotocol/clientCapabilities";
const CLIENT_INFO_META_KEY = "io.modelcontextprotocol/clientInfo";
const SERVER_INFO_META_KEY = "io.modelcontextprotocol/serverInfo";

export interface SkillsMcpServerOptions {
  readonly wire: SkillsWireHandlers;
  readonly stdin?: Readable;
  readonly stdout?: Writable;
  readonly onError?: (error: Error) => void;
}

export interface SkillsMcpServerHandle {
  close(): Promise<void>;
  readonly closed: Promise<void>;
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function isRequestMessage(message: JSONRPCMessage): message is JSONRPCRequest {
  return (
    isPlainObject(message) &&
    "id" in message &&
    message.id !== undefined &&
    message.id !== null &&
    "method" in message &&
    typeof message.method === "string"
  );
}

function validateAndStripEnvelopeParams(rawParams: unknown): {
  readonly cleanParams: Record<string, unknown>;
  readonly modernClaimed: boolean;
} {
  if (rawParams === undefined) {
    return { cleanParams: {}, modernClaimed: false };
  }
  if (!isPlainObject(rawParams)) {
    throw new ProtocolError(ProtocolErrorCode.InvalidParams, "Request params must be an object");
  }

  let modernClaimed = false;
  const cleanParams: Record<string, unknown> = { ...rawParams };

  if ("_meta" in rawParams) {
    const meta = rawParams._meta;
    if (meta !== undefined) {
      if (!isPlainObject(meta)) {
        throw new ProtocolError(ProtocolErrorCode.InvalidParams, "_meta must be an object");
      }
      if (PROTOCOL_VERSION_META_KEY in meta) {
        const claimedVersion = meta[PROTOCOL_VERSION_META_KEY];
        if (typeof claimedVersion !== "string") {
          throw new ProtocolError(
            ProtocolErrorCode.InvalidParams,
            `Invalid _meta['${PROTOCOL_VERSION_META_KEY}']: expected string`,
          );
        }
        if (claimedVersion !== MODERN_PROTOCOL_VERSION) {
          throw new ProtocolError(
            ProtocolErrorCode.UnsupportedProtocolVersion,
            `Unsupported protocol version: ${claimedVersion}`,
            {
              supported: [MODERN_PROTOCOL_VERSION],
              requested: claimedVersion,
            },
          );
        }
        modernClaimed = true;
      }
      if (
        CLIENT_CAPABILITIES_META_KEY in meta &&
        !isPlainObject(meta[CLIENT_CAPABILITIES_META_KEY])
      ) {
        throw new ProtocolError(
          ProtocolErrorCode.InvalidParams,
          `Invalid _meta['${CLIENT_CAPABILITIES_META_KEY}']: expected object`,
        );
      }
      if (CLIENT_INFO_META_KEY in meta && !isPlainObject(meta[CLIENT_INFO_META_KEY])) {
        throw new ProtocolError(
          ProtocolErrorCode.InvalidParams,
          `Invalid _meta['${CLIENT_INFO_META_KEY}']: expected object`,
        );
      }
    }
    delete cleanParams._meta;
  }

  return { cleanParams, modernClaimed };
}

function negotiateLegacyVersion(requested: unknown): string {
  if (
    typeof requested === "string" &&
    (LEGACY_PROTOCOL_VERSIONS as readonly string[]).includes(requested)
  ) {
    return requested;
  }
  return LEGACY_PROTOCOL_VERSIONS[0];
}

export async function startSkillsMcpStdioServer(
  options: SkillsMcpServerOptions,
): Promise<SkillsMcpServerHandle> {
  const transport = new StdioServerTransport(options.stdin, options.stdout);
  let activeEra: "modern" | "legacy" = "modern";

  let resolveClosed!: () => void;
  const closed = new Promise<void>((resolve) => {
    resolveClosed = resolve;
  });

  const reportError = (err: unknown) => {
    const normalized = err instanceof Error ? err : new Error(String(err));
    options.onError?.(normalized);
  };

  const sendError = async (
    id: JSONRPCRequest["id"],
    code: number,
    message: string,
    data?: unknown,
  ): Promise<void> => {
    const payload: JSONRPCErrorResponse = {
      jsonrpc: "2.0",
      id,
      error: {
        code,
        message,
        ...(data !== undefined ? { data } : {}),
      },
    };
    await transport.send(payload);
  };

  const sendResult = async (
    id: JSONRPCRequest["id"],
    result: Record<string, unknown>,
  ): Promise<void> => {
    const payload: JSONRPCResultResponse = {
      jsonrpc: "2.0",
      id,
      result,
    };
    await transport.send(payload);
  };

  const dispatchRequest = (request: JSONRPCRequest): Record<string, unknown> => {
    const { cleanParams, modernClaimed } = validateAndStripEnvelopeParams(request.params);
    if (modernClaimed) {
      activeEra = "modern";
    }

    switch (request.method) {
      case "server/discover": {
        if (Object.keys(cleanParams).length > 0) {
          throw new ProtocolError(
            ProtocolErrorCode.InvalidParams,
            "Unexpected parameters for server/discover",
          );
        }
        activeEra = "modern";
        return {
          resultType: "complete",
          ttlMs: 0,
          cacheScope: "private",
          supportedVersions: [MODERN_PROTOCOL_VERSION],
          capabilities: options.wire.getCapabilities(),
          _meta: {
            [SERVER_INFO_META_KEY]: SERVER_INFO,
          },
        };
      }

      case "initialize": {
        activeEra = "legacy";
        const negotiated = negotiateLegacyVersion(cleanParams.protocolVersion);
        return {
          protocolVersion: negotiated,
          capabilities: options.wire.getCapabilities(),
          serverInfo: SERVER_INFO,
        };
      }

      case "ping": {
        return activeEra === "modern"
          ? {
              resultType: "complete",
              _meta: { [SERVER_INFO_META_KEY]: SERVER_INFO },
            }
          : {};
      }

      case SKILLS_LIST_METHOD: {
        const result = options.wire.skillsList(cleanParams);
        return activeEra === "modern"
          ? {
              ...result,
              _meta: { [SERVER_INFO_META_KEY]: SERVER_INFO },
            }
          : result;
      }

      case SKILLS_GET_METHOD: {
        const result = options.wire.skillsGet(cleanParams);
        return activeEra === "modern"
          ? {
              ...result,
              _meta: { [SERVER_INFO_META_KEY]: SERVER_INFO },
            }
          : result;
      }

      case "resources/list": {
        const result = options.wire.resourcesList(cleanParams);
        return activeEra === "modern"
          ? {
              resultType: "complete",
              ttlMs: 0,
              cacheScope: "private",
              ...result,
              _meta: { [SERVER_INFO_META_KEY]: SERVER_INFO },
            }
          : result;
      }

      case "resources/templates/list": {
        const result = options.wire.resourcesTemplatesList(cleanParams);
        return activeEra === "modern"
          ? {
              resultType: "complete",
              ttlMs: 0,
              cacheScope: "private",
              ...result,
              _meta: { [SERVER_INFO_META_KEY]: SERVER_INFO },
            }
          : result;
      }

      case "resources/read": {
        const result = options.wire.resourcesRead(cleanParams);
        return activeEra === "modern"
          ? {
              resultType: "complete",
              ttlMs: 0,
              cacheScope: "private",
              ...result,
              _meta: { [SERVER_INFO_META_KEY]: SERVER_INFO },
            }
          : result;
      }

      default:
        throw new ProtocolError(ProtocolErrorCode.MethodNotFound, "Method not found");
    }
  };

  let queue: Promise<void> = Promise.resolve();

  const handleInbound = (message: JSONRPCMessage): void => {
    if (!isRequestMessage(message)) {
      return;
    }
    queue = queue.then(async () => {
      try {
        const result = dispatchRequest(message);
        await sendResult(message.id, result);
      } catch (err) {
        if (err instanceof ProtocolError) {
          const code =
            err.code === ProtocolErrorCode.ResourceNotFound
              ? ProtocolErrorCode.InvalidParams
              : err.code;
          await sendError(message.id, code, err.message, err.data).catch(reportError);
          return;
        }
        reportError(err);
        await sendError(message.id, ProtocolErrorCode.InternalError, "Internal server error").catch(
          reportError,
        );
      }
    });
  };

  transport.onmessage = handleInbound;
  transport.onerror = reportError;
  transport.onclose = () => {
    resolveClosed();
  };

  await transport.start();

  return {
    closed,
    async close() {
      await transport.close();
    },
  };
}
