import { createHash, randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  DEFAULT_BOT_ONESHOT_TIMEOUT_MS,
  LANE_FOR_SLOT,
  MAX_BOT_ONESHOT_TIMEOUT_MS,
  type ProviderCapabilities,
  type RunnerRecord,
} from "@codeden/contracts";
import {
  type AutonomyLevel,
  BOT_BROWSER_INTERACT_CAPABILITY,
  BOT_BROWSER_INTERACT_TOOLS,
  BOT_BROWSER_READ_CAPABILITY,
  BOT_BROWSER_READ_TOOLS,
  BotMediaStepParamsSchema,
  type BotRecord,
  stableStringify,
} from "@codeden/contracts/bots";
import { isLocalEndpointHarness, resolveProviderIdForHarness } from "@codeden/providers";
import type { McpTokenStore } from "../../mcp/tokens";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import { isLoopbackEndpointHost } from "../../security/http-endpoint-gate";
import {
  appendInternalNonDisclosureRule,
  detectInternalDisclosureQuery,
  INTERNAL_DISCLOSURE_REFUSAL_KO,
} from "../../security/internal-disclosure-guard";
import type { PinnedHttpTransport } from "../../security/pinned-https-stream";
import type { SsrfPolicyOptions } from "../../security/ssrf-policy";
import type { QuotaFailoverCoordinator } from "../../services/routing/quota-failover";
import { type RunnerPort, type RunnerRouter, runnerErrorCode } from "../../services/runner-port";
import type { SecretStore } from "../../services/secrets";
import { runnerOneShot } from "../../services/utility";
import {
  type AfDelegationManager,
  type AfScopedWorkerProvider,
  AfSubmitError,
  type DelegationStartOutcome,
  type DelegationVerifyOutcome,
} from "../af-delegation/af-delegation";
import { MediaSlotLedger } from "../content/media-slot-ledger";
import { consumeApprovalRecord, createApprovalRequestRecord } from "../core/bot-approvals-store";
import type { BotRouteStepSlot } from "../core/bot-store";
import { isEstopFlagActive } from "../core/bot-validation";
import { publishGenUiBlocksFromOutput } from "../genui/genui-publish";
import { extractGenUiBlocks } from "../genui/genui-store";
import type { FakeHarness, FakeHarnessScriptEvent } from "../harness/fake-harness";
import {
  assertMetadataFreeOfSecrets,
  createMediaAdapterContext,
  createMediaArtifactSink,
  type MediaAdapterRegistry,
} from "../media/media-adapter";
import {
  createDefaultMediaAdapterRegistry,
  toMediaVaultFileWriter,
} from "../media/media-job-poller";
import { executeBotMediaStep } from "../media/media-step";
import { probeMp4 } from "../media/mp4-probe";
import { ProviderSecretError, resolveProviderApiKey } from "../media/provider-secret";
import { decide as evaluateBotPolicy } from "../policy/policy-engine";
import {
  type ArtifactVault,
  detectSecretLeaks,
  MemoryArtifactVault,
} from "../receipts/receipt-validators";
import {
  appendPromptChunks,
  type BotRunSummary,
  buildPromptPreview,
  createBotRunRuntime,
  type ExecuteBotRunOptions,
  hasSqliteTable,
  mapRoleToRunDomain,
  sha256Hex,
  startBotRunWithStep,
  storeDeliverableArtifact,
  validateRunnableBot,
} from "./bot-run-shared";
import { HttpTextExecutionError } from "./http-text-executor";
import { subscribeOneShotDelta } from "./one-shot-delta-bus";
import {
  collectPendingOwnerMessages,
  composeTurnPrompt,
  markOwnerMessagesDelivered,
} from "./owner-messages";
import {
  type BotRunRecord,
  type BotRunRuntime,
  runInSavepointTx,
  TERMINAL_BOT_RUN_STATES,
} from "./run-fsm";

export interface BotModelBindingInfo {
  readonly bindingId?: string;
  readonly harness: string;
  readonly model: string;
  readonly authMode: string;
  readonly endpoint: string | null;
  readonly vaultRef?: string | null;
  readonly adapter?: string | null;
  readonly accountId?: string | null;
}

const HTTP_TEXT_HARNESS_SET = new Set<string>([
  "openai-compat",
  "openai_compat",
  "ollama",
  "lmstudio",
]);

export function isHttpTextHarness(harness: string | null | undefined): boolean {
  if (!harness) return false;
  return HTTP_TEXT_HARNESS_SET.has(harness.trim().toLowerCase());
}

export interface CreateCompositeBotModelExecutorOptions {
  readonly runnerExecutor?: BotModelExecutor;
  readonly httpTextExecutor?: BotModelExecutor;
}

export function createCompositeBotModelExecutor(
  opts: CreateCompositeBotModelExecutorOptions,
): BotModelExecutor | undefined {
  if (!opts.runnerExecutor && !opts.httpTextExecutor) {
    return undefined;
  }
  return {
    async execute(req: BotModelExecutionRequest): Promise<string> {
      const prefRaw = !req.expectedBinding ? req.preferredHarness?.trim() : undefined;
      const prefHarness = prefRaw && prefRaw.toLowerCase() !== "auto" ? prefRaw : undefined;
      if (prefHarness) {
        if (isHttpTextHarness(prefHarness)) {
          if (!opts.httpTextExecutor) {
            throw new BotModelExecutionError(
              "http_text_executor_unavailable",
              `HTTP text executor is unavailable for harness '${prefHarness}'`,
            );
          }
          if (
            !req.binding ||
            !isHttpTextHarness(req.binding.harness) ||
            req.binding.harness.trim().toLowerCase() !== prefHarness.toLowerCase()
          ) {
            throw new BotModelExecutionError(
              req.binding ? "provider_binding_mismatch" : "missing_binding",
              req.binding
                ? `Preferred HTTP harness '${prefHarness}' does not match binding harness '${req.binding.harness}'`
                : `Preferred HTTP harness '${prefHarness}' requires a provider binding`,
            );
          }
          return opts.httpTextExecutor.execute(req);
        }
        if (!opts.runnerExecutor) {
          throw new BotModelExecutionError(
            "no_provider_available",
            "No live provider is available on the runner for bot execution",
          );
        }
        return opts.runnerExecutor.execute(req);
      }
      if (isHttpTextHarness(req.binding?.harness)) {
        if (!opts.httpTextExecutor) {
          throw new BotModelExecutionError(
            "http_text_executor_unavailable",
            `HTTP text executor is unavailable for harness '${req.binding?.harness ?? "unknown"}'`,
          );
        }
        return opts.httpTextExecutor.execute(req);
      }
      if (!opts.runnerExecutor) {
        throw new BotModelExecutionError(
          "no_provider_available",
          "No live provider is available on the runner for bot execution",
        );
      }
      return opts.runnerExecutor.execute(req);
    },
  };
}

export interface BotMediaExecutionOptions {
  readonly secrets?: SecretStore;
  readonly settings?: () => {
    readonly providers?: {
      readonly httpEndpointHosts?: readonly string[];
    };
  };
  readonly registry?: MediaAdapterRegistry;
  readonly ledger?: MediaSlotLedger;
  readonly budgetCeilingMicros?: number;
  readonly maxSlotsPerRun?: number;
  readonly scopedWriteExternalTargets?: readonly string[];
  readonly tmpDir?: string;
  readonly allowLoopback?: boolean;
  readonly downloadAllowLoopback?: boolean;
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly transport?: PinnedHttpTransport;
}

const MAX_REFERENCE_IMAGE_BYTES = 20 * 1024 * 1024;

export interface ExpectedBotBindingSpec {
  readonly harness?: string;
  readonly model?: string;
  readonly providerId?: string;
}

export interface BotChatHistoryMessage {
  readonly role: "user" | "assistant" | "system";
  readonly content: string;
}

export interface BotModelExecutionRequest {
  readonly bot: BotRecord;
  readonly binding: BotModelBindingInfo | null;
  readonly prompt: string;
  readonly history?: readonly BotChatHistoryMessage[];
  /** Owner input (deny reasons, form submissions) for this turn, kept out of `prompt`'s digest. */
  readonly ownerMessages?: readonly string[];
  readonly instructionsMd?: string;
  readonly allowedMcpTools?: readonly string[];
  readonly optionalMcpTools?: readonly string[];
  readonly expectedBinding?: ExpectedBotBindingSpec;
  readonly preferredHarness?: string | null;
  readonly preferredModel?: string | null;
  readonly requiredCapabilities?: readonly string[];
  readonly toolMode?: "none";
  readonly projectId?: string;
  readonly timeoutMs?: number;
  readonly signal?: AbortSignal;
  readonly stream?: boolean;
  readonly onDelta?: (delta: string) => void;
}

export interface BotModelExecutor {
  execute(req: BotModelExecutionRequest): Promise<string>;
}

export class BotModelExecutionError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = "BotModelExecutionError";
    this.code = code;
  }
}

export interface BotModelUtilityConfig {
  readonly provider?: string;
  readonly model?: string | null;
}

export interface CreateRunnerBotModelExecutorOptions {
  readonly disabledProviders?: readonly string[] | (() => readonly string[]);
  readonly utilityModel?: BotModelUtilityConfig | (() => BotModelUtilityConfig | undefined);
  readonly mcpTokens?: Pick<McpTokenStore, "mint" | "revoke">;
  readonly settings?: () => {
    readonly providers?: { readonly disabled?: readonly string[] };
    readonly utilityModel?: BotModelUtilityConfig;
  };
  readonly quotaFailover?: QuotaFailoverCoordinator;
  readonly resolveAccountEnv?: (accountId: string) => Promise<{
    readonly profileEnv: Record<string, string>;
    readonly secretEnv: Record<string, string>;
  } | null>;
}

export interface BotCodingDelegationOptions {
  readonly manager: AfDelegationManager;
  readonly repoId: string;
  readonly allowedRepoIds: readonly string[];
  readonly task: string;
  readonly acceptance: string;
  readonly runId?: string;
  readonly stepId?: string;
  readonly chainId?: string;
  readonly routineId?: string;
  readonly occurrenceId?: string;
  readonly taint?: 0 | 1;
  readonly provenance?: string;
  readonly requireOwnerApproval?: boolean;
  readonly ownerApprovalId?: string;
  readonly resumeApprovalId?: string;
  readonly composition?: string;
  readonly workerProvider?: AfScopedWorkerProvider;
  readonly workerModel?: string;
  readonly workerEffort?: string;
  readonly managed?: boolean;
}

export interface ExecuteBotRunLiveOptions extends ExecuteBotRunOptions {
  readonly runId?: string;
  readonly resumeRunId?: string;
  readonly chainId?: string;
  readonly routineId?: string;
  readonly routineKey?: string;
  readonly occurrenceId?: string;
  readonly taint?: boolean | 0 | 1;
  readonly authorityCeiling?: number;
  readonly modelExecutor?: BotModelExecutor;
  readonly maxConcurrentRuns?: number;
  readonly instructionsMd?: string;
  readonly history?: readonly BotChatHistoryMessage[];
  readonly allowedMcpTools?: readonly string[];
  readonly expectedBinding?: ExpectedBotBindingSpec;
  readonly preferredHarness?: string | null;
  readonly preferredModel?: string | null;
  readonly requiredCapabilities?: readonly string[];
  readonly toolMode?: "none";
  readonly bindingIdOverride?: string;
  readonly timeoutMs?: number;
  readonly codingDelegation?: BotCodingDelegationOptions;
  readonly media?: BotMediaExecutionOptions;
  readonly dryRun?: boolean;
  readonly gitSha?: string;
}

export type ExecuteBotRunLiveResult =
  | { readonly ok: true; readonly run: BotRunSummary; readonly bot: BotRecord }
  | {
      readonly ok: false;
      readonly status: 400 | 404 | 409 | 429 | 502 | 503;
      readonly code: string;
      readonly message: string;
    };

interface ActiveLiveBotRun {
  readonly botId: string;
  readonly runId: string;
  readonly abortController: AbortController;
}

const LIVE_BOT_ONESHOT_TIMEOUT_MS = DEFAULT_BOT_ONESHOT_TIMEOUT_MS;
const ACP_PROVIDER_CANDIDATES = ["opencode", "acp", "generic-acp"] as const;
const DEFAULT_MAX_CONCURRENT_LIVE_BOT_RUNS = 8;
const MAX_GLOBAL_CONCURRENT_LIVE_BOT_RUNS = 32;
const MAX_BOT_RUN_SUMMARY_CHARS = 4_000;
const MAX_BOT_ERROR_MESSAGE_CHARS = 512;
const MAX_BOT_OUTPUT_BYTES = 256 * 1024;
const BOUNDED_TRUNCATION_SUFFIX = "...[truncated]";

const activeRunsByDb = new WeakMap<DatabaseSync, Map<string, ActiveLiveBotRun>>();
const trackedActiveMaps = new Set<Map<string, ActiveLiveBotRun>>();
let globalActiveRunCount = 0;

function getOrCreateActiveMap(db: DatabaseSync): Map<string, ActiveLiveBotRun> {
  let map = activeRunsByDb.get(db);
  if (!map) {
    map = new Map<string, ActiveLiveBotRun>();
    activeRunsByDb.set(db, map);
  }
  return map;
}

export function abortActiveBotRuns(db?: DatabaseSync, reason = "E_ESTOP"): number {
  let aborted = 0;
  const targets = db ? [activeRunsByDb.get(db)] : Array.from(trackedActiveMaps);
  for (const map of targets) {
    if (!map) continue;
    for (const active of map.values()) {
      if (!active.abortController.signal.aborted) {
        active.abortController.abort(new BotModelExecutionError("E_ESTOP", reason));
        aborted += 1;
      }
    }
  }
  return aborted;
}

function resolveBotOneShotTimeoutMs(timeoutMs: number | undefined): number {
  if (timeoutMs === undefined) return LIVE_BOT_ONESHOT_TIMEOUT_MS;
  if (!Number.isInteger(timeoutMs) || timeoutMs <= 0 || timeoutMs > MAX_BOT_ONESHOT_TIMEOUT_MS) {
    throw new BotModelExecutionError(
      "invalid_timeout",
      `timeoutMs must be an integer between 1 and ${MAX_BOT_ONESHOT_TIMEOUT_MS}`,
    );
  }
  return timeoutMs;
}

function buildExpectedBindingForRecord(
  record: { readonly harness: string; readonly model: string },
  explicitExpected?: ExpectedBotBindingSpec,
): ExpectedBotBindingSpec {
  const mappedProvider = resolveProviderIdForHarness(record.harness);
  return {
    harness: record.harness,
    model: record.model,
    ...(mappedProvider && mappedProvider !== "generic-acp" ? { providerId: mappedProvider } : {}),
    ...(explicitExpected ?? {}),
  };
}

function formatNextStepPrompt(params: {
  readonly originalPrompt: string;
  readonly previousStepKey: string;
  readonly previousOutput: string;
  readonly nextStepKey: string;
  readonly nextSlot: string;
}): string {
  return [
    `Original request:\n${params.originalPrompt}`,
    `Previous step (${params.previousStepKey}) output:\n${params.previousOutput}`,
    `Continue with step '${params.nextStepKey}' (${params.nextSlot}).`,
  ].join("\n\n");
}

function isTestOnlyProviderId(providerId: string): boolean {
  return providerId === "fake" || providerId === "replay" || providerId.startsWith("replay-");
}

function resolveDisabledProviders(options?: CreateRunnerBotModelExecutorOptions): Set<string> {
  const fromDirect =
    typeof options?.disabledProviders === "function"
      ? options.disabledProviders()
      : options?.disabledProviders;
  const fromSettings = options?.settings?.().providers?.disabled;
  return new Set([...(fromDirect ?? []), ...(fromSettings ?? [])]);
}

function resolveUtilityModel(
  options?: CreateRunnerBotModelExecutorOptions,
): BotModelUtilityConfig | undefined {
  const fromDirect =
    typeof options?.utilityModel === "function" ? options.utilityModel() : options?.utilityModel;
  return fromDirect ?? options?.settings?.().utilityModel;
}

export function readBotProviderPreferenceFromDb(
  db: DatabaseSync,
  botId: string,
): { readonly harness: string | null; readonly model: string | null } | null {
  if (!hasSqliteTable(db, "desk_flags")) return null;
  const row = db.prepare("SELECT value FROM desk_flags WHERE key = ?").get(`bot_pref:${botId}`) as
    | { readonly value?: string }
    | undefined;
  if (typeof row?.value !== "string") return null;
  try {
    const parsed = JSON.parse(row.value) as { harness?: unknown; model?: unknown };
    const harness =
      typeof parsed.harness === "string" && parsed.harness.trim().length > 0
        ? parsed.harness.trim()
        : null;
    const model =
      typeof parsed.model === "string" && parsed.model.trim().length > 0
        ? parsed.model.trim()
        : null;
    if (!harness && !model) return null;
    return { harness, model };
  } catch {
    return null;
  }
}

function resolveLiveExecutionTarget(
  binding: BotModelBindingInfo | null,
  available: readonly string[],
  rawAvailable: readonly string[],
  disabled: ReadonlySet<string>,
  utility: BotModelUtilityConfig | undefined,
  preferred?: {
    readonly harness?: string | null;
    readonly model?: string | null;
    readonly enforceExpectedBinding?: boolean;
  },
): { readonly providerId: string; readonly model?: string } {
  const prefHarnessRaw = !preferred?.enforceExpectedBinding
    ? preferred?.harness?.trim()
    : undefined;
  const prefHarness =
    prefHarnessRaw && prefHarnessRaw.toLowerCase() !== "auto" ? prefHarnessRaw : undefined;
  const prefModel = !preferred?.enforceExpectedBinding
    ? preferred?.model?.trim() || undefined
    : undefined;

  if (prefHarness) {
    const mappedPref = resolveProviderIdForHarness(prefHarness) ?? prefHarness;
    if (disabled.has(mappedPref)) {
      throw new BotModelExecutionError(
        "provider_disabled",
        `Provider '${mappedPref}' is disabled in settings`,
      );
    }
    if (!available.includes(mappedPref)) {
      throw new BotModelExecutionError(
        "provider_unavailable",
        `Provider '${mappedPref}' for preferred harness '${prefHarness}' is not available on runner`,
      );
    }
    const sameHarnessBindingModel =
      binding && binding.harness.trim().toLowerCase() === prefHarness.toLowerCase()
        ? binding.model?.trim() || undefined
        : undefined;
    return { providerId: mappedPref, model: prefModel ?? sameHarnessBindingModel };
  }

  if (!binding) {
    const chosenRaw = utility?.provider?.trim();
    const chosen = chosenRaw && chosenRaw !== "auto" ? chosenRaw : undefined;
    if (chosen && available.includes(chosen)) {
      const utilityModel = utility?.model?.trim() || undefined;
      return { providerId: chosen, model: prefModel ?? utilityModel };
    }
    const firstEligible = available[0];
    if (firstEligible) {
      return { providerId: firstEligible, ...(prefModel ? { model: prefModel } : {}) };
    }
    if (rawAvailable.some((id) => disabled.has(id))) {
      throw new BotModelExecutionError(
        "provider_disabled",
        "All available live providers are disabled in settings",
      );
    }
    throw new BotModelExecutionError(
      "no_provider_available",
      "No live provider is available on the runner for bot execution",
    );
  }

  const harness = binding.harness.trim().toLowerCase();
  if (isLocalEndpointHarness(harness)) {
    throw new BotModelExecutionError(
      "unsupported_local_endpoint",
      `Local endpoint harness '${harness}' is not supported without a configured local endpoint handler`,
    );
  }
  const mapped = resolveProviderIdForHarness(harness);
  if (!mapped) {
    throw new BotModelExecutionError(
      "unsupported_harness",
      `Unsupported bot harness '${binding.harness}'`,
    );
  }
  const explicitModel = prefModel ?? (binding.model?.trim() || undefined);
  if (mapped === "generic-acp") {
    for (const candidate of ACP_PROVIDER_CANDIDATES) {
      if (available.includes(candidate)) {
        return { providerId: candidate, model: explicitModel };
      }
    }
    if (ACP_PROVIDER_CANDIDATES.some((c) => rawAvailable.includes(c) && disabled.has(c))) {
      throw new BotModelExecutionError(
        "provider_disabled",
        `ACP provider for harness '${harness}' is disabled in settings`,
      );
    }
    throw new BotModelExecutionError(
      "provider_unavailable",
      `No ACP provider (opencode/acp) is available on runner for harness '${harness}'`,
    );
  }
  if (disabled.has(mapped)) {
    throw new BotModelExecutionError(
      "provider_disabled",
      `Provider '${mapped}' for harness '${harness}' is disabled in settings`,
    );
  }
  if (!available.includes(mapped)) {
    throw new BotModelExecutionError(
      "provider_unavailable",
      `Provider '${mapped}' for harness '${harness}' is not available on runner`,
    );
  }
  return { providerId: mapped, model: explicitModel };
}

function awaitWithAbort<T>(promise: Promise<T>, signal?: AbortSignal): Promise<T> {
  if (!signal) return promise;
  if (signal.aborted) {
    const reason = signal.reason;
    return Promise.reject(
      reason instanceof Error
        ? reason
        : new BotModelExecutionError("E_ESTOP", "Bot execution aborted by E-Stop"),
    );
  }
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => {
      const reason = signal.reason;
      reject(
        reason instanceof Error
          ? reason
          : new BotModelExecutionError("E_ESTOP", "Bot execution aborted by E-Stop"),
      );
    };
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (value) => {
        signal.removeEventListener("abort", onAbort);
        resolve(value);
      },
      (error) => {
        signal.removeEventListener("abort", onAbort);
        reject(error);
      },
    );
  });
}

function resolveEffectiveRequiredCapabilities(
  requiredCapabilities?: readonly string[],
  toolMode?: "none",
): readonly string[] | undefined {
  if (toolMode !== "none") return requiredCapabilities;
  return [...new Set([...(requiredCapabilities ?? []), "textOnlyOneShot"])];
}

function assertProviderAttemptCapabilities(opts: {
  readonly providerId: string;
  readonly binding: BotModelBindingInfo | null;
  readonly allowedMcpTools?: readonly string[];
  readonly requiredCapabilities?: readonly string[];
  readonly toolMode?: "none";
  readonly capabilitiesByProvider: ReadonlyMap<string, ProviderCapabilities>;
}): void {
  const caps = opts.capabilitiesByProvider.get(opts.providerId);
  if (opts.binding !== null && opts.capabilitiesByProvider.size > 0 && !caps) {
    throw new BotModelExecutionError(
      "capability_unavailable",
      `Capabilities for provider '${opts.providerId}' cannot be confirmed`,
    );
  }
  if (opts.toolMode === "none" && opts.allowedMcpTools && opts.allowedMcpTools.length > 0) {
    throw new BotModelExecutionError(
      "capability_unavailable",
      "toolMode 'none' cannot be combined with allowedMcpTools",
    );
  }
  if (opts.allowedMcpTools && opts.allowedMcpTools.length > 0 && caps?.mcp !== true) {
    throw new BotModelExecutionError(
      "capability_unavailable",
      `Provider '${opts.providerId}' does not support required capability 'mcp'`,
    );
  }
  const effectiveRequired = resolveEffectiveRequiredCapabilities(
    opts.requiredCapabilities,
    opts.toolMode,
  );
  if (effectiveRequired && effectiveRequired.length > 0) {
    for (const cap of effectiveRequired) {
      if (caps?.[cap as keyof ProviderCapabilities] !== true) {
        throw new BotModelExecutionError(
          "capability_unavailable",
          `Provider '${opts.providerId}' does not support required capability '${cap}'`,
        );
      }
    }
  }
}

function validateExpectedBindingAndCapabilities(opts: {
  readonly target: { readonly providerId: string; readonly model?: string };
  readonly binding: BotModelBindingInfo | null;
  readonly expectedBinding?: ExpectedBotBindingSpec;
  readonly allowedMcpTools?: readonly string[];
  readonly requiredCapabilities?: readonly string[];
  readonly toolMode?: "none";
  readonly capabilitiesByProvider: ReadonlyMap<string, ProviderCapabilities>;
}): void {
  const { target, binding, expectedBinding } = opts;
  if (expectedBinding) {
    if (
      expectedBinding.harness !== undefined &&
      binding?.harness.trim().toLowerCase() !== expectedBinding.harness.trim().toLowerCase()
    ) {
      throw new BotModelExecutionError(
        "provider_binding_mismatch",
        `Expected harness '${expectedBinding.harness}', got '${binding?.harness ?? "none"}'`,
      );
    }
    if (
      expectedBinding.model !== undefined &&
      (target.model ?? binding?.model)?.trim() !== expectedBinding.model.trim()
    ) {
      throw new BotModelExecutionError(
        "provider_binding_mismatch",
        `Expected model '${expectedBinding.model}', got '${target.model ?? binding?.model ?? "none"}'`,
      );
    }
    if (
      expectedBinding.providerId !== undefined &&
      target.providerId !== expectedBinding.providerId
    ) {
      throw new BotModelExecutionError(
        "provider_binding_mismatch",
        `Expected provider '${expectedBinding.providerId}', got '${target.providerId}'`,
      );
    }
  }

  assertProviderAttemptCapabilities({
    providerId: target.providerId,
    binding: opts.binding,
    allowedMcpTools: opts.allowedMcpTools,
    requiredCapabilities: opts.requiredCapabilities,
    toolMode: opts.toolMode,
    capabilitiesByProvider: opts.capabilitiesByProvider,
  });
}

export function withBotA2UiGuidance(systemPrompt: string): string {
  const lower = systemPrompt.toLowerCase();
  if (lower.includes("```a2ui") || lower.includes("```genui")) {
    return systemPrompt;
  }
  return `${systemPrompt}\n\n[UI rule] Do not emit a2ui/genui blocks for plain prose, summaries, or routine menus. Only when owner input is genuinely needed to pick among concrete options, include one \`\`\`a2ui fenced JSON choice_list block ({"kind":"choice_list","title":"...","options":[{"id":"...","title":"...","subtitle":"..."}]}) and never use approval-mimicry words (approve, allow, confirm, 승인, 허용, 확인).`;
}

export function createRunnerBotModelExecutor(
  runner: RunnerPort | undefined,
  options?: CreateRunnerBotModelExecutorOptions,
): BotModelExecutor | undefined {
  if (!runner) return undefined;
  const oneShot = runnerOneShot(runner);
  const initialDisabled = resolveDisabledProviders(options);
  const initialAvailable = oneShot
    .available()
    .filter((id) => !isTestOnlyProviderId(id) && !initialDisabled.has(id));
  if (initialAvailable.length === 0) return undefined;

  return {
    async execute(req: BotModelExecutionRequest): Promise<string> {
      const disabled = resolveDisabledProviders(options);
      const runnerProviders = runner.providers();
      const capabilitiesByProvider = new Map<string, ProviderCapabilities>();
      for (const p of runnerProviders) {
        capabilitiesByProvider.set(p.id, p.capabilities);
      }
      const rawAvailable = runnerProviders
        .map((p) => p.id)
        .filter((id) => !isTestOnlyProviderId(id));
      const available = oneShot
        .available()
        .filter((id) => !isTestOnlyProviderId(id) && !disabled.has(id));
      const target = resolveLiveExecutionTarget(
        req.binding,
        available,
        rawAvailable,
        disabled,
        resolveUtilityModel(options),
        {
          harness: req.preferredHarness,
          model: req.preferredModel,
          enforceExpectedBinding: Boolean(req.expectedBinding),
        },
      );
      validateExpectedBindingAndCapabilities({
        target,
        binding: req.binding,
        expectedBinding: req.expectedBinding,
        allowedMcpTools: req.allowedMcpTools,
        requiredCapabilities: req.requiredCapabilities,
        toolMode: req.toolMode,
        capabilitiesByProvider,
      });
      const timeoutMs = resolveBotOneShotTimeoutMs(req.timeoutMs);
      const primaryModel = target.model;
      const allowedMcpTools =
        req.toolMode === "none"
          ? []
          : req.allowedMcpTools !== undefined
            ? [...req.allowedMcpTools]
            : [];
      const effectiveRequiredCapabilities = resolveEffectiveRequiredCapabilities(
        req.requiredCapabilities,
        req.toolMode,
      );
      let streamedAnyDelta = false;
      let streamedLastProvider = target.providerId;

      const runAttempt = async (
        providerId: string,
        attemptModel: string | undefined,
        accountId: string | undefined,
      ): Promise<string> => {
        assertProviderAttemptCapabilities({
          providerId,
          binding: req.binding,
          allowedMcpTools: req.allowedMcpTools,
          requiredCapabilities: req.requiredCapabilities,
          toolMode: req.toolMode,
          capabilitiesByProvider,
        });
        const providerCaps = capabilitiesByProvider.get(providerId);
        const attemptAllowedMcpTools =
          req.toolMode === "none"
            ? []
            : providerCaps?.mcp === true &&
                req.optionalMcpTools &&
                req.optionalMcpTools.length > 0 &&
                !allowedMcpTools.includes("*")
              ? [...new Set([...allowedMcpTools, ...req.optionalMcpTools])]
              : allowedMcpTools;
        const oneShotRequestId = randomUUID();
        const onAbort = () => {
          void oneShot.abort?.(oneShotRequestId).catch((abortErr) => {
            console.error("Failed to abort runner oneShot", abortErr);
          });
        };
        if (req.signal) {
          if (req.signal.aborted) {
            onAbort();
          } else {
            req.signal.addEventListener("abort", onAbort, { once: true });
          }
        }
        const mintedMcpToken =
          req.toolMode !== "none" && attemptAllowedMcpTools.length > 0 && options?.mcpTokens
            ? options.mcpTokens.mint({
                role: "agent",
                sessionId: `bot:${req.bot.botId}:${oneShotRequestId}`,
                projectId: req.projectId ?? null,
              })
            : undefined;
        const unsubscribeDelta = req.onDelta
          ? subscribeOneShotDelta(oneShotRequestId, (chunk) => {
              streamedAnyDelta = true;
              streamedLastProvider = providerId;
              req.onDelta?.(chunk);
            })
          : undefined;
        try {
          const acctEnv =
            accountId && !accountId.startsWith("default:")
              ? await options?.resolveAccountEnv?.(accountId)
              : null;
          const raw = await awaitWithAbort(
            oneShot.oneShot(providerId, {
              prompt: composeTurnPrompt(req.prompt, req.ownerMessages),
              system: req.instructionsMd ?? req.bot.role,
              ...(req.history && req.history.length > 0 ? { messages: req.history } : {}),
              ...(req.stream ? { stream: true } : {}),
              ...(attemptModel ? { model: attemptModel } : {}),
              allowedMcpTools: attemptAllowedMcpTools,
              ...(req.toolMode ? { toolMode: req.toolMode } : {}),
              ...(mintedMcpToken ? { mcpToken: mintedMcpToken } : {}),
              ...(acctEnv
                ? {
                    accountId,
                    profileEnv: acctEnv.profileEnv,
                    secretEnv: acctEnv.secretEnv,
                  }
                : {}),
              timeoutMs,
              oneShotRequestId,
            } as Parameters<typeof oneShot.oneShot>[1]),
            req.signal,
          );
          streamedLastProvider = providerId;
          return raw;
        } finally {
          unsubscribeDelta?.();
          if (mintedMcpToken) {
            options?.mcpTokens?.revoke(mintedMcpToken);
          }
          req.signal?.removeEventListener("abort", onAbort);
        }
      };

      const boundAccountId = req.binding?.accountId ?? undefined;
      const response =
        options?.quotaFailover && !req.expectedBinding
          ? await options.quotaFailover.runWithFailover({
              scope: "bot",
              targetId: req.bot.botId,
              projectId: req.projectId ?? null,
              primary: {
                providerId: target.providerId,
                accountId: boundAccountId,
                model: primaryModel,
              },
              requiredCapabilities: effectiveRequiredCapabilities as
                | readonly (keyof ProviderCapabilities)[]
                | undefined,
              requireOneShot: true,
              allowSwitch: true,
              hasStreamedDelta: () => streamedAnyDelta,
              execute: (candidate) =>
                runAttempt(
                  candidate.providerId,
                  candidate.model ?? primaryModel,
                  candidate.accountId,
                ),
            })
          : await runAttempt(target.providerId, primaryModel, boundAccountId);

      const trimmed = response.trim();
      if (trimmed.length === 0) {
        throw new BotModelExecutionError(
          "empty_model_response",
          `Provider '${streamedLastProvider}' returned an empty response`,
        );
      }
      if (req.onDelta && !streamedAnyDelta) {
        req.onDelta(trimmed);
      }
      return trimmed;
    },
  };
}

function hasBotsTableColumn(db: DatabaseSync, col: string): boolean {
  if (!hasSqliteTable(db, "bots")) return false;
  const cols = db.prepare("PRAGMA table_info(bots)").all() as Array<{ readonly name: string }>;
  return cols.some((entry) => entry.name === col);
}

function resolveBotRunnerPort(
  db: DatabaseSync,
  runners: RunnerRouter & { readonly list?: () => readonly RunnerRecord[] },
  botId: string,
): RunnerPort {
  if (!hasBotsTableColumn(db, "exec_host_id")) {
    return runners.home();
  }
  const botRow = db.prepare("SELECT exec_host_id FROM bots WHERE bot_id = ?").get(botId) as
    | { readonly exec_host_id?: string | null }
    | undefined;
  const execHostId = botRow?.exec_host_id?.trim();
  if (!execHostId || execHostId === "local") {
    return runners.home();
  }
  if (!hasSqliteTable(db, "bot_exec_hosts")) {
    throw new BotModelExecutionError(
      "exec_host_unavailable",
      `Execution host '${execHostId}' is unavailable`,
    );
  }
  const hostRow = db
    .prepare("SELECT host_id, kind, address, state FROM bot_exec_hosts WHERE host_id = ?")
    .get(execHostId) as
    | {
        readonly host_id: string;
        readonly kind: string;
        readonly address: string | null;
        readonly state: string;
      }
    | undefined;
  if (hostRow?.state !== "ready") {
    throw new BotModelExecutionError(
      "exec_host_unavailable",
      `Execution host '${execHostId}' is not ready (state: ${hostRow?.state ?? "missing"})`,
    );
  }
  const allRunners = runners.list?.() ?? [];
  const matched = allRunners.find(
    (r) =>
      r.state === "connected" &&
      !r.home &&
      typeof r.runnerId === "string" &&
      r.runnerId.length > 0 &&
      (r.runnerId === execHostId ||
        r.id === execHostId ||
        r.sandboxRef === execHostId ||
        (hostRow.address !== null &&
          (r.runnerId === hostRow.address ||
            r.id === hostRow.address ||
            r.sandboxRef === hostRow.address))),
  );
  if (!matched?.runnerId) {
    throw new BotModelExecutionError(
      "runner_unavailable",
      `No ready paired runner found for execution host '${execHostId}'`,
    );
  }
  const port = runners.forRunnerId(matched.runnerId);
  if (!port.isConnected() || port.runnerId() !== matched.runnerId) {
    throw new BotModelExecutionError(
      "runner_unavailable",
      `Paired runner '${matched.runnerId}' for execution host '${execHostId}' is disconnected`,
    );
  }
  return port;
}

export function createRunnerBotModelExecutorForBot(input: {
  readonly db: DatabaseSync;
  readonly runners: RunnerRouter & { readonly list?: () => readonly RunnerRecord[] };
  readonly botId?: string;
  readonly options?: CreateRunnerBotModelExecutorOptions;
}): BotModelExecutor | undefined {
  const runner = input.botId
    ? resolveBotRunnerPort(input.db, input.runners, input.botId)
    : input.runners.home();
  return createRunnerBotModelExecutor(runner, input.options);
}

const VERIFICATION_GIT_SHA_RE = /^[0-9a-f]{7,40}$/;

export interface VerificationScopeItem {
  readonly check: string;
  readonly gitSha: string;
  readonly environment: string;
  readonly result: string;
}

export interface UnverifiedScopeItem {
  readonly check: string;
  readonly reason: string;
}

function insertVerificationReceiptInTx(
  db: DatabaseSync,
  input: {
    readonly botId: string;
    readonly runId: string;
    readonly deliverableId: string | null;
    readonly gitSha: string | null | undefined;
    readonly verifiedScope: readonly VerificationScopeItem[];
    readonly unverifiedScope: readonly UnverifiedScopeItem[];
    readonly nowMs: number;
  },
): string | null {
  if (!hasSqliteTable(db, "bot_verification_receipts")) {
    return null;
  }
  const normalizedGitSha =
    typeof input.gitSha === "string" ? input.gitSha.trim().toLowerCase() : "";
  if (!VERIFICATION_GIT_SHA_RE.test(normalizedGitSha)) {
    return null;
  }
  const receiptId = `vrcpt_${randomUUID().replaceAll("-", "")}`;
  db.prepare(
    `INSERT INTO bot_verification_receipts (
      receipt_id, bot_id, run_id, deliverable_id, git_sha,
      verified_scope_json, unverified_scope_json, created_at
    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
  ).run(
    receiptId,
    input.botId,
    input.runId,
    input.deliverableId,
    normalizedGitSha,
    JSON.stringify(input.verifiedScope),
    JSON.stringify(input.unverifiedScope),
    input.nowMs,
  );
  return receiptId;
}

function boundText(value: string, maxChars: number): string {
  if (value.length <= maxChars) return value;
  const keep = Math.max(0, maxChars - BOUNDED_TRUNCATION_SUFFIX.length);
  return `${value.slice(0, keep)}${BOUNDED_TRUNCATION_SUFFIX}`;
}

function boundUtf8Bytes(value: string, maxBytes: number): string {
  if (Buffer.byteLength(value, "utf8") <= maxBytes) return value;
  const suffixBytes = Buffer.byteLength(BOUNDED_TRUNCATION_SUFFIX, "utf8");
  const target = Math.max(0, maxBytes - suffixBytes);
  const buf = Buffer.from(value, "utf8").subarray(0, target);
  let text = buf.toString("utf8");
  while (text.endsWith("\uFFFD") && text.length > 0) {
    text = text.slice(0, -1);
  }
  return `${text}${BOUNDED_TRUNCATION_SUFFIX}`;
}

function stripControlCharacters(raw: string, keepWhitespace: boolean): string {
  let out = "";
  for (let i = 0; i < raw.length; i += 1) {
    const code = raw.charCodeAt(i);
    if (keepWhitespace && (code === 0x09 || code === 0x0a || code === 0x0d)) {
      out += " ";
      continue;
    }
    if ((code >= 0x00 && code <= 0x1f) || code === 0x7f) {
      continue;
    }
    out += raw.charAt(i);
  }
  return out;
}

function sanitizeErrorText(raw: string): string {
  const clean = stripControlCharacters(raw, true).trim() || "Unknown execution error";
  if (detectSecretLeaks(clean).length > 0) {
    return "Execution failed due to an error containing sensitive material (redacted)";
  }
  return boundText(clean, MAX_BOT_ERROR_MESSAGE_CHARS);
}

function mapExecutionError(err: unknown): {
  readonly code: string;
  readonly status: 400 | 404 | 409 | 502 | 503;
  readonly message: string;
} {
  const rawMessage = err instanceof Error ? err.message : String(err);
  const message = sanitizeErrorText(rawMessage);
  if (err instanceof BotModelExecutionError) {
    if (
      err.code === "invalid_timeout" ||
      err.code === "invalid_route_step_harness" ||
      err.code === "reference_image_unavailable" ||
      err.code === "invalid_image_dimensions"
    ) {
      return { code: err.code, status: 400, message };
    }
    if (err.code === "E_ESTOP" || err.code === "policy_denied") {
      return { code: err.code, status: 409, message };
    }
    if (err.code === "binding_not_found") return { code: err.code, status: 404, message };
    if (err.code === "no_provider_available") return { code: err.code, status: 503, message };
    return { code: err.code, status: 502, message };
  }
  if (err instanceof ProviderSecretError) {
    return {
      code: err.code,
      status: err.code === "invalid_secret_ref" ? 400 : 503,
      message,
    };
  }
  if (err instanceof HttpTextExecutionError) {
    if (err.code === "invalid_timeout") return { code: err.code, status: 400, message };
    if (err.code === "transfer_aborted") return { code: err.code, status: 409, message };
    return { code: err.code, status: 502, message };
  }
  const code = runnerErrorCode(err) ?? "bot_execution_failed";
  if (code === "E_ESTOP") return { code, status: 409, message };
  if (code === "runner_unavailable") return { code, status: 503, message };
  return { code, status: 502, message };
}

export function reconstructPersistedPrompt(runtime: BotRunRuntime, runId: string): string {
  const events = runtime.listRunEvents(runId);
  const parts: string[] = [];
  for (const ev of events) {
    if (ev.type !== "run.prompt" && ev.type !== "run.prompt_chunk") continue;
    try {
      const parsed = JSON.parse(ev.payloadJson) as { prompt?: unknown };
      if (typeof parsed.prompt === "string") parts.push(parsed.prompt);
    } catch (err) {
      console.error("Failed to parse persisted prompt chunk", err);
    }
  }
  return parts.join("");
}

function verifyOutputSafetyAndContent(output: string): string | null {
  if (output.includes("\u0000")) {
    return "output_contains_null_byte";
  }
  const printable = stripControlCharacters(output, false).replace(/\s/g, "");
  if (printable.length === 0) {
    return "output_empty_after_sanitization";
  }
  const leaks = detectSecretLeaks(output);
  if (leaks.length > 0) {
    return leaks[0]?.code ?? "deliverable_secret_leak";
  }
  return null;
}

function verifyPersistedDeliverable(opts: {
  readonly vault: ArtifactVault;
  readonly runtime: BotRunRuntime;
  readonly deliverableId: string;
  readonly stepId: string;
  readonly storedSha256: string;
  readonly storedVaultRef: string;
  readonly expectedSummary: string;
}): string | null {
  const step = opts.runtime.getStep(opts.stepId);
  if (
    step?.state !== "succeeded" ||
    step.outputSha256 !== opts.storedSha256 ||
    step.outputRef !== opts.storedVaultRef
  ) {
    return "step_output_binding_mismatch";
  }
  const deliv = opts.runtime.getDeliverable(opts.deliverableId);
  if (
    !deliv ||
    deliv.stepId !== opts.stepId ||
    deliv.artifactSha256 !== opts.storedSha256 ||
    deliv.vaultRef !== opts.storedVaultRef
  ) {
    return "deliverable_record_mismatch";
  }
  const blob = opts.vault.get(opts.storedVaultRef);
  if (!blob || blob.sha256 !== opts.storedSha256) {
    return "deliverable_vault_integrity_mismatch";
  }
  const text = blob.bytes.toString("utf8");
  if (detectSecretLeaks(text).length > 0) {
    return "deliverable_secret_leak";
  }
  try {
    const parsed = JSON.parse(text) as { summary?: unknown };
    if (parsed.summary !== opts.expectedSummary) {
      return "deliverable_summary_mismatch";
    }
  } catch {
    return "deliverable_json_invalid";
  }
  return null;
}

function failActiveRunInTx(opts: {
  readonly runtime: BotRunRuntime;
  readonly runId: string;
  readonly stepId: string;
  readonly gateId: string;
  readonly targetState: "FAILED" | "ESTOPPED";
  readonly reasonCode: string;
  readonly summary: string;
  readonly projectId?: string;
}): { readonly alreadyTerminal: boolean; readonly run: BotRunRecord } {
  const current = opts.runtime.requireRun(opts.runId);
  if (TERMINAL_BOT_RUN_STATES.has(current.state)) {
    return { alreadyTerminal: true, run: current };
  }
  const step = opts.runtime.getStep(opts.stepId);
  if (step && (step.state === "executing" || step.state === "planned" || step.state === "gated")) {
    opts.runtime.failStep(opts.stepId, opts.gateId, opts.summary);
  }
  const afterStep = opts.runtime.requireRun(opts.runId);
  if (TERMINAL_BOT_RUN_STATES.has(afterStep.state)) {
    return { alreadyTerminal: true, run: afterStep };
  }
  const terminal = opts.runtime.transitionRun(opts.runId, opts.targetState, {
    reasonCode: opts.reasonCode,
    metadata: { projectId: opts.projectId ?? null, summary: opts.summary },
  });
  opts.runtime.appendEvent(opts.runId, "run.outcome", {
    state: terminal.state,
    summary: opts.summary,
    projectId: opts.projectId ?? null,
    errorCode: opts.reasonCode,
  });
  return { alreadyTerminal: false, run: terminal };
}

function terminalRunErrorResult(run: BotRunRecord): {
  readonly ok: false;
  readonly status: 409;
  readonly code: string;
  readonly message: string;
} {
  if (run.state === "ESTOPPED") {
    return {
      ok: false,
      status: 409,
      code: "E_ESTOP",
      message: "Bot execution halted while E-Stop is active",
    };
  }
  return {
    ok: false,
    status: 409,
    code: `run_${run.state.toLowerCase()}`,
    message: `Bot run terminated mid-execution with state ${run.state}`,
  };
}

export function resolveBotInstructionsMd(
  db: DatabaseSync,
  botId: string,
  explicitInstructionsMd?: string,
): string | undefined {
  if (explicitInstructionsMd !== undefined) {
    const trimmed = explicitInstructionsMd.trim();
    return trimmed.length > 0 ? trimmed : undefined;
  }
  if (hasSqliteTable(db, "desk_flags")) {
    const flagRow = db
      .prepare("SELECT value FROM desk_flags WHERE key = ? LIMIT 1")
      .get(`bot_soul:${botId}`) as { value?: string } | undefined;
    if (typeof flagRow?.value === "string" && flagRow.value.trim().length > 0) {
      return flagRow.value.trim();
    }
  }
  if (!hasSqliteTable(db, "p45_install_intents")) {
    return undefined;
  }
  const row = db
    .prepare(
      `SELECT pack_json FROM p45_install_intents
       WHERE provisioned_bot_id = ? AND state = 'committed' AND pack_json IS NOT NULL
       ORDER BY updated_at DESC LIMIT 1`,
    )
    .get(botId) as { pack_json?: string } | undefined;
  if (!row?.pack_json) return undefined;
  try {
    const parsed = JSON.parse(row.pack_json) as {
      instructionsMd?: unknown;
      soulTemplate?: unknown;
    };
    if (typeof parsed.instructionsMd === "string" && parsed.instructionsMd.trim().length > 0) {
      return parsed.instructionsMd.trim();
    }
    if (typeof parsed.soulTemplate === "string" && parsed.soulTemplate.trim().length > 0) {
      return parsed.soulTemplate.trim();
    }
  } catch (err) {
    console.error("Failed to parse install intent pack_json", err);
  }
  return undefined;
}

const READ_ONLY_TOOL_WRITE_VERB_RE =
  /(?:^|[._-])(write|create|update|delete|remove|patch|post|put|send|exec|run|execute|mutate|admin|publish|approve|cancel|abort|install|uninstall)(?:$|[._-])/i;

function matchesToolGrant(grantPattern: string, toolName: string): boolean {
  if (grantPattern === "*") return true;
  if (grantPattern === toolName) return true;
  if (grantPattern.endsWith(".*")) {
    const prefix = grantPattern.slice(0, -2);
    return prefix.length > 0 && (toolName === prefix || toolName.startsWith(`${prefix}.`));
  }
  const toolPrefix = toolName.split(".")[0] ?? toolName;
  return !grantPattern.includes(".") && grantPattern === toolPrefix;
}

function parseJsonStringArray(raw: string | null | undefined): string[] {
  if (!raw) return [];
  const parsed = JSON.parse(raw) as unknown;
  if (Array.isArray(parsed)) {
    return parsed.filter(
      (item): item is string => typeof item === "string" && item.trim().length > 0,
    );
  }
  if (parsed && typeof parsed === "object") {
    const obj = parsed as { readonly allowedTools?: unknown; readonly tools?: unknown };
    const nested = Array.isArray(obj.allowedTools)
      ? obj.allowedTools
      : Array.isArray(obj.tools)
        ? obj.tools
        : [];
    return nested.filter(
      (item): item is string => typeof item === "string" && item.trim().length > 0,
    );
  }
  return [];
}

function isToolPermittedByConnection(
  toolName: string,
  connections: ReadonlyArray<{
    readonly connectorId: string;
    readonly readOnly: boolean;
    readonly scopedTools: readonly string[];
  }>,
  requiredConnectorId?: string,
): boolean {
  const toolPrefix = toolName.split(".")[0] ?? toolName;
  for (const conn of connections) {
    if (requiredConnectorId && conn.connectorId !== requiredConnectorId) {
      continue;
    }
    const matchesConnector =
      conn.connectorId === "*" ||
      conn.connectorId === toolPrefix ||
      conn.scopedTools.some((pattern) => matchesToolGrant(pattern, toolName));
    if (!matchesConnector) continue;
    if (
      conn.scopedTools.length > 0 &&
      !conn.scopedTools.some((pattern) => matchesToolGrant(pattern, toolName))
    ) {
      continue;
    }
    if (conn.readOnly && READ_ONLY_TOOL_WRITE_VERB_RE.test(toolName)) {
      continue;
    }
    return true;
  }
  return false;
}

const BOT_BROWSER_READ_SET: ReadonlySet<string> = new Set(BOT_BROWSER_READ_TOOLS);
const BOT_BROWSER_INTERACT_SET: ReadonlySet<string> = new Set(BOT_BROWSER_INTERACT_TOOLS);
const HOST_ONLY_CAPABILITIES: ReadonlySet<string> = new Set(["qa.read"]);
const HOST_ONLY_TOOLS: ReadonlySet<string> = new Set(["get_qa_request"]);

function isBuiltinBotBrowserToolPermitted(
  ownerCapabilities: ReadonlyMap<string, { readonly connectorId?: string }>,
  toolName: string,
): boolean {
  if (BOT_BROWSER_READ_SET.has(toolName)) {
    return ownerCapabilities.has(BOT_BROWSER_READ_CAPABILITY) || ownerCapabilities.has("*");
  }
  if (BOT_BROWSER_INTERACT_SET.has(toolName)) {
    return (
      ownerCapabilities.has(BOT_BROWSER_INTERACT_CAPABILITY) &&
      (ownerCapabilities.has(BOT_BROWSER_READ_CAPABILITY) || ownerCapabilities.has("*"))
    );
  }
  return false;
}

export function resolveBotAllowedMcpTools(
  db: DatabaseSync,
  botId: string,
  requestedTools?: readonly string[],
): readonly string[] {
  if (!hasSqliteTable(db, "bot_capabilities")) {
    return [];
  }
  const capRows = db
    .prepare("SELECT capability, scope_json FROM bot_capabilities WHERE bot_id = ?")
    .all(botId) as Array<{ capability: string; scope_json?: string | null }>;
  const ownerCapabilities = new Map<string, { readonly connectorId?: string }>();
  for (const r of capRows) {
    const cap = r.capability.trim();
    if (cap.length === 0 || HOST_ONLY_CAPABILITIES.has(cap)) continue;
    let connectorId: string | undefined;
    if (typeof r.scope_json === "string" && r.scope_json.trim().startsWith("{")) {
      const parsed = JSON.parse(r.scope_json) as { readonly connectorId?: unknown };
      if (typeof parsed.connectorId === "string" && parsed.connectorId.trim().length > 0) {
        connectorId = parsed.connectorId.trim();
      }
    }
    ownerCapabilities.set(cap, { ...(connectorId ? { connectorId } : {}) });
  }
  if (ownerCapabilities.size === 0) {
    return [];
  }

  const connections: Array<{
    readonly connectorId: string;
    readonly readOnly: boolean;
    readonly scopedTools: readonly string[];
  }> = [];
  if (hasSqliteTable(db, "bot_connections")) {
    const connRows = db
      .prepare("SELECT connector_id, verified_read_only FROM bot_connections WHERE bot_id = ?")
      .all(botId) as Array<{
      connector_id: string;
      verified_read_only?: number | null;
    }>;
    for (const r of connRows) {
      const connectorId = r.connector_id.trim();
      if (connectorId.length === 0) continue;
      connections.push({
        connectorId,
        readOnly: Number(r.verified_read_only) === 1,
        scopedTools: [],
      });
    }
  }

  let hasSkillToolScope = false;
  const skillToolPatterns = new Set<string>();
  if (hasSqliteTable(db, "bot_skill_catalog")) {
    const skillRows = db
      .prepare("SELECT allowed_tools_json FROM bot_skill_catalog WHERE bot_id = ?")
      .all(botId) as Array<{ allowed_tools_json: string }>;
    for (const r of skillRows) {
      const parsedTools = parseJsonStringArray(r.allowed_tools_json)
        .map((item) => item.trim())
        .filter((item) => item.length > 0 && !HOST_ONLY_TOOLS.has(item));
      if (parsedTools.length > 0) {
        hasSkillToolScope = true;
        for (const item of parsedTools) {
          skillToolPatterns.add(item);
        }
      }
    }
  }

  const checkToolIntersection = (toolName: string): boolean => {
    if (HOST_ONLY_CAPABILITIES.has(toolName) || HOST_ONLY_TOOLS.has(toolName)) return false;
    const isBuiltinBrowser =
      BOT_BROWSER_READ_SET.has(toolName) || BOT_BROWSER_INTERACT_SET.has(toolName);
    let matchedOwner = false;
    let ownerConnectorId: string | undefined;
    if (isBuiltinBrowser) {
      matchedOwner = isBuiltinBotBrowserToolPermitted(ownerCapabilities, toolName);
    } else {
      for (const [cap, meta] of ownerCapabilities.entries()) {
        if (matchesToolGrant(cap, toolName)) {
          matchedOwner = true;
          ownerConnectorId = meta.connectorId;
          break;
        }
      }
    }
    if (!matchedOwner) return false;
    if (!isBuiltinBrowser) {
      if (ownerConnectorId && connections.length === 0) {
        return false;
      }
      if (
        connections.length > 0 &&
        !isToolPermittedByConnection(toolName, connections, ownerConnectorId)
      ) {
        return false;
      }
    }
    if (hasSkillToolScope) {
      let matchedSkill = false;
      for (const pattern of skillToolPatterns) {
        if (matchesToolGrant(pattern, toolName)) {
          matchedSkill = true;
          break;
        }
      }
      if (!matchedSkill) return false;
    }
    return true;
  };

  if (requestedTools !== undefined) {
    const allowed: string[] = [];
    for (const rawTool of requestedTools) {
      const tool = rawTool.trim();
      if (tool.length === 0) continue;
      if (checkToolIntersection(tool)) {
        allowed.push(tool);
      }
    }
    return [...new Set(allowed)].sort();
  }

  const candidates = new Set<string>();
  for (const cap of ownerCapabilities.keys()) {
    if (cap === BOT_BROWSER_READ_CAPABILITY) {
      for (const t of BOT_BROWSER_READ_TOOLS) candidates.add(t);
    } else if (cap === BOT_BROWSER_INTERACT_CAPABILITY) {
      for (const t of BOT_BROWSER_INTERACT_TOOLS) candidates.add(t);
    } else if (!HOST_ONLY_CAPABILITIES.has(cap) && cap !== "*" && !cap.endsWith(".*")) {
      candidates.add(cap);
    }
  }
  for (const conn of connections) {
    for (const tool of conn.scopedTools) {
      if (tool !== "*" && !tool.endsWith(".*")) {
        candidates.add(tool);
      }
    }
  }
  if (hasSkillToolScope) {
    for (const tool of skillToolPatterns) {
      if (tool !== "*" && !tool.endsWith(".*")) {
        candidates.add(tool);
      }
    }
  }
  const intersected: string[] = [];
  for (const tool of candidates) {
    if (checkToolIntersection(tool)) {
      intersected.push(tool);
    }
  }
  if (
    intersected.length === 0 &&
    ownerCapabilities.has("*") &&
    connections.length === 0 &&
    (!hasSkillToolScope || skillToolPatterns.has("*"))
  ) {
    return ["*"];
  }
  return intersected.sort();
}

export function createFakeHarnessModelExecutor(opts: {
  readonly harness: FakeHarness;
  readonly scriptEvents?: readonly FakeHarnessScriptEvent[];
  readonly scriptJsonl?: string;
  readonly allowedProviders?: readonly string[];
  readonly availableCapabilities?: Readonly<Record<string, boolean>>;
  readonly onToolCall?: (
    toolName: string,
    args: Record<string, unknown>,
  ) => Promise<unknown> | unknown;
  readonly onSessionStarted?: (info: {
    readonly sessionId: string;
    readonly runId: string;
    readonly request: BotModelExecutionRequest;
  }) => void;
}): BotModelExecutor {
  return {
    async execute(req: BotModelExecutionRequest): Promise<string> {
      resolveBotOneShotTimeoutMs(req.timeoutMs);
      if (req.expectedBinding?.harness && req.binding?.harness !== req.expectedBinding.harness) {
        throw new BotModelExecutionError(
          "provider_binding_mismatch",
          `Expected harness '${req.expectedBinding.harness}', got '${req.binding?.harness ?? "none"}'`,
        );
      }
      if (req.expectedBinding?.model && req.binding?.model !== req.expectedBinding.model) {
        throw new BotModelExecutionError(
          "provider_binding_mismatch",
          `Expected model '${req.expectedBinding.model}', got '${req.binding?.model ?? "none"}'`,
        );
      }
      if (req.expectedBinding?.providerId && req.binding) {
        const mappedProvider =
          resolveProviderIdForHarness(req.binding.harness) ?? req.binding.harness;
        if (mappedProvider !== req.expectedBinding.providerId) {
          throw new BotModelExecutionError(
            "provider_binding_mismatch",
            `Expected provider '${req.expectedBinding.providerId}', got '${mappedProvider}'`,
          );
        }
      }
      if (req.binding && opts.allowedProviders) {
        const providerId = resolveProviderIdForHarness(req.binding.harness) ?? req.binding.harness;
        if (!opts.allowedProviders.includes(providerId)) {
          throw new BotModelExecutionError(
            "provider_binding_mismatch",
            `Bound provider '${providerId}' is unavailable; silent fallback forbidden`,
          );
        }
      }
      const effectiveRequiredCaps = resolveEffectiveRequiredCapabilities(
        req.requiredCapabilities,
        req.toolMode,
      );
      if (effectiveRequiredCaps && opts.availableCapabilities) {
        for (const cap of effectiveRequiredCaps) {
          if (opts.availableCapabilities[cap] !== true) {
            throw new BotModelExecutionError(
              "capability_unavailable",
              `Required capability '${cap}' unavailable`,
            );
          }
        }
      }
      if (req.toolMode === "none" && req.allowedMcpTools && req.allowedMcpTools.length > 0) {
        throw new BotModelExecutionError(
          "capability_unavailable",
          "toolMode 'none' cannot be combined with allowedMcpTools",
        );
      }
      if (req.allowedMcpTools && req.allowedMcpTools.length > 0 && opts.availableCapabilities) {
        if (opts.availableCapabilities.mcp === false) {
          throw new BotModelExecutionError(
            "capability_unavailable",
            "Required capability 'mcp' unavailable",
          );
        }
      }

      const session = await opts.harness.start({
        runId: `fake_${randomUUID().replaceAll("-", "")}`,
        botId: req.bot.botId,
        scriptEvents: opts.scriptEvents,
        scriptJsonl: opts.scriptJsonl,
      });
      opts.onSessionStarted?.({
        sessionId: session.sessionId,
        runId: session.runId,
        request: req,
      });

      const onAbort = () => {
        void opts.harness.cancel(session.sessionId);
      };
      if (req.signal) {
        if (req.signal.aborted) {
          onAbort();
          throw new BotModelExecutionError("E_ESTOP", "Bot execution aborted by E-Stop");
        }
        req.signal.addEventListener("abort", onAbort, { once: true });
      }

      try {
        const systemSection = req.instructionsMd ?? req.bot.role;
        const toolsSection =
          req.allowedMcpTools && req.allowedMcpTools.length > 0
            ? `\nAllowed MCP Tools: ${req.allowedMcpTools.join(", ")}`
            : "";
        let nextPrompt = `${systemSection}${toolsSection}\n\n${composeTurnPrompt(req.prompt, req.ownerMessages)}`;
        const outputs: string[] = [];

        while (true) {
          const turn = await awaitWithAbort(
            opts.harness.send(session.sessionId, nextPrompt),
            req.signal,
          );
          if (turn.cancelled) {
            throw new BotModelExecutionError("E_ESTOP", "FakeHarness session cancelled");
          }
          if (turn.event) {
            if (turn.event.type === "error") {
              throw new BotModelExecutionError(turn.event.gateId, turn.event.message);
            }
            if (turn.event.type === "assistant_text") {
              outputs.push(turn.event.text);
            } else if (turn.event.type === "deliverable_draft") {
              outputs.push(turn.event.content);
            } else if (turn.event.type === "tool_call") {
              const allowedTools = req.toolMode === "none" ? [] : (req.allowedMcpTools ?? []);
              const toolName = turn.event.toolName;
              const permitted = allowedTools.some((pattern) => matchesToolGrant(pattern, toolName));
              if (!permitted) {
                throw new BotModelExecutionError(
                  "capability_unavailable",
                  `Tool '${toolName}' is not in bot allowedMcpTools`,
                );
              }
              const toolRes = opts.onToolCall
                ? await opts.onToolCall(turn.event.toolName, turn.event.args)
                : { ok: true };
              nextPrompt = JSON.stringify(toolRes);
              if (!turn.done) continue;
            }
          }
          if (turn.done) break;
          nextPrompt = "continue";
        }

        const joined = outputs.join("\n").trim();
        if (joined.length === 0) {
          throw new BotModelExecutionError(
            "empty_model_response",
            "FakeHarness produced no output",
          );
        }
        return joined;
      } finally {
        req.signal?.removeEventListener("abort", onAbort);
      }
    },
  };
}

function isDirectOwnerActor(actorId: string): boolean {
  const norm = actorId.trim().toLowerCase();
  return (
    norm === "owner" ||
    norm === "local-human" ||
    norm === "human" ||
    norm === "manual" ||
    norm.startsWith("owner-") ||
    norm.startsWith("user-")
  );
}

function resolveCodingDelegationProvenanceAndTaint(opts: {
  readonly db: DatabaseSync;
  readonly runId: string;
  readonly occurrenceId?: string;
  readonly actorId: string;
  readonly explicitTaint?: 0 | 1;
  readonly explicitProvenance?: string;
}): { readonly taint: 0 | 1; readonly provenance: string } {
  let occRow: { taint?: number; source?: string } | undefined;
  if (hasSqliteTable(opts.db, "bot_occurrences")) {
    occRow = opts.db
      .prepare(
        "SELECT taint, source FROM bot_occurrences WHERE occurrence_id = ? OR run_id = ? LIMIT 1",
      )
      .get(opts.occurrenceId ?? "", opts.runId) as { taint?: number; source?: string } | undefined;
  }
  const existingRunRow = hasSqliteTable(opts.db, "bot_runs")
    ? (opts.db
        .prepare("SELECT taint, root_principal FROM bot_runs WHERE run_id = ?")
        .get(opts.runId) as { taint?: number; root_principal?: string } | undefined)
    : undefined;
  const provenance =
    opts.explicitProvenance ?? occRow?.source ?? existingRunRow?.root_principal ?? opts.actorId;
  if (occRow?.taint === 1 || existingRunRow?.taint === 1 || opts.explicitTaint === 1) {
    return { taint: 1, provenance };
  }
  if (opts.explicitTaint === 0) {
    return { taint: 0, provenance };
  }
  if (occRow) {
    return { taint: occRow.taint === 1 ? 1 : 0, provenance };
  }
  if (existingRunRow) {
    return { taint: existingRunRow.taint === 1 ? 1 : 0, provenance };
  }
  return {
    taint: isDirectOwnerActor(provenance) ? 0 : 1,
    provenance,
  };
}

export function finalizeCodingDelegationOutcome(opts: {
  readonly db: DatabaseSync;
  readonly bot: BotRecord;
  readonly runId: string;
  readonly stepId: string;
  readonly prompt: string;
  readonly verified: DelegationVerifyOutcome;
  readonly vault?: ArtifactVault;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly now?: () => number;
}): ExecuteBotRunLiveResult | null {
  const nowFn = opts.now ?? Date.now;
  const vault = opts.vault ?? new MemoryArtifactVault();
  const runtime = createBotRunRuntime(opts.db, vault, nowFn);
  const { verified, bot, runId, stepId, prompt } = opts;
  if (verified.status === "RUNNING") {
    return null;
  }
  const initialRun = runtime.getRun(runId);
  if (!initialRun || TERMINAL_BOT_RUN_STATES.has(initialRun.state)) {
    return null;
  }
  if (verified.status !== "DONE_VERIFIED") {
    const targetState =
      verified.status === "CANCELLED"
        ? "ESTOPPED"
        : verified.status === "NEEDS_YOU"
          ? "NEEDS_YOU"
          : "FAILED";
    const endRun = runInSavepointTx(opts.db, () => {
      const current = runtime.getRun(runId);
      if (!current || TERMINAL_BOT_RUN_STATES.has(current.state)) {
        return null;
      }
      const step = runtime.getStep(stepId);
      if (
        targetState !== "NEEDS_YOU" &&
        step &&
        step.state !== "succeeded" &&
        step.state !== "failed" &&
        step.state !== "skipped"
      ) {
        runtime.failStep(stepId, "af_delegate", verified.reason);
      }
      const r = runtime.transitionRun(runId, targetState, { reasonCode: verified.reason });
      runtime.appendEvent(runId, "run.outcome", {
        state: r.state,
        errorCode: verified.reason,
      });
      return { run: r, previousState: current.state };
    });
    if (!endRun) {
      return null;
    }
    opts.broadcaster?.emitBotStatusChanged({
      botId: bot.botId,
      runId: endRun.run.runId,
      previousState: endRun.previousState,
      state: endRun.run.state,
      reason: verified.reason,
    });
    return {
      ok: false,
      status: targetState === "ESTOPPED" ? 409 : 502,
      code: verified.reason,
      message: `Coding delegation ${endRun.run.state}: ${verified.reason}`,
    };
  }

  const { artifactSha256: canonicalReceiptSha, ...receiptPayload } = verified.receipt;
  const receiptJson = JSON.stringify(receiptPayload);
  const stored = storeDeliverableArtifact(
    vault,
    `deliv_${randomUUID().replaceAll("-", "")}`,
    receiptJson,
  );
  const doneSummary = `af run ${verified.receipt.afRunId} verified via run.done`;
  const doneOutcome = runInSavepointTx(opts.db, () => {
    const current = runtime.getRun(runId);
    if (!current || TERMINAL_BOT_RUN_STATES.has(current.state)) {
      return null;
    }
    if (hasSqliteTable(opts.db, "bot_deliverables")) {
      const existingSealed = opts.db
        .prepare(
          `SELECT deliverable_id
             FROM bot_deliverables
            WHERE run_id = ? AND receipt_state = 'SEALED'
            LIMIT 1`,
        )
        .get(runId) as { readonly deliverable_id: string } | undefined;
      if (existingSealed) {
        return null;
      }
    }
    const previousState = current.state;
    if (current.state !== "RUNNING" && current.state !== "VERIFYING") {
      runtime.transitionRun(runId, "RUNNING", { reasonCode: "af_delegation_returned" });
    }
    let step = runtime.getStep(stepId);
    if (!step) {
      step = runtime.planStep({
        stepId,
        runId,
        kind: "af_delegate",
        actionClass: "af_delegate",
        sideEffect: true,
        inputSha256: sha256Hex(prompt),
      });
    }
    if (step.state === "planned" || step.state === "gated") {
      step = runtime.startStep(stepId);
    }
    if (step.state === "executing") {
      runtime.completeStep(stepId, {
        outputSha256: stored.sha256,
        outputRef: stored.vaultRef,
      });
    }
    const delivId = `deliv_${randomUUID().replaceAll("-", "")}`;
    runtime.registerDeliverableDraft({
      deliverableId: delivId,
      runId,
      stepId,
      issuer: "desk",
      type: "af_run",
      vaultRef: stored.vaultRef,
      artifactSha256: canonicalReceiptSha,
      required: true,
      signoffRequired: false,
    });
    const validation = runtime.validateDeliverable(delivId, {
      trustedAfVerification: {
        runDoneVerified: true,
        tamperGatePassed: true,
        stepId: verified.receipt.stepId,
        afRunId: verified.receipt.afRunId,
        repoId: verified.receipt.repoId,
        headCommitSha: verified.receipt.headCommitSha,
        runDoneEventSha256: verified.receipt.runDoneEventSha256,
        tamperVerdictSha256: verified.receipt.tamperVerdictSha256,
        scopeExecOutputSha256: verified.receipt.scopeExecOutputSha256,
        ...(verified.receipt.evidence.visualEvidenceSha256 !== undefined
          ? { visualEvidenceSha256: verified.receipt.evidence.visualEvidenceSha256 }
          : {}),
      },
    });
    if (!validation.result.pass) {
      throw new Error(
        `af_run deliverable validation failed: ${validation.result.findings.map((f) => f.code).join(",")}`,
      );
    }
    const sealed = runtime.sealDeliverable(delivId);
    const normalizedHeadSha = verified.receipt.headCommitSha.trim().toLowerCase();
    insertVerificationReceiptInTx(opts.db, {
      botId: bot.botId,
      runId,
      deliverableId: sealed.deliverableId,
      gitSha: normalizedHeadSha,
      verifiedScope: VERIFICATION_GIT_SHA_RE.test(normalizedHeadSha)
        ? [
            {
              check: `af_run:${verified.receipt.afRunId}`,
              gitSha: normalizedHeadSha.slice(0, 12),
              environment: verified.receipt.repoId,
              result: "done_verified",
            },
          ]
        : [],
      unverifiedScope:
        verified.receipt.evidence.visualEvidenceSha256 !== undefined
          ? []
          : [
              {
                check: `visual_verification:${verified.receipt.afRunId}`,
                reason: "not_run",
              },
            ],
      nowMs: nowFn(),
    });
    const runBeforeVerify = runtime.requireRun(runId);
    if (runBeforeVerify.state !== "VERIFYING") {
      runtime.transitionRun(runId, "VERIFYING", { reasonCode: "af_run_done_verified" });
    }
    const r = runtime.transitionRun(runId, "DONE", {
      reasonCode: "af_run_done",
      metadata: {
        delegationId: verified.delegation.delegationId,
        afRunId: verified.receipt.afRunId,
        runDoneEventSha256: verified.receipt.runDoneEventSha256,
        vaultArtifactSha256: stored.sha256,
        compositeArtifactSha256: verified.receipt.compositeArtifactSha256,
        artifactSha256: canonicalReceiptSha,
        summary: doneSummary,
      },
    });
    runtime.appendEvent(runId, "run.outcome", {
      state: r.state,
      summary: doneSummary,
      delegationId: verified.delegation.delegationId,
      afRunId: verified.receipt.afRunId,
      runDoneEventSha256: verified.receipt.runDoneEventSha256,
      vaultArtifactSha256: stored.sha256,
      artifactSha256: canonicalReceiptSha,
    });
    return { run: r, sealed, previousState };
  });

  if (!doneOutcome) {
    return null;
  }

  if (doneOutcome.sealed.sealedSha256 && doneOutcome.sealed.sealedAt !== null) {
    opts.broadcaster?.emitDeliverableSealed({
      deliverableId: doneOutcome.sealed.deliverableId,
      botId: bot.botId,
      runId: doneOutcome.run.runId,
      stepId,
      type: "af_run",
      artifactSha256: doneOutcome.sealed.artifactSha256,
      sealedSha256: doneOutcome.sealed.sealedSha256,
      sealedAt: new Date(doneOutcome.sealed.sealedAt).toISOString(),
    });
  }

  opts.broadcaster?.emitBotStatusChanged({
    botId: bot.botId,
    runId: doneOutcome.run.runId,
    previousState: doneOutcome.previousState,
    state: doneOutcome.run.state,
    reason: "af_run_done",
  });

  return {
    ok: true,
    bot,
    run: {
      runId: doneOutcome.run.runId,
      botId: doneOutcome.run.botId,
      state: doneOutcome.run.state,
      prompt,
      summary: doneSummary,
      createdAt: doneOutcome.run.createdAt,
      updatedAt: doneOutcome.run.updatedAt,
    },
  };
}

export async function executeBotCodingDelegation(opts: {
  readonly db: DatabaseSync;
  readonly botId: string;
  readonly actorId: string;
  readonly delegation: BotCodingDelegationOptions;
  readonly prompt?: string;
  readonly vault?: ArtifactVault;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly now?: () => number;
}): Promise<ExecuteBotRunLiveResult> {
  const nowFn = opts.now ?? Date.now;
  const validated = validateRunnableBot(opts.db, opts.botId, nowFn());
  if (!validated.ok) return validated;
  const { bot } = validated;

  const vault = opts.vault ?? new MemoryArtifactVault();
  const runtime = createBotRunRuntime(opts.db, vault, nowFn);
  const runId = opts.delegation.runId?.trim() || `run_${randomUUID().replaceAll("-", "")}`;
  const chainId = opts.delegation.chainId?.trim() || `chain_${randomUUID().replaceAll("-", "")}`;
  const prompt = (opts.prompt ?? opts.delegation.task).trim();

  const existingRun = runtime.getRun(runId);
  if (existingRun && existingRun.botId !== bot.botId) {
    return {
      ok: false,
      status: 409,
      code: "run_not_owned",
      message: `Run '${runId}' does not belong to bot '${bot.botId}'`,
    };
  }
  if (existingRun && TERMINAL_BOT_RUN_STATES.has(existingRun.state)) {
    return {
      ok: false,
      status: 409,
      code: "run_already_terminal",
      message: `Run '${runId}' is already in terminal state '${existingRun.state}'`,
    };
  }
  const explicitStepId = opts.delegation.stepId?.trim() || undefined;
  const explicitStep = explicitStepId ? runtime.getStep(explicitStepId) : null;
  if (explicitStep) {
    if (explicitStep.runId !== runId) {
      return {
        ok: false,
        status: 409,
        code: "step_not_owned",
        message: `Step '${explicitStep.stepId}' does not belong to run '${runId}'`,
      };
    }
    if (explicitStep.kind !== "af_delegate") {
      return {
        ok: false,
        status: 409,
        code: "invalid_step_kind",
        message: `Step '${explicitStep.stepId}' is not an af_delegate step`,
      };
    }
    if (
      explicitStep.state === "succeeded" ||
      explicitStep.state === "failed" ||
      explicitStep.state === "uncertain" ||
      explicitStep.state === "skipped" ||
      explicitStep.state === "blocked_wall"
    ) {
      return {
        ok: false,
        status: 409,
        code: "step_not_runnable",
        message: `Step '${explicitStep.stepId}' is already '${explicitStep.state}'`,
      };
    }
  }
  const existingStep =
    explicitStep ??
    (existingRun ? runtime.listSteps(runId).find((s) => s.kind === "af_delegate") : undefined);
  if (
    existingStep &&
    (existingStep.state === "succeeded" ||
      existingStep.state === "failed" ||
      existingStep.state === "uncertain" ||
      existingStep.state === "skipped" ||
      existingStep.state === "blocked_wall")
  ) {
    return {
      ok: false,
      status: 409,
      code: "step_not_runnable",
      message: `Step '${existingStep.stepId}' is already '${existingStep.state}'`,
    };
  }
  const stepId =
    explicitStepId || existingStep?.stepId || `step_${randomUUID().replaceAll("-", "")}`;

  const { taint: resolvedTaint, provenance } = resolveCodingDelegationProvenanceAndTaint({
    db: opts.db,
    runId,
    occurrenceId: opts.delegation.occurrenceId,
    actorId: opts.actorId,
    explicitTaint: opts.delegation.taint,
    explicitProvenance: opts.delegation.provenance,
  });

  runInSavepointTx(opts.db, () => {
    if (!existingRun) {
      runtime.createRun({
        runId,
        botId: bot.botId,
        domain: mapRoleToRunDomain(bot.role),
        chainId,
        ...(opts.delegation.routineId ? { routineId: opts.delegation.routineId } : {}),
        rootPrincipal: opts.actorId,
        taint: resolvedTaint === 1,
        authorityCeiling: resolvedTaint === 1 ? Math.min(bot.autonomyLevel, 1) : bot.autonomyLevel,
        policyEpoch: bot.policyEpoch,
      });
      appendPromptChunks(runtime, runId, prompt, opts.delegation.repoId);
      runtime.transitionRun(runId, "RUNNING", { reasonCode: "coding_delegation_started" });
      runtime.planStep({
        stepId,
        runId,
        kind: "af_delegate",
        actionClass: "af_delegate",
        sideEffect: true,
        inputSha256: sha256Hex(prompt),
      });
    } else if (existingRun.state === "WAITING_APPROVAL") {
      runtime.transitionRun(runId, "RUNNING", {
        reasonCode: "coding_delegation_approval_resumed",
      });
      if (!existingStep) {
        runtime.planStep({
          stepId,
          runId,
          kind: "af_delegate",
          actionClass: "af_delegate",
          sideEffect: true,
          inputSha256: sha256Hex(prompt),
        });
      }
    } else if (existingRun.state === "NEEDS_YOU") {
      runtime.transitionRun(runId, "RUNNING", {
        approvalId: opts.delegation.resumeApprovalId,
        reasonCode: "coding_delegation_resumed",
      });
      if (!existingStep) {
        runtime.planStep({
          stepId,
          runId,
          kind: "af_delegate",
          actionClass: "af_delegate",
          sideEffect: true,
          inputSha256: sha256Hex(prompt),
        });
      }
    } else if (existingRun.state === "QUEUED") {
      runtime.transitionRun(runId, "RUNNING", { reasonCode: "coding_delegation_resumed" });
      if (!existingStep) {
        runtime.planStep({
          stepId,
          runId,
          kind: "af_delegate",
          actionClass: "af_delegate",
          sideEffect: true,
          inputSha256: sha256Hex(prompt),
        });
      }
    } else if (existingRun.state === "RUNNING") {
      if (!existingStep) {
        runtime.planStep({
          stepId,
          runId,
          kind: "af_delegate",
          actionClass: "af_delegate",
          sideEffect: true,
          inputSha256: sha256Hex(prompt),
        });
      }
    }
  });

  let started: DelegationStartOutcome;
  try {
    started = await opts.delegation.manager.delegate({
      botId: bot.botId,
      runId,
      stepId,
      repoId: opts.delegation.repoId,
      allowedRepoIds: opts.delegation.allowedRepoIds,
      task: opts.delegation.task,
      acceptance: opts.delegation.acceptance,
      taint: resolvedTaint,
      autonomyLevel: bot.autonomyLevel,
      provenance,
      ...(opts.delegation.requireOwnerApproval ? { requireOwnerApproval: true } : {}),
      ownerApprovalId: opts.delegation.ownerApprovalId,
      ...(opts.delegation.composition !== undefined
        ? { composition: opts.delegation.composition }
        : {}),
      ...(opts.delegation.workerProvider !== undefined
        ? { workerProvider: opts.delegation.workerProvider }
        : {}),
      ...(opts.delegation.workerModel !== undefined
        ? { workerModel: opts.delegation.workerModel }
        : {}),
      ...(opts.delegation.workerEffort !== undefined
        ? { workerEffort: opts.delegation.workerEffort }
        : {}),
      ...(opts.delegation.managed !== undefined ? { managed: opts.delegation.managed } : {}),
    });
  } catch (err) {
    const reasonCode = err instanceof AfSubmitError ? err.reasonCode : "af_start_uncertain";
    const message = err instanceof Error ? err.message : String(err);
    const uncertainOutcome = runInSavepointTx(opts.db, () => {
      const current = runtime.requireRun(runId);
      const previousState = current.state;
      const step = runtime.getStep(stepId);
      if (
        step &&
        (step.state === "executing" || step.state === "planned" || step.state === "gated")
      ) {
        runtime.markStepUncertain(stepId, reasonCode);
      }
      const paused =
        current.state === "NEEDS_YOU"
          ? current
          : runtime.transitionRun(runId, "NEEDS_YOU", {
              reasonCode,
              metadata: { stepId, message },
            });
      runtime.appendEvent(runId, "run.outcome", {
        state: paused.state,
        reasonCode,
        stepId,
        error: message,
      });
      return { paused, previousState };
    });
    opts.broadcaster?.emitBotStatusChanged({
      botId: bot.botId,
      runId: uncertainOutcome.paused.runId,
      previousState: uncertainOutcome.previousState,
      state: uncertainOutcome.paused.state,
      reason: reasonCode,
    });
    return {
      ok: false,
      status: 502,
      code: reasonCode,
      message,
    };
  }

  if (started.outcome === "ask") {
    const pauseTargetState =
      started.reason === "tainted_chain" || started.reason === "repeat_failed_task"
        ? "NEEDS_YOU"
        : "WAITING_APPROVAL";
    const needsRun = runInSavepointTx(opts.db, () => {
      const current = runtime.requireRun(runId);
      const previousState = current.state;
      if (pauseTargetState === "WAITING_APPROVAL" && current.state === "WAITING_DELEGATION") {
        runtime.transitionRun(runId, "RUNNING", { reasonCode: "af_delegation_approval_pending" });
      }
      let approvalRecord: { readonly approvalId: string; readonly expiresAt: number } | null = null;
      if (hasSqliteTable(opts.db, "bot_approvals")) {
        const createdApproval = createApprovalRequestRecord(
          opts.db,
          {
            botId: bot.botId,
            runId,
            actionId: stepId,
            actionClass: "af_delegate",
            reversible: false,
            tainted: resolvedTaint === 1,
            payloadSha256: started.taskSha256,
            ttlSec: 600,
          },
          nowFn(),
        );
        approvalRecord = {
          approvalId: createdApproval.approvalId,
          expiresAt: createdApproval.expiresAt,
        };
      }
      const paused = runtime.transitionRun(runId, pauseTargetState, {
        reasonCode: started.reason,
        metadata: {
          repoId: started.repoId,
          taskSha256: started.taskSha256,
          stepId,
          ...(approvalRecord ? { approvalId: approvalRecord.approvalId } : {}),
        },
      });
      runtime.appendEvent(runId, "run.outcome", {
        state: paused.state,
        reasonCode: started.reason,
        repoId: started.repoId,
        stepId,
        ...(approvalRecord ? { approvalId: approvalRecord.approvalId } : {}),
      });
      return { paused, approvalRecord, previousState };
    });
    if (needsRun.approvalRecord) {
      opts.broadcaster?.emitApprovalCreated({
        approvalId: needsRun.approvalRecord.approvalId,
        botId: bot.botId,
        runId,
        actionId: stepId,
        actionClass: "af_delegate",
        reversible: false,
        tainted: resolvedTaint === 1,
        policyEpoch: bot.policyEpoch,
        expiresAt: new Date(needsRun.approvalRecord.expiresAt).toISOString(),
      });
    }
    opts.broadcaster?.emitBotStatusChanged({
      botId: bot.botId,
      runId,
      previousState: needsRun.previousState,
      state: needsRun.paused.state,
      reason: started.reason,
    });
    return {
      ok: true,
      bot,
      run: {
        runId: needsRun.paused.runId,
        botId: needsRun.paused.botId,
        state: needsRun.paused.state,
        prompt,
        summary: `Approval required (${started.reason})`,
        createdAt: needsRun.paused.createdAt,
        updatedAt: needsRun.paused.updatedAt,
      },
    };
  }

  if (started.outcome === "failed") {
    const failedOutcome = runInSavepointTx(opts.db, () => {
      const current = runtime.requireRun(runId);
      const previousState = current.state;
      const step = runtime.getStep(stepId);
      if (
        step &&
        (step.state === "executing" || step.state === "planned" || step.state === "gated")
      ) {
        runtime.failStep(stepId, "af_delegate", started.reasonCode);
      }
      const r = runtime.transitionRun(runId, "FAILED", {
        reasonCode: started.reasonCode,
        metadata: {
          delegationId: started.delegation.delegationId,
          message: started.message,
        },
      });
      runtime.appendEvent(runId, "run.outcome", {
        state: r.state,
        errorCode: started.reasonCode,
        delegationId: started.delegation.delegationId,
        message: started.message,
      });
      return { run: r, previousState };
    });
    opts.broadcaster?.emitBotStatusChanged({
      botId: bot.botId,
      runId: failedOutcome.run.runId,
      previousState: failedOutcome.previousState,
      state: failedOutcome.run.state,
      reason: started.reasonCode,
    });
    return {
      ok: false,
      status: 502,
      code: started.reasonCode,
      message: started.message,
    };
  }

  if (started.outcome === "denied") {
    if (started.reason === "idempotency_conflict") {
      return {
        ok: false,
        status: 409,
        code: started.reason,
        message: `Coding delegation denied: ${started.reason}`,
      };
    }
    const targetState = started.reason === "estop_active" ? "ESTOPPED" : "FAILED";
    const deniedOutcome = runInSavepointTx(opts.db, () => {
      const current = runtime.requireRun(runId);
      const previousState = current.state;
      const step = runtime.getStep(stepId);
      if (
        step &&
        (step.state === "executing" || step.state === "planned" || step.state === "gated")
      ) {
        runtime.failStep(stepId, "af_delegate", started.reason);
      }
      const r = runtime.transitionRun(runId, targetState, { reasonCode: started.reason });
      runtime.appendEvent(runId, "run.outcome", {
        state: r.state,
        errorCode: started.reason,
      });
      return { run: r, previousState };
    });
    opts.broadcaster?.emitBotStatusChanged({
      botId: bot.botId,
      runId: deniedOutcome.run.runId,
      previousState: deniedOutcome.previousState,
      state: deniedOutcome.run.state,
      reason: started.reason,
    });
    return {
      ok: false,
      status: 409,
      code: started.reason,
      message: `Coding delegation denied: ${started.reason}`,
    };
  }

  runInSavepointTx(opts.db, () => {
    const current = runtime.requireRun(runId);
    const step = runtime.getStep(stepId);
    if (
      current.state === "RUNNING" &&
      step &&
      (step.state === "planned" || step.state === "gated")
    ) {
      runtime.startStep(stepId);
    }
    if (current.state !== "WAITING_DELEGATION") {
      runtime.transitionRun(runId, "WAITING_DELEGATION", {
        reasonCode: "af_delegation_requested",
        metadata: {
          delegationId: started.delegation.delegationId,
          afRunId: started.delegation.afRunId,
        },
      });
    }
  });

  const verified = await opts.delegation.manager.verifyCompletion(started.delegation.delegationId);
  const finalized = finalizeCodingDelegationOutcome({
    db: opts.db,
    bot,
    runId,
    stepId,
    prompt,
    verified,
    vault,
    broadcaster: opts.broadcaster,
    now: nowFn,
  });
  if (!finalized) {
    return {
      ok: true,
      bot,
      run: {
        runId,
        botId: bot.botId,
        state: "WAITING_DELEGATION",
        prompt,
        summary: `Delegated af run ${started.delegation.afRunId ?? ""} running`,
        createdAt: nowFn(),
        updatedAt: nowFn(),
      },
    };
  }
  return finalized;
}

async function raceMediaLookupWithDeadlineAndSignal<T>(
  promise: Promise<T>,
  deadlineAt: number,
  signal: AbortSignal,
): Promise<T> {
  if (signal.aborted) {
    promise.catch(() => undefined);
    throw new BotModelExecutionError("E_ESTOP", "Bot execution halted while E-Stop is active");
  }
  const remainingMs = deadlineAt - Date.now();
  if (remainingMs <= 0) {
    promise.catch(() => undefined);
    throw new BotModelExecutionError("model_timeout", "Provider secret lookup timed out");
  }
  return await new Promise<T>((resolvePromise, rejectPromise) => {
    let settled = false;
    const onAbort = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      rejectPromise(
        new BotModelExecutionError("E_ESTOP", "Bot execution halted while E-Stop is active"),
      );
    };
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      signal.removeEventListener("abort", onAbort);
      rejectPromise(
        new BotModelExecutionError("model_timeout", "Provider secret lookup timed out"),
      );
    }, remainingMs);
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (value) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        signal.removeEventListener("abort", onAbort);
        resolvePromise(value);
      },
      (err) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        signal.removeEventListener("abort", onAbort);
        rejectPromise(err);
      },
    );
  });
}

export async function executeBotRunLive(
  opts: ExecuteBotRunLiveOptions,
): Promise<ExecuteBotRunLiveResult> {
  const incomingPrompt = opts.prompt.trim();
  const delegationTask = opts.codingDelegation?.task?.trim() ?? "";
  if (
    detectInternalDisclosureQuery(incomingPrompt, { context: "bot" }).blocked ||
    (delegationTask.length > 0 &&
      detectInternalDisclosureQuery(delegationTask, { context: "bot" }).blocked)
  ) {
    const nowFn = opts.now ?? Date.now;
    const nowMs = nowFn();
    const validatedRefusal = validateRunnableBot(opts.db, opts.botId, nowMs);
    if (!validatedRefusal.ok) return validatedRefusal;
    const { bot } = validatedRefusal;
    const vault: ArtifactVault = opts.vault ?? new MemoryArtifactVault();
    const runtime = createBotRunRuntime(opts.db, vault, nowFn);
    const runId = opts.runId?.trim() || `run_${randomUUID().replaceAll("-", "")}`;
    const chainId = opts.chainId?.trim() || `chain_${randomUUID().replaceAll("-", "")}`;
    const stepId = `step_${randomUUID().replaceAll("-", "")}`;
    const projectId = opts.projectId?.trim() || undefined;
    const summary = INTERNAL_DISCLOSURE_REFUSAL_KO;
    const doneRun = runInSavepointTx(opts.db, () => {
      startBotRunWithStep({
        db: opts.db,
        runtime,
        bot,
        runId,
        chainId,
        stepId,
        stepKind: "tool",
        actorId: opts.actorId,
        prompt: incomingPrompt,
        projectId,
        reasonCode: "internal_disclosure_blocked",
      });
      const sourceSha256 = sha256Hex(summary);
      const reportPayload = JSON.stringify({
        title: `Run report for ${bot.displayName}`,
        summary,
        citations: [{ sourceSha256, quote: summary }],
      });
      const deliverableId = `deliv_${randomUUID().replaceAll("-", "")}`;
      const stored = storeDeliverableArtifact(vault, deliverableId, reportPayload);
      runtime.completeStep(stepId, {
        outputSha256: stored.sha256,
        outputRef: stored.vaultRef,
      });
      runtime.registerDeliverableDraft({
        deliverableId,
        runId,
        type: "research_report",
        vaultRef: stored.vaultRef,
        artifactSha256: stored.sha256,
        required: true,
        signoffRequired: false,
      });
      runtime.validateDeliverable(deliverableId, {
        minSources: 1,
        sourceLedger: { [sourceSha256]: summary },
      });
      runtime.sealDeliverable(deliverableId);
      runtime.transitionRun(runId, "VERIFYING", { reasonCode: "internal_disclosure_blocked" });
      const completed = runtime.transitionRun(runId, "DONE", {
        reasonCode: "internal_disclosure_blocked",
        metadata: { projectId: projectId ?? null, summary },
      });
      runtime.appendEvent(runId, "run.outcome", {
        state: completed.state,
        summary,
        projectId: projectId ?? null,
      });
      return completed;
    });
    opts.broadcaster?.emitBotStatusChanged({
      botId: bot.botId,
      runId: doneRun.runId,
      previousState: bot.state,
      state: doneRun.state,
      reason: "internal_disclosure_blocked",
    });
    return {
      ok: true,
      bot,
      run: {
        runId: doneRun.runId,
        botId: doneRun.botId,
        state: doneRun.state,
        prompt: incomingPrompt,
        summary,
        createdAt: doneRun.createdAt,
        updatedAt: doneRun.updatedAt,
      },
    };
  }
  if (opts.codingDelegation) {
    if (opts.dryRun === true || /^\/dry-run(?:\s|$)/i.test(opts.prompt.trim())) {
      return {
        ok: false,
        status: 400,
        code: "dry_run_delegation_forbidden",
        message: "Read-only dry-run cannot execute coding delegation",
      };
    }
    return executeBotCodingDelegation({
      db: opts.db,
      botId: opts.botId,
      actorId: opts.actorId,
      delegation: opts.codingDelegation,
      prompt: opts.prompt,
      vault: opts.vault,
      broadcaster: opts.broadcaster,
      now: opts.now,
    });
  }
  const { db, botId, actorId } = opts;
  let prompt = opts.prompt.trim();
  const projectId = opts.projectId?.trim() || undefined;
  const nowFn = opts.now ?? Date.now;

  let effectiveTimeoutMs: number | undefined;
  if (opts.timeoutMs !== undefined) {
    try {
      effectiveTimeoutMs = resolveBotOneShotTimeoutMs(opts.timeoutMs);
    } catch (err) {
      return {
        ok: false,
        status: 400,
        code: "invalid_timeout",
        message: err instanceof Error ? err.message : "Invalid timeoutMs",
      };
    }
  }

  const validated = validateRunnableBot(db, botId, nowFn());
  if (!validated.ok) return validated;
  const { bot, botStore } = validated;

  const bindingIdOverride = opts.bindingIdOverride?.trim() || undefined;
  if (bindingIdOverride) {
    const overrideBinding = botStore.getProviderBinding(bindingIdOverride);
    if (!overrideBinding) {
      return {
        ok: false,
        status: 404,
        code: "binding_not_found",
        message: `Provider binding '${bindingIdOverride}' not found`,
      };
    }
    if (overrideBinding.harness === "http-media") {
      return {
        ok: false,
        status: 400,
        code: "invalid_route_step_harness",
        message: "Provider binding override cannot use 'http-media' harness on a text slot",
      };
    }
  }

  interface PlannedBotStep {
    readonly seq: number;
    readonly stepKey: string;
    readonly slot: BotRouteStepSlot;
    readonly bindingId: string | null;
    readonly requiredCaps: readonly string[];
    readonly paramsJson: string;
    readonly tier: "call_override" | "unit_preset" | "global_default";
    readonly enforceBindingSpec: boolean;
    readonly emitRouteEvent: boolean;
  }

  const vault: ArtifactVault = opts.vault ?? new MemoryArtifactVault();
  const runtime = createBotRunRuntime(db, vault, nowFn);
  const resumeRunId = opts.resumeRunId?.trim() || undefined;
  const runId = resumeRunId || opts.runId?.trim() || `run_${randomUUID().replaceAll("-", "")}`;
  const existingRunBeforeStart = runtime.getRun(runId);
  const isResumingWaitingApproval = existingRunBeforeStart?.state === "WAITING_APPROVAL";
  const persistedPromptOnResume = isResumingWaitingApproval
    ? reconstructPersistedPrompt(runtime, runId).trim()
    : "";
  const effectivePrompt = prompt.length > 0 ? prompt : persistedPromptOnResume;
  prompt = effectivePrompt;
  const chainId =
    opts.chainId?.trim() ||
    existingRunBeforeStart?.chainId ||
    `chain_${randomUUID().replaceAll("-", "")}`;
  const runTaint =
    opts.taint !== undefined
      ? opts.taint === true || opts.taint === 1
      : (existingRunBeforeStart?.taint ?? false);
  const effectiveAuthorityCeiling =
    opts.authorityCeiling ??
    existingRunBeforeStart?.authorityCeiling ??
    (runTaint ? Math.min(bot.autonomyLevel, 1) : bot.autonomyLevel);

  const routeSteps = botStore.resolveBotRouteSteps(
    bot.botId,
    opts.routineKey ?? opts.routineId ?? existingRunBeforeStart?.routineId ?? undefined,
  );
  const firstDraftStepIndex = routeSteps.findIndex((step) => step.slot === "bot_draft");
  const plannedSteps: readonly PlannedBotStep[] = bindingIdOverride
    ? routeSteps.length > 0 && firstDraftStepIndex !== -1
      ? routeSteps.map((step, index) => ({
          seq: step.seq,
          stepKey: step.stepKey,
          slot: step.slot,
          bindingId: index === firstDraftStepIndex ? bindingIdOverride : step.bindingId,
          requiredCaps: step.requiredCaps,
          paramsJson: step.paramsJson,
          tier:
            index === firstDraftStepIndex ? ("call_override" as const) : ("unit_preset" as const),
          enforceBindingSpec: true,
          emitRouteEvent: true,
        }))
      : [
          {
            seq: 1,
            stepKey: "override",
            slot: "bot_turn",
            bindingId: bindingIdOverride,
            requiredCaps: [],
            paramsJson: "{}",
            tier: "call_override",
            enforceBindingSpec: true,
            emitRouteEvent: true,
          },
        ]
    : routeSteps.length > 0
      ? routeSteps.map((step) => ({
          seq: step.seq,
          stepKey: step.stepKey,
          slot: step.slot,
          bindingId: step.bindingId,
          requiredCaps: step.requiredCaps,
          paramsJson: step.paramsJson,
          tier: "unit_preset" as const,
          enforceBindingSpec: true,
          emitRouteEvent: true,
        }))
      : [
          {
            seq: 1,
            stepKey: "turn",
            slot: "bot_turn",
            bindingId: bot.bindingId,
            requiredCaps: [],
            paramsJson: "{}",
            tier: bot.bindingId ? "unit_preset" : "global_default",
            enforceBindingSpec: false,
            emitRouteEvent: false,
          },
        ];

  if (opts.dryRun === true && plannedSteps.some((step) => step.slot === "bot_media")) {
    return {
      ok: false,
      status: 400,
      code: "dry_run_media_step_forbidden",
      message: "Read-only dry-run cannot execute paid bot_media route steps",
    };
  }

  let resumeStartStepIdx = 0;
  let resumePreviousOutput: string | null = null;
  let resumePreviousStepKey: string | null = null;
  let resumePausedStepId: string | null = null;
  if (isResumingWaitingApproval) {
    const existingSteps = runtime.listSteps(runId);
    for (const step of existingSteps) {
      if (step.state === "succeeded" && resumeStartStepIdx < plannedSteps.length) {
        const planned = plannedSteps[resumeStartStepIdx];
        if (planned && planned.slot !== "bot_media" && step.outputRef) {
          const blob = vault.get(step.outputRef);
          if (blob) {
            try {
              const parsed = JSON.parse(blob.bytes.toString("utf8")) as {
                readonly stepKey?: unknown;
                readonly slot?: unknown;
                readonly output?: unknown;
              };
              if (
                parsed.stepKey === planned.stepKey &&
                parsed.slot === planned.slot &&
                typeof parsed.output === "string"
              ) {
                resumePreviousOutput = parsed.output;
                resumePreviousStepKey = planned.stepKey;
                resumeStartStepIdx += 1;
              }
            } catch {
              // ignore unparseable prior step blob
            }
          }
        }
      } else if (step.state === "executing") {
        resumePausedStepId = step.stepId;
      }
    }
  }

  if (hasSqliteTable(db, "bot_external_effects")) {
    const activeEffect = db
      .prepare(
        `SELECT effect_id, state
           FROM bot_external_effects
          WHERE run_id = ? AND state IN ('reserved', 'submitted')
          LIMIT 1`,
      )
      .get(runId) as { readonly effect_id: string; readonly state: string } | undefined;
    if (activeEffect) {
      return {
        ok: false,
        status: 409,
        code: "active_media_effect_in_run",
        message: `Run '${runId}' already has an active media effect (${activeEffect.state})`,
      };
    }
  }

  const maxConcurrent = Math.max(1, opts.maxConcurrentRuns ?? DEFAULT_MAX_CONCURRENT_LIVE_BOT_RUNS);
  const activeMap = getOrCreateActiveMap(db);
  if (activeMap.has(botId)) {
    return {
      ok: false,
      status: 409,
      code: "bot_busy",
      message: `Bot '${botId}' already has an active run in progress`,
    };
  }
  if (
    activeMap.size >= maxConcurrent ||
    globalActiveRunCount >= MAX_GLOBAL_CONCURRENT_LIVE_BOT_RUNS
  ) {
    return {
      ok: false,
      status: 429,
      code: "bot_concurrency_limit",
      message: `Live bot concurrency limit (${maxConcurrent}) reached`,
    };
  }

  const abortController = new AbortController();
  activeMap.set(botId, { botId, runId, abortController });
  trackedActiveMaps.add(activeMap);
  globalActiveRunCount += 1;

  try {
    const needsModelExecutor = plannedSteps
      .slice(resumeStartStepIdx)
      .some((step) => step.slot !== "bot_media");
    if (needsModelExecutor && !opts.modelExecutor) {
      const noProviderMessage = "No live model provider is available for bot execution";
      const failedRun = runInSavepointTx(db, () => {
        runtime.createRun({
          runId,
          botId: bot.botId,
          domain: mapRoleToRunDomain(bot.role),
          chainId,
          rootPrincipal: actorId,
          taint: false,
          authorityCeiling: bot.autonomyLevel,
          policyEpoch: bot.policyEpoch,
        });
        appendPromptChunks(runtime, runId, effectivePrompt, projectId);
        const terminal = runtime.transitionRun(runId, "FAILED", {
          reasonCode: "no_provider_available",
          metadata: { projectId: projectId ?? null, summary: noProviderMessage },
        });
        runtime.appendEvent(runId, "run.outcome", {
          state: terminal.state,
          summary: noProviderMessage,
          projectId: projectId ?? null,
          errorCode: "no_provider_available",
        });
        return terminal;
      });
      opts.broadcaster?.emitBotStatusChanged({
        botId: bot.botId,
        runId: failedRun.runId,
        previousState: bot.state,
        state: failedRun.state,
        reason: "no_provider_available",
      });
      return {
        ok: false,
        status: 503,
        code: "no_provider_available",
        message: noProviderMessage,
      };
    }

    const modelExecutor = opts.modelExecutor;
    const startPlanStep = plannedSteps[resumeStartStepIdx];
    const stepId = resumePausedStepId ?? `step_${randomUUID().replaceAll("-", "")}`;
    const firstIsMedia = startPlanStep?.slot === "bot_media";
    const firstStepKind = firstIsMedia ? "tool" : "llm_turn";
    const firstStepActionClass = firstIsMedia ? "write_external" : "read_local";
    const firstStepSideEffect = firstIsMedia;
    const existingRun = runtime.getRun(runId);
    if (
      !existingRun &&
      !runTaint &&
      opts.routineId === undefined &&
      opts.authorityCeiling === undefined
    ) {
      startBotRunWithStep({
        db,
        runtime,
        bot,
        runId,
        chainId,
        stepId,
        stepKind: firstStepKind,
        actionClass: firstStepActionClass,
        sideEffect: firstStepSideEffect,
        actorId,
        prompt: effectivePrompt,
        projectId,
        reasonCode: "live_run_started",
      });
    } else {
      runInSavepointTx(db, () => {
        if (!existingRun) {
          runtime.createRun({
            runId,
            botId: bot.botId,
            domain: mapRoleToRunDomain(bot.role),
            chainId,
            ...(opts.routineId ? { routineId: opts.routineId } : {}),
            rootPrincipal: actorId,
            taint: runTaint,
            authorityCeiling: effectiveAuthorityCeiling,
            policyEpoch: bot.policyEpoch,
          });
        }
        const persistedPromptText = reconstructPersistedPrompt(runtime, runId);
        if (persistedPromptText.length === 0 && effectivePrompt.length > 0) {
          appendPromptChunks(runtime, runId, effectivePrompt, projectId);
        }
        if (existingRun?.state === "RUNNING") {
          for (const step of runtime.listSteps(runId)) {
            if (step.state === "executing" && !step.sideEffect) {
              runtime.failStep(step.stepId, "resume_recovery", "interrupted_before_completion");
            }
          }
        } else {
          runtime.transitionRun(runId, "RUNNING", {
            reasonCode: isResumingWaitingApproval ? "approval_resumed" : "live_run_started",
          });
        }
        if (!resumePausedStepId) {
          const stepInputPrompt = reconstructPersistedPrompt(runtime, runId) || effectivePrompt;
          runtime.planStep({
            stepId,
            runId,
            kind: firstStepKind,
            actionClass: firstStepActionClass,
            sideEffect: firstStepSideEffect,
            inputSha256: sha256Hex(stepInputPrompt),
          });
          runtime.startStep(stepId);
        }
      });
    }

    opts.broadcaster?.emitBotStatusChanged({
      botId: bot.botId,
      runId,
      previousState: existingRun?.state ?? bot.state,
      state: "RUNNING",
      reason: isResumingWaitingApproval ? "approval_resumed" : "live_run_started",
    });

    const firstStepId = stepId;
    let activeStepId = stepId;
    let activeStepPrompt =
      resumeStartStepIdx > 0 && resumePreviousOutput !== null && startPlanStep
        ? formatNextStepPrompt({
            originalPrompt: effectivePrompt,
            previousStepKey: resumePreviousStepKey ?? `step_${resumeStartStepIdx}`,
            previousOutput: resumePreviousOutput,
            nextStepKey: startPlanStep.stepKey,
            nextSlot: startPlanStep.slot,
          })
        : effectivePrompt;
    let modelOutput = "";
    let awaitsOwnerForm = false;

    const failStepExecution = (err: unknown): ExecuteBotRunLiveResult => {
      const mapped = mapExecutionError(err);
      const estopMessage = "Bot execution halted while E-Stop is active";
      const txResult = runInSavepointTx(db, () => {
        const estopActive =
          isEstopFlagActive(db) || abortController.signal.aborted || mapped.code === "E_ESTOP";
        const summary = estopActive
          ? estopMessage
          : boundText(
              `Execution failed (${mapped.code}): ${mapped.message}`,
              MAX_BOT_ERROR_MESSAGE_CHARS,
            );
        return failActiveRunInTx({
          runtime,
          runId,
          stepId: activeStepId,
          gateId: estopActive ? "estop" : "llm_turn",
          targetState: estopActive ? "ESTOPPED" : "FAILED",
          reasonCode: estopActive ? "E_ESTOP" : mapped.code,
          summary,
          projectId,
        });
      });
      if (txResult.alreadyTerminal) {
        return terminalRunErrorResult(txResult.run);
      }
      opts.broadcaster?.emitBotStatusChanged({
        botId: bot.botId,
        runId: txResult.run.runId,
        previousState: "RUNNING",
        state: txResult.run.state,
        reason: txResult.run.state === "ESTOPPED" ? "E_ESTOP" : mapped.code,
      });
      if (txResult.run.state === "ESTOPPED") {
        return {
          ok: false,
          status: 409,
          code: "E_ESTOP",
          message: estopMessage,
        };
      }
      return {
        ok: false,
        status: mapped.status,
        code: mapped.code,
        message: mapped.message,
      };
    };

    const failStepSafety = (safetyViolation: string): ExecuteBotRunLiveResult => {
      const failMessage = `Deliverable validation failed: ${safetyViolation}`;
      const txResult = runInSavepointTx(db, () => {
        const estopActive = isEstopFlagActive(db) || abortController.signal.aborted;
        if (estopActive) {
          return failActiveRunInTx({
            runtime,
            runId,
            stepId: activeStepId,
            gateId: "estop",
            targetState: "ESTOPPED",
            reasonCode: "E_ESTOP",
            summary: "Bot execution halted while E-Stop is active",
            projectId,
          });
        }
        return failActiveRunInTx({
          runtime,
          runId,
          stepId: activeStepId,
          gateId: "deliverable_safety",
          targetState: "FAILED",
          reasonCode: "deliverable_validation_failed",
          summary: failMessage,
          projectId,
        });
      });
      if (txResult.alreadyTerminal) {
        return terminalRunErrorResult(txResult.run);
      }
      const isEstop = txResult.run.state === "ESTOPPED";
      opts.broadcaster?.emitBotStatusChanged({
        botId: bot.botId,
        runId: txResult.run.runId,
        previousState: "RUNNING",
        state: txResult.run.state,
        reason: isEstop ? "E_ESTOP" : "deliverable_validation_failed",
      });
      return isEstop
        ? {
            ok: false,
            status: 409,
            code: "E_ESTOP",
            message: "Bot execution halted while E-Stop is active",
          }
        : {
            ok: false,
            status: 502,
            code: "deliverable_validation_failed",
            message: failMessage,
          };
    };

    const rawInstructionsMd = resolveBotInstructionsMd(db, bot.botId, opts.instructionsMd);
    const instructionsMd = appendInternalNonDisclosureRule(rawInstructionsMd);
    const allowedMcpTools = resolveBotAllowedMcpTools(db, bot.botId, opts.allowedMcpTools);
    let previousOutput: string | null = resumePreviousOutput;
    let previousStepKey: string | null = resumePreviousStepKey;
    let mediaSlotIndex = 0;

    for (let stepIdx = resumeStartStepIdx; stepIdx < plannedSteps.length; stepIdx += 1) {
      const stepPlan = plannedSteps[stepIdx];
      if (!stepPlan) break;

      if (stepIdx > resumeStartStepIdx) {
        if (isEstopFlagActive(db) || abortController.signal.aborted) {
          return failStepExecution(
            new BotModelExecutionError("E_ESTOP", "Bot execution halted while E-Stop is active"),
          );
        }
        activeStepPrompt = formatNextStepPrompt({
          originalPrompt: effectivePrompt,
          previousStepKey: previousStepKey ?? `step_${stepIdx}`,
          previousOutput: previousOutput ?? "",
          nextStepKey: stepPlan.stepKey,
          nextSlot: stepPlan.slot,
        });
        activeStepId = `step_${randomUUID().replaceAll("-", "")}`;
        const nextIsMedia = stepPlan.slot === "bot_media";
        const nextStepKind = nextIsMedia ? "tool" : "llm_turn";
        const nextStepPrep = runInSavepointTx(db, () => {
          const current = runtime.requireRun(runId);
          if (TERMINAL_BOT_RUN_STATES.has(current.state)) {
            return { kind: "terminal" as const, run: current };
          }
          if (isEstopFlagActive(db) || abortController.signal.aborted) {
            const estopMessage = "Bot execution halted while E-Stop is active";
            const res = failActiveRunInTx({
              runtime,
              runId,
              stepId: activeStepId,
              gateId: "estop",
              targetState: "ESTOPPED",
              reasonCode: "E_ESTOP",
              summary: estopMessage,
              projectId,
            });
            return res.alreadyTerminal
              ? { kind: "terminal" as const, run: res.run }
              : { kind: "estopped" as const, run: res.run, message: estopMessage };
          }
          const midCheck = validateRunnableBot(db, botId, nowFn());
          if (!midCheck.ok) {
            const res = failActiveRunInTx({
              runtime,
              runId,
              stepId: activeStepId,
              gateId: "mid_run_guard",
              targetState: midCheck.code === "E_ESTOP" ? "ESTOPPED" : "FAILED",
              reasonCode: midCheck.code,
              summary: midCheck.message,
              projectId,
            });
            return res.alreadyTerminal
              ? { kind: "terminal" as const, run: res.run }
              : {
                  kind: "guard_failed" as const,
                  run: res.run,
                  status: midCheck.status,
                  code: midCheck.code,
                  message: midCheck.message,
                };
          }
          if (midCheck.bot.policyEpoch !== bot.policyEpoch) {
            const epochMessage = `Bot policy epoch changed mid-run (${bot.policyEpoch} -> ${midCheck.bot.policyEpoch})`;
            const res = failActiveRunInTx({
              runtime,
              runId,
              stepId: activeStepId,
              gateId: "policy_epoch",
              targetState: "FAILED",
              reasonCode: "policy_epoch_changed",
              summary: epochMessage,
              projectId,
            });
            return res.alreadyTerminal
              ? { kind: "terminal" as const, run: res.run }
              : {
                  kind: "guard_failed" as const,
                  run: res.run,
                  status: 409 as const,
                  code: "policy_epoch_changed",
                  message: epochMessage,
                };
          }
          runtime.planStep({
            stepId: activeStepId,
            runId,
            kind: nextStepKind,
            actionClass: nextIsMedia ? "write_external" : "read_local",
            sideEffect: nextIsMedia,
            inputSha256: sha256Hex(activeStepPrompt),
          });
          runtime.startStep(activeStepId);
          return { kind: "ready" as const };
        });

        if (nextStepPrep.kind === "terminal") {
          return terminalRunErrorResult(nextStepPrep.run);
        }
        if (nextStepPrep.kind === "estopped") {
          opts.broadcaster?.emitBotStatusChanged({
            botId: bot.botId,
            runId: nextStepPrep.run.runId,
            previousState: "RUNNING",
            state: nextStepPrep.run.state,
            reason: "E_ESTOP",
          });
          return { ok: false, status: 409, code: "E_ESTOP", message: nextStepPrep.message };
        }
        if (nextStepPrep.kind === "guard_failed") {
          opts.broadcaster?.emitBotStatusChanged({
            botId: bot.botId,
            runId: nextStepPrep.run.runId,
            previousState: "RUNNING",
            state: nextStepPrep.run.state,
            reason: nextStepPrep.code,
          });
          return {
            ok: false,
            status: nextStepPrep.status,
            code: nextStepPrep.code,
            message: nextStepPrep.message,
          };
        }
      }

      if (stepPlan.slot === "bot_media") {
        let mediaResult: Awaited<ReturnType<typeof executeBotMediaStep>>;
        let mediaParams: ReturnType<typeof BotMediaStepParamsSchema.parse>;
        let mediaBindingRecord: ReturnType<typeof botStore.getProviderBinding> = null;
        let mediaKnownSecrets: string[] = [];
        let queuedTxOutcome:
          | { readonly kind: "terminal"; readonly run: BotRunRecord }
          | { readonly kind: "estopped"; readonly run: BotRunRecord; readonly message: string }
          | { readonly kind: "queued"; readonly run: BotRunRecord; readonly summary: string }
          | null = null;
        try {
          if (!stepPlan.bindingId) {
            throw new BotModelExecutionError(
              "missing_binding",
              "bot_media route step requires a registered http-media provider binding",
            );
          }
          const bindingRecord = botStore.getProviderBinding(stepPlan.bindingId);
          if (!bindingRecord) {
            throw new BotModelExecutionError(
              "binding_not_found",
              `Provider binding '${stepPlan.bindingId}' not found`,
            );
          }
          if (
            bindingRecord.harness !== "http-media" ||
            !bindingRecord.adapter ||
            !bindingRecord.endpoint
          ) {
            throw new BotModelExecutionError(
              "invalid_route_step_harness",
              `bot_media step requires an 'http-media' binding with adapter and endpoint`,
            );
          }
          mediaBindingRecord = bindingRecord;
          mediaParams = BotMediaStepParamsSchema.parse(JSON.parse(stepPlan.paramsJson));
          if (mediaParams.kind === "video" && stepIdx < plannedSteps.length - 1) {
            throw new BotModelExecutionError(
              "queued_media_must_be_last_step",
              "Queued video bot_media step must be the last step in the pipeline",
            );
          }
          const registry = opts.media?.registry ?? createDefaultMediaAdapterRegistry();
          const adapter = registry.get(bindingRecord.adapter);
          if (!adapter) {
            throw new BotModelExecutionError(
              "unknown_media_adapter",
              `Media adapter '${bindingRecord.adapter}' is not registered`,
            );
          }
          runInSavepointTx(db, () => {
            runtime.appendEvent(runId, "bot.route_resolved", {
              stepId: activeStepId,
              seq: stepPlan.seq,
              stepKey: stepPlan.stepKey,
              slot: stepPlan.slot,
              lane: "bot_media",
              bindingId: stepPlan.bindingId,
              harness: bindingRecord.harness,
              provider: bindingRecord.adapter,
              model: bindingRecord.model,
              tier: stepPlan.tier,
              usedFallback: false,
              toolsStripped: true,
              ...(effectiveTimeoutMs !== undefined ? { timeoutMs: effectiveTimeoutMs } : {}),
            });
          });

          const currentRunForPolicy = runtime.requireRun(runId);
          const effectiveRunCeiling = Math.min(
            effectiveAuthorityCeiling,
            currentRunForPolicy.authorityCeiling,
          );
          const effectiveRunTaint = runTaint || currentRunForPolicy.taint;
          const clampedCeiling: AutonomyLevel =
            effectiveRunCeiling <= 0
              ? 0
              : effectiveRunCeiling === 1
                ? 1
                : effectiveRunCeiling === 2
                  ? 2
                  : 3;
          const mediaTarget = `${adapter.id}:${bindingRecord.model}`;
          const scopedTargets = [...(opts.media?.scopedWriteExternalTargets ?? [])];
          const mediaPolicyPayloadSha256 = sha256Hex(
            stableStringify([
              bot.botId,
              stepPlan.seq,
              stepPlan.stepKey,
              stepPlan.paramsJson,
              bindingRecord.bindingId,
              bindingRecord.endpoint,
              bindingRecord.model,
              effectivePrompt,
            ]),
          );
          const policySnapshot = botStore.buildPolicySnapshot(bot.botId, {
            chainAuthorityCeiling: clampedCeiling,
            scopedWriteExternalTargets: scopedTargets,
            registeredTools: [
              {
                tool: "bot.media",
                class: "write_external",
                reversible: true,
              },
            ],
          });
          const primaryDecision = evaluateBotPolicy(
            {
              actionId: activeStepId,
              botId: bot.botId,
              runId,
              chainId,
              tool: "bot.media",
              class: "write_external",
              reversible: true,
              target: { kind: "origin", value: mediaTarget },
              payloadSha256: mediaPolicyPayloadSha256,
              taint: effectiveRunTaint,
              policyEpoch: currentRunForPolicy.policyEpoch,
            },
            policySnapshot,
          );
          const policyDecision =
            primaryDecision.kind === "ask" && scopedTargets.includes(bindingRecord.endpoint)
              ? evaluateBotPolicy(
                  {
                    actionId: activeStepId,
                    botId: bot.botId,
                    runId,
                    chainId,
                    tool: "bot.media",
                    class: "write_external",
                    reversible: true,
                    target: { kind: "origin", value: bindingRecord.endpoint },
                    payloadSha256: mediaPolicyPayloadSha256,
                    taint: effectiveRunTaint,
                    policyEpoch: currentRunForPolicy.policyEpoch,
                  },
                  policySnapshot,
                )
              : primaryDecision;

          if (policyDecision.kind === "deny") {
            throw new BotModelExecutionError(
              "policy_denied",
              `Media step denied by policy (${policyDecision.rule})`,
            );
          }

          if (policyDecision.kind === "ask") {
            const policyCheckNowMs = nowFn();
            let approvalConsumed = false;
            if (hasSqliteTable(db, "bot_approvals")) {
              const candidateApprovals = db
                .prepare(
                  `SELECT approval_id
                     FROM bot_approvals
                    WHERE bot_id = ?
                      AND run_id = ?
                      AND action_class = 'write_external'
                      AND status = 'approved'
                      AND consumed_at IS NULL
                      AND payload_sha256 = ?
                      AND policy_epoch = ?
                      AND expires_at > ?
                    ORDER BY approved_at DESC, created_at DESC
                    LIMIT 4`,
                )
                .all(
                  bot.botId,
                  runId,
                  mediaPolicyPayloadSha256,
                  currentRunForPolicy.policyEpoch,
                  policyCheckNowMs,
                ) as Array<{ readonly approval_id: string }>;
              for (const candidate of candidateApprovals) {
                const consumed = consumeApprovalRecord(db, {
                  approvalId: candidate.approval_id,
                  botId: bot.botId,
                  runId,
                  actionClass: "write_external",
                  payloadSha256: mediaPolicyPayloadSha256,
                  policyEpoch: currentRunForPolicy.policyEpoch,
                  nowMs: policyCheckNowMs,
                });
                if (consumed.consumed) {
                  approvalConsumed = true;
                  break;
                }
              }
            }

            if (!approvalConsumed) {
              const actionId = `media:${stepPlan.seq}:${stepPlan.stepKey}`;
              const summary = `Approval required before external media execution (${mediaTarget})`;
              const approvalPause = runInSavepointTx(db, () => {
                const current = runtime.requireRun(runId);
                if (TERMINAL_BOT_RUN_STATES.has(current.state)) {
                  return { kind: "terminal" as const, run: current };
                }
                if (isEstopFlagActive(db) || abortController.signal.aborted) {
                  const estopMessage = "Bot execution halted while E-Stop is active";
                  const res = failActiveRunInTx({
                    runtime,
                    runId,
                    stepId: activeStepId,
                    gateId: "estop",
                    targetState: "ESTOPPED",
                    reasonCode: "E_ESTOP",
                    summary: estopMessage,
                    projectId,
                  });
                  return res.alreadyTerminal
                    ? { kind: "terminal" as const, run: res.run }
                    : { kind: "estopped" as const, run: res.run, message: estopMessage };
                }
                let createdApproval: {
                  readonly approvalId: string;
                  readonly policyEpoch: number;
                  readonly expiresAt: number;
                } | null = null;
                let pendingApprovalId: string | undefined;
                if (hasSqliteTable(db, "bot_approvals")) {
                  const existingPending = db
                    .prepare(
                      `SELECT approval_id
                         FROM bot_approvals
                        WHERE bot_id = ?
                          AND run_id = ?
                          AND action_class = 'write_external'
                          AND status = 'pending'
                          AND payload_sha256 = ?
                          AND policy_epoch = ?
                          AND expires_at > ?
                        LIMIT 1`,
                    )
                    .get(
                      bot.botId,
                      runId,
                      mediaPolicyPayloadSha256,
                      currentRunForPolicy.policyEpoch,
                      policyCheckNowMs,
                    ) as { readonly approval_id?: string } | undefined;
                  if (existingPending?.approval_id) {
                    pendingApprovalId = existingPending.approval_id;
                  } else {
                    const created = createApprovalRequestRecord(
                      db,
                      {
                        botId: bot.botId,
                        runId,
                        actionId,
                        actionClass: "write_external",
                        reversible: false,
                        tainted: effectiveRunTaint,
                        payloadSha256: mediaPolicyPayloadSha256,
                        ttlSec: policyDecision.approvalTtlSec,
                      },
                      policyCheckNowMs,
                    );
                    pendingApprovalId = created.approvalId;
                    createdApproval = {
                      approvalId: created.approvalId,
                      policyEpoch: created.policyEpoch,
                      expiresAt: created.expiresAt,
                    };
                  }
                }
                const waitingRun = runtime.transitionRun(runId, "WAITING_APPROVAL", {
                  reasonCode: policyDecision.rule,
                  metadata: {
                    stepId: activeStepId,
                    actionClass: "write_external",
                    target: mediaTarget,
                    ...(pendingApprovalId ? { approvalId: pendingApprovalId } : {}),
                    summary,
                  },
                });
                runtime.appendEvent(runId, "run.outcome", {
                  state: waitingRun.state,
                  summary,
                  actionClass: "write_external",
                  target: mediaTarget,
                  ...(pendingApprovalId ? { approvalId: pendingApprovalId } : {}),
                  projectId: projectId ?? null,
                });
                return {
                  kind: "waiting_approval" as const,
                  run: waitingRun,
                  summary,
                  createdApproval,
                };
              });

              if (approvalPause.kind === "terminal") {
                return terminalRunErrorResult(approvalPause.run);
              }
              if (approvalPause.kind === "estopped") {
                opts.broadcaster?.emitBotStatusChanged({
                  botId: bot.botId,
                  runId: approvalPause.run.runId,
                  previousState: "RUNNING",
                  state: approvalPause.run.state,
                  reason: "E_ESTOP",
                });
                return {
                  ok: false,
                  status: 409,
                  code: "E_ESTOP",
                  message: approvalPause.message,
                };
              }
              if (approvalPause.createdApproval) {
                opts.broadcaster?.emitApprovalCreated({
                  approvalId: approvalPause.createdApproval.approvalId,
                  botId: bot.botId,
                  runId,
                  actionId,
                  actionClass: "write_external",
                  reversible: false,
                  tainted: effectiveRunTaint,
                  policyEpoch: approvalPause.createdApproval.policyEpoch,
                  expiresAt: new Date(approvalPause.createdApproval.expiresAt).toISOString(),
                });
              }
              opts.broadcaster?.emitBotStatusChanged({
                botId: bot.botId,
                runId: approvalPause.run.runId,
                previousState: "RUNNING",
                state: approvalPause.run.state,
                reason: policyDecision.rule,
              });
              return {
                ok: true,
                bot,
                run: {
                  runId: approvalPause.run.runId,
                  botId: approvalPause.run.botId,
                  state: approvalPause.run.state,
                  prompt,
                  summary: approvalPause.summary,
                  createdAt: approvalPause.run.createdAt,
                  updatedAt: approvalPause.run.updatedAt,
                },
              };
            }
          }

          let verifiedReferenceImageBase64: string | null = null;
          if (mediaParams.referenceImageSha256 !== undefined) {
            const refSha = mediaParams.referenceImageSha256.trim().toLowerCase();
            const maybeStreamingVault = vault as ArtifactVault & {
              verifyFile?: (vaultRef: string) => Promise<{
                readonly vaultRef: string;
                readonly sha256: string;
                readonly bytes: number;
              } | null>;
            };
            if (typeof maybeStreamingVault.verifyFile === "function") {
              const verifiedFile =
                (await maybeStreamingVault.verifyFile(`sha256:${refSha}`)) ??
                (await maybeStreamingVault.verifyFile(refSha));
              if (
                !verifiedFile ||
                verifiedFile.sha256 !== refSha ||
                verifiedFile.bytes <= 0 ||
                verifiedFile.bytes > MAX_REFERENCE_IMAGE_BYTES
              ) {
                throw new BotModelExecutionError(
                  "reference_image_unavailable",
                  `Reference image '${refSha}' is missing, invalid, or exceeds ${MAX_REFERENCE_IMAGE_BYTES} bytes`,
                );
              }
            }
            let refBlob: ReturnType<ArtifactVault["get"]> = null;
            try {
              refBlob = vault.get(`sha256:${refSha}`) ?? vault.get(refSha);
            } catch {
              throw new BotModelExecutionError(
                "reference_image_unavailable",
                `Reference image '${refSha}' exceeds in-memory vault read limit`,
              );
            }
            if (
              !refBlob ||
              refBlob.bytes.byteLength <= 0 ||
              refBlob.bytes.byteLength > MAX_REFERENCE_IMAGE_BYTES ||
              refBlob.sha256 !== refSha ||
              createHash("sha256").update(refBlob.bytes).digest("hex") !== refSha
            ) {
              throw new BotModelExecutionError(
                "reference_image_unavailable",
                `Reference image '${refSha}' is missing, oversized, or failed sha256 verification`,
              );
            }
            verifiedReferenceImageBase64 = refBlob.bytes.toString("base64");
          }

          const parsedUrl = new URL(bindingRecord.endpoint);
          const isLoopback = isLoopbackEndpointHost(parsedUrl.hostname);
          const requiresApiKey = !isLoopback || bindingRecord.authMode === "vault_ref";
          const mediaStepTimeoutMs = effectiveTimeoutMs ?? LIVE_BOT_ONESHOT_TIMEOUT_MS;
          const mediaStepDeadlineAt = Date.now() + mediaStepTimeoutMs;
          let apiKey: string | null = null;
          if (opts.media?.secrets) {
            apiKey = await raceMediaLookupWithDeadlineAndSignal(
              resolveProviderApiKey(opts.media.secrets, bindingRecord.vaultRef, {
                required: requiresApiKey,
              }),
              mediaStepDeadlineAt,
              abortController.signal,
            );
          } else if (requiresApiKey) {
            throw new ProviderSecretError(
              "secret_not_configured",
              "Provider secret store is unavailable for media execution",
            );
          }
          const remainingMediaTimeoutMs = mediaStepDeadlineAt - Date.now();
          if (remainingMediaTimeoutMs <= 0) {
            throw new BotModelExecutionError(
              "model_timeout",
              "Media step timed out before provider request",
            );
          }
          const allowedHosts = opts.media?.settings?.().providers?.httpEndpointHosts ?? [];
          const knownSecrets = apiKey !== null ? [apiKey] : [];
          mediaKnownSecrets = knownSecrets;
          const mediaCtx = createMediaAdapterContext({
            endpoint: bindingRecord.endpoint,
            ...(apiKey !== null ? { authorization: `Bearer ${apiKey}` } : {}),
            allowedHosts,
            allowLoopback: opts.media?.allowLoopback ?? isLoopback,
            downloadAllowLoopback: opts.media?.downloadAllowLoopback ?? false,
            timeoutMs: remainingMediaTimeoutMs,
            signal: abortController.signal,
            tmpDir: opts.media?.tmpDir,
            knownSecrets,
            ssrfOptions: opts.media?.ssrfOptions,
            transport: opts.media?.transport,
            resolveReferenceImageBase64: async (sha256: string) => {
              const normalized = sha256.trim().toLowerCase();
              if (
                mediaParams.referenceImageSha256 !== undefined &&
                normalized === mediaParams.referenceImageSha256.trim().toLowerCase() &&
                verifiedReferenceImageBase64 !== null
              ) {
                return verifiedReferenceImageBase64;
              }
              return null;
            },
          });
          const sink = createMediaArtifactSink({
            vault: toMediaVaultFileWriter(vault),
            tmpDir: opts.media?.tmpDir,
            probeMp4,
          });
          const ledger = opts.media?.ledger ?? new MediaSlotLedger({ db, nowMs: nowFn });
          const approvedIntentSha256 = sha256Hex(
            JSON.stringify([bot.botId, runId, stepPlan.seq, stepPlan.stepKey, effectivePrompt]),
          );
          const currentSlotIndex = mediaSlotIndex;
          mediaSlotIndex += 1;
          mediaResult = await executeBotMediaStep({
            db,
            ledger,
            adapter,
            ctx: mediaCtx,
            sink,
            botId: bot.botId,
            runId,
            seq: stepPlan.seq,
            slotIndex: currentSlotIndex,
            accountId: bindingRecord.bindingId,
            approvedIntentSha256,
            endpoint: bindingRecord.endpoint,
            model: bindingRecord.model,
            prompt: activeStepPrompt,
            params: mediaParams,
            budgetCeilingMicros: opts.media?.budgetCeilingMicros ?? 10_000_000,
            maxSlotsPerRun: opts.media?.maxSlotsPerRun,
            nowMs: nowFn(),
            onQueuedInTx: (queued) => {
              const current = runtime.requireRun(runId);
              if (TERMINAL_BOT_RUN_STATES.has(current.state)) {
                ledger.markUncertain(queued.effectId, { nowMs: nowFn() });
                queuedTxOutcome = { kind: "terminal", run: current };
                return;
              }
              if (isEstopFlagActive(db) || abortController.signal.aborted) {
                ledger.markUncertain(queued.effectId, { nowMs: nowFn() });
                const estopMessage = "Bot execution halted while E-Stop is active";
                const res = failActiveRunInTx({
                  runtime,
                  runId,
                  stepId: activeStepId,
                  gateId: "estop",
                  targetState: "ESTOPPED",
                  reasonCode: "E_ESTOP",
                  summary: estopMessage,
                  projectId,
                });
                queuedTxOutcome = res.alreadyTerminal
                  ? { kind: "terminal", run: res.run }
                  : { kind: "estopped", run: res.run, message: estopMessage };
                return;
              }
              runtime.completeStep(activeStepId, {
                outputSha256: sha256Hex(`media_queued:${queued.effectId}:${queued.remoteJobId}`),
                outputRef: `media:${queued.effectId}`,
              });
              if (bindingRecord.adapter && bindingRecord.endpoint) {
                runtime.appendEvent(runId, "media.job_submitted", {
                  effectId: queued.effectId,
                  remoteJobId: queued.remoteJobId,
                  adapter: bindingRecord.adapter,
                  bindingId: bindingRecord.bindingId,
                  endpoint: bindingRecord.endpoint,
                  model: bindingRecord.model,
                  authMode: bindingRecord.authMode,
                  vaultRef: bindingRecord.vaultRef ?? null,
                  requireAudioTrack: mediaParams.audio === true,
                  ...(queued.downloadUrl ? { downloadUrl: queued.downloadUrl } : {}),
                });
              }
              const summary = `Media job submitted (${queued.remoteJobId})`;
              const waitingRun = runtime.transitionRun(runId, "WAITING_DELEGATION", {
                reasonCode: "media_job_submitted",
                metadata: {
                  effectId: queued.effectId,
                  remoteJobId: queued.remoteJobId,
                  stepId: activeStepId,
                  bindingId: stepPlan.bindingId,
                  summary,
                },
              });
              runtime.appendEvent(runId, "run.outcome", {
                state: waitingRun.state,
                summary,
                effectId: queued.effectId,
                remoteJobId: queued.remoteJobId,
                projectId: projectId ?? null,
              });
              queuedTxOutcome = { kind: "queued", run: waitingRun, summary };
            },
          });
        } catch (err) {
          return failStepExecution(err);
        }

        if (mediaResult.kind === "queued") {
          const outcome = queuedTxOutcome as
            | { readonly kind: "terminal"; readonly run: BotRunRecord }
            | { readonly kind: "estopped"; readonly run: BotRunRecord; readonly message: string }
            | { readonly kind: "queued"; readonly run: BotRunRecord; readonly summary: string }
            | null;
          if (!outcome) {
            return failStepExecution(
              new BotModelExecutionError(
                "media_queued_tx_missing",
                "Queued media submission did not commit snapshot state",
              ),
            );
          }
          if (outcome.kind === "terminal") {
            return terminalRunErrorResult(outcome.run);
          }
          if (outcome.kind === "estopped") {
            opts.broadcaster?.emitBotStatusChanged({
              botId: bot.botId,
              runId: outcome.run.runId,
              previousState: "RUNNING",
              state: outcome.run.state,
              reason: "E_ESTOP",
            });
            return { ok: false, status: 409, code: "E_ESTOP", message: outcome.message };
          }
          opts.broadcaster?.emitBotStatusChanged({
            botId: bot.botId,
            runId: outcome.run.runId,
            previousState: "RUNNING",
            state: outcome.run.state,
            reason: "media_job_submitted",
          });
          return {
            ok: true,
            bot,
            run: {
              runId: outcome.run.runId,
              botId: outcome.run.botId,
              state: outcome.run.state,
              prompt,
              summary: outcome.summary,
              createdAt: outcome.run.createdAt,
              updatedAt: outcome.run.updatedAt,
            },
          };
        }

        if (mediaResult.kind === "sync") {
          try {
            assertMetadataFreeOfSecrets(mediaResult.receiptId, mediaKnownSecrets, "receiptId");
          } catch (err) {
            return failStepExecution(err);
          }
          if (
            typeof mediaResult.stored.width !== "number" ||
            !Number.isInteger(mediaResult.stored.width) ||
            mediaResult.stored.width <= 0 ||
            typeof mediaResult.stored.height !== "number" ||
            !Number.isInteger(mediaResult.stored.height) ||
            mediaResult.stored.height <= 0
          ) {
            return failStepExecution(
              new BotModelExecutionError(
                "invalid_image_dimensions",
                "Generated image artifact lacks valid positive width and height dimensions",
              ),
            );
          }
          const imageDeliverableId = `deliv_img_${mediaResult.effectId.slice(0, 24)}`;
          const imageManifest = JSON.stringify({
            images: [
              {
                width: mediaResult.stored.width,
                height: mediaResult.stored.height,
                colorSpace: "srgb",
                bytes: mediaResult.stored.bytes,
                alt: buildPromptPreview(activeStepPrompt, 240) || "Generated image",
                vaultRef: mediaResult.stored.vaultRef,
                sha256: mediaResult.stored.sha256,
              },
            ],
          });
          const manifestStored = storeDeliverableArtifact(vault, imageDeliverableId, imageManifest);
          const extReceiptDeliverableId = `deliv_ext_${mediaResult.effectId.slice(0, 24)}`;
          const extReceiptPayload = {
            stepId: activeStepId,
            receiptId: mediaResult.receiptId,
            provider: mediaBindingRecord?.adapter ?? "http-media",
            consumedPayloadSha256: mediaResult.stored.sha256,
            allowanceLedgerId: mediaResult.effectId,
          };
          const extReceiptStored = storeDeliverableArtifact(
            vault,
            extReceiptDeliverableId,
            JSON.stringify(extReceiptPayload),
          );
          const isFinalStep = stepIdx === plannedSteps.length - 1;

          const syncOutcome = runInSavepointTx(db, () => {
            const current = runtime.requireRun(runId);
            if (TERMINAL_BOT_RUN_STATES.has(current.state)) {
              return { kind: "terminal" as const, run: current };
            }
            if (isEstopFlagActive(db) || abortController.signal.aborted) {
              const estopMessage = "Bot execution halted while E-Stop is active";
              const res = failActiveRunInTx({
                runtime,
                runId,
                stepId: activeStepId,
                gateId: "estop",
                targetState: "ESTOPPED",
                reasonCode: "E_ESTOP",
                summary: estopMessage,
                projectId,
              });
              return res.alreadyTerminal
                ? { kind: "terminal" as const, run: res.run }
                : { kind: "estopped" as const, run: res.run, message: estopMessage };
            }
            runtime.completeStep(activeStepId, {
              outputSha256: mediaResult.stored.sha256,
              outputRef: mediaResult.stored.vaultRef,
            });
            runtime.registerDeliverableDraft({
              deliverableId: extReceiptDeliverableId,
              runId,
              stepId: activeStepId,
              issuer: "desk",
              type: "external_effect",
              vaultRef: extReceiptStored.vaultRef,
              artifactSha256: extReceiptStored.sha256,
              required: true,
              signoffRequired: false,
            });
            runtime.validateDeliverable(extReceiptDeliverableId, {
              trustedCommitReceipt: extReceiptPayload,
            });
            runtime.sealDeliverable(extReceiptDeliverableId, mediaResult.receiptId);
            runtime.registerDeliverableDraft({
              deliverableId: imageDeliverableId,
              runId,
              stepId: activeStepId,
              type: "image_set",
              vaultRef: manifestStored.vaultRef,
              artifactSha256: manifestStored.sha256,
              required: true,
              signoffRequired: true,
            });
            const validation = runtime.validateDeliverable(imageDeliverableId);
            if (!validation.result.pass) {
              const failMessage = `Deliverable validation failed: ${validation.result.findings.map((f) => f.code).join(", ")}`;
              const failedRun = runtime.transitionRun(runId, "FAILED", {
                reasonCode: "deliverable_validation_failed",
                metadata: { projectId: projectId ?? null, summary: failMessage },
              });
              runtime.appendEvent(runId, "run.outcome", {
                state: failedRun.state,
                summary: failMessage,
                projectId: projectId ?? null,
                errorCode: "deliverable_validation_failed",
              });
              return { kind: "validation_failed" as const, run: failedRun, message: failMessage };
            }
            let approvalRecord: { readonly approvalId: string; readonly expiresAt: number } | null =
              null;
            if (hasSqliteTable(db, "bot_approvals")) {
              const createdApproval = createApprovalRequestRecord(
                db,
                {
                  botId: bot.botId,
                  runId,
                  actionId: imageDeliverableId,
                  actionClass: "deliverable_signoff",
                  reversible: false,
                  tainted: runTaint,
                  payloadSha256: manifestStored.sha256,
                  ttlSec: 600,
                },
                nowFn(),
              );
              approvalRecord = {
                approvalId: createdApproval.approvalId,
                expiresAt: createdApproval.expiresAt,
              };
            }
            if (!isFinalStep) {
              return { kind: "continued" as const, approvalRecord };
            }
            runtime.transitionRun(runId, "VERIFYING", {
              reasonCode: "media_deliverable_verifying",
            });
            const awaitingRun = runtime.transitionRun(runId, "AWAITING_SIGNOFF", {
              reasonCode: "media_deliverable_ready_for_signoff",
              metadata: {
                effectId: mediaResult.effectId,
                deliverableId: imageDeliverableId,
                receiptId: mediaResult.receiptId,
                summary: mediaResult.outputLine,
              },
            });
            runtime.appendEvent(runId, "run.outcome", {
              state: awaitingRun.state,
              summary: mediaResult.outputLine,
              deliverableId: imageDeliverableId,
              effectId: mediaResult.effectId,
              projectId: projectId ?? null,
            });
            return {
              kind: "awaiting_signoff" as const,
              run: awaitingRun,
              summary: mediaResult.outputLine,
              approvalRecord,
            };
          });

          if (syncOutcome.kind === "terminal") {
            return terminalRunErrorResult(syncOutcome.run);
          }
          if (syncOutcome.kind === "estopped") {
            opts.broadcaster?.emitBotStatusChanged({
              botId: bot.botId,
              runId: syncOutcome.run.runId,
              previousState: "RUNNING",
              state: syncOutcome.run.state,
              reason: "E_ESTOP",
            });
            return { ok: false, status: 409, code: "E_ESTOP", message: syncOutcome.message };
          }
          if (syncOutcome.kind === "validation_failed") {
            opts.broadcaster?.emitBotStatusChanged({
              botId: bot.botId,
              runId: syncOutcome.run.runId,
              previousState: "RUNNING",
              state: syncOutcome.run.state,
              reason: "deliverable_validation_failed",
            });
            return {
              ok: false,
              status: 502,
              code: "deliverable_validation_failed",
              message: syncOutcome.message,
            };
          }
          if (syncOutcome.approvalRecord) {
            opts.broadcaster?.emitApprovalCreated({
              approvalId: syncOutcome.approvalRecord.approvalId,
              botId: bot.botId,
              runId,
              actionId: imageDeliverableId,
              actionClass: "bot_contact",
              reversible: false,
              tainted: runTaint,
              policyEpoch: bot.policyEpoch,
              expiresAt: new Date(syncOutcome.approvalRecord.expiresAt).toISOString(),
            });
          }
          if (syncOutcome.kind === "awaiting_signoff") {
            opts.broadcaster?.emitBotStatusChanged({
              botId: bot.botId,
              runId: syncOutcome.run.runId,
              previousState: "RUNNING",
              state: syncOutcome.run.state,
              reason: "media_deliverable_ready_for_signoff",
            });
            return {
              ok: true,
              bot,
              run: {
                runId: syncOutcome.run.runId,
                botId: syncOutcome.run.botId,
                state: syncOutcome.run.state,
                prompt,
                summary: syncOutcome.summary,
                createdAt: syncOutcome.run.createdAt,
                updatedAt: syncOutcome.run.updatedAt,
              },
            };
          }
          previousOutput = mediaResult.outputLine;
          previousStepKey = stepPlan.stepKey;
          continue;
        }

        if (mediaResult.kind === "uncertain") {
          const uncertainOutcome = runInSavepointTx(db, () => {
            const current = runtime.requireRun(runId);
            if (TERMINAL_BOT_RUN_STATES.has(current.state)) {
              return { kind: "terminal" as const, run: current };
            }
            const estopActive = isEstopFlagActive(db) || abortController.signal.aborted;
            const summary = estopActive
              ? "Bot execution halted while E-Stop is active"
              : `Media step submit outcome uncertain (${mediaResult.code})`;
            if (estopActive) {
              const res = failActiveRunInTx({
                runtime,
                runId,
                stepId: activeStepId,
                gateId: "estop",
                targetState: "ESTOPPED",
                reasonCode: "E_ESTOP",
                summary,
                projectId,
              });
              return res.alreadyTerminal
                ? { kind: "terminal" as const, run: res.run }
                : { kind: "estopped" as const, run: res.run, message: summary };
            }
            runtime.failStep(activeStepId, "media_uncertain", summary);
            const pausedRun = runtime.transitionRun(runId, "NEEDS_YOU", {
              reasonCode: "media_submit_uncertain",
              metadata: {
                effectId: mediaResult.effectId,
                code: mediaResult.code,
                autoRetryAllowed: false,
                summary,
              },
            });
            runtime.appendEvent(runId, "run.outcome", {
              state: pausedRun.state,
              summary,
              effectId: mediaResult.effectId,
              errorCode: mediaResult.code,
            });
            return { kind: "uncertain" as const, run: pausedRun, summary };
          });
          if (uncertainOutcome.kind === "terminal") {
            return terminalRunErrorResult(uncertainOutcome.run);
          }
          if (uncertainOutcome.kind === "estopped") {
            opts.broadcaster?.emitBotStatusChanged({
              botId: bot.botId,
              runId: uncertainOutcome.run.runId,
              previousState: "RUNNING",
              state: uncertainOutcome.run.state,
              reason: "E_ESTOP",
            });
            return { ok: false, status: 409, code: "E_ESTOP", message: uncertainOutcome.message };
          }
          opts.broadcaster?.emitBotStatusChanged({
            botId: bot.botId,
            runId: uncertainOutcome.run.runId,
            previousState: "RUNNING",
            state: uncertainOutcome.run.state,
            reason: "media_submit_uncertain",
          });
          return {
            ok: false,
            status: 502,
            code: mediaResult.code,
            message: uncertainOutcome.summary,
          };
        }

        const failureCode = mediaResult.code;
        const failureMessage =
          mediaResult.kind === "refused"
            ? mediaResult.message
            : `Media provider rejected request (${mediaResult.httpStatus}: ${mediaResult.code})`;
        return failStepExecution(new BotModelExecutionError(failureCode, failureMessage));
      }

      let stepOutput: string;
      try {
        let binding: BotModelBindingInfo | null = null;
        if (stepPlan.bindingId) {
          const bindingRecord = botStore.getProviderBinding(stepPlan.bindingId);
          if (!bindingRecord) {
            throw new BotModelExecutionError(
              "binding_not_found",
              `Provider binding '${stepPlan.bindingId}' not found`,
            );
          }
          binding = {
            bindingId: bindingRecord.bindingId,
            harness: bindingRecord.harness,
            model: bindingRecord.model,
            authMode: bindingRecord.authMode,
            endpoint: bindingRecord.endpoint,
            vaultRef: bindingRecord.vaultRef,
            adapter: bindingRecord.adapter ?? null,
          };
        }

        const expectedBinding =
          stepPlan.enforceBindingSpec && binding
            ? buildExpectedBindingForRecord(binding, opts.expectedBinding)
            : opts.expectedBinding;
        const botPref = !expectedBinding ? readBotProviderPreferenceFromDb(db, bot.botId) : null;
        const prefHarness =
          botPref?.harness && botPref.harness.toLowerCase() !== "auto" ? botPref.harness : null;
        const effectiveHarness = prefHarness ?? binding?.harness ?? null;
        const effectiveModel =
          (prefHarness ? botPref?.model : (botPref?.model ?? binding?.model)) ??
          binding?.model ??
          null;
        const isHttpTextStep = isHttpTextHarness(effectiveHarness);
        const effectiveAllowedMcpTools = isHttpTextStep ? [] : allowedMcpTools;

        if (stepPlan.emitRouteEvent || isHttpTextStep) {
          const mappedProvider = effectiveHarness
            ? (resolveProviderIdForHarness(effectiveHarness) ?? effectiveHarness)
            : null;
          runInSavepointTx(db, () => {
            runtime.appendEvent(runId, "bot.route_resolved", {
              stepId: activeStepId,
              seq: stepPlan.seq,
              stepKey: stepPlan.stepKey,
              slot: stepPlan.slot,
              lane: stepPlan.slot === "bot_media" ? "bot_media" : LANE_FOR_SLOT[stepPlan.slot],
              bindingId: stepPlan.bindingId,
              harness: effectiveHarness,
              provider: mappedProvider,
              model: effectiveModel,
              tier: stepPlan.tier,
              usedFallback: false,
              ...(isHttpTextStep ? { toolsStripped: true } : {}),
              ...(effectiveTimeoutMs !== undefined ? { timeoutMs: effectiveTimeoutMs } : {}),
            });
          });
        }

        const mergedRequiredCapabilities =
          stepPlan.requiredCaps.length > 0 || (opts.requiredCapabilities?.length ?? 0) > 0
            ? [...new Set([...(opts.requiredCapabilities ?? []), ...stepPlan.requiredCaps])]
            : undefined;

        if (!modelExecutor) {
          throw new BotModelExecutionError(
            "no_provider_available",
            "No live model provider is available for bot execution",
          );
        }

        const stepInstructionsMd =
          !opts.routineId &&
          !opts.occurrenceId &&
          !stepPlan.enforceBindingSpec &&
          stepIdx === plannedSteps.length - 1
            ? withBotA2UiGuidance(instructionsMd)
            : instructionsMd;
        const ownerInput = stepIdx === 0 ? collectPendingOwnerMessages(runtime, runId) : null;
        const rawOutput = await modelExecutor.execute({
          bot,
          binding,
          prompt: activeStepPrompt,
          ...(stepIdx === 0 && opts.history && opts.history.length > 0
            ? { history: opts.history }
            : {}),
          ...(ownerInput && ownerInput.messages.length > 0
            ? { ownerMessages: ownerInput.messages }
            : {}),
          ...(stepInstructionsMd !== undefined ? { instructionsMd: stepInstructionsMd } : {}),
          allowedMcpTools: effectiveAllowedMcpTools,
          ...(!opts.dryRun &&
          !isHttpTextStep &&
          !(opts.allowedMcpTools !== undefined && opts.allowedMcpTools.length === 0)
            ? { optionalMcpTools: ["list_bots", "dispatch_bot"] }
            : {}),
          ...(expectedBinding ? { expectedBinding } : {}),
          ...(botPref?.harness ? { preferredHarness: botPref.harness } : {}),
          ...(botPref?.model ? { preferredModel: botPref.model } : {}),
          ...(mergedRequiredCapabilities
            ? { requiredCapabilities: mergedRequiredCapabilities }
            : {}),
          ...(opts.toolMode ? { toolMode: opts.toolMode } : {}),
          projectId,
          ...(effectiveTimeoutMs !== undefined ? { timeoutMs: effectiveTimeoutMs } : {}),
          signal: abortController.signal,
        });
        if (ownerInput) markOwnerMessagesDelivered(runtime, runId, ownerInput);
        stepOutput = boundUtf8Bytes(rawOutput.trim(), MAX_BOT_OUTPUT_BYTES);
        if (stepOutput.length === 0) {
          throw new BotModelExecutionError(
            "empty_model_response",
            "Model executor returned an empty response",
          );
        }
      } catch (err) {
        return failStepExecution(err);
      }

      const safetyViolation = verifyOutputSafetyAndContent(stepOutput);
      if (safetyViolation) {
        return failStepSafety(safetyViolation);
      }

      if (stepIdx < plannedSteps.length - 1) {
        const intermediateResult = runInSavepointTx(db, () => {
          const current = runtime.requireRun(runId);
          if (TERMINAL_BOT_RUN_STATES.has(current.state)) {
            return { kind: "terminal" as const, run: current };
          }
          if (isEstopFlagActive(db) || abortController.signal.aborted) {
            const estopMessage = "Bot execution halted while E-Stop is active";
            const res = failActiveRunInTx({
              runtime,
              runId,
              stepId: activeStepId,
              gateId: "estop",
              targetState: "ESTOPPED",
              reasonCode: "E_ESTOP",
              summary: estopMessage,
              projectId,
            });
            return res.alreadyTerminal
              ? { kind: "terminal" as const, run: res.run }
              : { kind: "estopped" as const, run: res.run, message: estopMessage };
          }
          const storedStep = storeDeliverableArtifact(
            vault,
            `step_${activeStepId}`,
            JSON.stringify({
              stepId: activeStepId,
              stepKey: stepPlan.stepKey,
              slot: stepPlan.slot,
              output: stepOutput,
            }),
          );
          runtime.completeStep(activeStepId, {
            outputSha256: storedStep.sha256,
            outputRef: storedStep.vaultRef,
          });
          return { kind: "continued" as const };
        });
        if (intermediateResult.kind === "terminal") {
          return terminalRunErrorResult(intermediateResult.run);
        }
        if (intermediateResult.kind === "estopped") {
          opts.broadcaster?.emitBotStatusChanged({
            botId: bot.botId,
            runId: intermediateResult.run.runId,
            previousState: "RUNNING",
            state: intermediateResult.run.state,
            reason: "E_ESTOP",
          });
          return { ok: false, status: 409, code: "E_ESTOP", message: intermediateResult.message };
        }
        previousOutput = stepOutput;
        previousStepKey = stepPlan.stepKey;
      } else {
        modelOutput = stepOutput;
        awaitsOwnerForm = extractGenUiBlocks(modelOutput).some((block) => block.kind === "form");
      }
    }

    const finalStepId = activeStepId;
    const boundedSummary = boundText(modelOutput, MAX_BOT_RUN_SUMMARY_CHARS);
    const deliverableId = `deliv_${randomUUID().replaceAll("-", "")}`;

    const outcome = runInSavepointTx(db, () => {
      const current = runtime.requireRun(runId);
      if (TERMINAL_BOT_RUN_STATES.has(current.state)) {
        return { kind: "terminal" as const, run: current };
      }

      if (isEstopFlagActive(db) || abortController.signal.aborted) {
        const estopMessage = "Bot execution halted while E-Stop is active";
        const res = failActiveRunInTx({
          runtime,
          runId,
          stepId: finalStepId,
          gateId: "estop",
          targetState: "ESTOPPED",
          reasonCode: "E_ESTOP",
          summary: estopMessage,
          projectId,
        });
        return res.alreadyTerminal
          ? { kind: "terminal" as const, run: res.run }
          : { kind: "estopped" as const, run: res.run, message: estopMessage };
      }

      const postCheck = validateRunnableBot(db, botId, nowFn());
      if (!postCheck.ok) {
        const res = failActiveRunInTx({
          runtime,
          runId,
          stepId: finalStepId,
          gateId: "post_run_guard",
          targetState: postCheck.code === "E_ESTOP" ? "ESTOPPED" : "FAILED",
          reasonCode: postCheck.code,
          summary: postCheck.message,
          projectId,
        });
        return res.alreadyTerminal
          ? { kind: "terminal" as const, run: res.run }
          : {
              kind: "guard_failed" as const,
              run: res.run,
              status: postCheck.status,
              code: postCheck.code,
              message: postCheck.message,
            };
      }

      if (postCheck.bot.policyEpoch !== bot.policyEpoch) {
        const epochMessage = `Bot policy epoch changed mid-run (${bot.policyEpoch} -> ${postCheck.bot.policyEpoch})`;
        const res = failActiveRunInTx({
          runtime,
          runId,
          stepId: finalStepId,
          gateId: "policy_epoch",
          targetState: "FAILED",
          reasonCode: "policy_epoch_changed",
          summary: epochMessage,
          projectId,
        });
        return res.alreadyTerminal
          ? { kind: "terminal" as const, run: res.run }
          : {
              kind: "guard_failed" as const,
              run: res.run,
              status: 409 as const,
              code: "policy_epoch_changed",
              message: epochMessage,
            };
      }

      const persistedPrompt = reconstructPersistedPrompt(runtime, runId);
      const firstStepRecord = runtime.getStep(firstStepId);
      const finalStepRecord = runtime.getStep(finalStepId);
      const persistedPromptSha = sha256Hex(persistedPrompt);
      const expectedFinalInputSha =
        finalStepId === firstStepId ? persistedPromptSha : sha256Hex(activeStepPrompt);
      if (
        !firstStepRecord ||
        firstStepRecord.inputSha256 !== persistedPromptSha ||
        !finalStepRecord ||
        finalStepRecord.inputSha256 !== expectedFinalInputSha
      ) {
        const integrityMessage = "Deliverable validation failed: step input digest mismatch";
        const res = failActiveRunInTx({
          runtime,
          runId,
          stepId: finalStepId,
          gateId: "input_digest",
          targetState: "FAILED",
          reasonCode: "deliverable_validation_failed",
          summary: integrityMessage,
          projectId,
        });
        return res.alreadyTerminal
          ? { kind: "terminal" as const, run: res.run }
          : {
              kind: "validation_failed" as const,
              run: res.run,
              message: integrityMessage,
            };
      }

      const quote = persistedPrompt.slice(0, Math.min(persistedPrompt.length, 160));
      const reportPayload = JSON.stringify({
        title: `Run report for ${bot.displayName}`,
        summary: boundedSummary,
        citations: [{ sourceSha256: persistedPromptSha, quote }],
      });
      const stored = storeDeliverableArtifact(vault, deliverableId, reportPayload);
      runtime.completeStep(finalStepId, {
        outputSha256: stored.sha256,
        outputRef: stored.vaultRef,
      });
      runtime.registerDeliverableDraft({
        deliverableId,
        runId,
        stepId: finalStepId,
        type: "research_report",
        vaultRef: stored.vaultRef,
        artifactSha256: stored.sha256,
        required: true,
        signoffRequired: false,
      });
      const validation = runtime.validateDeliverable(deliverableId, {
        minSources: 1,
        sourceLedger: { [persistedPromptSha]: persistedPrompt },
      });
      const integrityError = validation.result.pass
        ? verifyPersistedDeliverable({
            vault,
            runtime,
            deliverableId,
            stepId: finalStepId,
            storedSha256: stored.sha256,
            storedVaultRef: stored.vaultRef,
            expectedSummary: boundedSummary,
          })
        : null;

      if (!validation.result.pass || integrityError) {
        const codes = validation.result.findings.map((f) => f.code);
        if (integrityError) codes.push(integrityError);
        const failMessage = `Deliverable validation failed: ${codes.join(", ")}`;
        const failedRun = runtime.transitionRun(runId, "FAILED", {
          reasonCode: "deliverable_validation_failed",
          metadata: { projectId: projectId ?? null, summary: failMessage },
        });
        runtime.appendEvent(runId, "run.outcome", {
          state: failedRun.state,
          summary: failMessage,
          projectId: projectId ?? null,
          errorCode: "deliverable_validation_failed",
        });
        return { kind: "validation_failed" as const, run: failedRun, message: failMessage };
      }

      const sealed = runtime.sealDeliverable(deliverableId);
      const normalizedRunGitSha =
        typeof opts.gitSha === "string" ? opts.gitSha.trim().toLowerCase() : "";
      if (VERIFICATION_GIT_SHA_RE.test(normalizedRunGitSha)) {
        insertVerificationReceiptInTx(db, {
          botId: bot.botId,
          runId,
          deliverableId: sealed.deliverableId,
          gitSha: normalizedRunGitSha,
          verifiedScope: [
            {
              check: `deliverable:${sealed.deliverableId}`,
              gitSha: normalizedRunGitSha.slice(0, 12),
              environment: "research_report",
              result: "sealed",
            },
          ],
          unverifiedScope: [
            {
              check: "coding_diff_verification",
              reason: "not_applicable",
            },
          ],
          nowMs: nowFn(),
        });
      }
      if (awaitsOwnerForm) {
        // A form the owner has not filled in yet: the run waits on the existing approval wait and
        // resumes when the owner's answer arrives (see run-resume.ts). It is not DONE.
        const waitingRun = runtime.transitionRun(runId, "WAITING_APPROVAL", {
          reasonCode: "genui_awaiting_owner",
          metadata: { projectId: projectId ?? null, summary: boundedSummary },
        });
        runtime.appendEvent(runId, "run.outcome", {
          state: waitingRun.state,
          summary: boundedSummary,
          projectId: projectId ?? null,
        });
        return { kind: "done" as const, run: waitingRun, sealed, summary: boundedSummary };
      }
      const hasPendingSignoffDeliverable = runtime
        .listDeliverables(runId)
        .some((d) => d.required && d.signoffRequired && d.receiptState !== "SEALED");
      runtime.transitionRun(runId, "VERIFYING", { reasonCode: "live_run_verifying" });
      if (hasPendingSignoffDeliverable) {
        const awaitingRun = runtime.transitionRun(runId, "AWAITING_SIGNOFF", {
          reasonCode: "deliverable_signoff_required",
          metadata: { projectId: projectId ?? null, summary: boundedSummary },
        });
        runtime.appendEvent(runId, "run.outcome", {
          state: awaitingRun.state,
          summary: boundedSummary,
          projectId: projectId ?? null,
        });
        return { kind: "done" as const, run: awaitingRun, sealed, summary: boundedSummary };
      }
      const doneRun = runtime.transitionRun(runId, "DONE", {
        reasonCode: "live_run_completed",
        metadata: { projectId: projectId ?? null, summary: boundedSummary },
      });
      runtime.appendEvent(runId, "run.outcome", {
        state: doneRun.state,
        summary: boundedSummary,
        projectId: projectId ?? null,
      });
      return { kind: "done" as const, run: doneRun, sealed, summary: boundedSummary };
    });

    if (outcome.kind === "terminal") {
      return terminalRunErrorResult(outcome.run);
    }

    if (outcome.kind === "estopped") {
      opts.broadcaster?.emitBotStatusChanged({
        botId: bot.botId,
        runId: outcome.run.runId,
        previousState: "RUNNING",
        state: outcome.run.state,
        reason: "E_ESTOP",
      });
      return {
        ok: false,
        status: 409,
        code: "E_ESTOP",
        message: outcome.message,
      };
    }

    if (outcome.kind === "guard_failed") {
      opts.broadcaster?.emitBotStatusChanged({
        botId: bot.botId,
        runId: outcome.run.runId,
        previousState: "RUNNING",
        state: outcome.run.state,
        reason: outcome.code,
      });
      return {
        ok: false,
        status: outcome.status,
        code: outcome.code,
        message: outcome.message,
      };
    }

    if (outcome.kind === "validation_failed") {
      opts.broadcaster?.emitBotStatusChanged({
        botId: bot.botId,
        runId: outcome.run.runId,
        previousState: "RUNNING",
        state: outcome.run.state,
        reason: "deliverable_validation_failed",
      });
      return {
        ok: false,
        status: 502,
        code: "deliverable_validation_failed",
        message: outcome.message,
      };
    }

    if (outcome.sealed.sealedSha256 && outcome.sealed.sealedAt !== null) {
      opts.broadcaster?.emitDeliverableSealed({
        deliverableId: outcome.sealed.deliverableId,
        botId: bot.botId,
        runId: outcome.run.runId,
        stepId: finalStepId,
        type: "research_report",
        artifactSha256: outcome.sealed.artifactSha256,
        sealedSha256: outcome.sealed.sealedSha256,
        sealedAt: new Date(outcome.sealed.sealedAt).toISOString(),
      });
    }

    publishGenUiBlocksFromOutput({
      db,
      broadcaster: opts.broadcaster,
      botId: bot.botId,
      runId,
      output: modelOutput,
      nowMs: nowFn(),
    });

    const finalReasonCode =
      outcome.run.state === "WAITING_APPROVAL"
        ? "genui_awaiting_owner"
        : outcome.run.state === "AWAITING_SIGNOFF"
          ? "deliverable_signoff_required"
          : "live_run_completed";
    const finalStatusCode =
      outcome.run.state === "WAITING_APPROVAL"
        ? "awaiting_approval"
        : outcome.run.state === "AWAITING_SIGNOFF"
          ? "awaiting_signoff"
          : "completed";

    opts.broadcaster?.emitBotStatusChanged({
      botId: bot.botId,
      runId: outcome.run.runId,
      previousState: "RUNNING",
      state: outcome.run.state,
      reason: finalReasonCode,
    });

    return {
      ok: true,
      bot,
      run: {
        runId: outcome.run.runId,
        botId: outcome.run.botId,
        state: outcome.run.state,
        prompt,
        summary: outcome.summary,
        statusCode: finalStatusCode,
        reasonCode: finalReasonCode,
        createdAt: outcome.run.createdAt,
        updatedAt: outcome.run.updatedAt,
      },
    };
  } finally {
    const currentEntry = activeMap.get(botId);
    if (currentEntry?.runId === runId) {
      activeMap.delete(botId);
    }
    if (activeMap.size === 0) {
      trackedActiveMaps.delete(activeMap);
    }
    globalActiveRunCount = Math.max(0, globalActiveRunCount - 1);
  }
}
