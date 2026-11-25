import type {
  ModelInfo,
  ProviderCapabilities,
  ProviderStatus,
  SessionOptions,
} from "@codeden/contracts";
import { agentCan, modeIds, modelsOf } from "../acp/config";
import { classifyAcpError } from "../acp/errors";
import type { AcpAgentSpec } from "../acp/extensions";
import type { AcpInitializeResult, AcpSessionSetup } from "../acp/protocol";
import { AcpSession } from "../acp/session";
import { type ProviderAdapter, type ProviderSession, ProviderSessionError } from "../adapter";
import { ModelCatalog } from "../models";
import type { ResolvedCommand } from "../util/exec";
import { findExecutable, type LocateOptions } from "../util/locate";
import { detectGrok, GROK_LOGIN_COMMAND, resolveGrokAuthMethod, XAI_API_KEY_ENV } from "./detect";
import { grokExtensions } from "./extensions";
import { fallbackGrokModels, grokModelInfos } from "./models";
import {
  GROK_ACP_ARGS,
  GROK_AUTH_METHOD_API_KEY,
  GROK_AUTH_METHOD_CACHED,
  type GrokProbe,
  probeGrok,
  scrubGrokSecrets,
} from "./probe";

export const GROK_PROVIDER_ID = "grok";

export const GROK_AGENT: AcpAgentSpec = {
  label: "Grok",
  args: GROK_ACP_ARGS,
  authMethod: GROK_AUTH_METHOD_CACHED,
  modes: { agent: "default", plan: "plan" },
  extensions: grokExtensions,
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
  images: false,
  planMode: true,
  reasoningEffort: false,
  mcp: true,
  skills: false,
  liveAutonomy: true,
  readOnly: true,
};

export interface GrokAdapterOptions {
  executable?: ResolvedCommand;
  locate?: LocateOptions;
  probeTimeoutMs?: number;
  startTimeoutMs?: number;
  interruptTimeoutMs?: number;
  xaiApiKey?: string;
}

export class GrokAdapter implements ProviderAdapter {
  readonly id = GROK_PROVIDER_ID;
  readonly displayName = "Grok";
  private readonly catalog = new ModelCatalog(fallbackGrokModels());
  private info: AcpInitializeResult | undefined;
  private planListed: boolean | undefined;
  private found: ResolvedCommand | undefined;

  constructor(private readonly options: GrokAdapterOptions = {}) {}

  private async executable(): Promise<ResolvedCommand | undefined> {
    if (this.options.executable) return this.options.executable;
    if (this.found) return this.found;
    const lookup = await findExecutable("grok", {
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      ...this.options.locate,
    });
    this.found ??= lookup.command;
    return this.found;
  }

  async detect(): Promise<ProviderStatus> {
    this.found = undefined;
    return detectGrok({
      ...(this.options.executable ? { executable: this.options.executable } : {}),
      ...(this.options.locate ? { locate: this.options.locate } : {}),
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      ...(this.options.xaiApiKey ? { xaiApiKey: this.options.xaiApiKey } : {}),
      probe: (exe) => {
        this.found = exe;
        return this.probe(exe);
      },
    });
  }

  capabilities(): ProviderCapabilities {
    const info = this.info;
    const caps = info?.agentCapabilities;
    return {
      ...BASE_CAPABILITIES,
      ...(info && caps
        ? {
            resume: caps.loadSession === true,
            images: caps.promptCapabilities?.image === true,
            mcp: caps.mcpCapabilities?.http === true,
            subagents: agentCan(info, "subagents"),
          }
        : {}),
      ...(this.planListed === false ? { planMode: false } : {}),
    };
  }

  models(): ModelInfo[] {
    return this.catalog.list();
  }

  onModelsChanged(listener: () => void): () => void {
    return this.catalog.subscribe(listener);
  }

  async openSession(opts: SessionOptions): Promise<ProviderSession> {
    if (opts.afScope) {
      throw new ProviderSessionError(
        "unsupported",
        "Grok does not support scoped af execution (unscoped provider).",
        "setup",
      );
    }
    const executable = await this.executable();
    if (!executable) {
      throw new ProviderSessionError(
        "not_installed",
        "Grok CLI is not installed (no `grok` on PATH).",
        "setup",
      );
    }
    const explicitApiKey =
      opts.env?.[XAI_API_KEY_ENV]?.trim() || this.options.xaiApiKey?.trim() || undefined;
    const authMethod = resolveGrokAuthMethod({
      ...(this.options.xaiApiKey ? { xaiApiKey: this.options.xaiApiKey } : {}),
      ...(opts.env ? { sessionEnv: opts.env } : {}),
    });
    const sessionOpts = buildGrokSessionOptions(opts, authMethod, explicitApiKey);
    const spec: AcpAgentSpec = { ...GROK_AGENT, authMethod };
    const session = new AcpSession(sessionOpts, {
      executable,
      spec,
      onSetup: (setup, info) => this.onSetup(setup, info),
      ...(this.options.startTimeoutMs ? { startTimeoutMs: this.options.startTimeoutMs } : {}),
      ...(this.options.interruptTimeoutMs
        ? { interruptTimeoutMs: this.options.interruptTimeoutMs }
        : {}),
    });
    try {
      await session.start();
    } catch (error) {
      await session.close();
      throw sanitizeGrokSessionError(error, explicitApiKey);
    }
    return session;
  }

  private onSetup(setup: AcpSessionSetup, info: AcpInitializeResult): void {
    this.info = info;
    const modes = modeIds(setup);
    if (modes.length > 0) {
      this.planListed = modes.includes(GROK_AGENT.modes.plan ?? "plan");
    }
    const reported = modelsOf(setup);
    if (reported?.models.length) {
      this.catalog.set(grokModelInfos(reported.models));
    }
  }

  private async probe(exe: ResolvedCommand): Promise<GrokProbe> {
    const result = await probeGrok(exe, {
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
    });
    if (result.info) this.info = result.info;
    return result;
  }
}

function buildGrokSessionOptions(
  opts: SessionOptions,
  authMethod: string,
  explicitApiKey?: string,
): SessionOptions {
  if (authMethod === GROK_AUTH_METHOD_API_KEY && explicitApiKey) {
    return { ...opts, env: { ...opts.env, [XAI_API_KEY_ENV]: explicitApiKey } };
  }
  if (opts.env && XAI_API_KEY_ENV in opts.env) {
    const cleaned = { ...opts.env };
    delete cleaned[XAI_API_KEY_ENV];
    return { ...opts, env: cleaned };
  }
  return opts;
}

function sanitizeGrokSessionError(error: unknown, explicitApiKey?: string): unknown {
  const secrets = explicitApiKey ? [explicitApiKey] : [];
  const rawMessage = error instanceof Error ? error.message : String(error);
  const safeMessage = scrubGrokSecrets(rawMessage, secrets);
  if (classifyAcpError(error) === "auth") {
    return new ProviderSessionError(
      "not_logged_in",
      `Grok CLI is not signed in (${safeMessage.replace(/\.$/, "")}). Run \`${GROK_LOGIN_COMMAND}\`, or opt in with ${XAI_API_KEY_ENV}.`,
      "auth",
    );
  }
  if (error instanceof ProviderSessionError) {
    return new ProviderSessionError(error.code, safeMessage, error.kind);
  }
  return new Error(safeMessage);
}
