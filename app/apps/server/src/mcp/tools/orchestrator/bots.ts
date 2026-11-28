import { randomUUID } from "node:crypto";
import { BotOneShotTimeoutMs } from "@codeden/contracts";
import { z } from "zod";
import { BotStore } from "../../../bots/core/bot-store";
import { createDiskArtifactVault } from "../../../bots/p45-wiring/adapters";
import {
  createCompositeBotModelExecutor,
  createRunnerBotModelExecutor,
  executeBotRunLive,
  executeCrossBotDispatch,
  listLoadedBots,
  parseCallerBotIdFromSessionId,
  resolveTargetBot,
  validateBotCallLoopGuard,
} from "../../../bots/runtime/bot-dispatch";
import { createHttpTextBotModelExecutor } from "../../../bots/runtime/http-text-executor";
import type { AppServices } from "../../../services/container";
import { defineTool, ToolError } from "../../define";

function buildBotDispatchModelExecutor(services: AppServices, botStore: BotStore) {
  const runnerExecutor = createRunnerBotModelExecutor(services.runner, {
    ...(services.settings ? { settings: () => services.settings.get() } : {}),
    mcpTokens: services.mcpTokens,
    quotaFailover: services.quotaFailover,
    ...(services.providerAccounts
      ? {
          resolveAccountEnv: (accountId) =>
            services.providerAccounts.resolveAccountEnvForExecution(accountId),
        }
      : {}),
  });
  const httpTextExecutor = services.secrets
    ? createHttpTextBotModelExecutor({
        secrets: services.secrets,
        settings: () => services.settings?.get() ?? {},
        getBinding: (id) => botStore.getProviderBinding(id),
      })
    : undefined;
  return createCompositeBotModelExecutor({
    runnerExecutor,
    httpTextExecutor,
  });
}

export const listBots = defineTool({
  name: "list_bots",
  description:
    "List loaded non-archived bots with their botId, slug, displayName, role, state, autonomyLevel, capabilities, and routines summary.",
  roles: ["orchestrator", "pm", "agent"],
  scope: "global",
  alwaysLoad: true,
  isAvailable: (services) => Boolean(services.botDb),
  input: z.object({}),
  handler: async (_input, { services }) => {
    if (!services.botDb) {
      return { bots: [] };
    }
    const bots = listLoadedBots(services.botDb).map((bot) => ({
      botId: bot.botId,
      slug: bot.slug,
      displayName: bot.displayName,
      kind: bot.kind,
      role: bot.role,
      state: bot.state,
      autonomyLevel: bot.autonomyLevel,
      capabilities: bot.capabilities,
      routines: bot.routines.map((r) => ({
        routineId: r.routineId,
        triggerKind: r.triggerKind,
        state: r.state,
        watchDisabled: r.watchDisabled,
      })),
    }));
    return { bots };
  },
});

export const dispatchBot = defineTool({
  name: "dispatch_bot",
  description:
    "Dispatch a question, background handoff, or notification to a loaded bot by botId, slug, or displayName—or omit `bot` to automatically select the best-matching active bot by role, capabilities, and prompt keywords. `mode` supports `question` (wait for reply), `handoff` (background execution, returns immediately), and `notify` (deliver notice without invoking model). Optional `bindingId` or `variants` (max 2 registered binding IDs) select owner-registered provider bindings.",
  roles: ["orchestrator", "pm", "agent"],
  scope: "global",
  alwaysLoad: true,
  isAvailable: (services) => Boolean(services.botDb),
  input: z
    .object({
      bot: z.string().trim().min(1).max(128).optional(),
      prompt: z.string().trim().min(1).max(10_000),
      mode: z.enum(["question", "handoff", "notify"]).optional(),
      projectId: z.string().trim().min(1).max(128).optional(),
      bindingId: z.string().trim().min(1).max(128).optional(),
      variants: z.array(z.string().trim().min(1).max(128)).min(1).max(2).optional(),
      timeoutMs: BotOneShotTimeoutMs.optional(),
      callerBotId: z.string().trim().min(1).max(128).optional(),
      callChain: z.array(z.string().trim().min(1).max(128)).max(16).optional(),
    })
    .strict(),
  handler: async (
    { bot, prompt, mode, projectId, bindingId, variants, timeoutMs, callerBotId, callChain },
    { services, sessionId, role },
  ) => {
    if (!services.botDb) {
      throw new ToolError("Bot database is unavailable");
    }
    if (bindingId !== undefined && variants !== undefined) {
      throw new ToolError(
        "invalid_dispatch_override: specify either bindingId or variants, not both",
      );
    }
    const botStore = new BotStore(services.botDb, { skipSchemaInit: true });
    const modelExecutor = buildBotDispatchModelExecutor(services, botStore);
    const effectiveCallerBotId = callerBotId?.trim() || parseCallerBotIdFromSessionId(sessionId);
    const useLegacyRunPath =
      variants !== undefined ||
      bindingId !== undefined ||
      (role === "orchestrator" && mode === undefined && !effectiveCallerBotId);

    if (!useLegacyRunPath) {
      const crossResult = await executeCrossBotDispatch({
        db: services.botDb,
        bot,
        prompt,
        mode: mode ?? "question",
        projectId,
        actorId: sessionId ? `${role}:${sessionId}` : role,
        callerBotId: effectiveCallerBotId,
        callerRole: role,
        sessionId,
        callChain,
        language: services.settings?.get().appearance?.language,
        modelExecutor,
        broadcaster: services.botBroadcaster,
        vault: createDiskArtifactVault(services.paths.home),
        timeoutMs,
      });
      if (!crossResult.ok) {
        throw new ToolError(`${crossResult.code}: ${crossResult.message}`);
      }
      if (crossResult.mode === "question") {
        return {
          dispatched: true,
          mode: crossResult.mode,
          matchedBy: crossResult.matchedBy,
          bot: crossResult.bot,
          reply: crossResult.reply,
          conversationId: crossResult.conversationId,
        };
      }
      if (crossResult.mode === "handoff") {
        return {
          dispatched: true,
          mode: crossResult.mode,
          accepted: crossResult.accepted,
          matchedBy: crossResult.matchedBy,
          bot: crossResult.bot,
          conversationId: crossResult.conversationId,
          message: crossResult.message,
        };
      }
      return {
        dispatched: true,
        mode: crossResult.mode,
        delivered: crossResult.delivered,
        matchedBy: crossResult.matchedBy,
        bot: crossResult.bot,
        conversationId: crossResult.conversationId,
      };
    }

    const preGuard = validateBotCallLoopGuard({
      callerBotId: effectiveCallerBotId,
      callChain,
      sessionId,
    });
    if (!preGuard.ok) {
      throw new ToolError(`${preGuard.code}: ${preGuard.message}`);
    }
    const resolved = resolveTargetBot(services.botDb, {
      bot,
      prompt,
      projectId,
      excludeBotIds: preGuard.callChain,
    });
    if (!resolved.ok) {
      throw new ToolError(`${resolved.code}: ${resolved.message}`);
    }
    const targetGuard = validateBotCallLoopGuard({
      callerBotId: preGuard.callerBotId,
      callChain: preGuard.callChain,
      targetBotId: resolved.bot.botId,
      sessionId,
    });
    if (!targetGuard.ok) {
      throw new ToolError(`${targetGuard.code}: ${targetGuard.message}`);
    }

    const requestedBindings = variants ?? (bindingId !== undefined ? [bindingId] : []);
    for (const candidateBindingId of requestedBindings) {
      if (!botStore.getProviderBinding(candidateBindingId)) {
        throw new ToolError(
          `binding_not_found: Provider binding '${candidateBindingId}' is not registered`,
        );
      }
    }
    const vault = createDiskArtifactVault(services.paths.home);
    const mediaOptions = services.secrets
      ? {
          secrets: services.secrets,
          settings: () => services.settings?.get() ?? {},
        }
      : undefined;
    const actorId = sessionId ? `${role}:${sessionId}` : role;
    const botSummary = {
      botId: resolved.bot.botId,
      slug: resolved.bot.slug,
      displayName: resolved.bot.displayName,
      role: resolved.bot.role,
      autonomyLevel: resolved.bot.autonomyLevel,
    };

    if (variants !== undefined) {
      const chainId = `chain_${randomUUID().replaceAll("-", "")}`;
      const runs: Array<{
        readonly bindingId: string;
        readonly run: NonNullable<
          Extract<Awaited<ReturnType<typeof executeBotRunLive>>, { ok: true }>["run"]
        >;
      }> = [];
      for (const variantBindingId of variants) {
        const result = await executeBotRunLive({
          db: services.botDb,
          botId: resolved.bot.botId,
          prompt,
          projectId,
          chainId,
          actorId,
          vault,
          broadcaster: services.botBroadcaster,
          modelExecutor,
          bindingIdOverride: variantBindingId,
          ...(mediaOptions ? { media: mediaOptions } : {}),
          ...(timeoutMs !== undefined ? { timeoutMs } : {}),
        });
        if (!result.ok) {
          throw new ToolError(`${result.code}: ${result.message}`);
        }
        runs.push({ bindingId: variantBindingId, run: result.run });
      }
      return {
        dispatched: true,
        matchedBy: resolved.matchedBy,
        bot: botSummary,
        chainId,
        runs,
        run: runs[0]?.run,
      };
    }

    const result = await executeBotRunLive({
      db: services.botDb,
      botId: resolved.bot.botId,
      prompt,
      projectId,
      actorId,
      vault,
      broadcaster: services.botBroadcaster,
      modelExecutor,
      ...(mediaOptions ? { media: mediaOptions } : {}),
      ...(bindingId !== undefined ? { bindingIdOverride: bindingId } : {}),
      ...(timeoutMs !== undefined ? { timeoutMs } : {}),
    });
    if (!result.ok) {
      throw new ToolError(`${result.code}: ${result.message}`);
    }
    return {
      dispatched: true,
      matchedBy: resolved.matchedBy,
      bot: botSummary,
      ...(bindingId !== undefined ? { bindingId } : {}),
      run: result.run,
    };
  },
});
