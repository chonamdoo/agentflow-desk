import type { AcpInitializeResult } from "../acp/protocol";
import type { ResolvedCommand } from "../util/exec";

export const AGY_ACP_ARGS = ["acp", "--stdio", "--process-per-session"] as const;
export const AGY_EXTERNAL_ONLY_POLICY = "external_only_policy" as const;
export const AGY_EXTERNAL_ONLY_MESSAGE =
  "Antigravity (agy) is external-only by policy; use the official agy CLI outside AgentFlow.";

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

export async function probeAgy(
  _exe: ResolvedCommand,
  _opts: { timeoutMs?: number } = {},
): Promise<AgyProbe> {
  return {
    acp: false,
    error: AGY_EXTERNAL_ONLY_MESSAGE,
  };
}

export async function fetchAgyModels(
  _exe: ResolvedCommand,
  _opts: { timeoutMs?: number; env?: NodeJS.ProcessEnv } = {},
): Promise<AgyModelsFetchResult> {
  return {
    ok: false,
    stdout: "",
    error: AGY_EXTERNAL_ONLY_MESSAGE,
  };
}
