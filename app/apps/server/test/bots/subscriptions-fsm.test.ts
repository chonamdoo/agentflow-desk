import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  resolveNativeProviderExec,
  SubscriptionFsmError,
  stepSubscription,
} from "@codeden/providers";
import { describe, expect, it } from "vitest";
import { BotStore } from "../../src/bots/core/bot-store";
import { P45RunDriver } from "../../src/bots/p45-wiring/run-driver";
import {
  computeWebhookHmacHex,
  SqliteTriggerDedupStore,
  TriggerPipeline,
  type TriggerSource,
} from "../../src/bots/routines/trigger-pipeline";
import { SubscriptionManager, subscriptionStep } from "../../src/bots/subscriptions";
import {
  computeOccurrenceId,
  isRoutineActiveForOutboxDispatch,
  OccurrenceOutbox,
} from "../../src/bots/watches/occurrence-outbox";
import { openDatabase } from "../../src/db/client";

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

describe("Unified Subscription + AbortSignal Pipeline & Dedup Invariance", () => {
  it("evaluates the canonical subscriptionStep FSM deterministically across all states and events", () => {
    expect(subscriptionStep({ state: "open", event: "push" })).toEqual({
      nextState: "open",
      action: "deliver",
      reason: "open",
    });
    expect(subscriptionStep({ state: "open", event: "abort" })).toEqual({
      nextState: "closing",
      action: "close_now",
      reason: "aborted",
    });
    expect(subscriptionStep({ state: "open", event: "handler_settled" })).toEqual({
      nextState: "closed",
      action: "noop",
      reason: "handler_settled",
    });
    expect(subscriptionStep({ state: "closing", event: "push" })).toEqual({
      nextState: "closing",
      action: "drop_aborted",
      reason: "closing_aborted",
    });
    expect(subscriptionStep({ state: "closing", event: "abort" })).toEqual({
      nextState: "closing",
      action: "noop",
      reason: "already_closing",
    });
    expect(subscriptionStep({ state: "closing", event: "handler_settled" })).toEqual({
      nextState: "closed",
      action: "noop",
      reason: "handler_settled",
    });
    expect(subscriptionStep({ state: "closed", event: "push" })).toEqual({
      nextState: "closed",
      action: "drop_closed",
      reason: "closed",
    });
    expect(subscriptionStep({ state: "closed", event: "abort" })).toEqual({
      nextState: "closed",
      action: "noop",
      reason: "already_closed",
    });
    expect(() => subscriptionStep({ state: "closed", event: "handler_settled" })).toThrowError(
      SubscriptionFsmError,
    );
    try {
      subscriptionStep({ state: "closed", event: "handler_settled" });
    } catch (err) {
      expect(err).toBeInstanceOf(SubscriptionFsmError);
      expect((err as SubscriptionFsmError).code).toBe("invalid_transition");
    }

    const nativePath = resolveNativeProviderExec();
    const states = ["open", "closing", "closed"] as const;
    const events = ["push", "abort", "handler_settled"] as const;
    for (const state of states) {
      for (const event of events) {
        let adapterOutcome: { ok: true; value: unknown } | { ok: false; code: string };
        try {
          adapterOutcome = { ok: true, value: subscriptionStep({ state, event }) };
        } catch (err) {
          adapterOutcome = {
            ok: false,
            code: err instanceof SubscriptionFsmError ? err.code : "unknown",
          };
        }

        let twinOutcome: { ok: true; value: unknown } | { ok: false; code: string };
        try {
          twinOutcome = { ok: true, value: stepSubscription({ state, event }) };
        } catch (err) {
          twinOutcome = {
            ok: false,
            code: err instanceof SubscriptionFsmError ? err.code : "unknown",
          };
        }
        expect(adapterOutcome).toEqual(twinOutcome);

        if (nativePath) {
          let rustOutcome: { ok: true; value: unknown } | { ok: false; code: string };
          try {
            const stdout = execFileSync(nativePath, ["subscription-step", "--stdin"], {
              input: JSON.stringify({ state, event }),
              encoding: "utf8",
              stdio: ["pipe", "pipe", "pipe"],
            });
            const wire = JSON.parse(stdout) as {
              next_state: string;
              action: string;
              reason: string;
            };
            rustOutcome = {
              ok: true,
              value: { nextState: wire.next_state, action: wire.action, reason: wire.reason },
            };
          } catch (err) {
            const raw = String((err as { stdout?: string | Buffer }).stdout ?? "");
            const parsed = JSON.parse(raw) as { ok?: boolean; code: string };
            expect(parsed.ok).toBe(false);
            rustOutcome = { ok: false, code: parsed.code };
          }
          expect(adapterOutcome).toEqual(rustOutcome);
        }
      }
    }
  });

  it("unifies all 7 trigger sources, wires AbortSignal to precheck, drops pre-outbox aborts, and preserves L6 dedup & L7 committed outbox", async () => {
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const nowMs = 2_000_000;
      const botStore = new BotStore(db);
      const bot = botStore.createBot({
        botId: "bot-sub-1",
        slug: "sub-bot",
        displayName: "Sub Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-sub"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const dedupStore = new SqliteTriggerDedupStore(db);
      const outbox = new OccurrenceOutbox(db);

      let abortDuringPrecheck: (() => void) | null = null;
      const observedSignals: Array<boolean> = [];

      const pipeline = new TriggerPipeline({
        now: () => nowMs,
        store: dedupStore,
        outbox,
        precheck: async (_routine, _env, signal) => {
          observedSignals.push(Boolean(signal));
          if (abortDuringPrecheck) {
            abortDuringPrecheck();
            abortDuringPrecheck = null;
          }
          return { ok: true, stdoutSha256: sha256Hex("changed") };
        },
      });

      const sources: readonly TriggerSource[] = [
        "schedule",
        "watch",
        "webhook",
        "channel",
        "email",
        "mcp_event",
        "manual",
      ];

      const subs = new SubscriptionManager(pipeline);

      for (const source of sources) {
        const routineId = `rt-${source}`;
        pipeline.registerRoutine({
          routineId,
          botId: bot.botId,
          instruction: `Handle ${source}`,
          authorityCeiling: 2,
          webhookSecret: "sec-123456",
          hasPrecheck: source === "watch",
          state: "enabled",
        });

        const sub = subs.open({
          subscriptionId: `sub-${source}`,
          botId: bot.botId,
          routineId,
          source,
        });

        const dedupKey = `key-${source}-1`;
        const payloadText = `payload-${source}`;
        const sig =
          source === "webhook"
            ? computeWebhookHmacHex("sec-123456", payloadText, nowMs, dedupKey)
            : undefined;

        const firstPush = await sub.push({
          triggerId: `trig-${source}-1`,
          dedupKey,
          timestampMs: nowMs,
          payloadText,
          hmacSignatureHex: sig,
          dmarcAligned: source === "email",
          pairedOwner: source === "channel",
          mcpSessionVerified: source === "mcp_event",
        });

        expect(firstPush.delivered).toBe(true);
        if (firstPush.delivered) {
          expect(firstPush.outcome.accepted).toBe(true);
        }

        const dupPush = await sub.push({
          triggerId: `trig-${source}-2`,
          dedupKey,
          timestampMs: nowMs,
          payloadText,
          hmacSignatureHex: sig,
          dmarcAligned: source === "email",
          pairedOwner: source === "channel",
          mcpSessionVerified: source === "mcp_event",
        });
        expect(dupPush.delivered).toBe(true);
        if (dupPush.delivered) {
          expect(dupPush.outcome.accepted).toBe(false);
          if (!dupPush.outcome.accepted) {
            expect(dupPush.outcome.code).toBe("deduped");
          }
        }
      }

      expect(observedSignals).toEqual([true]);

      const expectedOccId = computeOccurrenceId({
        botId: bot.botId,
        routineId: "rt-schedule",
        routineRev: 1,
        source: "schedule",
        externalOccurrenceKey: "trig-schedule-1:key-schedule-1",
      });
      const storedOcc = db
        .prepare("SELECT occurrence_id FROM bot_occurrences WHERE occurrence_id = ?")
        .get(expectedOccId) as { occurrence_id?: string } | undefined;
      expect(storedOcc?.occurrence_id).toBe(expectedOccId);
      expect(dedupStore.hasActiveDedupKey("rt-schedule:k:key-schedule-1", nowMs)).toBe(true);

      const watchSub = subs.get("sub-watch");
      expect(watchSub).toBeDefined();
      if (!watchSub) return;
      abortDuringPrecheck = () => {
        subs.abortRoutine("rt-watch", "routine_paused");
      };
      const beforeAbortOccCount = outbox.countOccurrences(bot.botId);
      const abortedPush = await watchSub.push({
        triggerId: "trig-watch-aborted",
        dedupKey: "key-watch-aborted",
        payloadText: "new-watch-payload",
      });
      expect(abortedPush.delivered).toBe(true);
      if (abortedPush.delivered) {
        expect(abortedPush.outcome.accepted).toBe(false);
        if (!abortedPush.outcome.accepted) {
          expect(abortedPush.outcome.code).toBe("subscription_aborted");
        }
      }
      expect(outbox.countOccurrences(bot.botId)).toBe(beforeAbortOccCount);
      expect(dedupStore.getRoutineState("rt-watch")?.consecutivePrecheckFailures).toBe(0);
      expect(watchSub.getState()).toBe("closed");

      const lateAfterClose = await watchSub.push({
        triggerId: "trig-watch-late",
        dedupKey: "key-watch-late",
      });
      expect(lateAfterClose).toEqual({
        delivered: false,
        action: "drop_closed",
        reason: "closed",
      });

      const preCommittedOcc = db
        .prepare("SELECT occurrence_id FROM bot_occurrences WHERE routine_id = 'rt-schedule'")
        .get() as { occurrence_id: string };
      expect(preCommittedOcc).toBeDefined();

      pipeline.setRoutineState("rt-schedule", "paused");
      const driver = new P45RunDriver({
        db,
        clock: { nowMs: () => nowMs + 100 },
      });

      for (let i = 0; i < sources.length; i += 1) {
        await driver.drainOnce();
      }

      const scheduleOccRow = db
        .prepare("SELECT state FROM bot_occurrences WHERE occurrence_id = ?")
        .get(preCommittedOcc.occurrence_id) as { state: string };
      expect(scheduleOccRow.state).toBe("failed");

      const scheduleDeliveryRow = db
        .prepare("SELECT state, attempts FROM bot_outbox_deliveries WHERE occurrence_id = ?")
        .get(preCommittedOcc.occurrence_id) as { state: string; attempts: number };
      expect(scheduleDeliveryRow.state).toBe("failed");
      expect(scheduleDeliveryRow.attempts).toBe(1);

      expect(isRoutineActiveForOutboxDispatch(db, bot.botId, "rt-missing-999")).toBe(false);

      const subDelete = subs.open({
        subscriptionId: "sub-delete-check",
        botId: bot.botId,
        routineId: "rt-manual",
        source: "manual",
      });
      const pipelineWithSubs = new TriggerPipeline({
        now: () => nowMs,
        store: dedupStore,
        outbox,
        subscriptions: subs,
      });
      pipelineWithSubs.registerRoutine({
        routineId: "rt-manual",
        botId: bot.botId,
        instruction: "Manual",
        authorityCeiling: 2,
        state: "enabled",
      });
      expect(subDelete.getState()).toBe("open");
      pipelineWithSubs.setRoutineState("rt-manual", "paused");
      expect(["closing", "closed"]).toContain(subDelete.getState());
      expect(subDelete.getSignal().aborted).toBe(true);

      const subDelete2 = subs.open({
        subscriptionId: "sub-delete-check-2",
        botId: bot.botId,
        routineId: "rt-manual-2",
        source: "manual",
      });
      pipelineWithSubs.registerRoutine({
        routineId: "rt-manual-2",
        botId: bot.botId,
        instruction: "Manual 2",
        authorityCeiling: 2,
        state: "enabled",
      });
      expect(pipelineWithSubs.deleteRoutine("rt-manual-2")).toBe(true);
      expect(subDelete2.getSignal().aborted).toBe(true);
      expect(isRoutineActiveForOutboxDispatch(db, bot.botId, "rt-manual-2")).toBe(false);

      botStore.createBot({
        botId: "bot-sub-2",
        slug: "sub-bot-2",
        displayName: "Sub Bot 2",
        kind: "specialist",
        role: "ops",
        soulSha256: sha256Hex("soul-sub-2"),
        autonomyLevel: 1,
        execTier: 1,
      });
      const sharedPipeline = new TriggerPipeline({
        now: () => nowMs,
        store: dedupStore,
        outbox,
      });
      sharedPipeline.registerRoutine({
        routineId: "rt-shared-m08",
        botId: "bot-sub-2",
        instruction: "Bot 2 shared routine",
        authorityCeiling: 1,
        state: "enabled",
      });
      const savedShared = db
        .prepare("SELECT bot_id, state FROM trigger_routine_state WHERE routine_id = ?")
        .get("rt-shared-m08") as { bot_id: string | null; state: string };
      expect(savedShared.bot_id).toBe("bot-sub-2");
      expect(savedShared.state).toBe("enabled");
      expect(isRoutineActiveForOutboxDispatch(db, "bot-sub-2", "rt-shared-m08")).toBe(true);
      expect(isRoutineActiveForOutboxDispatch(db, bot.botId, "rt-shared-m08")).toBe(false);

      db.prepare(
        "INSERT INTO trigger_routine_state (routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state) VALUES ('rt-legacy-null', NULL, NULL, 0, 'enabled')",
      ).run();
      expect(isRoutineActiveForOutboxDispatch(db, bot.botId, "rt-legacy-null")).toBe(false);
      db.prepare(
        "CREATE TABLE IF NOT EXISTS bot_routines (routine_id TEXT PRIMARY KEY, bot_id TEXT NOT NULL, name TEXT, trigger_kind TEXT, schedule_json TEXT, prompt_template TEXT, authority_ceiling INTEGER, state TEXT, watch_disabled INTEGER NOT NULL DEFAULT 0, created_at INTEGER, updated_at INTEGER)",
      ).run();
      db.prepare(
        "INSERT INTO bot_routines (routine_id, bot_id, name, trigger_kind, schedule_json, prompt_template, authority_ceiling, state, created_at, updated_at) VALUES ('rt-legacy-null', 'bot-sub-2', 'Legacy', 'schedule', '{}', 'hi', 1, 'active', ?, ?)",
      ).run(nowMs, nowMs);
      expect(isRoutineActiveForOutboxDispatch(db, "bot-sub-2", "rt-legacy-null")).toBe(true);
      expect(isRoutineActiveForOutboxDispatch(db, bot.botId, "rt-legacy-null")).toBe(false);
    } finally {
      opened.close();
    }
  });
});
