import { randomUUID } from "node:crypto";
import { tmpdir } from "node:os";
import type { RunnerCommandOf } from "@codeden/contracts";
import { oneShotSignal, type ProviderAdapter } from "@codeden/providers";
import type { RunnerCore } from "./commands";
import { CommandError } from "./errors";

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

function isToolPermitted(
  allowedMcpTools: readonly string[] | undefined,
  toolName: string,
): boolean {
  if (allowedMcpTools === undefined) return true;
  if (allowedMcpTools.length === 0) return false;
  return allowedMcpTools.some((pattern) => matchesAllowedToolPattern(pattern, toolName));
}

async function runEphemeralSessionOneShot(
  adapter: ProviderAdapter,
  command: RunnerCommandOf<"provider.oneShot">,
  model: string,
  callerSignal: AbortSignal,
): Promise<string> {
  const { signal, dispose } = oneShotSignal({
    prompt: command.prompt,
    timeoutMs: command.timeoutMs,
    signal: callerSignal,
  });
  if (signal.aborted) {
    dispose();
    throw abortError(signal);
  }

  const session = await adapter.openSession({
    sessionId: `oneshot-${randomUUID()}`,
    role: "agent",
    cwd: tmpdir(),
    ...(command.model ? { model: command.model } : {}),
    autonomy: "read_only",
    ...(command.system ? { systemPrompt: command.system } : {}),
    mcpServers: [],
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
            if (!isToolPermitted(command.allowedMcpTools, event.item.toolName)) {
              void session.interrupt().catch(() => undefined);
              void closeSession();
              throw new CommandError(
                "unsupported",
                `capability_unavailable: Tool '${event.item.toolName}' is not permitted by allowedMcpTools`,
              );
            }
          } else if (
            event.item.kind === "approval_request" ||
            event.item.kind === "user_question"
          ) {
            void session.respond(event.item.id, { kind: "cancel" }).catch(() => undefined);
            if (
              event.item.kind === "approval_request" &&
              command.allowedMcpTools !== undefined &&
              command.allowedMcpTools.length === 0
            ) {
              void session.interrupt().catch(() => undefined);
              void closeSession();
              throw new CommandError(
                "unsupported",
                "capability_unavailable: Tool approval refused because allowedMcpTools is empty",
              );
            }
          }
          continue;
        }
        if (event.type === "item.delta" && event.delta.type === "text") {
          if (messages.has(event.itemId)) {
            messages.set(event.itemId, `${messages.get(event.itemId) ?? ""}${event.delta.text}`);
          }
          continue;
        }
        if (event.type === "item.updated" || event.type === "item.completed") {
          if (
            event.item.kind === "tool_call" &&
            !isToolPermitted(command.allowedMcpTools, event.item.toolName)
          ) {
            void session.interrupt().catch(() => undefined);
            void closeSession();
            throw new CommandError(
              "unsupported",
              `capability_unavailable: Tool '${event.item.toolName}' is not permitted by allowedMcpTools`,
            );
          }
          if (event.item.kind === "assistant_message") {
            if (event.item.text.length > 0 || !messages.has(event.item.id)) {
              ensureMessage(event.item.id, event.item.text);
            }
          }
          continue;
        }
        if (event.type === "turn.failed") {
          throw new Error(event.error.message || `One-shot failed on ${adapter.id} (${model})`);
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

    const sendPromise = session.send({ text: command.prompt, attachments: [] });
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

export async function runAdapterOneShot(
  core: RunnerCore,
  command: RunnerCommandOf<"provider.oneShot">,
): Promise<{ text: string; model: string }> {
  const adapter = core.registry.get(command.providerId);
  if (!adapter) {
    throw new CommandError("unsupported", `Provider ${command.providerId} is not available`);
  }
  if (adapter.id === "agy" || adapter.capabilities().oneShot === false) {
    throw new CommandError(
      "unsupported",
      `external_only_policy: Provider ${command.providerId} does not support one-shot execution`,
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

  try {
    const text = utility
      ? await utility.runOneShot({
          prompt: command.prompt,
          system: command.system,
          model,
          timeoutMs: command.timeoutMs,
          signal: controller.signal,
          ...(command.allowedMcpTools !== undefined
            ? { allowedMcpTools: [...command.allowedMcpTools] }
            : {}),
        })
      : await runEphemeralSessionOneShot(adapter, command, model, controller.signal);
    return { text, model };
  } finally {
    if (command.oneShotRequestId && activeMap?.get(command.oneShotRequestId) === controller) {
      activeMap.delete(command.oneShotRequestId);
    }
  }
}
