import type {
  ModelInfo,
  ProviderCapabilities,
  ProviderStatus,
  SessionOptions,
} from "@codeden/contracts";
import { modeIds, modelsOf } from "../acp/config";
import { classifyAcpError } from "../acp/errors";
import type { AcpAgentSpec } from "../acp/extensions";
import type { AcpInitializeResult, AcpSessionSetup } from "../acp/protocol";
import { AcpSession } from "../acp/session";
import {
  type ProviderAdapter,
  type ProviderSession,
  ProviderSessionError,
  type RefreshModelsOptions,
} from "../adapter";
import { executableFingerprint, ModelFreshness } from "../freshness";
import { ModelCatalog } from "../models";
import type { ResolvedCommand } from "../util/exec";
import { findExecutable, type LocateOptions } from "../util/locate";
import { withoutSession } from "../util/session-context";
import { AGY_LOGIN_COMMAND, detectAgy } from "./detect";
import { agyModelInfos, fallbackAgyModels, parseAgyModelsOutput } from "./models";
import {
  AGY_ACP_ARGS,
  type AgyModelsFetchResult,
  type AgyProbe,
  fetchAgyModels,
  probeAgy,
} from "./probe";

export const AGY_PROVIDER_ID = "agy";

export const AGY_AGENT: AcpAgentSpec = {
  label: "Antigravity (agy)",
  args: AGY_ACP_ARGS,
  modes: { agent: "default", plan: "plan" },
};

const BASE_CAPABILITIES: ProviderCapabilities = {
  resume: true,
  steer: false,
  interrupt: true,
  approvals: false,
  userQuestions: false,
  subagents: false,
  rollback: false,
  fork: false,
  images: true,
  planMode: true,
  reasoningEffort: false,
  mcp: true,
  skills: false,
  liveAutonomy: false,
  readOnly: false,
};

export interface AgyAdapterOptions {
  executable?: ResolvedCommand;
  locate?: LocateOptions;
  probeTimeoutMs?: number;
  startTimeoutMs?: number;
  interruptTimeoutMs?: number;
}

export class AgyAdapter implements ProviderAdapter {
  readonly id = AGY_PROVIDER_ID;
  readonly displayName = "Antigravity (agy)";
  private readonly catalog = new ModelCatalog(fallbackAgyModels());
  private readonly freshness = new ModelFreshness();
  private info: AcpInitializeResult | undefined;
  private planListed: boolean | undefined;
  private found: ResolvedCommand | undefined;

  constructor(private readonly options: AgyAdapterOptions = {}) {}

  private async executable(): Promise<ResolvedCommand | undefined> {
    if (this.options.executable) return this.options.executable;
    if (this.found) return this.found;
    const lookup = await withoutSession(() =>
      findExecutable("agy", {
        ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
        ...this.options.locate,
      }),
    );
    this.found ??= lookup.command;
    return this.found;
  }

  async detect(): Promise<ProviderStatus> {
    this.found = undefined;
    return detectAgy({
      ...(this.options.executable ? { executable: this.options.executable } : {}),
      ...(this.options.locate ? { locate: this.options.locate } : {}),
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      probe: (exe) => {
        this.found = exe;
        return this.probe(exe);
      },
      fetchModels: (exe) => this.loadModels(exe),
    });
  }

  capabilities(): ProviderCapabilities {
    const caps = this.info?.agentCapabilities;
    return {
      ...BASE_CAPABILITIES,
      ...(caps
        ? {
            resume: caps.loadSession === true,
            images: caps.promptCapabilities?.image === true,
            mcp: caps.mcpCapabilities?.http === true,
          }
        : {}),
      ...(this.planListed === false ? { planMode: false } : {}),
    };
  }

  models(): ModelInfo[] {
    return this.catalog.list();
  }

  async refreshModels(opts: RefreshModelsOptions = {}): Promise<void> {
    const exe = await this.executable();
    if (!exe) return;
    if (
      opts.maxAgeMs !== undefined &&
      this.freshness.isFresh(executableFingerprint(exe), opts.maxAgeMs)
    ) {
      return;
    }
    await this.loadModels(exe).catch(() => undefined);
  }

  onModelsChanged(listener: () => void): () => void {
    return this.catalog.subscribe(listener);
  }

  async openSession(opts: SessionOptions): Promise<ProviderSession> {
    const executable = await this.executable();
    if (!executable) {
      throw new Error("Antigravity (agy) is not installed (no `agy` on PATH)");
    }
    const session = new AcpSession(opts, {
      executable,
      spec: AGY_AGENT,
      onSetup: (setup, info) => this.onSetup(setup, info, executable),
      ...(this.options.startTimeoutMs ? { startTimeoutMs: this.options.startTimeoutMs } : {}),
      ...(this.options.interruptTimeoutMs
        ? { interruptTimeoutMs: this.options.interruptTimeoutMs }
        : {}),
    });
    try {
      await session.start();
    } catch (error) {
      await session.close();
      throw signInError(error);
    }
    return session;
  }

  private onSetup(setup: AcpSessionSetup, info: AcpInitializeResult, exe: ResolvedCommand): void {
    this.info = info;
    const modes = modeIds(setup);
    if (modes.length) this.planListed = modes.includes(AGY_AGENT.modes.plan ?? "plan");
    const reported = modelsOf(setup);
    if (reported?.models.length) {
      this.catalog.set(agyModelInfos(reported.models));
      this.freshness.confirm(executableFingerprint(exe));
    }
  }

  private async probe(exe: ResolvedCommand): Promise<AgyProbe> {
    const result = await probeAgy(exe, {
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
    });
    if (result.info) this.info = result.info;
    return result;
  }

  private async loadModels(exe: ResolvedCommand): Promise<AgyModelsFetchResult> {
    const result = await fetchAgyModels(exe, {
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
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
