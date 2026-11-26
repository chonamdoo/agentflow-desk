import { randomUUID } from "node:crypto";
import { BotOneShotTimeoutMs } from "@codeden/contracts";
import { z } from "zod";
import { BotStore } from "../../../bots/core/bot-store";
import { createDiskArtifactVault } from "../../../bots/p45-wiring/adapters";
import {
  createCompositeBotModelExecutor,
  createRunnerBotModelExecutor,
  executeBotRunLive,
  listLoadedBots,
  resolveTargetBot,
} from "../../../bots/runtime/bot-dispatch";
import { createHttpTextBotModelExecutor } from "../../../bots/runtime/http-text-executor";
import { defineTool, ToolError } from "../../define";

export const listBots = defineTool({
  name: "list_bots",
  description:
    "List loaded non-archived bots with their botId, slug, displayName, role, state, autonomyLevel, capabilities, and routines summary.",
  roles: ["orchestrator"],
  scope: "global",
  alwaysLoad: true,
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
    "Dispatch a task prompt to a loaded bot by botId, slug, or displayName—or omit `bot` to automatically select the best-matching active bot by role, capabilities, and prompt keywords. Optional `bindingId` or `variants` (max 2 registered binding IDs) select owner-registered provider bindings.",
  roles: ["orchestrator"],
  scope: "global",
  alwaysLoad: true,
  input: z
    .object({
      bot: z.string().trim().min(1).max(128).optional(),
      prompt: z.string().trim().min(1).max(10_000),
      projectId: z.string().trim().min(1).max(128).optional(),
      bindingId: z.string().trim().min(1).max(128).optional(),
      variants: z.array(z.string().trim().min(1).max(128)).min(1).max(2).optional(),
      timeoutMs: BotOneShotTimeoutMs.optional(),
    })
    .strict(),
  handler: async (
    { bot, prompt, projectId, bindingId, variants, timeoutMs },
    { services, sessionId },
  ) => {
    if (!services.botDb) {
      throw new ToolError("Bot database is unavailable");
    }
    if (bindingId !== undefined && variants !== undefined) {
      throw new ToolError(
        "invalid_dispatch_override: specify either bindingId or variants, not both",
      );
    }
    const resolved = resolveTargetBot(services.botDb, { bot, prompt, projectId });
    if (!resolved.ok) {
      throw new ToolError(`${resolved.code}: ${resolved.message}`);
    }
    const botStore = new BotStore(services.botDb, { skipSchemaInit: true });
    const requestedBindings = variants ?? (bindingId !== undefined ? [bindingId] : []);
    for (const candidateBindingId of requestedBindings) {
      if (!botStore.getProviderBinding(candidateBindingId)) {
        throw new ToolError(
          `binding_not_found: Provider binding '${candidateBindingId}' is not registered`,
        );
      }
    }
    const vault = createDiskArtifactVault(services.paths.home);
    const runnerExecutor = createRunnerBotModelExecutor(services.runner, {
      ...(services.settings ? { settings: () => services.settings.get() } : {}),
      mcpTokens: services.mcpTokens,
      quotaFailover: services.quotaFailover,
      resolveAccountEnv: (accountId) =>
        services.providerAccounts.resolveAccountEnvForExecution(accountId),
    });
    const httpTextExecutor = services.secrets
      ? createHttpTextBotModelExecutor({
          secrets: services.secrets,
          settings: () => services.settings?.get() ?? {},
          getBinding: (id) => botStore.getProviderBinding(id),
        })
      : undefined;
    const modelExecutor = createCompositeBotModelExecutor({
      runnerExecutor,
      httpTextExecutor,
    });
    const mediaOptions = services.secrets
      ? {
          secrets: services.secrets,
          settings: () => services.settings?.get() ?? {},
        }
      : undefined;
    const actorId = sessionId ? `orchestrator:${sessionId}` : "orchestrator";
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
