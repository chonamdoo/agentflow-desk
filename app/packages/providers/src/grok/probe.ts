import { mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { startAgent } from "../acp/process";
import type { AcpInitializeResult } from "../acp/protocol";
import { AcpRpcError, METHOD_NOT_FOUND } from "../acp/rpc";
import type { ResolvedCommand } from "../util/exec";

export const GROK_ACP_ARGS = ["--permission-mode", "default", "agent", "stdio"] as const;
export const GROK_AUTH_METHOD_CACHED = "cached_token" as const;
export const GROK_AUTH_METHOD_API_KEY = "xai.api_key" as const;

export type GrokAuthMethod = typeof GROK_AUTH_METHOD_CACHED | typeof GROK_AUTH_METHOD_API_KEY;

const MAX_STDERR_TAIL_CHARS = 1024;
const MAX_ERROR_CHARS = 400;
const XAI_KEY_PATTERN = /\bxai-[A-Za-z0-9_-]{8,}\b/g;
const BEARER_PATTERN = /\bBearer\s+[A-Za-z0-9._~+/=-]{8,}/gi;
const ENV_KEY_PATTERN = /\b(XAI_API_KEY\s*=\s*)([^\s"'`]+)/gi;

export interface GrokProbe {
  acp: boolean;
  info?: AcpInitializeResult;
  authMethods?: readonly string[];
  error?: string;
}

export function scrubGrokSecrets(text: string, secretValues: readonly string[] = []): string {
  let out = text;
  for (const secret of secretValues) {
    const trimmed = secret.trim();
    if (trimmed.length >= 4) {
      out = out.split(trimmed).join("[redacted]");
    }
  }
  return out
    .replace(XAI_KEY_PATTERN, "[redacted]")
    .replace(BEARER_PATTERN, "Bearer [redacted]")
    .replace(ENV_KEY_PATTERN, "$1[redacted]");
}

function scratchDir(): string {
  const dir = path.join(tmpdir(), "codeden-grok-probe");
  try {
    mkdirSync(dir, { recursive: true });
  } catch {
    return tmpdir();
  }
  return dir;
}

export async function probeGrok(
  exe: ResolvedCommand,
  opts: { timeoutMs?: number; env?: Record<string, string> } = {},
): Promise<GrokProbe> {
  let stderr = "";
  const secrets = opts.env?.XAI_API_KEY ? [opts.env.XAI_API_KEY] : [];
  let started: Awaited<ReturnType<typeof startAgent>> | undefined;
  try {
    started = await startAgent(
      exe,
      {
        onNotification: () => {},
        onRequest: async () => {
          throw new AcpRpcError(METHOD_NOT_FOUND, "not supported");
        },
        onExit: (_code, tail) => {
          stderr = tail.slice(-MAX_STDERR_TAIL_CHARS);
        },
      },
      {
        args: GROK_ACP_ARGS,
        label: "Grok",
        cwd: scratchDir(),
        ...(opts.env ? { env: opts.env } : {}),
        timeoutMs: opts.timeoutMs ?? 20_000,
      },
    );
    const authMethods = Array.isArray(started.info.authMethods)
      ? started.info.authMethods
          .map((method) => method?.id)
          .filter((id): id is string => typeof id === "string" && id.length > 0)
      : undefined;
    return {
      acp: true,
      info: started.info,
      ...(authMethods?.length ? { authMethods } : {}),
    };
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    const raw = [message, stderr.trim().split(/\r?\n/).slice(-3).join(" ")]
      .filter(Boolean)
      .join(": ");
    return {
      acp: false,
      error: scrubGrokSecrets(raw, secrets).slice(0, MAX_ERROR_CHARS),
    };
  } finally {
    await started?.rpc.close();
  }
}
