import { createHash } from "node:crypto";
import { type AgUiEvent, AgUiEventSchema } from "@codeden/contracts";
import { Hono } from "hono";
import { describe, expect, it } from "vitest";
import { createGenUiBlock, submitGenUiForm } from "../src/bots/genui/genui-store";
import { BotRunRuntime } from "../src/bots/runtime/run-fsm";
import { openDatabase } from "../src/db/client";
import { createBotRealtimeBroadcaster } from "../src/realtime/bot-events";
import { agUiRoutes } from "../src/routes/ag-ui";

function parseSse(text: string): AgUiEvent[] {
  return text
    .split("\n\n")
    .flatMap((frame) => frame.split("\n"))
    .filter((line) => line.startsWith("data: "))
    .map((line) => AgUiEventSchema.parse(JSON.parse(line.slice(6))));
}

function setup() {
  const opened = openDatabase(":memory:");
  const now = 1_764_086_400_000;
  opened.client
    .prepare(
      `INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256,
         autonomy_level, exec_tier, policy_epoch, state, created_at, updated_at)
       VALUES ('bot_mk', 'slug-mk', '마케팅', 'primary', 'ops', ?, 1, 1, 1, 'active', ?, ?)`,
    )
    .run(createHash("sha256").update("soul").digest("hex"), now, now);
  new BotRunRuntime(opened.client, {
    vault: { get: () => null },
    skipSchemaInit: true,
    approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
  }).createRun({
    runId: "run_1",
    botId: "bot_mk",
    domain: "custom",
    chainId: "chain_1",
    rootPrincipal: "owner",
  });
  const broadcaster = createBotRealtimeBroadcaster({ hub: { broadcastBotEvent: () => {} } });
  const app = new Hono().route("/api/ag-ui", agUiRoutes({ db: opened.client, broadcaster }));
  return { opened, db: opened.client, app, now };
}

const FORM = {
  kind: "form",
  title: "가게 정보 넣어 줘",
  fields: [{ id: "name", label: "가게 이름" }],
};

describe("AG-UI stream replays open GenUI blocks", () => {
  it("includes an ACTIVITY_SNAPSHOT of type genui for each open block and drops it once submitted", async () => {
    const ctx = setup();
    try {
      const block = createGenUiBlock(
        ctx.db,
        { botId: "bot_mk", runId: "run_1", block: FORM },
        ctx.now,
      );

      const first = parseSse(
        await (await ctx.app.request("/api/ag-ui/bots/bot_mk/stream?once=1")).text(),
      );
      const genUi = first.filter(
        (e) => e.type === "ACTIVITY_SNAPSHOT" && e.activityType === "genui",
      );
      expect(genUi).toHaveLength(1);
      expect(genUi[0]).toMatchObject({
        messageId: `genui:${block.blockId}`,
        content: { kind: "form", title: "가게 정보 넣어 줘", status: "open" },
      });

      const result = submitGenUiForm(
        ctx.db,
        { botId: "bot_mk", blockId: block.blockId, values: { name: "써니" } },
        ctx.now,
      );
      expect("ok" in result).toBe(true);
      const second = parseSse(
        await (await ctx.app.request("/api/ag-ui/bots/bot_mk/stream?once=1")).text(),
      );
      expect(second.some((e) => e.type === "ACTIVITY_SNAPSHOT" && e.activityType === "genui")).toBe(
        false,
      );
    } finally {
      ctx.opened.close();
    }
  });
});
