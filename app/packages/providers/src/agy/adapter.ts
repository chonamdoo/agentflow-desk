import type {
  ModelInfo,
  ProviderCapabilities,
  ProviderStatus,
  SessionOptions,
} from "@codeden/contracts";
import type { AcpModel } from "../acp/config";
import { classifyAcpError } from "../acp/errors";
import type { AcpAgentSpec } from "../acp/extensions";
import { AcpFlavorAdapter, type AcpSessionLaunch } from "../acp/flavor-adapter";
import { type DetectOptions, ProviderSessionError, type RefreshModelsOptions } from "../adapter";
import { executableFingerprint, ModelFreshness } from "../freshness";
import type { ResolvedCommand } from "../util/exec";
import { findExecutable, type LocateOptions, runsVersion } from "../util/locate";
import { withoutSession } from "../util/session-context";
import { AGY_LOGIN_COMMAND, detectAgy } from "./detect";
import { agyExtensions } from "./extensions";
import { agyModelInfos, fallbackAgyModels, parseAgyModelsOutput } from "./models";
import {
  AGY_ACP_ARGS,
  AGY_ENV_DEFAULTS,
  AGY_STRIP_ENV_KEYS,
  type AgyModelsFetchResult,
  type AgyProbe,
  agyClientInfo,
  fetchAgyModels,
  probeAgy,
} from "./probe";

export const AGY_PROVIDER_ID = "agy";

export const AGY_AGENT: AcpAgentSpec = {
  label: "Antigravity (agy)",
  args: AGY_ACP_ARGS,
  modes: { agent: "default", plan: "plan" },
  resumeMethod: "resume",
  envStripKeys: AGY_STRIP_ENV_KEYS,
  extensions: agyExtensions,
};

const BASE_CAPABILITIES: ProviderCapabilities = {
  resume: true,
  steer: false,
  interrupt: true,
  approvals: true,
  userQuestions: true,
  subagents: false,
  rollback: false,
  fork: false,
  images: true,
  planMode: true,
  reasoningEffort: false,
  mcp: true,
  skills: false,
  liveAutonomy: true,
  readOnly: true,
  oneShot: true,
};

export interface AgyAdapterOptions {
  executable?: ResolvedCommand;
  locate?: LocateOptions;
  probeTimeoutMs?: number;
  startTimeoutMs?: number;
  interruptTimeoutMs?: number;
}

export class AgyAdapter extends AcpFlavorAdapter {
  private readonly freshness = new ModelFreshness();
  private found: ResolvedCommand | undefined;
  private foundVersion: string | null | undefined;

  constructor(private readonly options: AgyAdapterOptions = {}) {
    super({
      id: AGY_PROVIDER_ID,
      displayName: "Antigravity (agy)",
      baseCapabilities: BASE_CAPABILITIES,
      fallbackModels: fallbackAgyModels(),
      resumeMethod: "resume",
      planModeId: AGY_AGENT.modes.plan,
      ...(options.startTimeoutMs ? { startTimeoutMs: options.startTimeoutMs } : {}),
      ...(options.interruptTimeoutMs ? { interruptTimeoutMs: options.interruptTimeoutMs } : {}),
    });
  }

  private async locateExecutable(): Promise<{
    command: ResolvedCommand | undefined;
    version: string | null;
  }> {
    if (this.options.executable) {
      if (this.foundVersion === undefined) {
        const checked = await withoutSession(() =>
          runsVersion(this.options.executable as ResolvedCommand, this.options.probeTimeoutMs),
        );
        this.foundVersion = checked.ok ? checked.version : null;
      }
      return { command: this.options.executable, version: this.foundVersion };
    }
    if (this.found) {
      return { command: this.found, version: this.foundVersion ?? null };
    }
    const lookup = await withoutSession(() =>
      findExecutable("agy", {
        ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
        ...this.options.locate,
      }),
    );
    if (lookup.command) {
      this.found = lookup.command;
      this.foundVersion = lookup.version;
    }
    return { command: lookup.command, version: lookup.version };
  }

  async detect(opts?: DetectOptions): Promise<ProviderStatus> {
    this.found = undefined;
    this.foundVersion = undefined;
    return detectAgy({
      ...(this.options.executable ? { executable: this.options.executable } : {}),
      ...(this.options.locate ? { locate: this.options.locate } : {}),
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      ...(opts?.env ? { env: opts.env } : {}),
      probe: (exe, version) => {
        this.found = exe;
        this.foundVersion = version;
        return this.probe(exe, version, opts?.env);
      },
      fetchModels: (exe) => this.loadModels(exe, opts?.env),
    });
  }

  async refreshModels(opts: RefreshModelsOptions = {}): Promise<void> {
    const { command: exe } = await this.locateExecutable();
    if (!exe) return;
    if (
      opts.maxAgeMs !== undefined &&
      this.freshness.isFresh(executableFingerprint(exe), opts.maxAgeMs)
    ) {
      return;
    }
    await this.loadModels(exe).catch(() => undefined);
  }

  protected async resolveSessionLaunch(opts: SessionOptions): Promise<AcpSessionLaunch> {
    const { command: executable, version } = await this.locateExecutable();
    if (!executable) {
      throw new ProviderSessionError(
        "not_installed",
        "Antigravity (agy) is not installed (no `agy` on PATH)",
        "setup",
      );
    }
    const spec: AcpAgentSpec = {
      ...AGY_AGENT,
      clientInfo: agyClientInfo(version),
    };
    const sessionOptions: SessionOptions = {
      ...opts,
      env: {
        ...AGY_ENV_DEFAULTS,
        ...opts.env,
      },
    };
    return { executable, spec, sessionOptions };
  }

  protected override toModelInfos(models: readonly AcpModel[]): ModelInfo[] {
    return agyModelInfos(models);
  }

  protected override onModelsUpdated(_models: ModelInfo[], executable: ResolvedCommand): void {
    this.freshness.confirm(executableFingerprint(executable));
  }

  protected override mapStartError(error: unknown): unknown {
    return signInError(error);
  }

  private async probe(
    exe: ResolvedCommand,
    version: string | null,
    env?: Record<string, string>,
  ): Promise<AgyProbe> {
    const result = await probeAgy(exe, {
      version,
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      ...(env ? { env } : {}),
    });
    this.recordInitializeInfo(result.info);
    return result;
  }

  private async loadModels(
    exe: ResolvedCommand,
    env?: Record<string, string>,
  ): Promise<AgyModelsFetchResult> {
    const result = await fetchAgyModels(exe, {
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      ...(env ? { env } : {}),
    });
    if (result.ok) {
      const parsed = parseAgyModelsOutput(result.stdout);
      if (parsed.length > 0) {
        this.catalog.set(agyModelInfos(parsed));
        this.freshness.confirm(executableFingerprint(exe));
      }
    }
    return result;
  }
}

function signInError(error: unknown): unknown {
  if (classifyAcpError(error) !== "auth") return error;
  const message = error instanceof Error ? error.message : String(error);
  return new ProviderSessionError(
    "not_logged_in",
    `Antigravity (agy) is not signed in (${message.replace(/\.$/, "")}). Run \`${AGY_LOGIN_COMMAND.join(" ")}\` to authenticate.`,
    "auth",
  );
}
