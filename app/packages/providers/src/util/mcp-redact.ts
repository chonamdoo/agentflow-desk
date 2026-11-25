import { createHash } from "node:crypto";

export const MAX_MCP_REDACT_INPUT_BYTES = 1024 * 1024;

export type McpRedactErrorCode = "invalid_utf8" | "input_too_large" | "invalid_json";

export class McpRedactError extends Error {
  readonly code: McpRedactErrorCode;

  constructor(code: McpRedactErrorCode, message: string) {
    super(message);
    this.name = "McpRedactError";
    this.code = code;
  }
}

export interface RedactedMcpTarget {
  capability?: string;
  event?: string;
  bytes?: number;
  status_class?: string;
  code?: string;
  target_ref?: string;
}

const HEX_16_RE = /^[0-9a-f]{16}$/;

function decodeInput(input: string | Buffer | Record<string, unknown>): Record<string, unknown> {
  let parsed: unknown;
  if (Buffer.isBuffer(input)) {
    if (input.byteLength > MAX_MCP_REDACT_INPUT_BYTES) {
      throw new McpRedactError(
        "input_too_large",
        `redact record exceeds ${MAX_MCP_REDACT_INPUT_BYTES} bytes`,
      );
    }
    let decoded: string;
    try {
      decoded = new TextDecoder("utf-8", { fatal: true }).decode(input);
    } catch (err) {
      throw new McpRedactError(
        "invalid_utf8",
        `stdin is not valid utf-8: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
    try {
      parsed = JSON.parse(decoded);
    } catch (err) {
      throw new McpRedactError(
        "invalid_json",
        `invalid json: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
  } else if (typeof input === "string") {
    if (Buffer.byteLength(input, "utf8") > MAX_MCP_REDACT_INPUT_BYTES) {
      throw new McpRedactError(
        "input_too_large",
        `redact record exceeds ${MAX_MCP_REDACT_INPUT_BYTES} bytes`,
      );
    }
    try {
      parsed = JSON.parse(input);
    } catch (err) {
      throw new McpRedactError(
        "invalid_json",
        `invalid json: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
  } else {
    parsed = input;
  }

  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new McpRedactError("invalid_json", "redact-mcp-target input must be a json object");
  }
  return parsed as Record<string, unknown>;
}

export function redactMcpTarget(
  input: string | Buffer | Record<string, unknown>,
): RedactedMcpTarget {
  const obj = decodeInput(input);
  const out: RedactedMcpTarget = {};

  if (typeof obj.capability === "string") out.capability = obj.capability;
  if (typeof obj.event === "string") out.event = obj.event;
  if (typeof obj.bytes === "number" && Number.isSafeInteger(obj.bytes) && obj.bytes >= 0) {
    out.bytes = obj.bytes === 0 ? 0 : obj.bytes;
  }
  if (typeof obj.status_class === "string") out.status_class = obj.status_class;
  if (typeof obj.code === "string") out.code = obj.code;

  if (typeof obj.url === "string" && obj.url.length > 0) {
    out.target_ref = createHash("sha256").update(obj.url, "utf8").digest("hex").slice(0, 16);
  } else if (typeof obj.target_ref === "string" && HEX_16_RE.test(obj.target_ref)) {
    out.target_ref = obj.target_ref;
  }

  return out;
}
