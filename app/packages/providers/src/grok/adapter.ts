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
import { type DetectOptions, ProviderSessionError } from "../adapter";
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
  oneShot: true,
};

export interface GrokAdapterOptions {
  executable?: ResolvedCommand;
  locate?: LocateOptions;
  probeTimeoutMs?: number;
  startTimeoutMs?: number;
  interruptTimeoutMs?: number;
  xaiApiKey?: string;
}

export class GrokAdapter extends AcpFlavorAdapter {
  private found: ResolvedCommand | undefined;

  constructor(private readonly options: GrokAdapterOptions = {}) {
    super({
      id: GROK_PROVIDER_ID,
      displayName: "Grok",
      baseCapabilities: BASE_CAPABILITIES,
      fallbackModels: fallbackGrokModels(),
      planModeId: GROK_AGENT.modes.plan ?? "plan",
      ...(options.startTimeoutMs ? { startTimeoutMs: options.startTimeoutMs } : {}),
      ...(options.interruptTimeoutMs ? { interruptTimeoutMs: options.interruptTimeoutMs } : {}),
    });
  }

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

  async detect(opts?: DetectOptions): Promise<ProviderStatus> {
    this.found = undefined;
    const xaiApiKey = opts?.env?.[XAI_API_KEY_ENV] ?? this.options.xaiApiKey;
    return detectGrok({
      ...(this.options.executable ? { executable: this.options.executable } : {}),
      ...(this.options.locate ? { locate: this.options.locate } : {}),
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      ...(xaiApiKey ? { xaiApiKey } : {}),
      ...(opts?.env ? { env: { ...process.env, ...opts.env } } : {}),
      probe: (exe) => {
        this.found = exe;
        return this.probe(exe);
      },
    });
  }

  protected async resolveSessionLaunch(opts: SessionOptions): Promise<AcpSessionLaunch> {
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
    const sessionOptions = buildGrokSessionOptions(opts, authMethod, explicitApiKey);
    const spec: AcpAgentSpec = { ...GROK_AGENT, authMethod };
    return {
      executable,
      spec,
      sessionOptions,
      mapStartError: (error) => sanitizeGrokSessionError(error, explicitApiKey),
    };
  }

  protected override toModelInfos(models: readonly AcpModel[]): ModelInfo[] {
    return grokModelInfos(models);
  }

  private async probe(exe: ResolvedCommand): Promise<GrokProbe> {
    const result = await probeGrok(exe, {
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
    });
    this.recordInitializeInfo(result.info);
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
