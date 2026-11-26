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
    targetChannelOrRecipient: "http-media:venice:video-model-a",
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
        expect(opts.downloadTimeoutMs).toBeGreaterThan(5_000);
        expect(opts.downloadTimeoutMs).toBeLessThanOrEqual(MEDIA_JOB_DEADLINE_MS);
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
    const cleanupPayload = JSON.parse(cleanupEvents[0]?.payloadJson ?? "{}") as Record<
      string,
      unknown
    >;
    expect(cleanupPayload).toMatchObject({
      effectId: effect.effectId,
      code: "media_cleanup_failed",
    });
    expect(cleanupPayload.error).toBeUndefined();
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
        return { status: "failed", code: "venice_failed" };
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
      code: "venice_failed",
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
      targetChannelOrRecipient: "http-media:venice:video-model-a",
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

    createRunInState(h.runtime, "run-estopped-uncertain", "WAITING_DELEGATION");
    const estoppedUncertain = reserveAndSubmitVideo(h.ledger, {
      runId: "run-estopped-uncertain",
      tag: "boot-estop-uncertain",
      remoteJobId: "queue-boot-estop-uncertain",
      nowMs: h.getNow(),
    });
    h.ledger.markUncertain(estoppedUncertain.effectId, { nowMs: h.getNow() });
    h.runtime.transitionRun("run-estopped-uncertain", "ESTOPPED", { reasonCode: "E_ESTOP" });

    createRunInState(h.runtime, "run-no-media-effects", "WAITING_DELEGATION");

    const readyMp4Blob = h.vault.put("sha256:ready-bytes", makeFakeMp4Bytes("ready-bytes"));
    const polledIds: string[] = [];
    let readyCleanupCalls = 0;
    const bootPoller: MediaJobPollerPort = {
      async pollEffect(row: MediaSlotEffectRow): Promise<MediaJobPollResult> {
        polledIds.push(row.effectId);
        if (row.remoteJobId === "queue-boot-pending") {
          return { status: "pending" };
        }
        if (row.remoteJobId === "queue-boot-ready") {
          return {
            status: "ready",
            artifactSha256: readyMp4Blob.sha256,
            bytes: readyMp4Blob.bytes.byteLength,
            vaultRef: readyMp4Blob.vaultRef,
            receiptId: "rcpt-boot-ready",
            payload: {
              durationSec: 5,
              width: 1280,
              height: 720,
              videoCodec: "h264",
              fps: 24,
              hasAudioTrack: false,
            },
            requireAudioTrack: false,
            confirmedCostMicros: 350_000,
            completeCleanup: async () => {
              readyCleanupCalls += 1;
            },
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
      targetChannelPrefix: "http-media:",
      skipUncertainReadback: true,
      readbackPort,
      nowMs: h.getNow(),
    });

    // Boot recovery must NEVER poll or download any effect (including uncertain / submitted / reserved)
    expect(polledIds).toEqual([]);
    expect(report.autoRepostedCount).toBe(0);
    expect(report.resolvedCommittedIds).toEqual([]);
    expect(report.resumedPendingIds).toEqual(
      expect.arrayContaining([pendingEffect.effectId, readyEffect.effectId, failedEffect.effectId]),
    );
    expect(report.heldUncertainIds).toContain(reservedOnly.record.effectId);
    expect(report.heldUncertainIds).toContain(estoppedUncertain.effectId);

    expect(h.ledger.getEffect(reservedOnly.record.effectId)?.state).toBe("uncertain");
    expect(h.ledger.getEffect(pendingEffect.effectId)?.state).toBe("submitted");
    expect(h.ledger.getEffect(readyEffect.effectId)?.state).toBe("submitted");
    expect(h.ledger.getEffect(failedEffect.effectId)?.state).toBe("submitted");
    expect(h.ledger.getEffect(estoppedUncertain.effectId)?.state).toBe("uncertain");

    const driver = new P45RunDriver({
      db: h.db,
      vault: h.vault,
      clock: { nowMs: h.getNow },
      mediaSlotLedger: h.ledger,
      mediaJobPoller: bootPoller,
    });

    const reconciled = driver.reconcileUncertainMediaRuns();
    expect(reconciled.transitionedRunIds).toEqual(
      expect.arrayContaining(["run-restore-waiting", "run-restore-running", "run-reserved-crash"]),
    );
    expect(reconciled.transitionedRunIds).not.toContain("run-submitted-pending");
    expect(reconciled.transitionedRunIds).not.toContain("run-submitted-ready");
    expect(reconciled.transitionedRunIds).not.toContain("run-no-media-effects");

    expect(h.runtime.getRun("run-restore-waiting")?.state).toBe("NEEDS_YOU");
    expect(h.runtime.getRun("run-restore-running")?.state).toBe("NEEDS_YOU");
    expect(h.runtime.getRun("run-reserved-crash")?.state).toBe("NEEDS_YOU");
    expect(h.runtime.getRun("run-estopped-uncertain")?.state).toBe("ESTOPPED");

    // Next driver tick downloads ready video, advances run to AWAITING_SIGNOFF, calls /video/complete,
    // moves failed job to NEEDS_YOU, and NEVER polls the E-Stop'd uncertain effect.
    await driver.drainOnce();

    expect(polledIds).not.toContain(estoppedUncertain.effectId);
    expect(polledIds).not.toContain(reservedOnly.record.effectId);
    expect(h.ledger.getEffect(readyEffect.effectId)?.state).toBe("committed");
    expect(h.runtime.getRun("run-submitted-ready")?.state).toBe("AWAITING_SIGNOFF");
    expect(h.runtime.listDeliverables("run-submitted-ready")).toHaveLength(1);
    expect(readyCleanupCalls).toBe(1);

    expect(h.ledger.getEffect(failedEffect.effectId)?.state).toBe("uncertain");
    expect(h.runtime.getRun("run-submitted-failed")?.state).toBe("NEEDS_YOU");
    expect(h.runtime.getRun("run-submitted-pending")?.state).toBe("WAITING_DELEGATION");
    expect(h.runtime.getRun("run-no-media-effects")?.state).toBe("WAITING_DELEGATION");

    const repeatReconcile = driver.reconcileUncertainMediaRuns();
    expect(repeatReconcile.transitionedRunIds).toEqual([]);
  });

  it("enforces deadline expiring during transfer, routes poll exceptions to uncertain+NEEDS_YOU, skips /video/complete on validation failure, ignores legacy tts/post effects, and skips terminal runs", async () => {
    const h = setupHarness();

    // 1. Deadline expires during transfer -> must NOT commit or call completeCleanup
    createRunInState(h.runtime, "run-late-complete", "WAITING_DELEGATION");
    const lateEffect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-late-complete",
      tag: "late-complete",
      remoteJobId: "q-late",
      nowMs: h.getNow(),
    });
    const lateMp4 = h.vault.put("sha256:late-mp4", makeFakeMp4Bytes("late-mp4"));
    let lateCleanupCalls = 0;

    // 2. Poll exception -> must mark uncertain + NEEDS_YOU (no silent retry)
    createRunInState(h.runtime, "run-poll-throws", "WAITING_DELEGATION");
    const throwingEffect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-poll-throws",
      tag: "poll-throws",
      remoteJobId: "q-throws",
      nowMs: h.getNow(),
    });

    // 3. Local validation fails (requireAudioTrack=true, hasAudioTrack=false) -> NEEDS_YOU & skip /video/complete
    createRunInState(h.runtime, "run-validation-fail", "WAITING_DELEGATION");
    reserveAndSubmitVideo(h.ledger, {
      runId: "run-validation-fail",
      tag: "val-fail",
      remoteJobId: "q-val-fail",
      nowMs: h.getNow(),
    });
    const silentMp4 = h.vault.put("sha256:silent-mp4", makeFakeMp4Bytes("silent-mp4"));
    let valFailCleanupCalls = 0;

    // 4. Terminal run with leftover submitted effect -> quarantined without polling
    createRunInState(h.runtime, "run-already-estopped", "WAITING_DELEGATION");
    const terminalRunEffect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-already-estopped",
      tag: "terminal-run",
      remoteJobId: "q-terminal-run",
      nowMs: h.getNow(),
    });
    h.runtime.transitionRun("run-already-estopped", "ESTOPPED", { reasonCode: "E_ESTOP" });

    // 5. Legacy tts/post effect (without http-media: prefix) -> completely ignored by HTTP media poller
    createRunInState(h.runtime, "run-legacy-post", "WAITING_DELEGATION");
    const legacyReserved = h.ledger.reserveEffect({
      botId: "bot-media-1",
      runId: "run-legacy-post",
      slotIndex: 0,
      kind: "post",
      accountId: "acct-threads-1",
      targetChannelOrRecipient: "@agentflow",
      approvedIntentSha256: sha256Hex("intent:legacy-post"),
      artifactSha256: sha256Hex("artifact:legacy-post"),
      estimatedCostMicros: 100_000,
      budgetCeilingMicros: 10_000_000,
      nowMs: h.getNow(),
    });
    if (legacyReserved.status !== "reserved") throw new Error("Expected legacy reserved");
    const legacyEffect = h.ledger.markSubmitted(legacyReserved.record.effectId, {
      remoteJobId: "q-legacy-post",
      nowMs: h.getNow(),
    });

    const polledRemoteIds: string[] = [];
    const poller: MediaJobPollerPort = {
      async pollEffect(row): Promise<MediaJobPollResult> {
        polledRemoteIds.push(row.remoteJobId ?? "");
        if (row.remoteJobId === "q-late") {
          // Simulate clock passing the 30m deadline during transfer
          h.advance(MEDIA_JOB_DEADLINE_MS + 1_000);
          return {
            status: "ready",
            artifactSha256: lateMp4.sha256,
            bytes: lateMp4.bytes.byteLength,
            vaultRef: lateMp4.vaultRef,
            receiptId: "rcpt-late",
            requireAudioTrack: false,
            payload: {
              durationSec: 5,
              width: 1280,
              height: 720,
              videoCodec: "h264",
              fps: 24,
              hasAudioTrack: false,
            },
            completeCleanup: async () => {
              lateCleanupCalls += 1;
            },
          };
        }
        if (row.remoteJobId === "q-throws") {
          throw new Error("socket_hang_up");
        }
        if (row.remoteJobId === "q-val-fail") {
          return {
            status: "ready",
            artifactSha256: silentMp4.sha256,
            bytes: silentMp4.bytes.byteLength,
            vaultRef: silentMp4.vaultRef,
            receiptId: "rcpt-val-fail",
            requireAudioTrack: true,
            payload: {
              durationSec: 5,
              width: 1280,
              height: 720,
              videoCodec: "h264",
              fps: 24,
              hasAudioTrack: false,
            },
            completeCleanup: async () => {
              valFailCleanupCalls += 1;
            },
          };
        }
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

    // Run val-fail and throws first before late advances clock past deadline
    // To isolate clock, run drainOnce with throwing + val-fail + terminal + legacy first:
    // Move lateEffect updatedAt slightly into future so q-throws & q-val-fail run first (ordered by updated_at ASC)
    h.db
      .prepare("UPDATE bot_external_effects SET updated_at = ? WHERE effect_id = ?")
      .run(h.getNow() + 50, lateEffect.effectId);

    await driver.drainOnce();

    expect(polledRemoteIds).not.toContain("q-legacy-post");
    expect(polledRemoteIds).not.toContain("q-terminal-run");
    expect(h.ledger.getEffect(legacyEffect.effectId)?.state).toBe("submitted");
    expect(h.ledger.getEffect(terminalRunEffect.effectId)?.state).toBe("uncertain");

    expect(h.ledger.getEffect(throwingEffect.effectId)?.state).toBe("uncertain");
    expect(h.runtime.getRun("run-poll-throws")?.state).toBe("NEEDS_YOU");

    expect(h.runtime.getRun("run-validation-fail")?.state).toBe("NEEDS_YOU");
    expect(valFailCleanupCalls).toBe(0);

    expect(h.ledger.getEffect(lateEffect.effectId)?.state).toBe("uncertain");
    expect(h.runtime.getRun("run-late-complete")?.state).toBe("NEEDS_YOU");
    expect(lateCleanupCalls).toBe(0);
  });

  it("sanitizes unallowlisted failure codes to media_job_failed, polls the 26th job fairly when 25 jobs are in backoff, and pauses at NEEDS_YOU on policyEpoch drift instead of creating AWAITING_SIGNOFF", async () => {
    const h = setupHarness();

    createRunInState(h.runtime, "run-unallowlisted-code", "WAITING_DELEGATION");
    reserveAndSubmitVideo(h.ledger, {
      runId: "run-unallowlisted-code",
      tag: "unallowlisted",
      remoteJobId: "q-unallowlisted",
      estimatedCostMicros: 10_000,
      nowMs: h.getNow(),
    });

    createRunInState(h.runtime, "run-epoch-drift", "WAITING_DELEGATION");
    const driftEffect = reserveAndSubmitVideo(h.ledger, {
      runId: "run-epoch-drift",
      tag: "epoch-drift",
      remoteJobId: "q-epoch-drift",
      estimatedCostMicros: 10_000,
      nowMs: h.getNow(),
    });
    const driftMp4 = h.vault.put("sha256:drift-mp4", makeFakeMp4Bytes("drift-mp4"));
    let driftCleanupCalls = 0;

    h.db
      .prepare("UPDATE bots SET policy_epoch = policy_epoch + 1 WHERE bot_id = ?")
      .run("bot-media-1");

    const jobIds: string[] = [];
    for (let i = 1; i <= 26; i += 1) {
      const runId = `run-fair-${i}`;
      createRunInState(h.runtime, runId, "WAITING_DELEGATION");
      h.db.prepare("UPDATE bot_runs SET policy_epoch = 2 WHERE run_id = ?").run(runId);
      const remoteJobId = `q-fair-${String(i).padStart(2, "0")}`;
      jobIds.push(remoteJobId);
      reserveAndSubmitVideo(h.ledger, {
        runId,
        tag: `fair-${i}`,
        remoteJobId,
        estimatedCostMicros: 10_000,
        nowMs: h.getNow() + i,
      });
    }

    const fair26Mp4 = h.vault.put("sha256:fair-26", makeFakeMp4Bytes("fair-26"));
    const polledOrder: string[] = [];
    const poller: MediaJobPollerPort = {
      async pollEffect(row): Promise<MediaJobPollResult> {
        const remoteId = row.remoteJobId ?? "";
        polledOrder.push(remoteId);
        if (remoteId === "q-unallowlisted") {
          return { status: "failed", code: "raw_secret_echo_error_999" };
        }
        if (remoteId === "q-epoch-drift") {
          return {
            status: "ready",
            artifactSha256: driftMp4.sha256,
            bytes: driftMp4.bytes.byteLength,
            vaultRef: driftMp4.vaultRef,
            receiptId: "rcpt-drift",
            requireAudioTrack: false,
            payload: {
              durationSec: 5,
              width: 1280,
              height: 720,
              videoCodec: "h264",
              fps: 24,
              hasAudioTrack: false,
            },
            completeCleanup: async () => {
              driftCleanupCalls += 1;
            },
          };
        }
        if (remoteId === "q-fair-26") {
          return {
            status: "ready",
            artifactSha256: fair26Mp4.sha256,
            bytes: fair26Mp4.bytes.byteLength,
            vaultRef: fair26Mp4.vaultRef,
            receiptId: "rcpt-fair-26",
            requireAudioTrack: false,
            payload: {
              durationSec: 5,
              width: 1280,
              height: 720,
              videoCodec: "h264",
              fps: 24,
              hasAudioTrack: false,
            },
          };
        }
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

    const tick1 = await driver.drainOnce();
    expect(tick1.polledMediaJobs).toBe(25);

    const failEvents = h.runtime
      .listRunEvents("run-unallowlisted-code")
      .filter((ev) => ev.type === "media.job_failed");
    expect(failEvents).toHaveLength(1);
    expect(JSON.parse(failEvents[0]?.payloadJson ?? "{}")).toMatchObject({
      code: "media_job_failed",
    });

    expect(h.ledger.getEffect(driftEffect.effectId)?.state).toBe("uncertain");
    expect(h.runtime.getRun("run-epoch-drift")?.state).toBe("NEEDS_YOU");
    expect(driftCleanupCalls).toBe(0);
    const driftApprovals = h.db
      .prepare("SELECT COUNT(*) AS cnt FROM bot_approvals WHERE run_id = ?")
      .get("run-epoch-drift") as { cnt: number };
    expect(driftApprovals.cnt).toBe(0);

    const tick2 = await driver.drainOnce();
    expect(tick2.polledMediaJobs).toBe(3);
    expect(polledOrder).toContain("q-fair-26");
    expect(h.runtime.getRun("run-fair-26")?.state).toBe("AWAITING_SIGNOFF");
  });
});
