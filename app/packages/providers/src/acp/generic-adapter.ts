import { existsSync, realpathSync } from "node:fs";
import path from "node:path";
import type {
  ModelInfo,
  ProviderCapabilities,
  ProviderIssue,
  ProviderStatus,
} from "@codeden/contracts";
import { ProviderSessionError } from "../adapter";
import { brokenInstallMessage, lookupForDetect } from "../util/detect-exe";
import type { ResolvedCommand } from "../util/exec";
import { findExecutable, type LocateOptions, runsVersion } from "../util/locate";
import { DEFAULT_MODEL_ID } from "../util/model";
import { compareVersions } from "../util/version";
import type { AcpAgentSpec } from "./extensions";
import { AcpFlavorAdapter, type AcpSessionLaunch } from "./flavor-adapter";
import { startAgent } from "./process";
import { AcpRpcError, METHOD_NOT_FOUND } from "./rpc";
import type { AcpResumeMethod } from "./setup";

const CONSERVATIVE_CAPABILITIES: ProviderCapabilities = {
  resume: false,
  steer: false,
  interrupt: false,
  approvals: false,
  userQuestions: false,
  subagents: false,
  rollback: false,
  fork: false,
  images: false,
  planMode: false,
  reasoningEffort: false,
  mcp: false,
  skills: false,
  liveAutonomy: false,
  readOnly: false,
  oneShot: true,
};

export interface GenericAcpConfig {
  readonly id: string;
  readonly displayName: string;
  readonly command: string;
  readonly args: readonly string[];
  readonly minVersion?: string;
  readonly envAllowKeys?: readonly string[];
  readonly envStripKeys?: readonly string[];
  readonly protocolVersions?: readonly number[];
  readonly resumeMethod?: AcpResumeMethod;
  readonly strictResume?: boolean;
  readonly modes?: { agent: string; plan?: string; readOnly?: string };
}

export interface GenericAcpAdapterOptions {
  readonly executable?: ResolvedCommand;
  readonly locate?: LocateOptions;
  readonly probeTimeoutMs?: number;
  readonly startTimeoutMs?: number;
  readonly interruptTimeoutMs?: number;
}

function fallbackGenericModels(displayName: string): ModelInfo[] {
  return [
    {
      id: DEFAULT_MODEL_ID,
      label: "Default",
      description: `The model selected in ${displayName}`,
      efforts: [],
      isDefault: true,
    },
  ];
}

const RESERVED_PROVIDER_IDS = new Set([
  "claude",
  "codex",
  "gemini",
  "grok",
  "cursor",
  "opencode",
  "agy",
  "fake",
]);

function isAgyCommandPath(target: string): boolean {
  const trimmed = target.trim();
  if (!trimmed) return false;
  const candidates = [trimmed];
  try {
    if (existsSync(trimmed)) candidates.push(realpathSync(trimmed));
  } catch {}
  return candidates.some((candidate) => {
    const base = path.win32.basename(candidate).replace(/\.(exe|cmd|bat|ps1|sh|js|mjs|cjs)$/i, "");
    return base.toLowerCase() === "agy";
  });
}

function isAgyExecutable(exe: ResolvedCommand): boolean {
  return isAgyCommandPath(exe.path) || (exe.kind === "node-script" && isAgyCommandPath(exe.script));
}

export function assertGenericAcpAllowed(
  config: Pick<GenericAcpConfig, "id" | "command">,
  executable?: ResolvedCommand,
): void {
  const normalizedId = config.id.trim().toLowerCase();
  if (!normalizedId || RESERVED_PROVIDER_IDS.has(normalizedId)) {
    throw new ProviderSessionError(
      "unsupported",
      `GenericAcpAdapter cannot use reserved provider id "${config.id}".`,
      "setup",
    );
  }
  if (isAgyCommandPath(config.command) || (executable && isAgyExecutable(executable))) {
    throw new ProviderSessionError(
      "unsupported",
      "Antigravity (agy) is external-only and cannot be launched via GenericAcpAdapter.",
      "setup",
    );
  }
}

export class GenericAcpAdapter extends AcpFlavorAdapter {
  constructor(
    readonly config: GenericAcpConfig,
    private readonly options: GenericAcpAdapterOptions = {},
  ) {
    assertGenericAcpAllowed(config, options.executable);
    super({
      id: config.id,
      displayName: config.displayName,
      baseCapabilities: CONSERVATIVE_CAPABILITIES,
      fallbackModels: fallbackGenericModels(config.displayName),
      ...(config.resumeMethod ? { resumeMethod: config.resumeMethod } : {}),
      ...(config.modes?.plan ? { planModeId: config.modes.plan } : {}),
      ...(options.startTimeoutMs ? { startTimeoutMs: options.startTimeoutMs } : {}),
      ...(options.interruptTimeoutMs ? { interruptTimeoutMs: options.interruptTimeoutMs } : {}),
    });
  }

  async detect(): Promise<ProviderStatus> {
    const status: ProviderStatus = {
      providerId: this.id,
      installed: false,
      version: null,
      executablePath: null,
      loggedIn: null,
      authMethod: null,
      account: null,
      loginExpiresAt: null,
      supported: false,
      issues: [],
      checkedAt: new Date().toISOString(),
    };
    const timeoutMs = this.options.probeTimeoutMs ?? 15_000;
    const lookup = await lookupForDetect(this.config.command, {
      ...(this.options.executable ? { executable: this.options.executable } : {}),
      ...(this.options.locate ? { locate: this.options.locate } : {}),
      timeoutMs,
      ...(this.config.minVersion ? { minVersion: this.config.minVersion } : {}),
    });
    const broken = lookup.broken.length > 0 ? { broken: lookup.broken } : {};
    const exe = lookup.command;
    if (!exe) {
      const issue: ProviderIssue =
        lookup.broken.length > 0
          ? {
              code: "broken_install",
              message: brokenInstallMessage(this.displayName, lookup.broken),
            }
          : {
              code: "not_installed",
              message: `${this.displayName} is not installed (no \`${this.config.command}\` on PATH).`,
            };
      return { ...status, ...broken, issues: [issue] };
    }
    const found = {
      ...status,
      ...broken,
      installed: true,
      version: lookup.version,
      executablePath: exe.kind === "node-script" ? exe.script : exe.path,
    };
    if (isAgyExecutable(exe)) {
      return {
        ...found,
        issues: [
          {
            code: "version_unsupported",
            message:
              "Antigravity (agy) is external-only and cannot be launched via GenericAcpAdapter.",
          },
        ],
      };
    }
    if (
      this.config.minVersion &&
      (!lookup.version || compareVersions(lookup.version, this.config.minVersion) < 0)
    ) {
      return {
        ...found,
        issues: [
          {
            code: "version_unsupported",
            message: `${this.displayName} ${lookup.version ?? "(unknown version)"} is too old (needs ${this.config.minVersion}+).`,
            minVersion: this.config.minVersion,
          },
        ],
      };
    }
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
          args: this.config.args,
          label: this.displayName,
          timeoutMs,
          ...(this.config.protocolVersions
            ? { protocolVersions: this.config.protocolVersions }
            : {}),
          ...(this.config.envAllowKeys ? { envAllowKeys: this.config.envAllowKeys } : {}),
          ...(this.config.envStripKeys ? { envStripKeys: this.config.envStripKeys } : {}),
        },
      );
      this.recordInitializeInfo(started.info);
      await started.rpc.close();
      return { ...found, supported: true };
    } catch (error) {
      const detail = [
        error instanceof Error ? error.message : String(error),
        stderr.trim().split(/\r?\n/).slice(-3).join(" "),
      ]
        .filter(Boolean)
        .join(": ")
        .slice(0, 400);
      return {
        ...found,
        supported: false,
        issues: [
          {
            code: "version_unsupported",
            message: `${this.displayName} did not start its ACP server${detail ? `: ${detail}` : ""}.`,
          },
        ],
      };
    }
  }

  protected async resolveSessionLaunch(): Promise<AcpSessionLaunch> {
    const { command, version } = await this.locateExecutable();
    if (isAgyExecutable(command)) {
      throw new ProviderSessionError(
        "unsupported",
        "Antigravity (agy) is external-only and cannot be launched via GenericAcpAdapter.",
        "setup",
      );
    }
    if (
      this.config.minVersion &&
      (!version || compareVersions(version, this.config.minVersion) < 0)
    ) {
      throw new ProviderSessionError(
        "version_unsupported",
        `${this.displayName} ${version ?? "(unknown version)"} is too old (needs ${this.config.minVersion}+).`,
        "setup",
      );
    }
    const spec: AcpAgentSpec = {
      label: this.displayName,
      args: this.config.args,
      modes: this.config.modes ?? { agent: "default" },
      ...(this.config.protocolVersions ? { protocolVersions: this.config.protocolVersions } : {}),
      ...(this.config.envAllowKeys ? { envAllowKeys: this.config.envAllowKeys } : {}),
      ...(this.config.envStripKeys ? { envStripKeys: this.config.envStripKeys } : {}),
      ...(this.config.resumeMethod ? { resumeMethod: this.config.resumeMethod } : {}),
      ...(this.config.strictResume !== undefined ? { strictResume: this.config.strictResume } : {}),
    };
    return { executable: command, spec };
  }

  private async locateExecutable(): Promise<{ command: ResolvedCommand; version: string | null }> {
    const timeoutMs = this.options.probeTimeoutMs ?? 15_000;
    if (this.options.executable) {
      if (!this.config.minVersion) return { command: this.options.executable, version: null };
      const checked = await runsVersion(this.options.executable, timeoutMs);
      return {
        command: this.options.executable,
        version: checked.ok ? checked.version : null,
      };
    }
    const lookup = await findExecutable(this.config.command, {
      timeoutMs,
      ...(this.config.minVersion ? { minVersion: this.config.minVersion } : {}),
      ...this.options.locate,
    });
    if (!lookup.command) {
      throw new ProviderSessionError(
        "not_installed",
        `${this.displayName} is not installed (no \`${this.config.command}\` on PATH)`,
        "setup",
      );
    }
    return { command: lookup.command, version: lookup.version };
  }
}
