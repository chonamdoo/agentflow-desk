import { z } from "zod";
import { createDiskArtifactVault } from "../../../bots/p45-wiring/adapters";
import {
  createRunnerBotModelExecutor,
  executeBotRunLive,
  listLoadedBots,
  resolveTargetBot,
} from "../../../bots/runtime/bot-dispatch";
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
    "Dispatch a task prompt to a loaded bot by botId, slug, or displayName—or omit `bot` to automatically select the best-matching active bot by role, capabilities, and prompt keywords.",
  roles: ["orchestrator"],
  scope: "global",
  alwaysLoad: true,
  input: z.object({
    bot: z.string().trim().min(1).max(128).optional(),
    prompt: z.string().trim().min(1).max(10_000),
    projectId: z.string().trim().min(1).max(128).optional(),
  }),
  handler: async ({ bot, prompt, projectId }, { services, sessionId }) => {
    if (!services.botDb) {
      throw new ToolError("Bot database is unavailable");
    }
    const resolved = resolveTargetBot(services.botDb, { bot, prompt, projectId });
    if (!resolved.ok) {
      throw new ToolError(`${resolved.code}: ${resolved.message}`);
    }
    const vault = createDiskArtifactVault(services.paths.home);
    const modelExecutor = createRunnerBotModelExecutor(services.runner, {
      ...(services.settings ? { settings: () => services.settings.get() } : {}),
      mcpTokens: services.mcpTokens,
    });
    const result = await executeBotRunLive({
      db: services.botDb,
      botId: resolved.bot.botId,
      prompt,
      projectId,
      actorId: sessionId ? `orchestrator:${sessionId}` : "orchestrator",
      vault,
      broadcaster: services.botBroadcaster,
      modelExecutor,
    });
    if (!result.ok) {
      throw new ToolError(`${result.code}: ${result.message}`);
    }
    return {
      dispatched: true,
      matchedBy: resolved.matchedBy,
      bot: {
        botId: resolved.bot.botId,
        slug: resolved.bot.slug,
        displayName: resolved.bot.displayName,
        role: resolved.bot.role,
        autonomyLevel: resolved.bot.autonomyLevel,
      },
      run: result.run,
    };
  },
});
