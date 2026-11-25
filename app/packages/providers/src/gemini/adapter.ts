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
import { ProviderSessionError } from "../adapter";
import type { ResolvedCommand } from "../util/exec";
import { ensureLocated, type LocateOptions } from "../util/locate";
import { geminiSessionArgs, writeGeminiAdminPolicies } from "./admin-policy";
import { geminiAllowListNotice } from "./allow-list";
import {
  detectGemini,
  GEMINI_MIN_VERSION,
  GEMINI_UPGRADE_COMMAND,
  geminiTooOldMessage,
  isSupportedGeminiVersion,
} from "./detect";
import { geminiExtensions } from "./extensions";
import { fallbackGeminiModels, geminiModelInfos } from "./models";
import { GEMINI_ACP_ARGS, type GeminiProbe, probeGemini } from "./probe";

export const GEMINI_PROVIDER_ID = "gemini";

export const GEMINI_AGENT: AcpAgentSpec = {
  label: "Gemini CLI",
  args: GEMINI_ACP_ARGS,
  modes: { agent: "default", plan: "plan" },
  extensions: geminiExtensions,
  allowListNotice: geminiAllowListNotice,
};

const BASE_CAPABILITIES: ProviderCapabilities = {
  resume: true,
  steer: false,
  interrupt: true,
  approvals: true,
  userQuestions: false,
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
};

export interface GeminiAdapterOptions {
  executable?: ResolvedCommand;
  locate?: LocateOptions;
  probeTimeoutMs?: number;
  startTimeoutMs?: number;
  interruptTimeoutMs?: number;
  envAllowKeys?: readonly string[];
  envStripKeys?: readonly string[];
}

export class GeminiAdapter extends AcpFlavorAdapter {
  constructor(private readonly options: GeminiAdapterOptions = {}) {
    super({
      id: GEMINI_PROVIDER_ID,
      displayName: "Gemini CLI",
      baseCapabilities: BASE_CAPABILITIES,
      fallbackModels: fallbackGeminiModels(),
      allowAfScope: false,
      planModeId: GEMINI_AGENT.modes.plan ?? "plan",
      ...(options.startTimeoutMs ? { startTimeoutMs: options.startTimeoutMs } : {}),
      ...(options.interruptTimeoutMs ? { interruptTimeoutMs: options.interruptTimeoutMs } : {}),
    });
  }

  private async executable(): Promise<{ command: ResolvedCommand; version: string | null }> {
    if (this.options.executable) return { command: this.options.executable, version: null };
    const lookup = await ensureLocated("gemini", GEMINI_MIN_VERSION, {
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      minVersion: GEMINI_MIN_VERSION,
      ...this.options.locate,
    });
    if (!lookup.command) throw new Error("Gemini CLI is not installed (no `gemini` on PATH)");
    return { command: lookup.command, version: lookup.version };
  }

  async detect(): Promise<ProviderStatus> {
    return detectGemini({
      ...(this.options.executable ? { executable: this.options.executable } : {}),
      ...(this.options.locate ? { locate: this.options.locate } : {}),
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      ...(this.options.envAllowKeys ? { envAllowKeys: this.options.envAllowKeys } : {}),
      ...(this.options.envStripKeys ? { envStripKeys: this.options.envStripKeys } : {}),
      probe: (exe) => this.probe(exe),
    });
  }

  protected async resolveSessionLaunch(opts: SessionOptions): Promise<AcpSessionLaunch> {
    const { command, version } = await this.executable();
    if (version && !isSupportedGeminiVersion(version)) {
      throw new ProviderSessionError(
        "version_unsupported",
        `${geminiTooOldMessage(version)}. Update it with \`${GEMINI_UPGRADE_COMMAND}\`.`,
        "setup",
      );
    }
    const policies = writeGeminiAdminPolicies(opts.codedenHome, { cwd: opts.cwd });
    return {
      executable: command,
      spec: {
        ...GEMINI_AGENT,
        args: geminiSessionArgs(GEMINI_AGENT.args, policies),
        ...(this.options.envAllowKeys ? { envAllowKeys: this.options.envAllowKeys } : {}),
        ...(this.options.envStripKeys ? { envStripKeys: this.options.envStripKeys } : {}),
      },
    };
  }

  protected override toModelInfos(models: readonly AcpModel[]): ModelInfo[] {
    return geminiModelInfos(models);
  }

  protected override mapStartError(error: unknown): unknown {
    return signInError(error);
  }

  private async probe(exe: ResolvedCommand): Promise<GeminiProbe> {
    const result = await probeGemini(exe, {
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      ...(this.options.envAllowKeys ? { envAllowKeys: this.options.envAllowKeys } : {}),
      ...(this.options.envStripKeys ? { envStripKeys: this.options.envStripKeys } : {}),
    });
    this.recordInitializeInfo(result.info);
    return result;
  }
}

function signInError(error: unknown): unknown {
  if (classifyAcpError(error) !== "auth") return error;
  const message = error instanceof Error ? error.message : String(error);
  return new ProviderSessionError(
    "not_logged_in",
    `Gemini CLI is not signed in (${message.replace(/\.$/, "")}). Run \`gemini\` and sign in with Google, or set GEMINI_API_KEY.`,
    "auth",
  );
}
