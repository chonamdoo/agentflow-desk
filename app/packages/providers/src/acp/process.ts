import { CODEDEN_VERSION } from "@codeden/contracts";
import type { ResolvedCommand } from "../util/exec";
import {
  buildProviderEnv,
  scopeTierForProvider,
  spawnWithEnvelope,
} from "../util/execution-envelope";
import type { AfScope } from "../util/scope";
import type { AcpClientInfo } from "./extensions";
import { type AcpInitializeResult, DEFAULT_ACP_PROTOCOL_VERSIONS } from "./protocol";
import { AcpRpc, AcpRpcError, type AcpRpcHandlers } from "./rpc";

export interface AcpEnvPolicy {
  envAllowKeys?: readonly string[];
  envStripKeys?: readonly string[];
}

export interface StartAgentOptions extends AcpEnvPolicy {
  providerId?: string;
  sessionId?: string;
  args: readonly string[];
  label: string;
  clientInfo?: AcpClientInfo;
  authMethod?: string;
  authGuard?: () => Promise<string | undefined>;
  clientCapabilities?: Record<string, unknown>;
  cwd?: string;
  env?: Record<string, string>;
  afScope?: AfScope;
  ownedProcessGroup?: boolean;
  timeoutMs?: number;
  protocolVersions?: readonly number[];
  maxLineBytes?: number;
}

export function sanitizeAcpEnv(
  extra: Record<string, string> = {},
  policy: AcpEnvPolicy = {},
  base: NodeJS.ProcessEnv = process.env,
): Record<string, string> {
  return buildProviderEnv(extra, {
    allowKeys: policy.envAllowKeys,
    stripKeys: policy.envStripKeys,
    base,
  });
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
  const providerId = opts.providerId ?? opts.label.toLowerCase();
  const child = spawnWithEnvelope(
    {
      providerId,
      tier: scopeTierForProvider(providerId),
      executable: exe,
      ...(opts.afScope ? { afScope: opts.afScope } : {}),
      ...(opts.sessionId ? { sessionId: opts.sessionId } : {}),
      ...(opts.cwd ? { cwd: opts.cwd } : {}),
      ...(opts.env ? { env: opts.env } : {}),
      ...(opts.envAllowKeys ? { envAllowKeys: opts.envAllowKeys } : {}),
      ...(opts.envStripKeys ? { envStripKeys: opts.envStripKeys } : {}),
      ownedProcessGroup: opts.ownedProcessGroup ?? !opts.afScope,
    },
    opts.args,
    {
      stdio: ["pipe", "pipe", "pipe"],
    },
  );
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
        clientInfo: opts.clientInfo ?? {
          name: "agentflow",
          title: "AgentFlow",
          version: CODEDEN_VERSION,
        },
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
