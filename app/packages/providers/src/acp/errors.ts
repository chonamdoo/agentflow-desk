import type { ErrorKind } from "@codeden/contracts";
import { AcpRpcError } from "./rpc";

const AUTH =
  /\bauth|unauthori[sz]ed|not logged in|log ?in required|sign ?in|api key|credential|forbidden/i;
const CONTEXT = /context (window|length)|too long|maximum context|prompt is too long|token limit/i;
const QUOTA_EXHAUSTED =
  /usage limit|quota(?: exceeded| exhausted| reached)?|usage.*exceeded|out of (?:credits|requests)|billing.*limit/i;
const RATE_LIMIT = /rate limit(?: exceeded)?|too many requests|\b429\b/i;
const LIMIT_REACHED = /\blimit (?:reached|exceeded)\b/i;
const TRANSIENT =
  /overload|unavailable|timeout|timed out|econnreset|connection|network|socket|stream|temporar|try again/i;

const ISO_TIMESTAMP_RE = /\b(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2})?(?:\.\d+)?Z)\b/;

function extractAcpRetryAt(text: string): string | undefined {
  const match = ISO_TIMESTAMP_RE.exec(text);
  if (!match?.[1]) return undefined;
  const parsed = Date.parse(match[1]);
  return Number.isNaN(parsed) ? undefined : new Date(parsed).toISOString();
}

/** How a turn on an ACP agent ended. */
export type AcpTurnOutcome =
  | { type: "completed"; stopReason?: string }
  | { type: "interrupted"; reason?: "user" | "provider" | "runner_restart" }
  | {
      type: "failed";
      message: string;
      code?: string;
      detail?: string;
      kind?: ErrorKind;
      retryAt?: string;
    };

function errorText(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error ?? "");
  const data = error instanceof AcpRpcError && error.data !== undefined ? safeJson(error.data) : "";
  return `${message} ${data}`;
}

/**
 * Classify a failed prompt (§7.3 `ErrorInfo.kind`) from the agent's JSON-RPC error: auth
 * failures, a full context, usage limits, and transient trouble (the agent exiting, a dropped
 * connection); anything else is fatal. ACP agents report errors as text, so this reads it.
 */
export function classifyAcpError(error: unknown): ErrorKind {
  const message = error instanceof Error ? error.message : String(error ?? "");
  const text = errorText(error);
  if (error instanceof AcpRpcError && error.code === -32000 && /exited|not running/.test(message)) {
    return "transient";
  }
  if (AUTH.test(text)) return "auth";
  if (CONTEXT.test(text)) return "context_full";
  if (QUOTA_EXHAUSTED.test(text)) return "usage_limit";
  if (RATE_LIMIT.test(text)) {
    return extractAcpRetryAt(text) ? "usage_limit" : "transient";
  }
  if (LIMIT_REACHED.test(text)) return "usage_limit";
  if (TRANSIENT.test(text)) return "transient";
  return "fatal";
}

/** A failed prompt as a turn outcome. */
export function failedPrompt(error: unknown, label: string): AcpTurnOutcome {
  const message = error instanceof Error ? error.message : String(error);
  const data =
    error instanceof AcpRpcError && error.data !== undefined ? safeJson(error.data) : undefined;
  const kind = classifyAcpError(error);
  const retryAt = kind === "usage_limit" ? extractAcpRetryAt(errorText(error)) : undefined;
  return {
    type: "failed",
    code: "prompt_failed",
    message: message || `${label} turn failed`,
    kind,
    ...(retryAt ? { retryAt } : {}),
    ...(data ? { detail: data.slice(0, 2000) } : {}),
  };
}

/** The agent process exited: the turn fails as transient, and the next message resumes. */
export function exitedOutcome(label: string, code: number | null, stderr: string): AcpTurnOutcome {
  return {
    type: "failed",
    code: "provider_exited",
    kind: "transient",
    message: `${label} exited (code ${code ?? "unknown"})`,
    ...(stderr ? { detail: stderr.slice(-2000) } : {}),
  };
}

/** A notice for a turn the agent cut short at a limit, if it did. */
export function stopNotice(stopReason: string | undefined, label: string): string | undefined {
  if (stopReason === "max_tokens") return `${label} stopped: the response hit its token limit.`;
  if (stopReason === "max_turn_requests")
    return `${label} stopped: the turn hit its request limit.`;
  return undefined;
}

/** A `session/prompt` stop reason as a turn outcome. */
export function stopOutcome(stopReason: string | undefined, label: string): AcpTurnOutcome {
  switch (stopReason) {
    case "cancelled":
      return { type: "interrupted", reason: "user" };
    case "refusal":
      return {
        type: "failed",
        code: "refusal",
        message: `${label} refused to continue this turn.`,
        kind: "fatal",
      };
    default:
      return { type: "completed", stopReason: stopReason || "end_turn" };
  }
}

function safeJson(value: unknown): string {
  try {
    return typeof value === "string" ? value : JSON.stringify(value);
  } catch {
    return "";
  }
}
