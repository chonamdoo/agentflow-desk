import { rmSync } from "node:fs";
import { DEFAULT_BOT_ONESHOT_TIMEOUT_MS, MAX_BOT_ONESHOT_TIMEOUT_MS } from "@codeden/contracts";
import {
  HttpEndpointGateError,
  isLoopbackEndpointHost,
  normalizeEndpointHostname,
  scrubUpstreamErrorText,
} from "../../security/http-endpoint-gate";
import { type PinnedHttpTransport, pinnedHttpsRequest } from "../../security/pinned-https-stream";
import type { SsrfPolicyOptions } from "../../security/ssrf-policy";
import type { SecretStore } from "../../services/secrets";
import { ProviderSecretError, resolveProviderApiKey } from "../media/provider-secret";
import type {
  BotModelBindingInfo,
  BotModelExecutionRequest,
  BotModelExecutor,
} from "./bot-live-run";
import { composeTurnPrompt } from "./owner-messages";

const DEFAULT_HTTP_TEXT_MAX_JSON_BYTES = 512 * 1024;
const OLLAMA_DEFAULT_ENDPOINT = "http://127.0.0.1:11434/v1";
const LMSTUDIO_DEFAULT_ENDPOINT = "http://127.0.0.1:1234/v1";

type SupportedHttpTextHarness = "openai-compat" | "ollama" | "lmstudio";

export interface HttpTextBindingInfo extends BotModelBindingInfo {
  readonly bindingId?: string;
  readonly vaultRef?: string | null;
}

export interface HttpTextExecutionRequest extends Omit<BotModelExecutionRequest, "binding"> {
  readonly binding: HttpTextBindingInfo | null;
}

export interface HttpTextTokenUsage {
  readonly promptTokens?: number;
  readonly completionTokens?: number;
  readonly totalTokens?: number;
}

export interface HttpTextCompletionResult {
  readonly output: string;
  readonly model: string;
  readonly usage?: HttpTextTokenUsage;
}

export interface HttpTextBotModelExecutor extends BotModelExecutor {
  execute(req: HttpTextExecutionRequest): Promise<string>;
  executeDetailed(req: HttpTextExecutionRequest): Promise<HttpTextCompletionResult>;
}

export interface HttpTextBotModelExecutorDeps {
  readonly secrets: SecretStore;
  readonly settings: () => {
    readonly providers?: {
      readonly httpEndpointHosts?: readonly string[];
    };
  };
  readonly resolveVaultRef?: (
    req: HttpTextExecutionRequest,
  ) => string | null | undefined | Promise<string | null | undefined>;
  readonly getBinding?: (
    bindingId: string,
  ) => { readonly vaultRef: string | null } | null | undefined;
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly transport?: PinnedHttpTransport;
  readonly maxJsonBytes?: number;
  readonly defaultTimeoutMs?: number;
}

export class HttpTextExecutionError extends Error {
  readonly code: string;
  readonly upstreamStatus?: number;

  constructor(code: string, message: string, opts?: { readonly upstreamStatus?: number }) {
    super(message);
    this.name = "HttpTextExecutionError";
    this.code = code;
    if (opts?.upstreamStatus !== undefined) {
      this.upstreamStatus = opts.upstreamStatus;
    }
  }
}

function normalizeHttpTextHarness(raw: string): SupportedHttpTextHarness | null {
  const normalized = raw.trim().toLowerCase();
  if (normalized === "openai-compat" || normalized === "openai_compat") {
    return "openai-compat";
  }
  if (normalized === "ollama" || normalized === "lmstudio") {
    return normalized;
  }
  return null;
}

function resolveDefaultEndpoint(harness: SupportedHttpTextHarness): string | null {
  if (harness === "ollama") return OLLAMA_DEFAULT_ENDPOINT;
  if (harness === "lmstudio") return LMSTUDIO_DEFAULT_ENDPOINT;
  return null;
}

function resolveTimeoutMs(requested: number | undefined, fallback: number): number {
  const value = requested ?? fallback;
  if (!Number.isInteger(value) || value <= 0 || value > MAX_BOT_ONESHOT_TIMEOUT_MS) {
    throw new HttpTextExecutionError(
      "invalid_timeout",
      `timeoutMs must be an integer between 1 and ${MAX_BOT_ONESHOT_TIMEOUT_MS}`,
    );
  }
  return value;
}

function buildApiHost(url: URL): string {
  const hostname = normalizeEndpointHostname(url.hostname);
  const formattedHost = hostname.includes(":") ? `[${hostname}]` : hostname;
  const isDefaultPort =
    url.port === "" ||
    (url.protocol === "https:" && url.port === "443") ||
    (url.protocol === "http:" && url.port === "80");
  return isDefaultPort ? formattedHost : `${formattedHost}:${url.port}`;
}

function resolveChatCompletionsEndpoint(
  harness: SupportedHttpTextHarness,
  rawEndpoint: string | null,
): { readonly url: string; readonly apiHost: string; readonly isLoopback: boolean } {
  const trimmed = rawEndpoint?.trim() ?? "";
  const effectiveBase = trimmed.length > 0 ? trimmed : resolveDefaultEndpoint(harness);
  if (!effectiveBase) {
    throw new HttpTextExecutionError(
      "missing_endpoint",
      `Endpoint is required for '${harness}' binding`,
    );
  }

  let parsed: URL;
  try {
    parsed = new URL(effectiveBase);
  } catch {
    throw new HttpTextExecutionError("invalid_url", "Provider endpoint URL is malformed");
  }

  if (parsed.username !== "" || parsed.password !== "") {
    throw new HttpTextExecutionError(
      "embedded_credentials",
      "Provider endpoint URL must not include embedded credentials",
    );
  }

  if (parsed.search !== "" || parsed.hash !== "") {
    throw new HttpTextExecutionError(
      "invalid_url",
      "Provider endpoint URL must not include query parameters or fragments",
    );
  }

  const normalizedPath = parsed.pathname.replace(/\/+$/, "");
  parsed.pathname = normalizedPath.endsWith("/chat/completions")
    ? normalizedPath
    : `${normalizedPath}/chat/completions`;

  return {
    url: parsed.toString(),
    apiHost: buildApiHost(parsed),
    isLoopback: isLoopbackEndpointHost(parsed.hostname),
  };
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readOptionalTokenCount(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : undefined;
}

function extractUsage(rawUsage: unknown): HttpTextTokenUsage | undefined {
  if (!isPlainRecord(rawUsage)) return undefined;
  const promptTokens = readOptionalTokenCount(rawUsage.prompt_tokens);
  const completionTokens = readOptionalTokenCount(rawUsage.completion_tokens);
  const totalTokens = readOptionalTokenCount(rawUsage.total_tokens);
  if (promptTokens === undefined && completionTokens === undefined && totalTokens === undefined) {
    return undefined;
  }
  return {
    ...(promptTokens !== undefined ? { promptTokens } : {}),
    ...(completionTokens !== undefined ? { completionTokens } : {}),
    ...(totalTokens !== undefined ? { totalTokens } : {}),
  };
}

function extractMessageText(content: unknown): string | null {
  if (typeof content === "string") {
    return content;
  }
  if (!Array.isArray(content)) {
    return null;
  }
  const parts: string[] = [];
  for (const part of content) {
    if (!isPlainRecord(part)) continue;
    const partType = part.type;
    if (partType !== undefined && partType !== "text" && partType !== "output_text") {
      continue;
    }
    if (typeof part.text === "string") {
      parts.push(part.text);
    }
  }
  return parts.length > 0 ? parts.join("") : null;
}

function parseChatCompletionResponse(
  body: unknown,
  fallbackModel: string,
): HttpTextCompletionResult {
  if (!isPlainRecord(body) || !Array.isArray(body.choices) || body.choices.length === 0) {
    throw new HttpTextExecutionError(
      "invalid_response",
      "Chat completion response is missing choices",
    );
  }
  const firstChoice = body.choices[0];
  if (!isPlainRecord(firstChoice) || !isPlainRecord(firstChoice.message)) {
    throw new HttpTextExecutionError(
      "invalid_response",
      "Chat completion response is missing choices[0].message",
    );
  }
  const extracted = extractMessageText(firstChoice.message.content);
  if (extracted === null) {
    throw new HttpTextExecutionError(
      "invalid_response",
      "Chat completion response is missing text content",
    );
  }
  const output = extracted.trim();
  if (output.length === 0) {
    throw new HttpTextExecutionError(
      "empty_model_response",
      "Provider returned an empty chat completion response",
    );
  }
  const responseModel =
    typeof body.model === "string" && body.model.trim().length > 0
      ? body.model.trim()
      : fallbackModel;
  const usage = extractUsage(body.usage);
  return {
    output,
    model: responseModel,
    ...(usage ? { usage } : {}),
  };
}

function containsEchoedSecret(value: unknown, secret: string): boolean {
  if (typeof value === "string") {
    return value.includes(secret);
  }
  if (Array.isArray(value)) {
    return value.some((item) => containsEchoedSecret(item, secret));
  }
  if (isPlainRecord(value)) {
    for (const [key, nested] of Object.entries(value)) {
      if (key.includes(secret) || containsEchoedSecret(nested, secret)) {
        return true;
      }
    }
  }
  return false;
}

function assertNoEchoedApiKey(
  rawBody: unknown,
  completionOutput: string,
  apiKey: string | null,
): void {
  if (apiKey === null) return;
  const candidates = new Set<string>();
  if (apiKey.length > 0) candidates.add(apiKey);
  const trimmed = apiKey.trim();
  if (trimmed.length > 0) candidates.add(trimmed);
  for (const candidate of candidates) {
    if (completionOutput.includes(candidate) || containsEchoedSecret(rawBody, candidate)) {
      throw new HttpTextExecutionError(
        "provider_secret_echoed_in_response",
        "Provider response echoed a configured API key and was refused",
      );
    }
  }
}

function assertNotAbortedOrExpired(deadlineAt: number, signal?: AbortSignal): number {
  if (signal?.aborted) {
    throw new HttpTextExecutionError("transfer_aborted", "HTTP text execution aborted");
  }
  const remainingMs = deadlineAt - Date.now();
  if (remainingMs <= 0) {
    throw new HttpTextExecutionError("transfer_timeout", "HTTP text execution timed out");
  }
  return remainingMs;
}

function awaitWithDeadlineAndSignal<T>(
  promise: Promise<T>,
  deadlineAt: number,
  signal?: AbortSignal,
): Promise<T> {
  if (signal?.aborted) {
    void promise.catch(() => undefined);
    return Promise.reject(
      new HttpTextExecutionError("transfer_aborted", "HTTP text execution aborted"),
    );
  }
  const remainingMs = deadlineAt - Date.now();
  if (remainingMs <= 0) {
    void promise.catch(() => undefined);
    return Promise.reject(
      new HttpTextExecutionError("transfer_timeout", "HTTP text execution timed out"),
    );
  }

  return new Promise<T>((resolve, reject) => {
    let settled = false;

    const cleanup = () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
    };

    const onAbort = () => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(new HttpTextExecutionError("transfer_aborted", "HTTP text execution aborted"));
    };

    const timer = setTimeout(
      () => {
        if (settled) return;
        settled = true;
        cleanup();
        reject(new HttpTextExecutionError("transfer_timeout", "HTTP text execution timed out"));
      },
      Math.max(1, remainingMs),
    );
    timer.unref?.();

    signal?.addEventListener("abort", onAbort, { once: true });

    promise.then(
      (value) => {
        if (settled) return;
        settled = true;
        cleanup();
        resolve(value);
      },
      (err) => {
        if (settled) return;
        settled = true;
        cleanup();
        reject(err);
      },
    );
  });
}

function removeUnexpectedTempFile(tmpPath: string): void {
  try {
    rmSync(tmpPath, { force: true });
  } catch (err) {
    const code =
      typeof err === "object" && err !== null && "code" in err
        ? String((err as { code?: unknown }).code)
        : "unknown";
    if (code !== "ENOENT") {
      process.stderr.write(`http-text-executor: temp cleanup error (${code})\n`);
    }
  }
}

const SUPPORTED_HTTP_TEXT_CAPABILITIES = new Set<string>(["textOnlyOneShot"]);
const TOOL_DECLARATION_KEYS = ["tools", "tool_choice", "functions", "function_call"] as const;

function validateRequestGuards(req: HttpTextExecutionRequest): {
  readonly harness: SupportedHttpTextHarness;
  readonly model: string;
} {
  if (req.signal?.aborted) {
    throw new HttpTextExecutionError("transfer_aborted", "HTTP text execution aborted");
  }
  if (req.allowedMcpTools && req.allowedMcpTools.length > 0) {
    throw new HttpTextExecutionError(
      "capability_unavailable",
      "HTTP text executor does not support MCP tools",
    );
  }
  if (req.requiredCapabilities && req.requiredCapabilities.length > 0) {
    for (const cap of req.requiredCapabilities) {
      if (!SUPPORTED_HTTP_TEXT_CAPABILITIES.has(cap)) {
        throw new HttpTextExecutionError(
          "capability_unavailable",
          `HTTP text executor does not support required capability '${cap}'`,
        );
      }
    }
  }
  if (!req.binding) {
    throw new HttpTextExecutionError(
      "missing_binding",
      "HTTP text executor requires a provider binding",
    );
  }
  const harness = normalizeHttpTextHarness(req.binding.harness);
  if (!harness) {
    throw new HttpTextExecutionError(
      "unsupported_harness",
      `Unsupported HTTP text harness '${req.binding.harness}'`,
    );
  }
  if (harness === "openai-compat" && req.binding.authMode === "host_cli_login") {
    throw new HttpTextExecutionError(
      "invalid_auth_mode",
      "host_cli_login authMode is not allowed for openai-compat harness",
    );
  }
  const prefModel = !req.expectedBinding ? req.preferredModel?.trim() || undefined : undefined;
  const model = prefModel ?? req.binding.model.trim();
  if (model.length === 0) {
    throw new HttpTextExecutionError("invalid_model", "Provider binding model must be non-empty");
  }
  if (req.expectedBinding) {
    if (req.expectedBinding.harness !== undefined) {
      const expectedHarness = normalizeHttpTextHarness(req.expectedBinding.harness);
      if (expectedHarness !== harness) {
        throw new HttpTextExecutionError(
          "provider_binding_mismatch",
          `Expected harness '${req.expectedBinding.harness}', got '${harness}'`,
        );
      }
    }
    if (req.expectedBinding.model !== undefined && req.expectedBinding.model.trim() !== model) {
      throw new HttpTextExecutionError(
        "provider_binding_mismatch",
        `Expected model '${req.expectedBinding.model}', got '${model}'`,
      );
    }
  }
  return { harness, model };
}

async function resolveBindingVaultRef(
  req: HttpTextExecutionRequest,
  deps: HttpTextBotModelExecutorDeps,
): Promise<string | null | undefined> {
  if (req.binding && req.binding.vaultRef !== undefined) {
    return req.binding.vaultRef;
  }
  if (deps.resolveVaultRef) {
    return await deps.resolveVaultRef(req);
  }
  const bindingId = req.binding?.bindingId ?? req.bot.bindingId;
  if (bindingId && deps.getBinding) {
    return deps.getBinding(bindingId)?.vaultRef ?? null;
  }
  return null;
}

export function createHttpTextBotModelExecutor(
  deps: HttpTextBotModelExecutorDeps,
): HttpTextBotModelExecutor {
  const defaultTimeoutMs = deps.defaultTimeoutMs ?? DEFAULT_BOT_ONESHOT_TIMEOUT_MS;
  const maxJsonBytes = deps.maxJsonBytes ?? DEFAULT_HTTP_TEXT_MAX_JSON_BYTES;

  const executeDetailed = async (
    req: HttpTextExecutionRequest,
  ): Promise<HttpTextCompletionResult> => {
    const { harness, model } = validateRequestGuards(req);
    const binding = req.binding;
    if (!binding) {
      throw new HttpTextExecutionError(
        "missing_binding",
        "HTTP text executor requires a provider binding",
      );
    }

    const timeoutMs = resolveTimeoutMs(req.timeoutMs, defaultTimeoutMs);
    const deadlineAt = Date.now() + timeoutMs;
    const endpoint = resolveChatCompletionsEndpoint(harness, binding.endpoint);
    const requiresApiKey = !endpoint.isLoopback || binding.authMode === "vault_ref";
    const vaultRef = await awaitWithDeadlineAndSignal(
      resolveBindingVaultRef(req, deps),
      deadlineAt,
      req.signal,
    );
    assertNotAbortedOrExpired(deadlineAt, req.signal);
    const apiKey = await awaitWithDeadlineAndSignal(
      resolveProviderApiKey(deps.secrets, vaultRef, {
        required: requiresApiKey,
      }),
      deadlineAt,
      req.signal,
    );
    const remainingMs = assertNotAbortedOrExpired(deadlineAt, req.signal);
    const knownSecrets = apiKey !== null ? [apiKey] : [];

    const systemContent = (req.instructionsMd ?? req.bot.role).trim();
    const userContent = composeTurnPrompt(req.prompt, req.ownerMessages);
    const messages: Array<{
      readonly role: "system" | "user" | "assistant";
      readonly content: string;
    }> = [];
    if (systemContent.length > 0) {
      messages.push({ role: "system", content: systemContent });
    }
    if (req.history && req.history.length > 0) {
      for (const prior of req.history) {
        if (prior.content.trim().length === 0) continue;
        messages.push({ role: prior.role, content: prior.content });
      }
    }
    messages.push({ role: "user", content: userContent });

    const allowedHosts = deps.settings().providers?.httpEndpointHosts ?? [];
    const requestBody: Record<string, unknown> = { model, messages };
    if (
      (req.requiredCapabilities?.includes("textOnlyOneShot") || req.toolMode === "none") &&
      TOOL_DECLARATION_KEYS.some((key) => Object.hasOwn(requestBody, key))
    ) {
      throw new HttpTextExecutionError(
        "capability_unavailable",
        "HTTP text executor cannot send tool declarations in text-only mode",
      );
    }
    const payload = JSON.stringify(requestBody);

    try {
      const response = await pinnedHttpsRequest(endpoint.url, {
        method: "POST",
        headers: {
          "content-type": "application/json",
          accept: "application/json",
        },
        ...(apiKey !== null ? { authorization: `Bearer ${apiKey}` } : {}),
        apiHost: endpoint.apiHost,
        allowedHosts,
        allowLoopback: true,
        body: payload,
        maxJsonBytes,
        maxBytes: maxJsonBytes,
        timeoutMs: remainingMs,
        signal: req.signal,
        knownSecrets,
        ssrfOptions: deps.ssrfOptions,
        transport: deps.transport,
      });

      if (response.kind !== "json") {
        removeUnexpectedTempFile(response.tmpPath);
        throw new HttpTextExecutionError(
          "invalid_response",
          "Provider returned non-JSON response for chat completion",
        );
      }

      const parsed = parseChatCompletionResponse(response.body, model);
      assertNoEchoedApiKey(response.body, parsed.output, apiKey);
      if (req.onDelta && parsed.output.length > 0) {
        req.onDelta(parsed.output);
      }
      return parsed;
    } catch (err) {
      if (err instanceof HttpTextExecutionError || err instanceof ProviderSecretError) {
        throw err;
      }
      if (err instanceof HttpEndpointGateError) {
        const scrubbedMessage = scrubUpstreamErrorText(err.message, knownSecrets);
        throw new HttpTextExecutionError(err.code, scrubbedMessage, {
          ...(err.upstreamStatus !== undefined ? { upstreamStatus: err.upstreamStatus } : {}),
        });
      }
      const rawMessage = err instanceof Error ? err.message : String(err);
      const scrubbedMessage = scrubUpstreamErrorText(rawMessage, knownSecrets);
      throw new HttpTextExecutionError("upstream_error", scrubbedMessage);
    }
  };

  return {
    async execute(req: HttpTextExecutionRequest): Promise<string> {
      const result = await executeDetailed(req);
      return result.output;
    },
    executeDetailed,
  };
}
