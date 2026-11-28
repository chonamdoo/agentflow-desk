import { randomUUID } from "node:crypto";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { McpServerConfig, RunnerCommandOf } from "@codeden/contracts";
import {
  oneShotSignal,
  type ProviderAdapter,
  ProviderSessionError,
  type UtilityModel,
} from "@codeden/providers";
import { buildAccountCallEnv, scrubAccountSecrets } from "./account-env";
import type { RunnerCore } from "./commands";
import { CommandError } from "./errors";
import { readLock } from "./lock";

const activeOneShotsByCore = new WeakMap<RunnerCore, Map<string, AbortController>>();

function getOrCreateActiveOneShots(core: RunnerCore): Map<string, AbortController> {
  let map = activeOneShotsByCore.get(core);
  if (!map) {
    map = new Map<string, AbortController>();
    activeOneShotsByCore.set(core, map);
  }
  return map;
}

export function abortOneShot(core: RunnerCore, oneShotRequestId: string): boolean {
  const map = activeOneShotsByCore.get(core);
  const controller = map?.get(oneShotRequestId);
  if (!controller) return false;
  map?.delete(oneShotRequestId);
  if (!controller.signal.aborted) {
    controller.abort(new Error("One-shot aborted"));
  }
  return true;
}

function defaultModelForAdapter(adapter: ProviderAdapter): string {
  const models = adapter.models();
  return models.find((m) => m.isDefault)?.id ?? models[0]?.id ?? "default";
}

function abortError(signal: AbortSignal): Error {
  return signal.reason instanceof Error ? signal.reason : new Error("One-shot aborted");
}

function matchesAllowedToolPattern(pattern: string, toolName: string): boolean {
  if (pattern === "*") return true;
  if (pattern === toolName) return true;
  if (pattern.endsWith(".*")) {
    return toolName.startsWith(pattern.slice(0, -1));
  }
  return false;
}

function normalizeMcpToolName(toolName: string): readonly string[] {
  const candidates = [toolName];
  for (const prefix of [
    "mcp__agentflow__",
    "agentflow__",
    "agentflow_",
    "mcp__codeden__",
    "codeden__",
    "codeden_",
  ]) {
    if (toolName.startsWith(prefix)) {
      candidates.push(toolName.slice(prefix.length));
      break;
    }
  }
  return candidates;
}

function isToolPermitted(
  allowedMcpTools: readonly string[] | undefined,
  toolName: string | undefined,
): boolean {
  if (allowedMcpTools === undefined) return true;
  if (allowedMcpTools.length === 0 || !toolName) return false;
  const candidates = normalizeMcpToolName(toolName);
  return allowedMcpTools.some((pattern) =>
    candidates.some((candidate) => matchesAllowedToolPattern(pattern, candidate)),
  );
}

export type OneShotCommandWithMcpToken = RunnerCommandOf<"provider.oneShot"> & {
  readonly mcpToken?: string;
};

function resolveScopedDeskMcpServers(
  core: RunnerCore,
  command: OneShotCommandWithMcpToken,
): McpServerConfig[] {
  if (!command.allowedMcpTools || command.allowedMcpTools.length === 0) {
    return [];
  }
  const mcpToken =
    typeof command.mcpToken === "string" &&
    command.mcpToken.trim().length > 0 &&
    !/[\r\n]/.test(command.mcpToken)
      ? command.mcpToken.trim()
      : undefined;
  const authHeaders = mcpToken ? { Authorization: `Bearer ${mcpToken}` } : undefined;
  const coreWithMcp = core as RunnerCore & {
    readonly mcpProxyUrl?: () => string | null;
    readonly deskMcpServer?: McpServerConfig;
  };
  if (coreWithMcp.deskMcpServer) {
    if (coreWithMcp.deskMcpServer.transport === "http") {
      const mergedHeaders = {
        ...(coreWithMcp.deskMcpServer.headers ?? {}),
        ...(authHeaders ?? {}),
      };
      return [
        {
          ...coreWithMcp.deskMcpServer,
          ...(Object.keys(mergedHeaders).length > 0 ? { headers: mergedHeaders } : {}),
          trusted: false,
        },
      ];
    }
    return [coreWithMcp.deskMcpServer];
  }
  let url = coreWithMcp.mcpProxyUrl?.() ?? null;
  if (!url && typeof core.home === "string" && core.home.length > 0) {
    const lock = readLock(join(core.home, "runner", "runner.json"));
    if (lock && typeof lock.port === "number" && lock.port > 0) {
      url = `http://127.0.0.1:${lock.port}/mcp`;
    }
  }
  if (!url) {
    return [];
  }
  return [
    {
      transport: "http",
      name: "agentflow",
      url,
      ...(authHeaders ? { headers: authHeaders } : {}),
      trusted: false,
    },
  ];
}

function formatPromptWithHistory(
  prompt: string,
  messages: RunnerCommandOf<"provider.oneShot">["messages"],
): string {
  if (!messages || messages.length === 0) return prompt;
  const transcript = messages
    .map((m) => {
      const label = m.role === "user" ? "User" : m.role === "assistant" ? "Assistant" : "System";
      return `${label}: ${m.content}`;
    })
    .join("\n\n");
  return `Conversation history (ordered oldest to newest):\n\n${transcript}\n\nCurrent user message:\n${prompt}`;
}

async function runEphemeralSessionOneShot(
  core: RunnerCore,
  adapter: ProviderAdapter,
  command: RunnerCommandOf<"provider.oneShot">,
  model: string,
  callerSignal: AbortSignal,
  accountEnv: Record<string, string> | undefined,
  secretValues: readonly string[],
): Promise<string> {
  const effectivePrompt = formatPromptWithHistory(command.prompt, command.messages);
  const { signal, dispose } = oneShotSignal({
    prompt: effectivePrompt,
    timeoutMs: command.timeoutMs,
    signal: callerSignal,
  });
  if (signal.aborted) {
    dispose();
    throw abortError(signal);
  }

  const hasAllowedMcpTools = Boolean(command.allowedMcpTools && command.allowedMcpTools.length > 0);
  const mcpServers = resolveScopedDeskMcpServers(core, command);

  const session = await adapter.openSession({
    sessionId: `oneshot-${randomUUID()}`,
    role: "agent",
    cwd: tmpdir(),
    ...(command.model ? { model: command.model } : {}),
    autonomy: hasAllowedMcpTools ? "supervised" : "read_only",
    ...(command.system ? { systemPrompt: command.system } : {}),
    ...(accountEnv ? { env: accountEnv } : {}),
    mcpServers,
    ...(command.allowedMcpTools !== undefined
      ? { allowedMcpTools: [...command.allowedMcpTools] }
      : {}),
    ...(typeof core.home === "string" && core.home.length > 0 ? { codedenHome: core.home } : {}),
    additionalDirectories: [],
    planMode: false,
    readOnly: true,
  });

  let closed = false;
  const closeSession = async (): Promise<void> => {
    if (closed) return;
    closed = true;
    await session.close().catch(() => {});
  };

  let onAbort: (() => void) | undefined;
  try {
    if (signal.aborted) {
      throw abortError(signal);
    }

    const messages = new Map<string, string>();
    const messageOrder: string[] = [];
    const ensureMessage = (id: string, initial: string): void => {
      if (!messages.has(id)) {
        messageOrder.push(id);
      }
      messages.set(id, initial);
    };

    const abortPromise = new Promise<never>((_resolve, reject) => {
      onAbort = () => {
        void session.interrupt().catch(() => {});
        void closeSession();
        reject(abortError(signal));
      };
      signal.addEventListener("abort", onAbort, { once: true });
    });

    const turnPromise = (async (): Promise<string> => {
      for await (const event of session.events) {
        if (event.type === "item.started") {
          if (event.item.kind === "assistant_message") {
            ensureMessage(event.item.id, event.item.text);
          } else if (event.item.kind === "tool_call") {
            const toolId =
              event.item.toolKind === "mcp" && event.item.tool
                ? event.item.tool
                : event.item.toolName;
            if (!isToolPermitted(command.allowedMcpTools, toolId)) {
              void session.interrupt().catch(() => undefined);
              void closeSession();
              throw new CommandError(
                "unsupported",
                `capability_unavailable: Tool '${toolId}' is not permitted by allowedMcpTools`,
              );
            }
          } else if (event.item.kind === "approval_request") {
            const toolLabel = event.item.toolName ?? event.item.action;
            const permitted =
              hasAllowedMcpTools &&
              event.item.action === "tool" &&
              isToolPermitted(command.allowedMcpTools, event.item.toolName);
            if (permitted) {
              await session
                .respond(event.item.requestId, {
                  kind: "approval",
                  decision: "allow_once",
                  decidedBy: "policy",
                })
                .catch(() => undefined);
            } else {
              await session
                .respond(event.item.requestId, {
                  kind: "approval",
                  decision: "deny",
                  decidedBy: "policy",
                  message: `Tool '${toolLabel}' is not permitted by allowedMcpTools`,
                })
                .catch(() => undefined);
              void session.interrupt().catch(() => undefined);
              void closeSession();
              throw new CommandError(
                "unsupported",
                `capability_unavailable: Tool '${toolLabel}' is not permitted by allowedMcpTools`,
              );
            }
          } else if (event.item.kind === "user_question") {
            void session.respond(event.item.requestId, { kind: "cancel" }).catch(() => undefined);
          }
          continue;
        }
        if (event.type === "item.delta" && event.delta.type === "text") {
          if (messages.has(event.itemId)) {
            messages.set(event.itemId, `${messages.get(event.itemId) ?? ""}${event.delta.text}`);
          }
          if (command.oneShotRequestId && event.delta.text.length > 0) {
            core.stream?.({
              kind: "oneShot.delta",
              oneShotRequestId: command.oneShotRequestId,
              text: event.delta.text,
            });
          }
          continue;
        }
        if (event.type === "item.updated" || event.type === "item.completed") {
          if (event.item.kind === "tool_call") {
            const toolId =
              event.item.toolKind === "mcp" && event.item.tool
                ? event.item.tool
                : event.item.toolName;
            if (!isToolPermitted(command.allowedMcpTools, toolId)) {
              void session.interrupt().catch(() => undefined);
              void closeSession();
              throw new CommandError(
                "unsupported",
                `capability_unavailable: Tool '${toolId}' is not permitted by allowedMcpTools`,
              );
            }
          }
          if (event.item.kind === "assistant_message") {
            if (event.item.text.length > 0 || !messages.has(event.item.id)) {
              ensureMessage(event.item.id, event.item.text);
            }
          }
          continue;
        }
        if (event.type === "turn.failed") {
          const msg = scrubAccountSecrets(
            event.error.message || `One-shot failed on ${adapter.id} (${model})`,
            secretValues,
          );
          throw new CommandError(
            event.error.code ?? "one_shot_failed",
            msg,
            event.error.kind,
            event.error.retryAt,
          );
        }
        if (event.type === "turn.interrupted") {
          throw new Error("One-shot interrupted");
        }
        if (event.type === "turn.completed") {
          return messageOrder
            .map((id) => messages.get(id) ?? "")
            .filter((text) => text.length > 0)
            .join("\n\n")
            .trim();
        }
      }
      if (signal.aborted) {
        throw abortError(signal);
      }
      return messageOrder
        .map((id) => messages.get(id) ?? "")
        .filter((text) => text.length > 0)
        .join("\n\n")
        .trim();
    })();

    const sendPromise = session.send({ text: effectivePrompt, attachments: [] });
    const [text] = await Promise.race([Promise.all([turnPromise, sendPromise]), abortPromise]);
    return text;
  } finally {
    if (onAbort) {
      signal.removeEventListener("abort", onAbort);
    }
    dispose();
    await closeSession();
  }
}

async function invokeUtilityOneShot(
  utility: UtilityModel,
  command: RunnerCommandOf<"provider.oneShot">,
  effectivePrompt: string,
  model: string,
  signal: AbortSignal,
  env: Record<string, string> | undefined,
): Promise<string> {
  return utility.runOneShot({
    prompt: effectivePrompt,
    system: command.system,
    model,
    timeoutMs: command.timeoutMs,
    signal,
    ...(env ? { env } : {}),
    ...(command.allowedMcpTools !== undefined
      ? { allowedMcpTools: [...command.allowedMcpTools] }
      : {}),
  });
}

export async function runAdapterOneShot(
  core: RunnerCore,
  command: RunnerCommandOf<"provider.oneShot">,
): Promise<{ text: string; model: string }> {
  const adapter = core.registry.get(command.providerId);
  if (!adapter) {
    throw new CommandError("unsupported", `Provider ${command.providerId} is not available`);
  }
  if (adapter.capabilities().oneShot === false) {
    throw new CommandError(
      "unsupported",
      `Provider ${command.providerId} does not support one-shot execution`,
    );
  }

  const utility = adapter.utilityModel?.();
  const model = command.model ?? utility?.defaultModel ?? defaultModelForAdapter(adapter);
  if (command.sessionId && core.host.isAfSession(command.sessionId)) {
    return { text: "", model };
  }

  const controller = new AbortController();
  const activeMap = command.oneShotRequestId ? getOrCreateActiveOneShots(core) : undefined;
  if (command.oneShotRequestId && activeMap) {
    activeMap.set(command.oneShotRequestId, controller);
  }

  const hasAllowedMcpTools = Boolean(command.allowedMcpTools && command.allowedMcpTools.length > 0);
  const wantsStream = command.stream === true;
  const effectivePrompt = formatPromptWithHistory(command.prompt, command.messages);
  const accountBundle = buildAccountCallEnv(
    command.providerId,
    command.profileEnv,
    command.secretEnv,
  );
  try {
    let text: string;
    if (command.toolMode === "none") {
      if (hasAllowedMcpTools) {
        throw new ProviderSessionError(
          "capability_unavailable",
          "capability_unavailable: toolMode 'none' cannot be combined with allowedMcpTools",
        );
      }
      if (!utility || adapter.capabilities().textOnlyOneShot !== true) {
        throw new ProviderSessionError(
          "capability_unavailable",
          `capability_unavailable: Provider ${command.providerId} does not support text-only one-shot execution`,
        );
      }
      text = await invokeUtilityOneShot(
        utility,
        command,
        effectivePrompt,
        model,
        controller.signal,
        accountBundle.env,
      );
    } else if (utility && !hasAllowedMcpTools && !wantsStream) {
      text = await invokeUtilityOneShot(
        utility,
        command,
        effectivePrompt,
        model,
        controller.signal,
        accountBundle.env,
      );
    } else {
      text = await runEphemeralSessionOneShot(
        core,
        adapter,
        command,
        model,
        controller.signal,
        accountBundle.env,
        accountBundle.secretValues,
      );
    }
    return { text, model };
  } catch (error) {
    if (error instanceof CommandError) {
      throw new CommandError(
        error.code,
        scrubAccountSecrets(error.message, accountBundle.secretValues),
        error.kind,
        error.retryAt,
      );
    }
    if (error instanceof ProviderSessionError) {
      throw new CommandError(
        error.code,
        scrubAccountSecrets(error.message, accountBundle.secretValues),
        error.kind,
        error.retryAt,
      );
    }
    const rawMsg = error instanceof Error ? error.message : String(error);
    throw new Error(scrubAccountSecrets(rawMsg, accountBundle.secretValues));
  } finally {
    if (command.oneShotRequestId && activeMap?.get(command.oneShotRequestId) === controller) {
      activeMap.delete(command.oneShotRequestId);
    }
  }
}
