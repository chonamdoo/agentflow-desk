import { CODEDEN_VERSION } from "@codeden/contracts";
import { agentEnv } from "../util/agent-env";
import { type ResolvedCommand, spawnResolved } from "../util/exec";
import { type AcpInitializeResult, DEFAULT_ACP_PROTOCOL_VERSIONS } from "./protocol";
import { AcpRpc, AcpRpcError, type AcpRpcHandlers } from "./rpc";

const ALWAYS_BLOCKED_PREFIX = /^(?:CODEDEN_|AF_TEST_)/i;
const ALWAYS_BLOCKED_EXACT = new Set([
  "ELECTRON_RUN_AS_NODE",
  "DBUS_SESSION_BUS_ADDRESS",
  "AF_HUMAN_SURFACE",
  "AF_HOST_SESSION",
  "AF_CGROUP_ROOT",
]);

export interface AcpEnvPolicy {
  envAllowKeys?: readonly string[];
  envStripKeys?: readonly string[];
}

export interface StartAgentOptions extends AcpEnvPolicy {
  args: readonly string[];
  label: string;
  authMethod?: string;
  authGuard?: () => Promise<string | undefined>;
  clientCapabilities?: Record<string, unknown>;
  cwd?: string;
  env?: Record<string, string>;
  timeoutMs?: number;
  protocolVersions?: readonly number[];
  maxLineBytes?: number;
}

export function sanitizeAcpEnv(
  extra: Record<string, string> = {},
  policy: AcpEnvPolicy = {},
  base: NodeJS.ProcessEnv = process.env,
): Record<string, string> {
  const allow = new Set((policy.envAllowKeys ?? []).map((key) => key.toUpperCase()));
  const strip = new Set((policy.envStripKeys ?? []).map((key) => key.toUpperCase()));
  const out = agentEnv({}, base);
  for (const [key, value] of Object.entries(base)) {
    if (value === undefined) continue;
    const upper = key.toUpperCase();
    if (strip.has(upper)) {
      delete out[key];
      continue;
    }
    if (allow.has(upper) && !ALWAYS_BLOCKED_PREFIX.test(key) && !ALWAYS_BLOCKED_EXACT.has(upper)) {
      out[key] = value;
    }
  }
  for (const [key, value] of Object.entries(extra)) {
    const upper = key.toUpperCase();
    if (strip.has(upper)) continue;
    out[key] = value;
  }
  for (const key of Object.keys(out)) {
    if (strip.has(key.toUpperCase())) delete out[key];
  }
  return out;
}

export function clientCapabilities(extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { fs: { readTextFile: false, writeTextFile: false }, terminal: false, ...extra };
}

export async function startAgent(
  exe: ResolvedCommand,
  handlers: AcpRpcHandlers,
  opts: StartAgentOptions,
): Promise<{ rpc: AcpRpc; info: AcpInitializeResult }> {
  const acceptedVersions = opts.protocolVersions?.length
    ? opts.protocolVersions
    : DEFAULT_ACP_PROTOCOL_VERSIONS;
  const requestedVersion = Math.max(...acceptedVersions);
  const child = spawnResolved(exe, opts.args, {
    stdio: ["pipe", "pipe", "pipe"],
    env: sanitizeAcpEnv(opts.env, {
      ...(opts.envAllowKeys ? { envAllowKeys: opts.envAllowKeys } : {}),
      ...(opts.envStripKeys ? { envStripKeys: opts.envStripKeys } : {}),
    }),
    ...(opts.cwd ? { cwd: opts.cwd } : {}),
  });
  const rpc = new AcpRpc(child, handlers, opts.label, {
    ...(opts.maxLineBytes !== undefined ? { maxLineBytes: opts.maxLineBytes } : {}),
  });
  const timeoutMs = opts.timeoutMs ?? 30_000;
  let timer: NodeJS.Timeout | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(
      () =>
        reject(new AcpRpcError(-32000, `${opts.label} did not answer within ${timeoutMs / 1000}s`)),
      timeoutMs,
    );
    timer.unref?.();
  });
  const guard = opts.authMethod && opts.authGuard ? opts.authGuard().catch(() => undefined) : null;
  try {
    const info = await Promise.race([
      rpc.request<AcpInitializeResult>("initialize", {
        protocolVersion: requestedVersion,
        clientCapabilities: clientCapabilities(opts.clientCapabilities),
        clientInfo: { name: "codeden", title: "CodeDen", version: CODEDEN_VERSION },
      }),
      timeout,
    ]);
    if (
      typeof info?.protocolVersion === "number" &&
      !acceptedVersions.includes(info.protocolVersion)
    ) {
      throw new AcpRpcError(
        -32000,
        `${opts.label} speaks ACP version ${info.protocolVersion}; supported versions: ${acceptedVersions.join(", ")}`,
      );
    }
    const methods = Array.isArray(info?.authMethods) ? info.authMethods : [];
    if (opts.authMethod && methods.some((m) => m?.id === opts.authMethod)) {
      const refused = guard ? await Promise.race([guard, timeout]) : undefined;
      if (refused) throw new AcpRpcError(-32001, refused);
      await Promise.race([rpc.request("authenticate", { methodId: opts.authMethod }), timeout]);
    }
    return { rpc, info: info ?? {} };
  } catch (error) {
    void rpc.close();
    throw error;
  } finally {
    clearTimeout(timer);
  }
}
