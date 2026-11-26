import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { MEDIA_JOB_DEADLINE_MS } from "@codeden/contracts/bots";
import { afterEach, describe, expect, it } from "vitest";
import { type AfDelegationManager, SqliteAfDelegationStore } from "../af-delegation/af-delegation";
import { createPollerBackedEffectReadbackPort, MediaRecovery } from "../content/media-recovery";
import { MediaSlotLedger } from "../content/media-slot-ledger";
import { BotStore } from "../core/bot-store";
import { MemoryArtifactVault } from "../receipts/receipt-validators";
import { BotRunRuntime } from "../runtime/run-fsm";
import {
  type MediaJobPollerPort,
  type MediaJobPollResult,
  type MediaSlotEffectRow,
  P45RunDriver,
} from "./run-driver";

const openDbs: DatabaseSync[] = [];

afterEach(() => {
  while (openDbs.length > 0) {
    openDbs.pop()?.close();
  }
});

function sha256Hex(value: Buffer | string): string {
  return createHash("sha256").update(value).digest("hex");
}

function makeFakeMp4Bytes(tag: string): Buffer {
  return Buffer.concat([
    Buffer.from([0x00, 0x00, 0x00, 0x18]),
    Buffer.from("ftypisom0000", "ascii"),
    Buffer.from(tag, "utf8"),
  ]);
}

function setupHarness(initialNowMs = 1_760_000_000_000) {
  let nowMs = initialNowMs;
  const db = new DatabaseSync(":memory:");
  openDbs.push(db);
  const botStore = new BotStore(db, { now: () => nowMs });
  botStore.createBot({
    botId: "bot-media-1",
    slug: "bot-media-1",
    displayName: "Media Bot",
    kind: "primary",
    role: "studio",
    soulSha256: "a".repeat(64),
    autonomyLevel: 2,
  });
  const vault = new MemoryArtifactVault();
  const runtime = new BotRunRuntime(db, {
    vault,
    now: () => nowMs,
    approvalConsumer: {
      consume: () => ({ consumed: true }),
    },
  });
  const ledger = new MediaSlotLedger({ db, nowMs: () => nowMs });
  return {
    db,
    botStore,
    vault,
    runtime,
    ledger,
    getNow: () => nowMs,
    setNow: (next: number) => {
      nowMs = next;
    },
    advance: (deltaMs: number) => {
      nowMs += deltaMs;
    },
  };
}

function createRunInState(
  runtime: BotRunRuntime,
  runId: string,
  targetState: "RUNNING" | "WAITING_DELEGATION",
) {
  runtime.createRun({
    runId,
    botId: "bot-media-1",
    domain: "studio",
    chainId: `chain-${runId}`,
    rootPrincipal: "owner",
    taint: false,
    authorityCeiling: 2,
    policyEpoch: 1,
  });
  runtime.transitionRun(runId, "RUNNING", { reasonCode: "started" });
  if (targetState === "WAITING_DELEGATION") {
    runtime.transitionRun(runId, "WAITING_DELEGATION", { reasonCode: "media_job_queued" });
  }
}

function reserveAndSubmitVideo(
  ledger: MediaSlotLedger,
  opts: {
    readonly runId: string;
    readonly slotIndex?: number;
    readonly tag: string;
    readonly remoteJobId?: string;
    readonly estimatedCostMicros?: number;
    readonly nowMs?: number;
  },
) {
  const reserved = ledger.reserveEffect({
    botId: "bot-media-1",
    runId: opts.runId,
    slotIndex: opts.slotIndex ?? 0,
    kind: "video",
    accountId: "acct-venice-1",
    targetChannelOrRecipient: "venice:video-model-a",
    approvedIntentSha256: sha256Hex(`intent:${opts.tag}`),
    artifactSha256: sha256Hex(`pre-artifact:${opts.tag}`),
    estimatedCostMicros: opts.estimatedCostMicros ?? 400_000,
    budgetCeilingMicros: 10_000_000,
    nowMs: opts.nowMs,
  });
  if (reserved.status !== "reserved") {
    throw new Error(`Expected reserved, got ${reserved.status}`);
  }
  return ledger.markSubmitted(reserved.record.effectId, {
    remoteJobId: opts.remoteJobId ?? `job-${opts.tag}`,
    nowMs: opts.nowMs,
  });
}

describe("P45RunDriver single-timer media job poller & recovery", () => {
  it("polls pending -> ready with backoff, commits ledger, registers media draft, and transitions WAITING_DELEGATION -> RUNNING -> VERIFYING -> AWAITING_SIGNOFF without sealing", async () => {
    const h = setupHarness();
    createRunInState(h.runtime, "run-video-ok", "WAITING_DELEGATION");
    const effect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-video-ok",
      tag: "clip-ok",
      remoteJobId: "queue-ok-1",
      nowMs: h.getNow(),
    });

    const mp4Blob = h.vault.put("sha256:media-clip-ok", makeFakeMp4Bytes("clip-ok"));
    let pollCalls = 0;
    let cleanupCalls = 0;
    const poller: MediaJobPollerPort = {
      async pollEffect(row, opts): Promise<MediaJobPollResult> {
        pollCalls += 1;
        expect(row.effectId).toBe(effect.effectId);
        expect(opts.timeoutMs).toBe(5_000);
        expect(opts.signal.aborted).toBe(false);
        if (pollCalls === 1) {
          return { status: "pending" };
        }
        return {
          status: "ready",
          artifactSha256: mp4Blob.sha256,
          bytes: mp4Blob.bytes.byteLength,
          vaultRef: mp4Blob.vaultRef,
          receiptId: "rcpt-video-ok-1",
          requireAudioTrack: true,
          payload: {
            durationSec: 6,
            width: 1280,
            height: 720,
            videoCodec: "h264",
            fps: 24,
            hasAudioTrack: true,
          },
          completeCleanup: async () => {
            cleanupCalls += 1;
          },
        };
      },
    };

    const driver = new P45RunDriver({
      db: h.db,
      vault: h.vault,
      clock: { nowMs: h.getNow },
      mediaSlotLedger: h.ledger,
      mediaJobPoller: poller,
    });

    const first = await driver.drainOnce();
    expect(first.polledMediaJobs).toBe(1);
    expect(pollCalls).toBe(1);
    expect(h.runtime.getRun("run-video-ok")?.state).toBe("WAITING_DELEGATION");
    expect(h.ledger.getEffect(effect.effectId)?.state).toBe("submitted");

    h.advance(1_000);
    const duringBackoff = await driver.drainOnce();
    expect(duringBackoff.polledMediaJobs).toBe(0);
    expect(pollCalls).toBe(1);

    h.advance(1_500);
    const readyTick = await driver.drainOnce();
    expect(readyTick.polledMediaJobs).toBe(1);
    expect(pollCalls).toBe(2);
    expect(cleanupCalls).toBe(1);

    const committedEffect = h.ledger.getEffect(effect.effectId);
    expect(committedEffect?.state).toBe("committed");
    expect(committedEffect?.remoteReceiptId).toBe("rcpt-video-ok-1");
    expect(committedEffect?.pendingCostMicros).toBe(0);
    expect(committedEffect?.confirmedCostMicros).toBe(400_000);

    const finalRun = h.runtime.getRun("run-video-ok");
    expect(finalRun?.state).toBe("AWAITING_SIGNOFF");

    const stateChanges = h.runtime
      .listRunEvents("run-video-ok")
      .filter((ev) => ev.type === "run.state_changed")
      .map((ev) => {
        const parsed = JSON.parse(ev.payloadJson) as { from: string; to: string };
        return `${parsed.from}->${parsed.to}`;
      });
    expect(stateChanges).toEqual([
      "QUEUED->RUNNING",
      "RUNNING->WAITING_DELEGATION",
      "WAITING_DELEGATION->RUNNING",
      "RUNNING->VERIFYING",
      "VERIFYING->AWAITING_SIGNOFF",
    ]);

    const deliverables = h.runtime.listDeliverables("run-video-ok");
    expect(deliverables).toHaveLength(1);
    expect(deliverables[0]).toMatchObject({
      type: "media",
      required: true,
      signoffRequired: true,
      receiptState: "VALIDATED",
      sealedSha256: null,
      sealedAt: null,
    });
  });

  it("logs cleanup failure event without reverting committed ledger or AWAITING_SIGNOFF transition", async () => {
    const h = setupHarness();
    createRunInState(h.runtime, "run-video-cleanup-err", "WAITING_DELEGATION");
    const effect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-video-cleanup-err",
      tag: "clip-cleanup-err",
      nowMs: h.getNow(),
    });
    const mp4Blob = h.vault.put("sha256:media-clip-cleanup", makeFakeMp4Bytes("clip-cleanup"));

    const poller: MediaJobPollerPort = {
      async pollEffect(): Promise<MediaJobPollResult> {
        return {
          status: "ready",
          artifactSha256: mp4Blob.sha256,
          bytes: mp4Blob.bytes.byteLength,
          vaultRef: mp4Blob.vaultRef,
          receiptId: "rcpt-cleanup-err",
          requireAudioTrack: false,
          payload: {
            durationSec: 5,
            width: 1280,
            height: 720,
            videoCodec: "h264",
            fps: 30,
            hasAudioTrack: false,
          },
          completeCleanup: async () => {
            throw new Error("remote_cleanup_503");
          },
        };
      },
    };

    const driver = new P45RunDriver({
      db: h.db,
      vault: h.vault,
      clock: { nowMs: h.getNow },
      mediaSlotLedger: h.ledger,
      mediaJobPoller: poller,
    });

    await driver.drainOnce();

    expect(h.ledger.getEffect(effect.effectId)?.state).toBe("committed");
    expect(h.runtime.getRun("run-video-cleanup-err")?.state).toBe("AWAITING_SIGNOFF");
    const cleanupEvents = h.runtime
      .listRunEvents("run-video-cleanup-err")
      .filter((ev) => ev.type === "media.cleanup_failed");
    expect(cleanupEvents).toHaveLength(1);
    expect(JSON.parse(cleanupEvents[0]?.payloadJson ?? "{}")).toMatchObject({
      effectId: effect.effectId,
      error: "remote_cleanup_503",
    });
  });

  it("marks effect uncertain and transitions WAITING_DELEGATION -> NEEDS_YOU when 30-min deadline is exceeded with zero auto-retry", async () => {
    const h = setupHarness();
    createRunInState(h.runtime, "run-video-deadline", "WAITING_DELEGATION");
    const effect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-video-deadline",
      tag: "clip-deadline",
      nowMs: h.getNow(),
    });

    let pollCalls = 0;
    const poller: MediaJobPollerPort = {
      async pollEffect(): Promise<MediaJobPollResult> {
        pollCalls += 1;
        return { status: "pending" };
      },
    };

    const driver = new P45RunDriver({
      db: h.db,
      vault: h.vault,
      clock: { nowMs: h.getNow },
      mediaSlotLedger: h.ledger,
      mediaJobPoller: poller,
    });

    h.advance(MEDIA_JOB_DEADLINE_MS);
    const tick = await driver.drainOnce();
    expect(tick.polledMediaJobs).toBe(1);
    expect(pollCalls).toBe(0);
    expect(h.ledger.getEffect(effect.effectId)?.state).toBe("uncertain");
    expect(h.ledger.getBudgetUsage("bot-media-1").pendingCostMicros).toBe(400_000);
    expect(h.runtime.getRun("run-video-deadline")?.state).toBe("NEEDS_YOU");

    const deadlineEvents = h.runtime
      .listRunEvents("run-video-deadline")
      .filter((ev) => ev.type === "media.job_deadline_exceeded");
    expect(deadlineEvents).toHaveLength(1);

    h.advance(60_000);
    const followUp = await driver.drainOnce();
    expect(followUp.polledMediaJobs).toBe(0);
    expect(pollCalls).toBe(0);
  });

  it("keeps effect uncertain (never released) and moves run to NEEDS_YOU on poll failed (Approved #5)", async () => {
    const h = setupHarness();
    createRunInState(h.runtime, "run-video-failed", "WAITING_DELEGATION");
    const effect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-video-failed",
      tag: "clip-failed",
      nowMs: h.getNow(),
    });

    let pollCalls = 0;
    const poller: MediaJobPollerPort = {
      async pollEffect(): Promise<MediaJobPollResult> {
        pollCalls += 1;
        return { status: "failed", code: "render_moderation_failed" };
      },
    };

    const driver = new P45RunDriver({
      db: h.db,
      vault: h.vault,
      clock: { nowMs: h.getNow },
      mediaSlotLedger: h.ledger,
      mediaJobPoller: poller,
    });

    const tick = await driver.drainOnce();
    expect(tick.polledMediaJobs).toBe(1);
    expect(pollCalls).toBe(1);

    const afterFail = h.ledger.getEffect(effect.effectId);
    expect(afterFail?.state).toBe("uncertain");
    expect(afterFail?.pendingCostMicros).toBe(400_000);
    expect(h.runtime.getRun("run-video-failed")?.state).toBe("NEEDS_YOU");
    expect(h.runtime.listDeliverables("run-video-failed")).toHaveLength(0);

    const failEvents = h.runtime
      .listRunEvents("run-video-failed")
      .filter((ev) => ev.type === "media.job_failed");
    expect(failEvents).toHaveLength(1);
    expect(JSON.parse(failEvents[0]?.payloadJson ?? "{}")).toMatchObject({
      code: "render_moderation_failed",
      effectState: "uncertain",
      autoRetryAllowed: false,
    });

    h.advance(60_000);
    const second = await driver.drainOnce();
    expect(second.polledMediaJobs).toBe(0);
    expect(pollCalls).toBe(1);
  });

  it("handleEstop attempts bounded cancelEffect, marks submitted effects uncertain, stops runs, and performs 0 downloads, 0 seals, 0 af calls, and 0 auto-resume", async () => {
    const h = setupHarness();
    new SqliteAfDelegationStore(h.db);
    createRunInState(h.runtime, "run-video-estop", "WAITING_DELEGATION");
    const effect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-video-estop",
      tag: "clip-estop",
      remoteJobId: "queue-estop-1",
      nowMs: h.getNow(),
    });

    let estopped = false;
    let pollCalls = 0;
    let afCalls = 0;
    const cancelInvocations: Array<{ effectId: string; timeoutMs: number }> = [];

    const poller: MediaJobPollerPort = {
      async pollEffect(): Promise<MediaJobPollResult> {
        pollCalls += 1;
        return { status: "pending" };
      },
      async cancelEffect(row, opts): Promise<boolean> {
        cancelInvocations.push({ effectId: row.effectId, timeoutMs: opts.timeoutMs });
        return true;
      },
    };

    const fakeDelegationManager = {
      verifyCompletion: async () => {
        afCalls += 1;
        return { status: "RUNNING" as const };
      },
    } as unknown as AfDelegationManager;

    const driver = new P45RunDriver({
      db: h.db,
      vault: h.vault,
      clock: { nowMs: h.getNow },
      estop: { isEstopped: () => estopped },
      delegationManager: fakeDelegationManager,
      mediaSlotLedger: h.ledger,
      mediaJobPoller: poller,
    });

    estopped = true;
    h.botStore.triggerEstop();
    const drainDuringEstop = await driver.drainOnce();
    expect(drainDuringEstop.polledMediaJobs).toBe(0);
    expect(pollCalls).toBe(0);

    await driver.handleEstop();

    expect(cancelInvocations).toEqual([{ effectId: effect.effectId, timeoutMs: 2_000 }]);
    expect(h.ledger.getEffect(effect.effectId)?.state).toBe("uncertain");
    expect(h.runtime.getRun("run-video-estop")?.state).toBe("ESTOPPED");
    expect(h.runtime.listDeliverables("run-video-estop")).toHaveLength(0);
    expect(pollCalls).toBe(0);
    expect(afCalls).toBe(0);

    estopped = false;
    h.botStore.clearEstop({ clearedBy: "owner", channel: "desktop" });
    h.advance(60_000);
    const drainAfterRelease = await driver.drainOnce();
    expect(drainAfterRelease.polledMediaJobs).toBe(0);
    expect(pollCalls).toBe(0);
    expect(afCalls).toBe(0);
    expect(h.ledger.getEffect(effect.effectId)?.state).toBe("uncertain");
    expect(h.runtime.getRun("run-video-estop")?.state).toBe("ESTOPPED");
  });

  it("reconciles RUNNING/WAITING_DELEGATION runs with all-uncertain effects to NEEDS_YOU and safely handles boot crash recovery via createPollerBackedEffectReadbackPort", async () => {
    const h = setupHarness();

    createRunInState(h.runtime, "run-restore-waiting", "WAITING_DELEGATION");
    const restoredSubmitted = reserveAndSubmitVideo(h.ledger, {
      runId: "run-restore-waiting",
      tag: "restore-waiting",
      nowMs: h.getNow(),
    });
    h.ledger.markUncertain(restoredSubmitted.effectId, { nowMs: h.getNow() });

    createRunInState(h.runtime, "run-restore-running", "RUNNING");
    const runningUncertain = reserveAndSubmitVideo(h.ledger, {
      runId: "run-restore-running",
      slotIndex: 0,
      tag: "restore-running-unc",
      nowMs: h.getNow(),
    });
    h.ledger.markUncertain(runningUncertain.effectId, { nowMs: h.getNow() });
    const runningReleased = reserveAndSubmitVideo(h.ledger, {
      runId: "run-restore-running",
      slotIndex: 1,
      tag: "restore-running-rel",
      nowMs: h.getNow(),
    });
    h.ledger.releaseSubmitted(runningReleased.effectId, { nowMs: h.getNow() });

    createRunInState(h.runtime, "run-reserved-crash", "RUNNING");
    const reservedOnly = h.ledger.reserveEffect({
      botId: "bot-media-1",
      runId: "run-reserved-crash",
      slotIndex: 0,
      kind: "video",
      accountId: "acct-venice-1",
      targetChannelOrRecipient: "venice:video-model-a",
      approvedIntentSha256: sha256Hex("intent:reserved-crash"),
      artifactSha256: sha256Hex("artifact:reserved-crash"),
      estimatedCostMicros: 300_000,
      budgetCeilingMicros: 10_000_000,
      nowMs: h.getNow(),
    });
    if (reservedOnly.status !== "reserved") {
      throw new Error("Expected reserved");
    }

    createRunInState(h.runtime, "run-submitted-pending", "WAITING_DELEGATION");
    const pendingEffect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-submitted-pending",
      tag: "boot-pending",
      remoteJobId: "queue-boot-pending",
      nowMs: h.getNow(),
    });

    createRunInState(h.runtime, "run-submitted-ready", "WAITING_DELEGATION");
    const readyEffect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-submitted-ready",
      tag: "boot-ready",
      remoteJobId: "queue-boot-ready",
      nowMs: h.getNow(),
    });

    createRunInState(h.runtime, "run-submitted-failed", "WAITING_DELEGATION");
    const failedEffect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-submitted-failed",
      tag: "boot-failed",
      remoteJobId: "queue-boot-failed",
      nowMs: h.getNow(),
    });

    createRunInState(h.runtime, "run-no-media-effects", "WAITING_DELEGATION");

    const polledIds: string[] = [];
    const bootPoller: MediaJobPollerPort = {
      async pollEffect(row: MediaSlotEffectRow): Promise<MediaJobPollResult> {
        polledIds.push(row.effectId);
        if (row.remoteJobId === "queue-boot-pending") {
          return { status: "pending" };
        }
        if (row.remoteJobId === "queue-boot-ready") {
          return {
            status: "ready",
            artifactSha256: sha256Hex("ready-bytes"),
            bytes: 1024,
            vaultRef: "sha256:ready-bytes",
            receiptId: "rcpt-boot-ready",
            payload: {},
            requireAudioTrack: false,
            confirmedCostMicros: 350_000,
          };
        }
        if (row.remoteJobId === "queue-boot-failed") {
          return { status: "failed", code: "provider_job_failed" };
        }
        return { status: "failed", code: "unexpected_poll" };
      },
    };

    const recovery = new MediaRecovery(h.ledger);
    const readbackPort = createPollerBackedEffectReadbackPort(bootPoller, { ledger: h.ledger });
    const report = await recovery.reconcileInFlightEffects({
      readbackPort,
      nowMs: h.getNow(),
    });

    expect(polledIds).not.toContain(reservedOnly.record.effectId);
    expect(report.autoRepostedCount).toBe(0);
    expect(report.resumedPendingIds).toEqual([pendingEffect.effectId]);
    expect(report.resolvedCommittedIds).toEqual([readyEffect.effectId]);
    expect(report.heldUncertainIds).toContain(reservedOnly.record.effectId);
    expect(report.heldUncertainIds).toContain(failedEffect.effectId);

    expect(h.ledger.getEffect(reservedOnly.record.effectId)?.state).toBe("uncertain");
    expect(h.ledger.getEffect(pendingEffect.effectId)?.state).toBe("submitted");
    expect(h.ledger.getEffect(readyEffect.effectId)?.state).toBe("committed");
    expect(h.ledger.getEffect(failedEffect.effectId)?.state).toBe("uncertain");

    const driver = new P45RunDriver({
      db: h.db,
      vault: h.vault,
      clock: { nowMs: h.getNow },
      mediaSlotLedger: h.ledger,
      mediaJobPoller: bootPoller,
    });

    const reconciled = driver.reconcileUncertainMediaRuns();
    expect(reconciled.transitionedRunIds).toEqual(
      expect.arrayContaining([
        "run-restore-waiting",
        "run-restore-running",
        "run-reserved-crash",
        "run-submitted-failed",
      ]),
    );
    expect(reconciled.transitionedRunIds).not.toContain("run-submitted-pending");
    expect(reconciled.transitionedRunIds).not.toContain("run-no-media-effects");

    expect(h.runtime.getRun("run-restore-waiting")?.state).toBe("NEEDS_YOU");
    expect(h.runtime.getRun("run-restore-running")?.state).toBe("NEEDS_YOU");
    expect(h.runtime.getRun("run-reserved-crash")?.state).toBe("NEEDS_YOU");
    expect(h.runtime.getRun("run-submitted-failed")?.state).toBe("NEEDS_YOU");
    expect(h.runtime.getRun("run-submitted-pending")?.state).toBe("WAITING_DELEGATION");
    expect(h.runtime.getRun("run-no-media-effects")?.state).toBe("WAITING_DELEGATION");

    const repeatReconcile = driver.reconcileUncertainMediaRuns();
    expect(repeatReconcile.transitionedRunIds).toEqual([]);
  });
});
