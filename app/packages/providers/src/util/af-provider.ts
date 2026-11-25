import { createHash } from "node:crypto";
import { constants, createReadStream } from "node:fs";
import { access, readFile, realpath, stat } from "node:fs/promises";
import { isAbsolute, join } from "node:path";
import type { AfScope, SessionOptions } from "@codeden/contracts";
import { ProviderSessionError } from "../adapter";
import { isSecretPath } from "../policy/paths";
import { isProviderLoginFile } from "../policy/provider-logins";
import { agentEnv } from "./agent-env";
import { classify, type ResolvedCommand } from "./exec";
import { runsVersion } from "./locate";
import { withoutSession } from "./session-context";
import { compareVersions } from "./version";

type Provider = "claude" | "codex";
type LockedProvider = { path?: unknown; sha256?: unknown };
type ToolsLock = {
  schema?: unknown;
  af?: { path?: unknown };
  providers?: Partial<Record<Provider, LockedProvider | null>>;
};

function unavailable(provider: Provider, reason: string): ProviderSessionError {
  return new ProviderSessionError(
    "locked_provider_unavailable",
    `Locked ${provider} is unavailable: ${reason}. Run \`af tools resolve\` with a supported executable.`,
    "setup",
  );
}

async function readToolsLock(stateRoot: string, provider: Provider): Promise<ToolsLock> {
  try {
    const file = await realpath(join(stateRoot, "tools.lock.json"));
    if (isSecretPath(file) || isProviderLoginFile(file) || !(await stat(file)).isFile()) {
      throw unavailable(provider, "invalid tools.lock.json");
    }
    return JSON.parse(await readFile(file, "utf8")) as ToolsLock;
  } catch (error) {
    if (error instanceof ProviderSessionError) throw error;
    throw unavailable(provider, "tools.lock.json could not be read");
  }
}

async function executableIdentity(file: string): Promise<string> {
  const metadata = await stat(file, { bigint: true });
  if (!metadata.isFile()) throw new Error("not a regular file");
  if (process.platform !== "win32") await access(file, constants.X_OK);
  return `${metadata.dev}:${metadata.ino}:${metadata.ctimeNs}:${metadata.mtimeNs}:${metadata.size}`;
}

async function digest(file: string): Promise<string> {
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  return hash.digest("hex");
}

function isUnsafePath(file: string): boolean {
  return isSecretPath(file) || isProviderLoginFile(file);
}

async function resolveVerifiedAf(
  file: string,
  provider: Provider,
  unsafeReason: string,
  unresolvableReason: string,
): Promise<{ canonical: string; identity: string }> {
  if (!isAbsolute(file) || isUnsafePath(file)) {
    throw unavailable(provider, unsafeReason);
  }
  try {
    await executableIdentity(file);
    const canonical = await realpath(file);
    if (isUnsafePath(canonical)) {
      throw unavailable(provider, unsafeReason);
    }
    const identity = await executableIdentity(canonical);
    return { canonical, identity };
  } catch (error) {
    if (error instanceof ProviderSessionError) throw error;
    throw unavailable(provider, unresolvableReason);
  }
}

export interface VerifiedToolsLock {
  readonly lock: ToolsLock;
  readonly afPath: string;
  readonly providerPath: string;
  readonly executable: ResolvedCommand;
  readonly identity: string;
  readonly stateRoot: string;
}

export async function verifyToolsLock(
  stateRoot: string,
  provider: Provider,
  scopeAfPath?: string,
): Promise<VerifiedToolsLock> {
  if (!stateRoot || !isAbsolute(stateRoot)) {
    throw unavailable(provider, "AGENT_FLOW_STATE_ROOT is missing or invalid");
  }
  const lock = await readToolsLock(stateRoot, provider);
  const afPath = lock?.af?.path;
  const entry = lock?.providers?.[provider];
  const path = entry?.path;
  const sha256 = entry?.sha256;
  if (lock?.schema !== 1 || typeof afPath !== "string" || !isAbsolute(afPath)) {
    throw unavailable(provider, "tools.lock.json has an invalid af entry");
  }
  if (
    typeof path !== "string" ||
    !isAbsolute(path) ||
    typeof sha256 !== "string" ||
    !/^[a-f\d]{64}$/i.test(sha256)
  ) {
    throw unavailable(provider, `tools.lock.json has no valid ${provider} entry`);
  }

  const lockedAf = await resolveVerifiedAf(
    afPath,
    provider,
    "unsafe executable path",
    "executable could not be verified",
  );
  if (scopeAfPath !== undefined && scopeAfPath !== afPath) {
    const scopeAf = await resolveVerifiedAf(
      scopeAfPath,
      provider,
      "scope af path does not match tools.lock.json",
      "scope af path does not match tools.lock.json",
    );
    if (scopeAf.canonical !== lockedAf.canonical || scopeAf.identity !== lockedAf.identity) {
      throw unavailable(provider, "scope af path does not match tools.lock.json");
    }
  }

  try {
    const target = await realpath(path);
    if ([path, target].some(isUnsafePath)) {
      throw unavailable(provider, "unsafe executable path");
    }
    const identity = await executableIdentity(target);
    if (
      (await digest(target)) !== sha256.toLowerCase() ||
      identity !== (await executableIdentity(path))
    ) {
      throw unavailable(provider, "executable does not match the locked SHA-256");
    }
    const executable = classify(path, process.platform === "win32");
    return { lock, afPath, providerPath: path, executable, identity, stateRoot };
  } catch (error) {
    if (error instanceof ProviderSessionError) throw error;
    throw unavailable(provider, "executable could not be verified");
  }
}

export async function resolveAfProvider(
  opts: SessionOptions & { afScope: AfScope },
  provider: Provider,
  minimum: string,
): Promise<{ executable: ResolvedCommand; options: SessionOptions }> {
  if (opts.forkFrom && !opts.resumeToken) {
    throw new ProviderSessionError("unsupported", "An AF-scoped worker cannot fork a conversation");
  }
  const stateRoot = (opts.env?.AGENT_FLOW_STATE_ROOT ?? process.env.AGENT_FLOW_STATE_ROOT)?.trim();
  if (!stateRoot || !isAbsolute(stateRoot)) {
    throw unavailable(provider, "AGENT_FLOW_STATE_ROOT is missing or invalid");
  }
  const verified = await verifyToolsLock(stateRoot, provider, opts.afScope.afPath);

  try {
    const version = await withoutSession(() =>
      runsVersion(verified.executable, undefined, agentEnv()),
    );
    if (verified.identity !== (await executableIdentity(verified.providerPath))) {
      throw unavailable(provider, "executable changed during the version check");
    }
    if (!version.ok) throw unavailable(provider, version.reason);
    if (!version.version || compareVersions(version.version, minimum) < 0) {
      throw new ProviderSessionError(
        "version_unsupported",
        `Locked ${provider} ${version.version ?? "(unknown version)"} is older than ${minimum}. Run \`af tools resolve\` with a supported executable.`,
        "setup",
      );
    }
    return {
      executable: verified.executable,
      options: {
        ...opts,
        afScope: { ...opts.afScope, afPath: verified.afPath },
        env: { ...opts.env, AGENT_FLOW_STATE_ROOT: verified.stateRoot },
      },
    };
  } catch (error) {
    if (error instanceof ProviderSessionError) throw error;
    throw unavailable(provider, "executable could not be verified");
  }
}
