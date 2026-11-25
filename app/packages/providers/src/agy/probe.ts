import { mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { startAgent } from "../acp/process";
import type { AcpInitializeResult } from "../acp/protocol";
import { AcpRpcError, METHOD_NOT_FOUND } from "../acp/rpc";
import { type ResolvedCommand, runCommand } from "../util/exec";

export const AGY_ACP_ARGS = ["acp", "--stdio", "--process-per-session"] as const;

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

function scratchDir(): string {
  const dir = path.join(tmpdir(), "codeden-agy-probe");
  try {
    mkdirSync(dir, { recursive: true });
  } catch {}
  return dir;
}

export async function probeAgy(
  exe: ResolvedCommand,
  opts: { timeoutMs?: number } = {},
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
        args: AGY_ACP_ARGS,
        label: "Antigravity (agy)",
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
    env: opts.env,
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
