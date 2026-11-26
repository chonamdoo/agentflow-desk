import type { DatabaseSync } from "node:sqlite";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import { createGenUiBlock, extractGenUiBlocks, type StoredGenUiBlock } from "./genui-store";

/** Publishes the block's AG-UI `genui` activity through the bot event stream. */
export function emitGenUiBlock(
  broadcaster: BotRealtimeBroadcaster | undefined,
  block: StoredGenUiBlock,
): void {
  broadcaster?.emitGenUiBlock({
    blockId: block.blockId,
    botId: block.botId,
    runId: block.runId,
    status: block.status,
    content: block.content,
    updatedAt: new Date(block.updatedAt).toISOString(),
  });
}

/**
 * Turns ```genui blocks in a finished bot output into stored blocks and activity events. A
 * failure here must never fail the run, so storage errors are logged and swallowed.
 */
export function publishGenUiBlocksFromOutput(input: {
  readonly db: DatabaseSync;
  readonly broadcaster: BotRealtimeBroadcaster | undefined;
  readonly botId: string;
  readonly runId: string;
  readonly output: string;
  readonly nowMs: number;
}): number {
  let published = 0;
  for (const block of extractGenUiBlocks(input.output)) {
    try {
      const stored = createGenUiBlock(
        input.db,
        { botId: input.botId, runId: input.runId, block },
        input.nowMs,
      );
      emitGenUiBlock(input.broadcaster, stored);
      published += 1;
    } catch (error) {
      console.error("Failed to publish GenUI block from bot output", error);
    }
  }
  return published;
}
