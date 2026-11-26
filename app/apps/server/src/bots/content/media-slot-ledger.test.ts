import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import type { P45ExternalEffectKind } from "@codeden/contracts/bots";
import { describe, expect, it } from "vitest";
import { MediaSlotLedger, runInP45Savepoint } from "./media-slot-ledger";

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function reserveHelper(
  ledger: MediaSlotLedger,
  overrides: {
    botId?: string;
    runId?: string;
    slotIndex?: number;
    kind?: P45ExternalEffectKind;
    keyTag: string;
    estimatedCostMicros?: number;
    budgetCeilingMicros?: number;
    maxSlotsPerRun?: number;
    nowMs?: number;
  },
) {
  const res = ledger.reserveEffect({
    botId: overrides.botId ?? "bot-media",
    runId: overrides.runId ?? "run-1",
    slotIndex: overrides.slotIndex ?? 0,
    kind: overrides.kind ?? "image",
    accountId: "acct-media-1",
    targetChannelOrRecipient: "provider-endpoint-1",
    approvedIntentSha256: sha256Hex(`intent:${overrides.keyTag}`),
    artifactSha256: sha256Hex(`artifact:${overrides.keyTag}`),
    estimatedCostMicros: overrides.estimatedCostMicros ?? 500_000,
    budgetCeilingMicros: overrides.budgetCeilingMicros ?? 1_000_000,
    maxSlotsPerRun: overrides.maxSlotsPerRun,
    nowMs: overrides.nowMs,
  });
  if (res.status !== "reserved") {
    throw new Error(`Expected reserved for ${overrides.keyTag}, got ${res.status}`);
  }
  return res.record;
}

describe("MediaSlotLedger releaseSubmitted and query helpers", () => {
  it("transitions submitted -> released, frees budget and run slot capacity, and allows re-reservation", () => {
    const db = new DatabaseSync(":memory:");
    try {
      let currentNow = 1_760_000_000_000;
      const ledger = new MediaSlotLedger({ db, nowMs: () => currentNow });

      const first = reserveHelper(ledger, {
        runId: "run-1",
        slotIndex: 0,
        kind: "video",
        keyTag: "video-1",
        estimatedCostMicros: 700_000,
        budgetCeilingMicros: 1_000_000,
        maxSlotsPerRun: 1,
      });
      const submitted = ledger.markSubmitted(first.effectId, {
        remoteJobId: "job-video-404",
        nowMs: 1_760_000_001_000,
      });
      expect(submitted.state).toBe("submitted");
      expect(ledger.getBudgetUsage("bot-media")).toEqual({
        confirmedCostMicros: 0,
        pendingCostMicros: 700_000,
        totalCostMicros: 700_000,
      });

      const blockedByBudget = ledger.reserveEffect({
        botId: "bot-media",
        runId: "run-2",
        slotIndex: 0,
        kind: "image",
        accountId: "acct-media-1",
        targetChannelOrRecipient: "provider-endpoint-1",
        approvedIntentSha256: sha256Hex("intent:img-after-fail"),
        artifactSha256: sha256Hex("artifact:img-after-fail"),
        estimatedCostMicros: 500_000,
        budgetCeilingMicros: 1_000_000,
      });
      expect(blockedByBudget.status).toBe("rejected_budget_ceiling");

      expect(() => ledger.releaseReservation(first.effectId)).toThrow(
        /only pre-network reserved effects can be released/,
      );

      const released = ledger.releaseSubmitted(first.effectId, {
        evidence: "provider_terminal_failure:422",
        now: 1_760_000_005_000,
      });
      expect(released.state).toBe("released");
      expect(released.pendingCostMicros).toBe(0);
      expect(released.confirmedCostMicros).toBe(0);
      expect(released.remoteJobId).toBe("job-video-404");
      expect(released.remoteReceiptId).toBeNull();
      expect(released.updatedAt).toBe(1_760_000_005_000);

      expect(ledger.getBudgetUsage("bot-media")).toEqual({
        confirmedCostMicros: 0,
        pendingCostMicros: 0,
        totalCostMicros: 0,
      });

      const nowFitsBudget = ledger.reserveEffect({
        botId: "bot-media",
        runId: "run-2",
        slotIndex: 0,
        kind: "image",
        accountId: "acct-media-1",
        targetChannelOrRecipient: "provider-endpoint-1",
        approvedIntentSha256: sha256Hex("intent:img-after-fail"),
        artifactSha256: sha256Hex("artifact:img-after-fail"),
        estimatedCostMicros: 500_000,
        budgetCeilingMicros: 1_000_000,
      });
      expect(nowFitsBudget.status).toBe("reserved");

      currentNow = 1_760_000_010_000;
      const reReserved = ledger.reserveEffect({
        botId: "bot-media",
        runId: "run-1",
        slotIndex: 0,
        kind: "video",
        accountId: "acct-media-1",
        targetChannelOrRecipient: "provider-endpoint-1",
        approvedIntentSha256: sha256Hex("intent:video-1"),
        artifactSha256: sha256Hex("artifact:video-1"),
        estimatedCostMicros: 400_000,
        budgetCeilingMicros: 1_000_000,
        maxSlotsPerRun: 1,
      });
      expect(reReserved.status).toBe("reserved");
      if (reReserved.status !== "reserved") throw new Error("Expected re-reservation to succeed");
      expect(reReserved.record.effectId).toBe(first.effectId);
      expect(reReserved.record.state).toBe("reserved");
      expect(reReserved.record.remoteJobId).toBeNull();
      expect(reReserved.record.pendingCostMicros).toBe(400_000);
      expect(reReserved.record.updatedAt).toBe(1_760_000_010_000);
    } finally {
      db.close();
    }
  });

  it("forbids releasing uncertain, committed, reserved, released, and unknown effects via releaseSubmitted", () => {
    const db = new DatabaseSync(":memory:");
    try {
      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_760_000_000_000 });

      const reservedRec = reserveHelper(ledger, {
        runId: "run-guards",
        slotIndex: 0,
        keyTag: "guard-reserved",
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 2_000_000,
      });

      const uncertainRec = reserveHelper(ledger, {
        runId: "run-guards",
        slotIndex: 1,
        keyTag: "guard-uncertain",
        estimatedCostMicros: 200_000,
        budgetCeilingMicros: 2_000_000,
      });
      ledger.markSubmitted(uncertainRec.effectId, {
        remoteJobId: "job-unc-1",
        nowMs: 1_760_000_001_000,
      });
      ledger.markUncertain(uncertainRec.effectId, { nowMs: 1_760_000_002_000 });

      const committedRec = reserveHelper(ledger, {
        runId: "run-guards",
        slotIndex: 2,
        keyTag: "guard-committed",
        estimatedCostMicros: 300_000,
        budgetCeilingMicros: 2_000_000,
      });
      ledger.markSubmitted(committedRec.effectId, {
        remoteJobId: "job-com-1",
        nowMs: 1_760_000_001_000,
      });
      ledger.markCommitted(committedRec.effectId, {
        remoteReceiptId: "rcpt-com-1",
        confirmedCostMicros: 280_000,
        nowMs: 1_760_000_003_000,
      });

      const alreadyReleasedRec = reserveHelper(ledger, {
        runId: "run-guards",
        slotIndex: 3,
        keyTag: "guard-released",
        estimatedCostMicros: 150_000,
        budgetCeilingMicros: 2_000_000,
      });
      ledger.markSubmitted(alreadyReleasedRec.effectId, {
        remoteJobId: "job-rel-1",
        nowMs: 1_760_000_001_000,
      });
      ledger.releaseSubmitted(alreadyReleasedRec.effectId, { now: 1_760_000_004_000 });

      expect(() =>
        ledger.releaseSubmitted(uncertainRec.effectId, {
          evidence: "must_never_auto_release_uncertain",
          now: 1_760_000_099_000,
        }),
      ).toThrow(
        /from state uncertain: only submitted effects can be released via releaseSubmitted/,
      );
      expect(ledger.getEffect(uncertainRec.effectId)).toMatchObject({
        state: "uncertain",
        pendingCostMicros: 200_000,
        updatedAt: 1_760_000_002_000,
      });

      expect(() =>
        ledger.releaseSubmitted(committedRec.effectId, {
          evidence: "must_never_release_committed",
          now: 1_760_000_099_000,
        }),
      ).toThrow(
        /from state committed: only submitted effects can be released via releaseSubmitted/,
      );
      expect(ledger.getEffect(committedRec.effectId)).toMatchObject({
        state: "committed",
        confirmedCostMicros: 280_000,
        remoteReceiptId: "rcpt-com-1",
        updatedAt: 1_760_000_003_000,
      });

      expect(() =>
        ledger.releaseSubmitted(reservedRec.effectId, {
          evidence: "wrong_method_for_reserved",
          now: 1_760_000_099_000,
        }),
      ).toThrow(/from state reserved: only submitted effects can be released via releaseSubmitted/);
      expect(ledger.getEffect(reservedRec.effectId)).toMatchObject({
        state: "reserved",
        pendingCostMicros: 100_000,
        updatedAt: 1_760_000_000_000,
      });

      expect(() =>
        ledger.releaseSubmitted(alreadyReleasedRec.effectId, {
          now: 1_760_000_099_000,
        }),
      ).toThrow(/from state released: only submitted effects can be released via releaseSubmitted/);

      const unknownId = sha256Hex("unknown-effect-id");
      expect(() => ledger.releaseSubmitted(unknownId, { now: 1_760_000_099_000 })).toThrow(
        new RegExp(`Unknown effect ${unknownId}`),
      );

      expect(ledger.getBudgetUsage("bot-media")).toEqual({
        confirmedCostMicros: 280_000,
        pendingCostMicros: 300_000,
        totalCostMicros: 580_000,
      });
    } finally {
      db.close();
    }
  });

  it("validates timestamp input and respects savepoint rollback isolation in releaseSubmitted", () => {
    const db = new DatabaseSync(":memory:");
    try {
      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_760_000_000_000 });
      const rec = reserveHelper(ledger, {
        runId: "run-sp",
        slotIndex: 0,
        keyTag: "sp-submitted",
        estimatedCostMicros: 250_000,
      });
      ledger.markSubmitted(rec.effectId, { remoteJobId: "job-sp-1", nowMs: 1_760_000_001_000 });

      expect(() => ledger.releaseSubmitted(rec.effectId, { now: -1 })).toThrow(RangeError);
      expect(() => ledger.releaseSubmitted(rec.effectId, { now: 1.5 })).toThrow(RangeError);
      expect(() => ledger.releaseSubmitted(rec.effectId, { now: Number.NaN })).toThrow(RangeError);
      expect(ledger.getEffect(rec.effectId)?.state).toBe("submitted");

      expect(() =>
        runInP45Savepoint(db, () => {
          const released = ledger.releaseSubmitted(rec.effectId, {
            evidence: "rolled_back_failure",
            now: 1_760_000_002_000,
          });
          expect(released.state).toBe("released");
          throw new Error("abort outer savepoint");
        }),
      ).toThrow(/abort outer savepoint/);

      expect(ledger.getEffect(rec.effectId)).toMatchObject({
        state: "submitted",
        pendingCostMicros: 250_000,
        updatedAt: 1_760_000_001_000,
      });

      const defaultClockRelease = ledger.releaseSubmitted(rec.effectId);
      expect(defaultClockRelease.state).toBe("released");
      expect(defaultClockRelease.updatedAt).toBe(1_760_000_000_000);
    } finally {
      db.close();
    }
  });

  it("keeps getBudgetUsage bot-cumulative across runs and long time spans", () => {
    const db = new DatabaseSync(":memory:");
    try {
      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_700_000_000_000 });

      const jan = reserveHelper(ledger, {
        botId: "bot-cumulative",
        runId: "run-jan",
        slotIndex: 0,
        keyTag: "cum-jan",
        estimatedCostMicros: 400_000,
        budgetCeilingMicros: 2_000_000,
        nowMs: 1_704_067_200_000,
      });
      ledger.markCommitted(jan.effectId, {
        remoteReceiptId: "rcpt-jan",
        confirmedCostMicros: 350_000,
        nowMs: 1_704_067_201_000,
      });

      const mar = reserveHelper(ledger, {
        botId: "bot-cumulative",
        runId: "run-mar",
        slotIndex: 0,
        keyTag: "cum-mar",
        estimatedCostMicros: 500_000,
        budgetCeilingMicros: 2_000_000,
        nowMs: 1_709_251_200_000,
      });
      ledger.markSubmitted(mar.effectId, {
        remoteJobId: "job-mar",
        nowMs: 1_709_251_201_000,
      });

      expect(ledger.getBudgetUsage("bot-cumulative")).toEqual({
        confirmedCostMicros: 350_000,
        pendingCostMicros: 500_000,
        totalCostMicros: 850_000,
      });

      ledger.releaseSubmitted(mar.effectId, { now: 1_709_251_300_000 });
      expect(ledger.getBudgetUsage("bot-cumulative")).toEqual({
        confirmedCostMicros: 350_000,
        pendingCostMicros: 0,
        totalCostMicros: 350_000,
      });
    } finally {
      db.close();
    }
  });

  it("filters active submitted effects cleanly via listActiveSubmittedEffects", () => {
    const db = new DatabaseSync(":memory:");
    try {
      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_760_000_000_000 });

      const aImg = reserveHelper(ledger, {
        botId: "bot-a",
        runId: "run-a1",
        slotIndex: 0,
        kind: "image",
        keyTag: "a-img",
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 5_000_000,
      });
      ledger.markSubmitted(aImg.effectId, { remoteJobId: "job-a-img", nowMs: 1_760_000_003_000 });

      const aVid = reserveHelper(ledger, {
        botId: "bot-a",
        runId: "run-a1",
        slotIndex: 1,
        kind: "video",
        keyTag: "a-vid",
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 5_000_000,
      });
      ledger.markSubmitted(aVid.effectId, { remoteJobId: "job-a-vid", nowMs: 1_760_000_001_000 });

      const aReserved = reserveHelper(ledger, {
        botId: "bot-a",
        runId: "run-a1",
        slotIndex: 2,
        kind: "image",
        keyTag: "a-reserved",
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 5_000_000,
      });

      const aUncertain = reserveHelper(ledger, {
        botId: "bot-a",
        runId: "run-a1",
        slotIndex: 3,
        kind: "tts",
        keyTag: "a-uncertain",
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 5_000_000,
      });
      ledger.markSubmitted(aUncertain.effectId, {
        remoteJobId: "job-a-unc",
        nowMs: 1_760_000_002_000,
      });
      ledger.markUncertain(aUncertain.effectId, { nowMs: 1_760_000_004_000 });

      const bImg = reserveHelper(ledger, {
        botId: "bot-b",
        runId: "run-b1",
        slotIndex: 0,
        kind: "image",
        keyTag: "b-img",
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 5_000_000,
      });
      ledger.markSubmitted(bImg.effectId, { remoteJobId: "job-b-img", nowMs: 1_760_000_002_000 });

      const bCommitted = reserveHelper(ledger, {
        botId: "bot-b",
        runId: "run-b1",
        slotIndex: 1,
        kind: "post",
        keyTag: "b-committed",
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 5_000_000,
      });
      ledger.markCommitted(bCommitted.effectId, {
        remoteReceiptId: "rcpt-b1",
        nowMs: 1_760_000_005_000,
      });

      expect(aReserved.state).toBe("reserved");

      expect(ledger.listActiveSubmittedEffects().map((r) => r.effectId)).toEqual([
        aVid.effectId,
        bImg.effectId,
        aImg.effectId,
      ]);
      expect(ledger.listActiveSubmittedEffects({ botId: "bot-a" }).map((r) => r.effectId)).toEqual([
        aVid.effectId,
        aImg.effectId,
      ]);
      expect(ledger.listActiveSubmittedEffects({ runId: "run-b1" }).map((r) => r.effectId)).toEqual(
        [bImg.effectId],
      );
      expect(ledger.listActiveSubmittedEffects({ kind: "image" }).map((r) => r.effectId)).toEqual([
        bImg.effectId,
        aImg.effectId,
      ]);
      expect(
        ledger
          .listActiveSubmittedEffects({ botId: "bot-a", runId: "run-a1", kind: "video" })
          .map((r) => r.effectId),
      ).toEqual([aVid.effectId]);
      expect(ledger.listActiveSubmittedEffects({ botId: "   " })).toEqual([]);
      expect(ledger.listActiveSubmittedEffects({ runId: "" })).toEqual([]);

      ledger.releaseSubmitted(aVid.effectId, { now: 1_760_000_006_000 });
      expect(ledger.listActiveSubmittedEffects().map((r) => r.effectId)).toEqual([
        bImg.effectId,
        aImg.effectId,
      ]);
    } finally {
      db.close();
    }
  });

  it("returns only uncertain effects for a run ordered by slotIndex via listUncertainEffectsForRun", () => {
    const db = new DatabaseSync(":memory:");
    try {
      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_760_000_000_000 });

      const r1Slot2 = reserveHelper(ledger, {
        runId: "run-u1",
        slotIndex: 2,
        kind: "video",
        keyTag: "u1-s2",
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 5_000_000,
      });
      ledger.markUncertain(r1Slot2.effectId, { remoteJobId: "job-u1-2", nowMs: 1_760_000_001_000 });

      const r1Slot0 = reserveHelper(ledger, {
        runId: "run-u1",
        slotIndex: 0,
        kind: "image",
        keyTag: "u1-s0",
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 5_000_000,
      });
      ledger.markSubmitted(r1Slot0.effectId, { remoteJobId: "job-u1-0", nowMs: 1_760_000_001_000 });
      ledger.markUncertain(r1Slot0.effectId, { nowMs: 1_760_000_002_000 });

      const r1Slot1Submitted = reserveHelper(ledger, {
        runId: "run-u1",
        slotIndex: 1,
        kind: "tts",
        keyTag: "u1-s1-sub",
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 5_000_000,
      });
      ledger.markSubmitted(r1Slot1Submitted.effectId, {
        remoteJobId: "job-u1-1",
        nowMs: 1_760_000_001_000,
      });

      const r2Slot0 = reserveHelper(ledger, {
        runId: "run-u2",
        slotIndex: 0,
        kind: "post",
        keyTag: "u2-s0",
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 5_000_000,
      });
      ledger.markUncertain(r2Slot0.effectId, { remoteJobId: "job-u2-0", nowMs: 1_760_000_001_000 });

      expect(ledger.listUncertainEffectsForRun("run-u1").map((r) => r.effectId)).toEqual([
        r1Slot0.effectId,
        r1Slot2.effectId,
      ]);
      expect(ledger.listUncertainEffectsForRun("run-u2").map((r) => r.effectId)).toEqual([
        r2Slot0.effectId,
      ]);
      expect(ledger.listUncertainEffectsForRun("run-none")).toEqual([]);
      expect(ledger.listUncertainEffectsForRun("   ")).toEqual([]);

      ledger.markCommitted(r1Slot0.effectId, {
        remoteReceiptId: "rcpt-u1-0",
        nowMs: 1_760_000_005_000,
      });
      expect(ledger.listUncertainEffectsForRun("run-u1").map((r) => r.effectId)).toEqual([
        r1Slot2.effectId,
      ]);
    } finally {
      db.close();
    }
  });
});
