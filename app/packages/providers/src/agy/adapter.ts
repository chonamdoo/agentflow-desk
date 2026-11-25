import type {
  ModelInfo,
  ProviderCapabilities,
  ProviderStatus,
  SessionOptions,
} from "@codeden/contracts";
import type { AcpAgentSpec } from "../acp/extensions";
import {
  type ProviderAdapter,
  type ProviderSession,
  ProviderSessionError,
  type RefreshModelsOptions,
} from "../adapter";
import { ModelCatalog } from "../models";
import type { ResolvedCommand } from "../util/exec";
import type { LocateOptions } from "../util/locate";
import { detectAgy } from "./detect";
import { fallbackAgyModels } from "./models";
import { AGY_ACP_ARGS, AGY_EXTERNAL_ONLY_MESSAGE } from "./probe";

export const AGY_PROVIDER_ID = "agy";

export const AGY_AGENT: AcpAgentSpec = {
  label: "Antigravity (agy)",
  args: AGY_ACP_ARGS,
  modes: { agent: "default", plan: "plan" },
};

const EXTERNAL_ONLY_CAPABILITIES: ProviderCapabilities = {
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
  oneShot: false,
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

  constructor(private readonly options: AgyAdapterOptions = {}) {}

  async detect(): Promise<ProviderStatus> {
    return detectAgy({
      ...(this.options.executable ? { executable: this.options.executable } : {}),
      ...(this.options.locate ? { locate: this.options.locate } : {}),
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
    });
  }

  capabilities(): ProviderCapabilities {
    return { ...EXTERNAL_ONLY_CAPABILITIES };
  }

  models(): ModelInfo[] {
    return this.catalog.list();
  }

  async refreshModels(_opts: RefreshModelsOptions = {}): Promise<void> {}

  onModelsChanged(listener: () => void): () => void {
    return this.catalog.subscribe(listener);
  }

  async openSession(_opts: SessionOptions): Promise<ProviderSession> {
    throw new ProviderSessionError("unsupported", AGY_EXTERNAL_ONLY_MESSAGE, "setup");
  }
}
