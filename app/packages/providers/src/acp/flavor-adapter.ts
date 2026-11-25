import type {
  ModelInfo,
  ProviderCapabilities,
  ProviderStatus,
  SessionOptions,
} from "@codeden/contracts";
import type { ProviderAdapter, ProviderSession } from "../adapter";
import { ModelCatalog } from "../models";
import type { ResolvedCommand } from "../util/exec";
import { assertScopeSupported, scopeTierForProvider } from "../util/execution-envelope";
import { DEFAULT_MODEL_ID } from "../util/model";
import { type AcpModel, agentCan, modeIds, modelsOf } from "./config";
import type { AcpAgentSpec } from "./extensions";
import type { AcpInitializeResult, AcpSessionSetup } from "./protocol";
import { AcpSession } from "./session";
import type { AcpResumeMethod } from "./setup";

export interface AcpFlavorAdapterOptions {
  readonly id: string;
  readonly displayName: string;
  readonly baseCapabilities: ProviderCapabilities;
  readonly fallbackModels: ModelInfo[];
  readonly resumeMethod?: AcpResumeMethod;
  readonly planModeId?: string;
  readonly startTimeoutMs?: number;
  readonly interruptTimeoutMs?: number;
}

export interface AcpSessionLaunch {
  readonly executable: ResolvedCommand;
  readonly spec: AcpAgentSpec;
  readonly sessionOptions?: SessionOptions;
  readonly mapStartError?: (error: unknown) => unknown;
}

export abstract class AcpFlavorAdapter implements ProviderAdapter {
  readonly id: string;
  readonly displayName: string;
  protected readonly catalog: ModelCatalog;
  protected readonly baseCapabilities: ProviderCapabilities;
  protected readonly resumeMethod: AcpResumeMethod | undefined;
  protected readonly planModeId: string | undefined;
  protected readonly startTimeoutMs: number | undefined;
  protected readonly interruptTimeoutMs: number | undefined;
  protected info: AcpInitializeResult | undefined;
  protected planListed: boolean | undefined;

  protected constructor(config: AcpFlavorAdapterOptions) {
    this.id = config.id;
    this.displayName = config.displayName;
    this.baseCapabilities = config.baseCapabilities;
    this.catalog = new ModelCatalog(config.fallbackModels);
    this.resumeMethod = config.resumeMethod;
    this.planModeId = config.planModeId;
    this.startTimeoutMs = config.startTimeoutMs;
    this.interruptTimeoutMs = config.interruptTimeoutMs;
  }

  abstract detect(): Promise<ProviderStatus>;

  protected abstract resolveSessionLaunch(opts: SessionOptions): Promise<AcpSessionLaunch>;

  capabilities(): ProviderCapabilities {
    const info = this.info;
    const caps = info?.agentCapabilities;
    return {
      ...this.baseCapabilities,
      ...(info && caps
        ? {
            resume:
              caps.loadSession === true ||
              (this.resumeMethod === "resume" && Boolean(caps.sessionCapabilities?.resume)),
            images: caps.promptCapabilities?.image === true,
            mcp: caps.mcpCapabilities?.http === true,
            subagents: agentCan(info, "subagents"),
          }
        : {}),
      ...(this.planModeId && this.planListed !== undefined ? { planMode: this.planListed } : {}),
    };
  }

  models(): ModelInfo[] {
    return this.catalog.list();
  }

  onModelsChanged(listener: () => void): () => void {
    return this.catalog.subscribe(listener);
  }

  async openSession(opts: SessionOptions): Promise<ProviderSession> {
    assertScopeSupported(this.id, scopeTierForProvider(this.id), opts.afScope);
    const launch = await this.resolveSessionLaunch(opts);
    const session = new AcpSession(launch.sessionOptions ?? opts, {
      providerId: this.id,
      executable: launch.executable,
      spec: launch.spec,
      onSetup: (setup, info) => this.onSetup(setup, info, launch.executable),
      ...(this.startTimeoutMs ? { startTimeoutMs: this.startTimeoutMs } : {}),
      ...(this.interruptTimeoutMs ? { interruptTimeoutMs: this.interruptTimeoutMs } : {}),
    });
    try {
      await session.start();
    } catch (error) {
      await session.close();
      throw launch.mapStartError ? launch.mapStartError(error) : this.mapStartError(error);
    }
    return session;
  }

  protected toModelInfos(models: readonly AcpModel[]): ModelInfo[] {
    const seen = new Set<string>();
    const out: ModelInfo[] = [
      {
        id: DEFAULT_MODEL_ID,
        label: "Default",
        description: `The model selected in ${this.displayName}`,
        efforts: [],
        isDefault: true,
      },
    ];
    for (const model of models) {
      if (!model.id || model.id === DEFAULT_MODEL_ID || seen.has(model.id)) continue;
      seen.add(model.id);
      out.push({
        id: model.id,
        label: model.name || model.id,
        ...(model.description ? { description: model.description } : {}),
        efforts: [],
      });
    }
    return out;
  }

  protected onSetup(
    setup: AcpSessionSetup,
    info: AcpInitializeResult,
    executable: ResolvedCommand,
  ): void {
    this.info = info;
    if (this.planModeId) {
      const modes = modeIds(setup);
      if (modes.length) this.planListed = modes.includes(this.planModeId);
    }
    const reported = modelsOf(setup);
    if (reported?.models.length) {
      const next = this.toModelInfos(reported.models);
      this.catalog.set(next);
      this.onModelsUpdated(next, executable);
    }
  }

  protected onModelsUpdated(_models: ModelInfo[], _executable: ResolvedCommand): void {}

  protected mapStartError(error: unknown): unknown {
    return error;
  }

  protected recordInitializeInfo(info: AcpInitializeResult | undefined): void {
    if (info) this.info = info;
  }
}
