export const DEFAULT_MAX_RPC_LINE_BYTES = 4 * 1024 * 1024;
export const MAX_ALLOWED_RPC_LINE_BYTES = 64 * 1024 * 1024;

export type FrameRpcErrorCode = "invalid_args" | "invalid_rpc" | "line_too_long";

export class FrameRpcError extends Error {
  readonly code: FrameRpcErrorCode;

  constructor(code: FrameRpcErrorCode, message: string) {
    super(message);
    this.name = "FrameRpcError";
    this.code = code;
  }
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

function isValidRpcId(value: unknown): boolean {
  return value === null || typeof value === "string" || typeof value === "number";
}

export function validateJsonRpcFrame(value: unknown): Record<string, unknown> {
  if (!isPlainObject(value)) {
    throw new FrameRpcError("invalid_rpc", "json-rpc 2.0 frame must be a json object");
  }
  if (value.jsonrpc !== "2.0") {
    throw new FrameRpcError("invalid_rpc", 'json-rpc 2.0 frame must contain "jsonrpc":"2.0"');
  }

  const hasMethod = Object.hasOwn(value, "method");
  const hasResult = Object.hasOwn(value, "result");
  const hasError = Object.hasOwn(value, "error");

  if (hasMethod) {
    if (hasResult || hasError) {
      throw new FrameRpcError(
        "invalid_rpc",
        "json-rpc 2.0 request cannot contain 'result' or 'error'",
      );
    }
    if (typeof value.method !== "string") {
      throw new FrameRpcError("invalid_rpc", "'method' must be a string");
    }
    if (value.method.length === 0) {
      throw new FrameRpcError("invalid_rpc", "'method' must not be empty");
    }
    if (Object.hasOwn(value, "id") && !isValidRpcId(value.id)) {
      throw new FrameRpcError("invalid_rpc", "'id' must be string, number, or null");
    }
    if (
      Object.hasOwn(value, "params") &&
      !Array.isArray(value.params) &&
      !isPlainObject(value.params)
    ) {
      throw new FrameRpcError("invalid_rpc", "'params' must be an array or object");
    }
    return value;
  }

  if (hasResult === hasError) {
    throw new FrameRpcError(
      "invalid_rpc",
      "json-rpc 2.0 response must contain exactly one of 'result' or 'error'",
    );
  }
  if (!Object.hasOwn(value, "id") || !isValidRpcId(value.id)) {
    throw new FrameRpcError("invalid_rpc", "json-rpc 2.0 response requires valid 'id'");
  }
  if (hasError) {
    const errObj = value.error;
    if (!isPlainObject(errObj)) {
      throw new FrameRpcError("invalid_rpc", "json-rpc 2.0 'error' must be an object");
    }
    if (typeof errObj.code !== "number" || !Number.isSafeInteger(errObj.code)) {
      throw new FrameRpcError("invalid_rpc", "json-rpc 2.0 error object requires integer 'code'");
    }
    if (typeof errObj.message !== "string") {
      throw new FrameRpcError("invalid_rpc", "json-rpc 2.0 error object requires string 'message'");
    }
  }

  return value;
}

export function validateJsonRpcLine(line: string): Record<string, unknown> {
  let parsed: unknown;
  try {
    parsed = JSON.parse(line);
  } catch (err) {
    throw new FrameRpcError(
      "invalid_rpc",
      `invalid json: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  return validateJsonRpcFrame(parsed);
}

const UTF8_FATAL_DECODER = new TextDecoder("utf-8", { fatal: true });

function isAsciiWhitespaceOnly(bytes: Uint8Array): boolean {
  for (let i = 0; i < bytes.length; i += 1) {
    const b = bytes[i];
    if (b !== 0x20 && b !== 0x09 && b !== 0x0d && b !== 0x0a) return false;
  }
  return true;
}

export function frameRpcLines(
  input: string | Uint8Array,
  maxLineBytes = DEFAULT_MAX_RPC_LINE_BYTES,
): string[] {
  if (
    !Number.isSafeInteger(maxLineBytes) ||
    maxLineBytes < 2 ||
    maxLineBytes > MAX_ALLOWED_RPC_LINE_BYTES
  ) {
    throw new FrameRpcError(
      "invalid_args",
      `--max-line-bytes must be between 2 and ${MAX_ALLOWED_RPC_LINE_BYTES}`,
    );
  }

  const raw = typeof input === "string" ? Buffer.from(input, "utf8") : input;
  const out: string[] = [];
  let start = 0;

  while (start < raw.length) {
    const nl = raw.indexOf(0x0a, start);
    const end = nl === -1 ? raw.length : nl;
    const rawLineLen = end - start;
    if (rawLineLen > maxLineBytes) {
      throw new FrameRpcError(
        "line_too_long",
        `rpc frame line exceeds max_line_bytes (${maxLineBytes})`,
      );
    }
    const lineEnd = rawLineLen > 0 && raw[end - 1] === 0x0d ? end - 1 : end;
    const slice = raw.subarray(start, lineEnd);
    start = nl === -1 ? raw.length : nl + 1;

    if (slice.length === 0 || isAsciiWhitespaceOnly(slice)) continue;

    let text: string;
    try {
      text = UTF8_FATAL_DECODER.decode(slice);
    } catch {
      continue;
    }

    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      continue;
    }
    if (!isPlainObject(parsed)) continue;

    try {
      const validated = validateJsonRpcFrame(parsed);
      out.push(JSON.stringify(validated));
    } catch (error) {
      if (!(error instanceof FrameRpcError)) throw error;
    }
  }

  return out;
}
