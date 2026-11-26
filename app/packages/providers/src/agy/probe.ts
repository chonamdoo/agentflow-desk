import { mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { CODEDEN_VERSION } from "@codeden/contracts";
import type { AcpClientInfo } from "../acp/extensions";
import { startAgent } from "../acp/process";
import type { AcpInitializeResult } from "../acp/protocol";
import { AcpRpcError, METHOD_NOT_FOUND } from "../acp/rpc";
import { type ResolvedCommand, runCommand } from "../util/exec";
import { buildProviderEnv } from "../util/execution-envelope";
import { compareVersions } from "../util/version";

export const AGY_ACP_ARGS = ["acp", "--stdio", "--process-per-session"] as const;

export const AGY_STRIP_ENV_KEYS = [
  "AGY_ACP_FORCE_FILE_STORAGE",
  "AGY_ACP_CCPA_PROJECT",
  "AGY_ACP_ENABLE_OAUTH",
  "CHROME_CRASHPAD_PIPE_NAME",
] as const;

export const AGY_ENV_DEFAULTS: Readonly<Record<string, string>> = Object.freeze({
  AGY_CLI_DISABLE_AUTO_UPDATE: "true",
});

const AGY_OPEN_CLIENT_INFO_MIN_VERSION = "1.5.1";

export interface AgyProbe {
  acp: boolean;
  info?: AcpInitializeResult;
  error?: string;
}

export interface AgyModelsFetchResult {
  ok: boolean;
  stdout: string;
  error?: string;
}

/**
 * Antigravity CLI 1.5.1+ opens full model access to any ACP client; earlier builds restrict
 * non-Gemini models to the `zed` client identity.
 */
export function agyClientInfo(version?: string | null): AcpClientInfo {
  if (version && compareVersions(version, AGY_OPEN_CLIENT_INFO_MIN_VERSION) >= 0) {
    return {
      name: "agentflow-desk",
      title: "AgentFlow Desk",
      version: CODEDEN_VERSION,
    };
  }
  return {
    name: "zed",
    version: "0.0.0",
  };
}

function scratchDir(): string {
  const dir = path.join(tmpdir(), "codeden-agy-probe");
  mkdirSync(dir, { recursive: true });
  return dir;
}

export async function probeAgy(
  exe: ResolvedCommand,
  opts: { timeoutMs?: number; version?: string | null; env?: Record<string, string> } = {},
): Promise<AgyProbe> {
  let stderr = "";
  try {
    const started = await startAgent(
      exe,
      {
        onNotification: () => {},
        onRequest: async () => {
          throw new AcpRpcError(METHOD_NOT_FOUND, "not supported");
        },
        onExit: (_code, tail) => {
          stderr = tail;
        },
      },
      {
        providerId: "agy",
        args: AGY_ACP_ARGS,
        label: "Antigravity (agy)",
        clientInfo: agyClientInfo(opts.version),
        env: { ...AGY_ENV_DEFAULTS, ...opts.env },
        envStripKeys: AGY_STRIP_ENV_KEYS,
        cwd: scratchDir(),
        timeoutMs: opts.timeoutMs ?? 20_000,
      },
    );
    await started.rpc.close();
    return { acp: true, info: started.info };
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return {
      acp: false,
      error: [message, stderr.trim().split(/\r?\n/).slice(-3).join(" ")]
        .filter(Boolean)
        .join(": ")
        .slice(0, 400),
    };
  }
}

export async function fetchAgyModels(
  exe: ResolvedCommand,
  opts: { timeoutMs?: number; env?: NodeJS.ProcessEnv } = {},
): Promise<AgyModelsFetchResult> {
  const run = await runCommand(exe, ["models"], {
    timeoutMs: opts.timeoutMs ?? 10_000,
    cwd: scratchDir(),
    env: buildProviderEnv(
      { ...AGY_ENV_DEFAULTS },
      { stripKeys: AGY_STRIP_ENV_KEYS, base: opts.env ?? process.env },
    ),
  });
  if (run.error) {
    return { ok: false, stdout: run.stdout, error: run.error.message };
  }
  if (run.timedOut) {
    return { ok: false, stdout: run.stdout, error: "timed out running `agy models`" };
  }
  if (run.code !== 0) {
    const detail = (run.stderr.trim() || run.stdout.trim()).split(/\r?\n/).slice(-2).join(" ");
    return {
      ok: false,
      stdout: run.stdout,
      error: detail ? `exited with code ${run.code}: ${detail}` : `exited with code ${run.code}`,
    };
  }
  return { ok: true, stdout: run.stdout };
}
