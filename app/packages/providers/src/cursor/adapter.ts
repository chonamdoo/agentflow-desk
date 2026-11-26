import type { ModelInfo, ProviderCapabilities, ProviderStatus } from "@codeden/contracts";
import type { AcpModel } from "../acp/config";
import type { AcpAgentSpec } from "../acp/extensions";
import { AcpFlavorAdapter, type AcpSessionLaunch } from "../acp/flavor-adapter";
import type { DetectOptions, RefreshModelsOptions } from "../adapter";
import { executableFingerprint, ModelFreshness } from "../freshness";
import type { ResolvedCommand } from "../util/exec";
import type { LocateOptions } from "../util/locate";
import { cursorAllowListNotice } from "./allow-list";
import { cursorAuthGuard, detectCursor, findCursor } from "./detect";
import { cursorExtensions } from "./extensions";
import { cursorModelInfos, fallbackCursorModels } from "./models";
import { type CursorProbe, probeCursor } from "./probe";

export const CURSOR_PROVIDER_ID = "cursor";

export const CURSOR_AGENT: AcpAgentSpec = {
  label: "Cursor",
  args: ["acp"],
  authMethod: "cursor_login",
  authGuard: (exe) => cursorAuthGuard(exe),
  modes: { agent: "agent", plan: "plan", readOnly: "ask" },
  extensions: cursorExtensions,
  allowListNotice: cursorAllowListNotice,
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

export interface CursorAdapterOptions {
  executable?: ResolvedCommand;
  locate?: LocateOptions;
  probeTimeoutMs?: number;
  startTimeoutMs?: number;
  interruptTimeoutMs?: number;
  envAllowKeys?: readonly string[];
  envStripKeys?: readonly string[];
}

export class CursorAdapter extends AcpFlavorAdapter {
  private readonly freshness = new ModelFreshness();
  private listed = false;
  private signedIn: boolean | undefined;
  private found: ResolvedCommand | undefined;
  private probing: Promise<CursorProbe> | undefined;

  constructor(private readonly options: CursorAdapterOptions = {}) {
    super({
      id: CURSOR_PROVIDER_ID,
      displayName: "Cursor",
      baseCapabilities: BASE_CAPABILITIES,
      fallbackModels: fallbackCursorModels(),
      planModeId: CURSOR_AGENT.modes.plan ?? "plan",
      ...(options.startTimeoutMs ? { startTimeoutMs: options.startTimeoutMs } : {}),
      ...(options.interruptTimeoutMs ? { interruptTimeoutMs: options.interruptTimeoutMs } : {}),
    });
  }

  private async executable(): Promise<ResolvedCommand | undefined> {
    if (this.options.executable) return this.options.executable;
    if (this.found) return this.found;
    const lookup = await findCursor({
      ...(this.options.locate ? { locate: this.options.locate } : {}),
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
    });
    this.found ??= lookup.command;
    return this.found;
  }

  async detect(opts?: DetectOptions): Promise<ProviderStatus> {
    this.found = undefined;
    const allowKeys = [
      ...(this.options.envAllowKeys ?? []),
      ...(opts?.env?.CURSOR_API_KEY ? ["CURSOR_API_KEY"] : []),
    ];
    return detectCursor({
      ...(this.options.executable ? { executable: this.options.executable } : {}),
      ...(this.options.locate ? { locate: this.options.locate } : {}),
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      ...(allowKeys.length > 0 ? { envAllowKeys: allowKeys } : {}),
      ...(this.options.envStripKeys ? { envStripKeys: this.options.envStripKeys } : {}),
      ...(opts?.env ? { env: { ...process.env, ...opts.env } } : {}),
      probe: (exe, signedIn) => {
        this.found = exe;
        this.signedIn = signedIn;
        return this.probe(exe);
      },
    });
  }

  async refreshModels(opts: RefreshModelsOptions = {}): Promise<void> {
    const exe = await this.executable();
    if (!exe) return;
    if (
      opts.maxAgeMs !== undefined &&
      !this.probing &&
      this.freshness.isFresh(executableFingerprint(exe), opts.maxAgeMs)
    ) {
      return;
    }
    await this.probe(exe).catch(() => undefined);
  }

  protected async resolveSessionLaunch(): Promise<AcpSessionLaunch> {
    const executable = await this.executable();
    if (!executable) {
      throw new Error(
        "The Cursor CLI is not installed (no `cursor-agent`, or `agent` from Cursor)",
      );
    }
    return {
      executable,
      spec: {
        ...CURSOR_AGENT,
        ...(this.options.envAllowKeys ? { envAllowKeys: this.options.envAllowKeys } : {}),
        ...(this.options.envStripKeys ? { envStripKeys: this.options.envStripKeys } : {}),
      },
    };
  }

  protected override toModelInfos(models: readonly AcpModel[]): ModelInfo[] {
    return cursorModelInfos(models);
  }

  protected override onModelsUpdated(_models: ModelInfo[], executable: ResolvedCommand): void {
    this.listed = true;
    this.freshness.confirm(executableFingerprint(executable));
  }

  private probe(exe: ResolvedCommand): Promise<CursorProbe> {
    this.probing ??= probeCursor(exe, {
      ...(this.signedIn !== undefined ? { signedIn: this.signedIn } : {}),
      ...(this.options.probeTimeoutMs ? { timeoutMs: this.options.probeTimeoutMs } : {}),
      ...(this.options.envAllowKeys ? { envAllowKeys: this.options.envAllowKeys } : {}),
      ...(this.options.envStripKeys ? { envStripKeys: this.options.envStripKeys } : {}),
    })
      .then((result) => {
        this.recordInitializeInfo(result.info);
        if (result.models.length) this.setModels(cursorModelInfos(result.models), exe);
        else if (!this.listed) {
          this.catalog.set(
            fallbackCursorModels(
              result.acp ? "Cursor listed no models yet." : "Cursor's ACP server did not start.",
            ),
          );
        }
        return result;
      })
      .finally(() => {
        this.probing = undefined;
      });
    return this.probing;
  }

  private setModels(models: ModelInfo[], from: ResolvedCommand): void {
    this.listed = true;
    this.freshness.confirm(executableFingerprint(from));
    this.catalog.set(models);
  }
}
