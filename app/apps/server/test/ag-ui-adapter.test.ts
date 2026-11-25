import { createHash } from "node:crypto";
import {
  type AgUiEvent,
  AgUiEventSchema,
  AgUiEventTypeSchema,
  type BotRealtimeEvent,
} from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import { openDatabase } from "../src/db/client";
import {
  applyBotEventToAgUiState,
  diffToJsonPatch,
  encodeAgUiComment,
  encodeAgUiSseEvent,
  mapBotEventToAgUiEvents,
  scrubAgUiValue,
} from "../src/realtime/ag-ui-adapter";
import { createBotRealtimeBroadcaster } from "../src/realtime/bot-events";
import { agUiRoutes } from "../src/routes/ag-ui";

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function parseSseFrames(buffer: string): { readonly events: AgUiEvent[]; readonly rest: string } {
  const frames = buffer.split("\n\n");
  const rest = frames.pop() ?? "";
  const events: AgUiEvent[] = [];
  for (const frame of frames) {
    const trimmed = frame.trim();
    if (!trimmed || trimmed.startsWith(":")) continue;
    for (const line of trimmed.split("\n")) {
      if (line.startsWith("data: ")) {
        events.push(AgUiEventSchema.parse(JSON.parse(line.slice(6))));
      }
    }
  }
  return { events, rest };
}

function parseSsePayloads(rawText: string): AgUiEvent[] {
  return parseSseFrames(rawText).events;
}

async function readAtLeastEvents(
  reader: ReadableStreamDefaultReader<Uint8Array>,
  decoder: InstanceType<typeof TextDecoder>,
  state: { buffer: string; pending: AgUiEvent[] },
  minCount: number,
): Promise<AgUiEvent[]> {
  while (state.pending.length < minCount) {
    const chunk = await reader.read();
    if (chunk.done) break;
    state.buffer += decoder.decode(chunk.value, { stream: true });
    const parsed = parseSseFrames(state.buffer);
    state.buffer = parsed.rest;
    state.pending.push(...parsed.events);
  }
  return state.pending.splice(0, minCount);
}

function createTestContext() {
  const opened = openDatabase(":memory:");
  const db = opened.client;
  const hubEvents: BotRealtimeEvent[] = [];
  const broadcaster = createBotRealtimeBroadcaster({
    hub: {
      broadcastBotEvent: (event) => {
        hubEvents.push(event);
      },
    },
    now: () => "2026-11-25T16:00:00.000Z",
  });
  const app = new Hono().route("/api/ag-ui", agUiRoutes({ db, broadcaster }));
  return { opened, db, hubEvents, broadcaster, app };
}

function seedBotAndRun(
  db: ReturnType<typeof openDatabase>["client"],
  opts?: {
    readonly botId?: string;
    readonly runId?: string;
    readonly runState?: string;
    readonly withPendingApproval?: boolean;
    readonly withSealedDeliverable?: boolean;
    readonly estop?: boolean;
  },
) {
  const now = 1_764_086_400_000;
  const botId = opts?.botId ?? "bot_alpha";
  const runId = opts?.runId ?? "run_alpha";
  const runState = opts?.runState ?? "RUNNING";
  const soulSha = sha256Hex(`soul:${botId}`);

  db.prepare(
    `INSERT INTO bots (
       bot_id, slug, display_name, kind, role, soul_sha256,
       autonomy_level, exec_tier, policy_epoch, state, created_at, updated_at
     ) VALUES (?, ?, ?, 'primary', 'research', ?, 1, 1, 1, 'active', ?, ?)`,
  ).run(botId, `slug-${botId}`, `Bot ${botId}`, soulSha, now, now);

  if (opts?.estop) {
    db.prepare(
      "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?)",
    ).run(now);
  }

  db.prepare(
    `INSERT INTO bot_runs (
       run_id, bot_id, domain, chain_id, root_principal, taint,
       authority_ceiling, policy_epoch, state, token_budget, tokens_used,
       created_at, updated_at
     ) VALUES (?, ?, 'research', ?, 'owner', 0, 2, 1, ?, 10000, 250, ?, ?)`,
  ).run(runId, botId, `chain_${runId}`, runState, now, now);

  db.prepare(
    `INSERT INTO bot_run_steps (
       step_id, run_id, seq, kind, side_effect, state, started_at
     ) VALUES (?, ?, 1, 'llm_turn', 0, 'succeeded', ?)`,
  ).run(`step_${runId}_1`, runId, now);

  if (opts?.withPendingApproval) {
    db.prepare(
      `INSERT INTO bot_approvals (
         approval_id, bot_id, run_id, action_id, action_class,
         reversible, tainted, payload_sha256, policy_epoch, status,
         created_at, expires_at
       ) VALUES (?, ?, ?, 'act_send_1', 'send', 0, 1, ?, 1, 'pending', ?, ?)`,
    ).run(`appr_${runId}`, botId, runId, sha256Hex(`payload:${runId}`), now, now + 60_000);
  }

  if (opts?.withSealedDeliverable) {
    const deliverableId = `deliv_${runId}`;
    const artifactSha = sha256Hex(`artifact:${runId}`);
    const sealedSha = sha256Hex(`sealed:${runId}`);
    db.prepare(
      `INSERT INTO bot_deliverables (
         deliverable_id, run_id, bot_id, step_id, issuer, type,
         artifact_sha256, bytes, vault_ref, receipt_state, required,
         signoff_required, sealed_sha256, sealed_at
       ) VALUES (?, ?, ?, ?, 'desk', 'research_report', ?, 128, ?, 'SEALED', 1, 0, ?, ?)`,
    ).run(
      deliverableId,
      runId,
      botId,
      `step_${runId}_1`,
      artifactSha,
      `vault:${artifactSha}`,
      sealedSha,
      now,
    );
    db.prepare(
      `INSERT INTO bot_verification_receipts (
         receipt_id, bot_id, run_id, deliverable_id, git_sha,
         verified_scope_json, unverified_scope_json, created_at
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
    ).run(
      `rcpt_${runId}`,
      botId,
      runId,
      deliverableId,
      "abcdef123456",
      JSON.stringify([
        {
          check: "vitest:ag-ui",
          gitSha: "abcdef123456",
          environment: "node24",
          result: "passed",
        },
      ]),
      JSON.stringify([
        {
          check: "live_model",
          reason: "not_run_in_unit_test",
        },
      ]),
      now,
    );
  }
}

describe("ag-ui contracts and diffToJsonPatch", () => {
  it("validates all 17 AG-UI event types", () => {
    const types = AgUiEventTypeSchema.options;
    expect(types).toHaveLength(17);

    const ts = 1_764_086_400_000;
    const samples: AgUiEvent[] = [
      { type: "RUN_STARTED", threadId: "t1", runId: "r1", timestamp: ts },
      { type: "RUN_FINISHED", threadId: "t1", runId: "r1", outcome: "success", timestamp: ts },
      { type: "RUN_ERROR", threadId: "t1", runId: "r1", message: "boom", code: "E", timestamp: ts },
      { type: "STEP_STARTED", threadId: "t1", runId: "r1", stepName: "s1", timestamp: ts },
      { type: "STEP_FINISHED", threadId: "t1", runId: "r1", stepName: "s1", timestamp: ts },
      { type: "TEXT_MESSAGE_START", messageId: "m1", role: "assistant", timestamp: ts },
      { type: "TEXT_MESSAGE_CONTENT", messageId: "m1", delta: "hi", timestamp: ts },
      { type: "TEXT_MESSAGE_END", messageId: "m1", timestamp: ts },
      { type: "TOOL_CALL_START", toolCallId: "tc1", toolCallName: "read", timestamp: ts },
      { type: "TOOL_CALL_ARGS", toolCallId: "tc1", delta: "{}", timestamp: ts },
      { type: "TOOL_CALL_END", toolCallId: "tc1", timestamp: ts },
      {
        type: "TOOL_CALL_RESULT",
        messageId: "m2",
        toolCallId: "tc1",
        content: "ok",
        role: "tool",
        timestamp: ts,
      },
      { type: "STATE_SNAPSHOT", snapshot: { count: 1 }, timestamp: ts },
      { type: "STATE_DELTA", delta: [{ op: "replace", path: "/count", value: 2 }], timestamp: ts },
      {
        type: "ACTIVITY_SNAPSHOT",
        messageId: "a1",
        activityType: "NEEDS_YOU",
        content: { ok: true },
        replace: true,
        timestamp: ts,
      },
      {
        type: "ACTIVITY_DELTA",
        messageId: "a1",
        activityType: "NEEDS_YOU",
        patch: [{ op: "add", path: "/note", value: "done" }],
        timestamp: ts,
      },
      { type: "CUSTOM", name: "agentflow.review_alpha", value: { ok: true }, timestamp: ts },
    ];

    for (const sample of samples) {
      expect(AgUiEventSchema.parse(sample)).toEqual(sample);
    }
  });

  it("computes minimal RFC 6902 patches for add, replace, remove, nested objects, arrays, and skips prototype pollution keys", () => {
    const prev = {
      keep: 1,
      change: "old",
      removeMe: true,
      nested: { a: 1, "slash/tilde~key": "v1" },
      arr: ["a", "b", "c"],
    };
    const next = {
      keep: 1,
      change: "new",
      added: { x: 42 },
      nested: { a: 2, "slash/tilde~key": "v2" },
      arr: ["a"],
    };
    const prevSnapshot = structuredClone(prev);
    const nextSnapshot = structuredClone(next);

    const ops = diffToJsonPatch(prev, next);
    expect(prev).toEqual(prevSnapshot);
    expect(next).toEqual(nextSnapshot);

    expect(ops).toEqual([
      { op: "remove", path: "/removeMe" },
      { op: "replace", path: "/change", value: "new" },
      { op: "add", path: "/added", value: { x: 42 } },
      { op: "replace", path: "/nested/a", value: 2 },
      { op: "replace", path: "/nested/slash~1tilde~0key", value: "v2" },
      { op: "remove", path: "/arr/2" },
      { op: "remove", path: "/arr/1" },
    ]);

    const poisonedPrev = JSON.parse(
      '{"safe":"a","__proto__":{"polluted":true},"constructor":{"x":1},"prototype":{"y":2}}',
    ) as Record<string, unknown>;
    const poisonedNext = JSON.parse(
      '{"safe":"b","__proto__":{"polluted":false},"constructor":{"x":2},"prototype":{"y":3}}',
    ) as Record<string, unknown>;

    const safeOps = diffToJsonPatch(poisonedPrev, poisonedNext);
    expect(safeOps).toEqual([{ op: "replace", path: "/safe", value: "b" }]);
    expect(({} as { polluted?: unknown }).polluted).toBeUndefined();
  });
});

describe("BotRealtimeBroadcaster.subscribe and ag-ui-adapter", () => {
  it("delivers events to subscribers while keeping hub backwards-compatible, and cleanly unsubscribes", () => {
    const hubEvents: BotRealtimeEvent[] = [];
    const broadcaster = createBotRealtimeBroadcaster({
      hub: {
        broadcastBotEvent: (ev) => {
          hubEvents.push(ev);
        },
      },
      now: () => "2026-11-25T16:00:00.000Z",
    });

    const receivedA: BotRealtimeEvent[] = [];
    const receivedB: BotRealtimeEvent[] = [];
    const unsubA = broadcaster.subscribe((ev) => receivedA.push(ev));
    const unsubB = broadcaster.subscribe((ev) => receivedB.push(ev));
    expect(broadcaster.getListenerCount()).toBe(2);

    broadcaster.emitBotUpdated({ botId: "bot_1", action: "updated", state: "active" });
    expect(hubEvents).toHaveLength(1);
    expect(receivedA).toHaveLength(1);
    expect(receivedB).toHaveLength(1);

    unsubA();
    unsubA();
    expect(broadcaster.getListenerCount()).toBe(1);

    broadcaster.emitEstopChanged({ active: true, estopEpoch: 2, reason: "manual" });
    expect(hubEvents).toHaveLength(2);
    expect(receivedA).toHaveLength(1);
    expect(receivedB).toHaveLength(2);

    unsubB();
    expect(broadcaster.getListenerCount()).toBe(0);
  });

  it("maps NEEDS_YOU approval_created to ACTIVITY_SNAPSHOT + RUN_FINISHED interrupt, and approval_resolved to STEP_FINISHED + STATE_DELTA", () => {
    const createdEvent: BotRealtimeEvent = {
      type: "bot.approval_created",
      ts: "2026-11-25T16:00:01.000Z",
      payload: {
        approvalId: "appr_1",
        botId: "bot_1",
        runId: "run_1",
        actionId: "act_1",
        actionClass: "send",
        reversible: false,
        tainted: true,
        policyEpoch: 2,
        expiresAt: "2026-11-25T16:10:00.000Z",
      },
    };
    const prevState = { pendingApprovalCount: 0, bot: { botId: "bot_1" } };
    const createdMapped = mapBotEventToAgUiEvents(createdEvent, { prevState });

    expect(createdMapped.map((e) => e.type)).toEqual([
      "STATE_DELTA",
      "ACTIVITY_SNAPSHOT",
      "RUN_FINISHED",
    ]);
    const finished = createdMapped[2];
    expect(finished?.type).toBe("RUN_FINISHED");
    if (finished?.type === "RUN_FINISHED") {
      expect(finished.outcome).toBe("interrupt");
      expect(finished.interrupt?.id).toBe("appr_1");
      expect(finished.interrupt?.reason).toBe("approval_required:send");
    }

    const nextState = applyBotEventToAgUiState(prevState, createdEvent);
    expect(nextState.pendingApprovalCount).toBe(1);

    const resolvedEvent: BotRealtimeEvent = {
      type: "bot.approval_resolved",
      ts: "2026-11-25T16:00:05.000Z",
      payload: {
        approvalId: "appr_1",
        botId: "bot_1",
        runId: "run_1",
        status: "approved",
        channel: "desktop",
        resolvedBy: "local-human",
        policyEpoch: 2,
      },
    };
    const resolvedMapped = mapBotEventToAgUiEvents(resolvedEvent, { prevState: nextState });
    expect(resolvedMapped.map((e) => e.type)).toEqual(["STEP_FINISHED", "STATE_DELTA"]);
    const stepFinished = resolvedMapped[0];
    if (stepFinished?.type === "STEP_FINISHED") {
      expect(stepFinished.stepName).toBe("approval:appr_1");
    }
  });

  it("maps bot.deliverable_sealed to ACTIVITY_SNAPSHOT + CUSTOM(agentflow.review_alpha) + RUN_FINISHED success", () => {
    const artifactSha = sha256Hex("artifact-data");
    const sealedSha = sha256Hex("sealed-data");
    const sealedEvent: BotRealtimeEvent = {
      type: "bot.deliverable_sealed",
      ts: "2026-11-25T16:02:00.000Z",
      payload: {
        deliverableId: "deliv_1",
        botId: "bot_1",
        runId: "run_1",
        stepId: "step_9",
        type: "research_report",
        artifactSha256: artifactSha,
        sealedSha256: sealedSha,
        sealedAt: "2026-11-25T16:02:00.000Z",
      },
    };

    const mapped = mapBotEventToAgUiEvents(sealedEvent, {
      prevState: { sealedDeliverableCount: 0 },
      reviewAlpha: {
        gitSha: "deadbeef1234",
        verifiedScope: [
          {
            check: "vitest:adapter",
            gitSha: "deadbeef1234",
            environment: "node24",
            result: "passed",
          },
        ],
        unverifiedScope: [{ check: "e2e", reason: "headless_not_run" }],
      },
    });

    expect(mapped.map((e) => e.type)).toEqual([
      "STATE_DELTA",
      "ACTIVITY_SNAPSHOT",
      "CUSTOM",
      "RUN_FINISHED",
    ]);

    const custom = mapped[2];
    expect(custom?.type).toBe("CUSTOM");
    if (custom?.type === "CUSTOM") {
      expect(custom.name).toBe("agentflow.review_alpha");
      expect(custom.value).toMatchObject({
        botId: "bot_1",
        runId: "run_1",
        deliverableId: "deliv_1",
        artifactSha256: artifactSha,
        sealedSha256: sealedSha,
        gitSha: "deadbeef1234",
        verifiedScope: [
          {
            check: "vitest:adapter",
            gitSha: "deadbeef1234",
            environment: "node24",
            result: "passed",
          },
        ],
        unverifiedScope: [{ check: "e2e", reason: "headless_not_run" }],
      });
    }

    const finished = mapped[3];
    if (finished?.type === "RUN_FINISHED") {
      expect(finished.outcome).toBe("success");
    }
  });

  it("scrubs non-CANARY_ custom passwords, tokens, requestState, signedUrl, and bearer values before SSE serialization", () => {
    const raw = {
      token: "custom_plain_token_alpha",
      secret: "top_secret_alpha",
      password: "myCustomPasswordWithoutDigits",
      authorization: "Bearer custom_bearer_xyz",
      apiKey: "custom_api_key_value",
      credential: { clientSecret: "nested_secret_value" },
      requestState: "opaque_state_abc",
      signedUrl: "https://storage.example.com/obj?X-Amz-Signature=12345",
      bearer: "raw_bearer_val",
      tokenBudget: 5000,
      tokensUsed: 120,
      artifactSha256: sha256Hex("preserve-hex"),
      note: "password: customPlainWord bearer myCustomToken ghp_1234567890123456789012345 https://alice:hunterPass@host.test/api",
    };

    const scrubbed = scrubAgUiValue(raw) as Record<string, unknown>;
    expect(scrubbed).not.toHaveProperty("token");
    expect(scrubbed).not.toHaveProperty("secret");
    expect(scrubbed).not.toHaveProperty("password");
    expect(scrubbed).not.toHaveProperty("authorization");
    expect(scrubbed).not.toHaveProperty("apiKey");
    expect(scrubbed).not.toHaveProperty("credential");
    expect(scrubbed).not.toHaveProperty("requestState");
    expect(scrubbed).not.toHaveProperty("signedUrl");
    expect(scrubbed).not.toHaveProperty("bearer");
    expect(scrubbed.tokenBudget).toBe(5000);
    expect(scrubbed.tokensUsed).toBe(120);
    expect(scrubbed.artifactSha256).toBe(raw.artifactSha256);

    const sseLine = encodeAgUiSseEvent({
      type: "CUSTOM",
      name: "test.scrub",
      value: raw,
      timestamp: 1_764_086_400_000,
    });
    expect(sseLine.startsWith("data: ")).toBe(true);
    expect(sseLine.endsWith("\n\n")).toBe(true);
    for (const leaked of [
      "custom_plain_token_alpha",
      "top_secret_alpha",
      "myCustomPasswordWithoutDigits",
      "custom_bearer_xyz",
      "custom_api_key_value",
      "nested_secret_value",
      "opaque_state_abc",
      "X-Amz-Signature",
      "raw_bearer_val",
      "customPlainWord",
      "myCustomToken",
      "ghp_1234567890123456789012345",
      "hunterPass",
    ]) {
      expect(sseLine).not.toContain(leaked);
    }

    const comment = encodeAgUiComment("heartbeat\npassword=secretPass123");
    expect(comment).toBe(": heartbeat password=***\n\n");
  });
});

describe("Hono SSE /api/ag-ui/bots/:botId/stream", () => {
  const cleanups: Array<() => void> = [];

  afterEach(() => {
    while (cleanups.length > 0) {
      cleanups.pop()?.();
    }
  });

  it("returns 404 for unknown bot, 400 for invalid query, and 503 when db is null", async () => {
    const ctx = createTestContext();
    cleanups.push(() => ctx.opened.close());

    const notFoundRes = await ctx.app.request("/api/ag-ui/bots/missing_bot/stream?once=1");
    expect(notFoundRes.status).toBe(404);

    const badQueryRes = await ctx.app.request("/api/ag-ui/bots/bot_alpha/stream?bogus=1");
    expect(badQueryRes.status).toBe(400);

    const nullDbApp = new Hono().route(
      "/api/ag-ui",
      agUiRoutes({ db: null, broadcaster: ctx.broadcaster }),
    );
    const unavailableRes = await nullDbApp.request("/api/ag-ui/bots/bot_alpha/stream");
    expect(unavailableRes.status).toBe(503);
  });

  it("flushes STATE_SNAPSHOT, pending approval + sealed deliverable ACTIVITY_SNAPSHOTs, and RUN_FINISHED interrupt on ?once=1", async () => {
    const ctx = createTestContext();
    cleanups.push(() => ctx.opened.close());
    seedBotAndRun(ctx.db, {
      botId: "bot_needs_you",
      runId: "run_needs_you",
      runState: "NEEDS_YOU",
      withPendingApproval: true,
      withSealedDeliverable: true,
      estop: true,
    });

    const res = await ctx.app.request("/api/ag-ui/bots/bot_needs_you/stream?once=1");
    expect(res.status).toBe(200);
    expect(res.headers.get("content-type")).toContain("text/event-stream");
    expect(res.headers.get("cache-control")).toContain("no-cache");

    const text = await res.text();
    const events = parseSsePayloads(text);

    expect(events.map((e) => e.type)).toEqual([
      "STATE_SNAPSHOT",
      "ACTIVITY_SNAPSHOT",
      "ACTIVITY_SNAPSHOT",
      "RUN_FINISHED",
    ]);

    const snapshot = events[0];
    if (snapshot?.type === "STATE_SNAPSHOT") {
      expect(snapshot.snapshot.estop).toEqual({ active: true });
      expect(snapshot.snapshot.pendingApprovalCount).toBe(1);
      expect(snapshot.snapshot.sealedDeliverableCount).toBe(1);
      expect(snapshot.snapshot.activeRun).toMatchObject({
        runId: "run_needs_you",
        state: "NEEDS_YOU",
      });
    }

    const approvalActivity = events[1];
    if (approvalActivity?.type === "ACTIVITY_SNAPSHOT") {
      expect(approvalActivity.activityType).toBe("NEEDS_YOU");
      expect(approvalActivity.content.approvalId).toBe("appr_run_needs_you");
    }

    const deliverableActivity = events[2];
    if (deliverableActivity?.type === "ACTIVITY_SNAPSHOT") {
      expect(deliverableActivity.activityType).toBe("DELIVERABLE_SEALED");
      expect(deliverableActivity.content.deliverableId).toBe("deliv_run_needs_you");
    }

    const interruptEvent = events[3];
    if (interruptEvent?.type === "RUN_FINISHED") {
      expect(interruptEvent.outcome).toBe("interrupt");
      expect(interruptEvent.interrupt?.id).toBe("appr_run_needs_you");
    }

    expect(ctx.broadcaster.getListenerCount()).toBe(0);
  });

  it("streams live filtered events and removes subscriber cleanly on client abort with 0 lingering listeners", async () => {
    const ctx = createTestContext();
    cleanups.push(() => ctx.opened.close());
    seedBotAndRun(ctx.db, {
      botId: "bot_live",
      runId: "run_target",
      runState: "RUNNING",
      withSealedDeliverable: true,
    });

    const abortController = new AbortController();
    const res = await ctx.app.request("/api/ag-ui/bots/bot_live/stream?runId=run_target", {
      signal: abortController.signal,
    });
    expect(res.status).toBe(200);
    expect(ctx.broadcaster.getListenerCount()).toBe(1);

    const reader = res.body?.getReader();
    expect(reader).toBeDefined();
    if (!reader) return;

    const decoder = new TextDecoder();
    const sseState = { buffer: "", pending: [] as AgUiEvent[] };
    const initialEvents = await readAtLeastEvents(reader, decoder, sseState, 2);
    expect(initialEvents.map((e) => e.type)).toEqual(["STATE_SNAPSHOT", "ACTIVITY_SNAPSHOT"]);

    ctx.broadcaster.emitBotUpdated({ botId: "other_bot", action: "updated", state: "active" });
    ctx.broadcaster.emitApprovalCreated({
      approvalId: "appr_other_run",
      botId: "bot_live",
      runId: "run_other",
      actionClass: "send",
      policyEpoch: 1,
      expiresAt: "2026-11-25T16:10:00.000Z",
    });

    ctx.broadcaster.emitDeliverableSealed({
      deliverableId: "deliv_run_target",
      botId: "bot_live",
      runId: "run_target",
      stepId: "step_run_target_1",
      type: "research_report",
      artifactSha256: sha256Hex("artifact:run_target"),
      sealedSha256: sha256Hex("sealed:run_target"),
      sealedAt: "2026-11-25T16:05:00.000Z",
    });

    const liveEvents = await readAtLeastEvents(reader, decoder, sseState, 4);
    expect(liveEvents.map((e) => e.type)).toEqual([
      "STATE_DELTA",
      "ACTIVITY_SNAPSHOT",
      "CUSTOM",
      "RUN_FINISHED",
    ]);

    const custom = liveEvents[2];
    if (custom?.type === "CUSTOM") {
      expect(custom.name).toBe("agentflow.review_alpha");
      expect(custom.value).toMatchObject({
        gitSha: "abcdef123456",
        verifiedScope: [{ check: "vitest:ag-ui", result: "passed" }],
        unverifiedScope: [{ check: "live_model", reason: "not_run_in_unit_test" }],
      });
    }

    ctx.broadcaster.emitEstopChanged({
      active: true,
      estopEpoch: 3,
      reason: "token=secretPass123 halted",
    });

    const estopEvents = await readAtLeastEvents(reader, decoder, sseState, 2);
    expect(estopEvents.map((e) => e.type)).toEqual(["STATE_DELTA", "RUN_ERROR"]);
    const runErr = estopEvents[1];
    if (runErr?.type === "RUN_ERROR") {
      expect(runErr.code).toBe("ESTOP");
      expect(runErr.message).not.toContain("secretPass123");
    }

    abortController.abort();
    const finalRead = await reader.read();
    expect(finalRead.done).toBe(true);
    expect(ctx.broadcaster.getListenerCount()).toBe(0);
  });

  it("cleans up subscriber when stream reader is cancelled", async () => {
    const ctx = createTestContext();
    cleanups.push(() => ctx.opened.close());
    seedBotAndRun(ctx.db, { botId: "bot_cancel", runId: "run_cancel" });

    const res = await ctx.app.request("/api/ag-ui/bots/bot_cancel/stream");
    expect(res.status).toBe(200);
    expect(ctx.broadcaster.getListenerCount()).toBe(1);

    await res.body?.cancel();
    expect(ctx.broadcaster.getListenerCount()).toBe(0);
  });

  it("emits periodic keepalive comments and cleans up heartbeat timer on abort", async () => {
    const opened = openDatabase(":memory:");
    cleanups.push(() => opened.close());
    const broadcaster = createBotRealtimeBroadcaster({
      hub: { broadcastBotEvent: () => {} },
      now: () => "2026-11-25T16:00:00.000Z",
    });
    const app = new Hono().route(
      "/api/ag-ui",
      agUiRoutes({ db: opened.client, broadcaster, heartbeatIntervalMs: 25 }),
    );
    seedBotAndRun(opened.client, { botId: "bot_hb", runId: "run_hb" });

    const abortController = new AbortController();
    const res = await app.request("/api/ag-ui/bots/bot_hb/stream", {
      signal: abortController.signal,
    });
    expect(res.status).toBe(200);
    const reader = res.body?.getReader();
    expect(reader).toBeDefined();
    if (!reader) return;

    const decoder = new TextDecoder();
    let raw = "";
    const deadline = Date.now() + 2_000;
    while (!raw.includes(": keepalive\n\n") && Date.now() < deadline) {
      const chunk = await reader.read();
      if (chunk.done) break;
      raw += decoder.decode(chunk.value, { stream: true });
    }
    expect(raw).toContain(": keepalive\n\n");

    abortController.abort();
    const end = await reader.read();
    expect(end.done).toBe(true);
    expect(broadcaster.getListenerCount()).toBe(0);
  });

  it("disconnects stalled clients immediately on real event backpressure without diverging deltas", async () => {
    const opened = openDatabase(":memory:");
    cleanups.push(() => opened.close());
    const broadcaster = createBotRealtimeBroadcaster({
      hub: { broadcastBotEvent: () => {} },
      now: () => "2026-11-25T16:00:00.000Z",
    });
    const app = new Hono().route(
      "/api/ag-ui",
      agUiRoutes({
        db: opened.client,
        broadcaster,
        heartbeatIntervalMs: 0,
        highWaterMark: 2,
        maxBackpressureDrops: 5,
      }),
    );
    seedBotAndRun(opened.client, { botId: "bot_bp", runId: "run_bp" });

    const res = await app.request("/api/ag-ui/bots/bot_bp/stream");
    expect(res.status).toBe(200);
    expect(broadcaster.getListenerCount()).toBe(1);

    broadcaster.emitBotUpdated({
      botId: "bot_bp",
      action: "updated",
      state: "paused",
    });
    expect(broadcaster.getListenerCount()).toBe(1);

    broadcaster.emitBotUpdated({
      botId: "bot_bp",
      action: "updated",
      state: "active",
    });

    expect(broadcaster.getListenerCount()).toBe(0);
    const bodyText = await res.text();
    const parsed = parseSsePayloads(bodyText);
    expect(parsed.map((event) => event.type)).toEqual(["STATE_SNAPSHOT", "STATE_DELTA"]);
  });
});
