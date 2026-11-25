import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type { BotRecord } from "@codeden/contracts/bots";
import { isLocalEndpointHarness, resolveProviderIdForHarness } from "@codeden/providers";
import { type RunnerPort, runnerErrorCode } from "../../services/runner-port";
import { runnerOneShot } from "../../services/utility";
import { isEstopFlagActive } from "../core/bot-validation";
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
  executeL0NeedsYouGate,
  mapRoleToRunDomain,
  sha256Hex,
  startBotRunWithStep,
  storeDeliverableArtifact,
  validateRunnableBot,
} from "./bot-run-shared";
import {
  type BotRunRecord,
  type BotRunRuntime,
  runInSavepointTx,
  TERMINAL_BOT_RUN_STATES,
} from "./run-fsm";

export interface BotModelBindingInfo {
  readonly harness: string;
  readonly model: string;
  readonly authMode: string;
  readonly endpoint: string | null;
}

export interface BotModelExecutionRequest {
  readonly bot: BotRecord;
  readonly binding: BotModelBindingInfo | null;
  readonly prompt: string;
  readonly projectId?: string;
  readonly signal?: AbortSignal;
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
  readonly settings?: () => {
    readonly providers?: { readonly disabled?: readonly string[] };
    readonly utilityModel?: BotModelUtilityConfig;
  };
}

export interface ExecuteBotRunLiveOptions extends ExecuteBotRunOptions {
  readonly modelExecutor?: BotModelExecutor;
  readonly maxConcurrentRuns?: number;
}

export type ExecuteBotRunLiveResult =
  | { readonly ok: true; readonly run: BotRunSummary; readonly bot: BotRecord }
  | {
      readonly ok: false;
      readonly status: 404 | 409 | 429 | 502 | 503;
      readonly code: string;
      readonly message: string;
    };

interface ActiveLiveBotRun {
  readonly botId: string;
  readonly runId: string;
  readonly abortController: AbortController;
}

const LIVE_BOT_ONESHOT_TIMEOUT_MS = 60_000;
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

function resolveLiveExecutionTarget(
  binding: BotModelBindingInfo | null,
  available: readonly string[],
  rawAvailable: readonly string[],
  disabled: ReadonlySet<string>,
  utility: BotModelUtilityConfig | undefined,
): { readonly providerId: string; readonly model?: string } {
  if (!binding) {
    const chosenRaw = utility?.provider?.trim();
    const chosen = chosenRaw && chosenRaw !== "auto" ? chosenRaw : undefined;
    if (chosen === "agy") {
      throw new BotModelExecutionError(
        "external_only_policy",
        "external_only_policy: agy is external-only and cannot execute bot runs",
      );
    }
    if (chosen && available.includes(chosen)) {
      const utilityModel = utility?.model?.trim() || undefined;
      return { providerId: chosen, model: utilityModel };
    }
    const firstEligible = available.find((id) => id !== "agy");
    if (firstEligible) {
      return { providerId: firstEligible };
    }
    if (rawAvailable.some((id) => id !== "agy" && disabled.has(id))) {
      throw new BotModelExecutionError(
        "provider_disabled",
        "All available live providers are disabled in settings",
      );
    }
    if (available.includes("agy") || rawAvailable.includes("agy")) {
      throw new BotModelExecutionError(
        "external_only_policy",
        "external_only_policy: agy is external-only and cannot execute bot runs",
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
  if (mapped === "agy") {
    throw new BotModelExecutionError(
      "external_only_policy",
      "external_only_policy: agy harness is external-only and cannot be invoked directly",
    );
  }
  const explicitModel = binding.model?.trim() || undefined;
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

export function createRunnerBotModelExecutor(
  runner: RunnerPort | undefined,
  options?: CreateRunnerBotModelExecutorOptions,
): BotModelExecutor | undefined {
  if (!runner) return undefined;
  const oneShot = runnerOneShot(runner);
  const initialDisabled = resolveDisabledProviders(options);
  const initialRunnerIds = runner
    .providers()
    .map((p) => p.id)
    .filter((id) => !isTestOnlyProviderId(id));
  const initialAvailable = oneShot
    .available()
    .filter((id) => !isTestOnlyProviderId(id) && !initialDisabled.has(id));
  if (initialAvailable.length === 0 && !initialRunnerIds.includes("agy")) return undefined;

  return {
    async execute(req: BotModelExecutionRequest): Promise<string> {
      const disabled = resolveDisabledProviders(options);
      const rawAvailable = runner
        .providers()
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
      );
      const model = req.binding ? target.model : (target.model ?? undefined);
      const oneShotRequestId = randomUUID();
      const onAbort = () => {
        void oneShot.abort?.(oneShotRequestId).catch(() => {});
      };
      if (req.signal) {
        if (req.signal.aborted) {
          onAbort();
        } else {
          req.signal.addEventListener("abort", onAbort, { once: true });
        }
      }
      let response: string;
      try {
        response = await awaitWithAbort(
          oneShot.oneShot(target.providerId, {
            prompt: req.prompt,
            system: req.bot.role,
            ...(model ? { model } : {}),
            timeoutMs: LIVE_BOT_ONESHOT_TIMEOUT_MS,
            oneShotRequestId,
          }),
          req.signal,
        );
      } finally {
        req.signal?.removeEventListener("abort", onAbort);
      }
      const trimmed = response.trim();
      if (trimmed.length === 0) {
        throw new BotModelExecutionError(
          "empty_model_response",
          `Provider '${target.providerId}' returned an empty response`,
        );
      }
      return trimmed;
    },
  };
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
  readonly status: 404 | 409 | 502 | 503;
  readonly message: string;
} {
  const rawMessage = err instanceof Error ? err.message : String(err);
  const message = sanitizeErrorText(rawMessage);
  if (err instanceof BotModelExecutionError) {
    if (err.code === "E_ESTOP") return { code: err.code, status: 409, message };
    if (err.code === "binding_not_found") return { code: err.code, status: 404, message };
    if (err.code === "no_provider_available") return { code: err.code, status: 503, message };
    return { code: err.code, status: 502, message };
  }
  const code = runnerErrorCode(err) ?? "bot_execution_failed";
  if (code === "E_ESTOP") return { code, status: 409, message };
  if (code === "runner_unavailable") return { code, status: 503, message };
  return { code, status: 502, message };
}

function reconstructPersistedPrompt(runtime: BotRunRuntime, runId: string): string {
  const events = runtime.listRunEvents(runId);
  const parts: string[] = [];
  for (const ev of events) {
    if (ev.type !== "run.prompt" && ev.type !== "run.prompt_chunk") continue;
    try {
      const parsed = JSON.parse(ev.payloadJson) as { prompt?: unknown };
      if (typeof parsed.prompt === "string") parts.push(parsed.prompt);
    } catch {}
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

export async function executeBotRunLive(
  opts: ExecuteBotRunLiveOptions,
): Promise<ExecuteBotRunLiveResult> {
  const { db, botId, actorId } = opts;
  const prompt = opts.prompt.trim();
  const projectId = opts.projectId?.trim() || undefined;
  const nowFn = opts.now ?? Date.now;

  const validated = validateRunnableBot(db, botId, nowFn());
  if (!validated.ok) return validated;
  const { bot, botStore } = validated;

  const vault: ArtifactVault = opts.vault ?? new MemoryArtifactVault();
  const runtime = createBotRunRuntime(db, vault, nowFn);
  const runId = `run_${randomUUID().replaceAll("-", "")}`;
  const chainId = `chain_${randomUUID().replaceAll("-", "")}`;
  const preview = buildPromptPreview(prompt);

  if (bot.autonomyLevel === 0) {
    return executeL0NeedsYouGate({
      db,
      runtime,
      bot,
      runId,
      chainId,
      actorId,
      prompt,
      preview,
      projectId,
      broadcaster: opts.broadcaster,
    });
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
    if (!opts.modelExecutor) {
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
        appendPromptChunks(runtime, runId, prompt, projectId);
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
    const stepId = `step_${randomUUID().replaceAll("-", "")}`;
    startBotRunWithStep({
      db,
      runtime,
      bot,
      runId,
      chainId,
      stepId,
      stepKind: "llm_turn",
      actorId,
      prompt,
      projectId,
      reasonCode: "live_run_started",
    });

    opts.broadcaster?.emitBotStatusChanged({
      botId: bot.botId,
      runId,
      previousState: bot.state,
      state: "RUNNING",
      reason: "live_run_started",
    });

    let modelOutput: string;
    try {
      let binding: BotModelBindingInfo | null = null;
      if (bot.bindingId) {
        const bindingRecord = botStore.getProviderBinding(bot.bindingId);
        if (!bindingRecord) {
          throw new BotModelExecutionError(
            "binding_not_found",
            `Provider binding '${bot.bindingId}' not found`,
          );
        }
        binding = {
          harness: bindingRecord.harness,
          model: bindingRecord.model,
          authMode: bindingRecord.authMode,
          endpoint: bindingRecord.endpoint,
        };
      }
      const rawOutput = await modelExecutor.execute({
        bot,
        binding,
        prompt,
        projectId,
        signal: abortController.signal,
      });
      modelOutput = boundUtf8Bytes(rawOutput.trim(), MAX_BOT_OUTPUT_BYTES);
      if (modelOutput.length === 0) {
        throw new BotModelExecutionError(
          "empty_model_response",
          "Model executor returned an empty response",
        );
      }
    } catch (err) {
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
          stepId,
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
    }

    const safetyViolation = verifyOutputSafetyAndContent(modelOutput);
    if (safetyViolation) {
      const failMessage = `Deliverable validation failed: ${safetyViolation}`;
      const txResult = runInSavepointTx(db, () => {
        const estopActive = isEstopFlagActive(db) || abortController.signal.aborted;
        if (estopActive) {
          return failActiveRunInTx({
            runtime,
            runId,
            stepId,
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
          stepId,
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
    }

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
          stepId,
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
          stepId,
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
          stepId,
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
      const stepRecord = runtime.getStep(stepId);
      const persistedPromptSha = sha256Hex(persistedPrompt);
      if (!stepRecord || stepRecord.inputSha256 !== persistedPromptSha) {
        const integrityMessage = "Deliverable validation failed: step input digest mismatch";
        const res = failActiveRunInTx({
          runtime,
          runId,
          stepId,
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
      runtime.completeStep(stepId, {
        outputSha256: stored.sha256,
        outputRef: stored.vaultRef,
      });
      runtime.registerDeliverableDraft({
        deliverableId,
        runId,
        stepId,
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
            stepId,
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
      runtime.transitionRun(runId, "VERIFYING", { reasonCode: "live_run_verifying" });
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
        stepId,
        type: "research_report",
        artifactSha256: outcome.sealed.artifactSha256,
        sealedSha256: outcome.sealed.sealedSha256,
        sealedAt: new Date(outcome.sealed.sealedAt).toISOString(),
      });
    }

    opts.broadcaster?.emitBotStatusChanged({
      botId: bot.botId,
      runId: outcome.run.runId,
      previousState: "RUNNING",
      state: outcome.run.state,
      reason: "live_run_completed",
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
