import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { deflateSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import type {
  P45ArtifactVault,
  P45DeliverableType,
  P45DeliverableValidator,
} from "../../../../packages/contracts/src/p45-content-media";
import {
  buildLocalIcsCalendarDraft,
  CsvReconcileValidator,
  composeDeliverableValidators,
  createP45ContentDeliverableValidators,
  exportSlideDeckToPdf,
  exportSlideDeckToPngs,
  exportSlideDeckToSvg,
  IcsCalendarValidator,
  PdfDocumentValidator,
  PngImageValidator,
} from "../../src/bots/content/artifact-export";
import { MediaRecovery } from "../../src/bots/content/media-recovery";
import {
  computeExternalEffectId,
  DEFAULT_MEDIA_SLOTS_PER_RUN,
  MediaSlotLedger,
  runInP45Savepoint,
} from "../../src/bots/content/media-slot-ledger";
import {
  computeXWeightedLength,
  validatePlatformContent,
} from "../../src/bots/content/platform-content-validators";
import {
  MAX_DRAFTS_PER_RUN,
  MAX_EMAIL_DRAFT_ATTACHMENT_BYTES,
  ReadAndDraftFence,
} from "../../src/bots/draft-fence/read-and-draft-fence";

function sha256Hex(value: Buffer | string): string {
  return createHash("sha256").update(value).digest("hex");
}

function buildTestPngWithCustomScanlines(width: number, height: number, scanlines: Buffer): Buffer {
  const sig = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i += 1) {
    let c = i;
    for (let k = 0; k < 8; k += 1) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
    table[i] = c >>> 0;
  }
  const crc = (buf: Buffer): number => {
    let val = 0xffffffff;
    for (let i = 0; i < buf.length; i += 1) {
      val = ((table[(val ^ (buf[i] ?? 0)) & 0xff] ?? 0) ^ (val >>> 8)) >>> 0;
    }
    return (val ^ 0xffffffff) >>> 0;
  };
  const chunk = (type: string, data: Buffer): Buffer => {
    const len = Buffer.alloc(4);
    len.writeUInt32BE(data.length, 0);
    const typeBuf = Buffer.from(type, "ascii");
    const crcBuf = Buffer.alloc(4);
    crcBuf.writeUInt32BE(crc(Buffer.concat([typeBuf, data])), 0);
    return Buffer.concat([len, typeBuf, data, crcBuf]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  return Buffer.concat([
    sig,
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(scanlines)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

describe("P4.5-3A Cross-Run MediaSlotLedger & MediaRecovery (D-12)", () => {
  it("enforces cross-run external_effect_id idempotency, pending_cost_micros ceiling, slot caps, slot conflicts, SAVEPOINT rollback isolation, and zero auto-repost on crash/restore", async () => {
    const db = new DatabaseSync(":memory:");
    try {
      const ledger = new MediaSlotLedger({ db, nowMs: () => 1_760_000_000_000 });
      const intentSha = sha256Hex("post-launch-announcement-v1");
      const artifactSha = sha256Hex("slide-deck-png-bytes");

      const expectedId = computeExternalEffectId({
        accountId: "acct-threads-1",
        targetChannelOrRecipient: "@agentflow",
        approvedIntentSha256: intentSha,
        artifactSha256: artifactSha,
      });

      const first = ledger.reserveEffect({
        botId: "bot-studio",
        runId: "run-1",
        slotIndex: 0,
        kind: "post",
        accountId: "acct-threads-1",
        targetChannelOrRecipient: "@agentflow",
        approvedIntentSha256: intentSha,
        artifactSha256: artifactSha,
        estimatedCostMicros: 600_000,
        budgetCeilingMicros: 1_000_000,
      });
      expect(first.status).toBe("reserved");
      if (first.status !== "reserved") throw new Error("Expected reserved");
      expect(first.record.effectId).toBe(expectedId);
      expect(ledger.getBudgetUsage("bot-studio")).toEqual({
        confirmedCostMicros: 0,
        pendingCostMicros: 600_000,
        totalCostMicros: 600_000,
      });

      const slotConflict = ledger.reserveEffect({
        botId: "bot-studio",
        runId: "run-1",
        slotIndex: 0,
        kind: "image",
        accountId: "acct-threads-1",
        targetChannelOrRecipient: "@agentflow",
        approvedIntentSha256: sha256Hex("different-intent-same-slot"),
        artifactSha256: sha256Hex("different-artifact"),
        estimatedCostMicros: 100_000,
        budgetCeilingMicros: 1_000_000,
      });
      expect(slotConflict).toMatchObject({
        status: "rejected_slot_conflict",
        existingEffectId: expectedId,
      });

      expect(() => ledger.markSubmitted(expectedId, { remoteJobId: "   " })).toThrow(RangeError);
      expect(() => ledger.markSubmitted(expectedId, { remoteJobId: "j".repeat(257) })).toThrow(
        RangeError,
      );
      expect(ledger.getEffect(expectedId)?.state).toBe("reserved");

      ledger.markSubmitted(expectedId, { remoteJobId: "job-remote-001" });

      const crossRunDuplicate = ledger.reserveEffect({
        botId: "bot-studio",
        runId: "run-2",
        slotIndex: 0,
        kind: "post",
        accountId: "acct-threads-1",
        targetChannelOrRecipient: "@agentflow",
        approvedIntentSha256: intentSha,
        artifactSha256: artifactSha,
        estimatedCostMicros: 600_000,
        budgetCeilingMicros: 1_000_000,
      });
      expect(crossRunDuplicate.status).toBe("blocked_uncertain");

      const overBudget = ledger.reserveEffect({
        botId: "bot-studio",
        runId: "run-1",
        slotIndex: 1,
        kind: "image",
        accountId: "acct-threads-1",
        targetChannelOrRecipient: "@agentflow",
        approvedIntentSha256: sha256Hex("second-intent"),
        artifactSha256: sha256Hex("second-artifact"),
        estimatedCostMicros: 500_000,
        budgetCeilingMicros: 1_000_000,
      });
      expect(overBudget.status).toBe("rejected_budget_ceiling");

      let providerDispatchCalls = 0;
      let readbackQueries = 0;
      const dispatchProvider = () => {
        providerDispatchCalls += 1;
      };

      const recovery = new MediaRecovery(ledger);
      const afterCrash = await recovery.reconcileInFlightEffects({
        botId: "bot-studio",
        readbackPort: {
          async queryEffectStatus() {
            readbackQueries += 1;
            throw new Error("network timeout");
          },
        },
      });
      expect(readbackQueries).toBe(1);
      expect(providerDispatchCalls).toBe(0);
      expect(afterCrash.autoRepostedCount).toBe(0);
      expect(afterCrash.heldUncertainIds).toEqual([expectedId]);
      expect(afterCrash.needsYouCards).toHaveLength(1);
      expect(afterCrash.needsYouCards[0]?.autoRepostAllowed).toBe(false);
      expect(afterCrash.errors).toEqual([]);
      expect(ledger.getEffect(expectedId)?.state).toBe("uncertain");
      expect(ledger.getBudgetUsage("bot-studio").pendingCostMicros).toBe(600_000);

      const postRestore = recovery.reconcileAfterRestore({ botId: "bot-studio" });
      expect(providerDispatchCalls).toBe(0);
      expect(postRestore.autoRepostedCount).toBe(0);
      expect(postRestore.heldUncertainIds).toEqual([expectedId]);

      const blockedAfterRestore = ledger.reserveEffect({
        botId: "bot-studio",
        runId: "run-3-after-restore",
        slotIndex: 0,
        kind: "post",
        accountId: "acct-threads-1",
        targetChannelOrRecipient: "@agentflow",
        approvedIntentSha256: intentSha,
        artifactSha256: artifactSha,
        estimatedCostMicros: 600_000,
        budgetCeilingMicros: 2_000_000,
      });
      expect(blockedAfterRestore.status).toBe("blocked_uncertain");
      if (blockedAfterRestore.status === "reserved") {
        dispatchProvider();
      }
      expect(providerDispatchCalls).toBe(0);

      const resolved = await recovery.reconcileInFlightEffects({
        botId: "bot-studio",
        readbackPort: {
          async queryEffectStatus(q) {
            readbackQueries += 1;
            expect(q.effectId).toBe(expectedId);
            expect(q.remoteJobId).toBe("job-remote-001");
            return {
              status: "committed",
              remoteReceiptId: "rcpt-threads-999",
              confirmedCostMicros: 550_000,
            };
          },
        },
      });
      expect(readbackQueries).toBe(2);
      expect(resolved.resolvedCommittedIds).toEqual([expectedId]);
      expect(ledger.getBudgetUsage("bot-studio")).toEqual({
        confirmedCostMicros: 550_000,
        pendingCostMicros: 0,
        totalCostMicros: 550_000,
      });

      const alreadyDone = ledger.reserveEffect({
        botId: "bot-studio",
        runId: "run-4",
        slotIndex: 0,
        kind: "post",
        accountId: "acct-threads-1",
        targetChannelOrRecipient: "@agentflow",
        approvedIntentSha256: intentSha,
        artifactSha256: artifactSha,
        estimatedCostMicros: 600_000,
        budgetCeilingMicros: 2_000_000,
      });
      expect(alreadyDone.status).toBe("already_committed");

      const preBackupRes = ledger.reserveEffect({
        botId: "bot-restore-attack",
        runId: "run-backup-1",
        slotIndex: 0,
        kind: "post",
        accountId: "acct-x-9",
        targetChannelOrRecipient: "@handle",
        approvedIntentSha256: sha256Hex("pre-backup-intent"),
        artifactSha256: sha256Hex("pre-backup-artifact"),
        estimatedCostMicros: 200_000,
        budgetCeilingMicros: 1_000_000,
      });
      expect(preBackupRes.status).toBe("reserved");
      if (preBackupRes.status !== "reserved") throw new Error("Expected reserved");
      const restoreReport = recovery.reconcileAfterRestore({ botId: "bot-restore-attack" });
      expect(restoreReport.heldUncertainIds).toEqual([preBackupRes.record.effectId]);
      expect(ledger.getEffect(preBackupRes.record.effectId)?.state).toBe("uncertain");
      expect(() => ledger.releaseReservation(preBackupRes.record.effectId)).toThrow(
        /only pre-network reserved effects/,
      );
      expect(
        ledger.reserveEffect({
          botId: "bot-restore-attack",
          runId: "run-backup-2",
          slotIndex: 0,
          kind: "post",
          accountId: "acct-x-9",
          targetChannelOrRecipient: "@handle",
          approvedIntentSha256: sha256Hex("pre-backup-intent"),
          artifactSha256: sha256Hex("pre-backup-artifact"),
          estimatedCostMicros: 200_000,
          budgetCeilingMicros: 1_000_000,
        }).status,
      ).toBe("blocked_uncertain");

      db.exec("BEGIN IMMEDIATE");
      try {
        const kept = ledger.reserveEffect({
          botId: "bot-savepoint",
          runId: "run-sp-test",
          slotIndex: 0,
          kind: "image",
          accountId: "acct-sp",
          targetChannelOrRecipient: "ch-sp",
          approvedIntentSha256: sha256Hex("sp-keep"),
          artifactSha256: sha256Hex("sp-keep-art"),
          estimatedCostMicros: 100,
          budgetCeilingMicros: 10_000,
        });
        expect(kept.status).toBe("reserved");

        expect(() =>
          runInP45Savepoint(db, () => {
            const inner = ledger.reserveEffect({
              botId: "bot-savepoint",
              runId: "run-sp-test",
              slotIndex: 1,
              kind: "image",
              accountId: "acct-sp",
              targetChannelOrRecipient: "ch-sp",
              approvedIntentSha256: sha256Hex("sp-rollback"),
              artifactSha256: sha256Hex("sp-rollback-art"),
              estimatedCostMicros: 100,
              budgetCeilingMicros: 10_000,
            });
            expect(inner.status).toBe("reserved");
            throw new Error("simulated inner savepoint failure");
          }),
        ).toThrow(/simulated inner savepoint failure/);

        for (let slot = 0; slot < DEFAULT_MEDIA_SLOTS_PER_RUN; slot += 1) {
          const r = ledger.reserveEffect({
            botId: "bot-slots",
            runId: "run-slot-cap",
            slotIndex: slot,
            kind: "image",
            accountId: "acct-1",
            targetChannelOrRecipient: "ch-1",
            approvedIntentSha256: sha256Hex(`intent-${slot}`),
            artifactSha256: sha256Hex(`art-${slot}`),
            estimatedCostMicros: 100,
            budgetCeilingMicros: 10_000,
          });
          expect(r.status).toBe("reserved");
        }
        const fifthSlot = ledger.reserveEffect({
          botId: "bot-slots",
          runId: "run-slot-cap",
          slotIndex: 4,
          kind: "image",
          accountId: "acct-1",
          targetChannelOrRecipient: "ch-1",
          approvedIntentSha256: sha256Hex("intent-4"),
          artifactSha256: sha256Hex("art-4"),
          estimatedCostMicros: 100,
          budgetCeilingMicros: 10_000,
        });
        expect(fifthSlot.status).toBe("rejected_slot_cap");
        db.exec("COMMIT");
      } catch (err) {
        db.exec("ROLLBACK");
        throw err;
      }

      const persistedSpRun = ledger.listByRun("run-sp-test");
      expect(persistedSpRun).toHaveLength(1);
      expect(persistedSpRun[0]?.slotIndex).toBe(0);
    } finally {
      db.close();
    }
  });
});

describe("P4.5-3A 5-Platform Content Validators (D-12)", () => {
  it("enforces exact twitter-text v3 X weights, bare domains, Threads, LinkedIn, Instagram, and YouTube (incl. fail-closed missing metadata)", () => {
    const longUrl = ["https:", "", "example.com", "very", "long", "path", "a".repeat(80)].join("/");
    expect(computeXWeightedLength(`Check ${longUrl}`)).toBe(6 + 23);
    expect(computeXWeightedLength("Visit example.com.")).toBe(6 + 23 + 1);
    expect(computeXWeightedLength("bob@example.com")).toBe(15);
    expect(computeXWeightedLength("€")).toBe(2);
    expect(computeXWeightedLength("•")).toBe(2);
    expect(computeXWeightedLength("ệ")).toBe(2);
    expect(computeXWeightedLength("አ")).toBe(2);
    expect(computeXWeightedLength("❤️")).toBe(2);
    expect(computeXWeightedLength("✅")).toBe(2);
    expect(computeXWeightedLength("⭐")).toBe(2);
    expect(computeXWeightedLength("1️⃣")).toBe(2);
    expect(computeXWeightedLength("ก้")).toBe(2);
    expect(computeXWeightedLength("कि")).toBe(2);

    const xOk = validatePlatformContent({
      platform: "x",
      text: `${"a".repeat(250)} ${longUrl}`,
      media: [{ kind: "image", mimeType: "image/png" }],
    });
    expect(xOk.valid).toBe(true);
    expect(xOk.metrics.weightedLength).toBe(250 + 1 + 23);

    const xCjkOver = validatePlatformContent({
      platform: "x",
      text: "가".repeat(141),
      media: [],
    });
    expect(xCjkOver.valid).toBe(false);
    expect(xCjkOver.issues[0]?.code).toBe("x_weighted_length_exceeded");

    const xEuroOver = validatePlatformContent({
      platform: "x",
      text: "€".repeat(141),
      media: [],
    });
    expect(xEuroOver.valid).toBe(false);
    expect(xEuroOver.metrics.weightedLength).toBe(282);

    const threadsOk = validatePlatformContent({
      platform: "threads",
      text: "a".repeat(500),
      textAttachment: "b".repeat(10_000),
      media: Array.from({ length: 20 }, () => ({ kind: "image" as const, mimeType: "image/png" })),
    });
    expect(threadsOk.valid).toBe(true);

    const threadsTooMany = validatePlatformContent({
      platform: "threads",
      text: "hi",
      textAttachment: "b".repeat(10_001),
      media: Array.from({ length: 21 }, () => ({ kind: "image" as const, mimeType: "image/png" })),
    });
    expect(threadsTooMany.valid).toBe(false);
    expect(threadsTooMany.issues.map((i) => i.code)).toContain("threads_carousel_limit_exceeded");
    expect(threadsTooMany.issues.map((i) => i.code)).toContain(
      "threads_text_attachment_limit_exceeded",
    );

    const linkedinAdvisory = validatePlatformContent({
      platform: "linkedin",
      text: "a".repeat(260),
      media: [{ kind: "pdf", mimeType: "application/pdf" }],
    });
    expect(linkedinAdvisory.valid).toBe(true);
    expect(linkedinAdvisory.hook210Advisory).toBe(true);

    const igMissingDims = validatePlatformContent({
      platform: "instagram",
      caption: "Hello world",
      media: [{ kind: "image", mimeType: "image/png" }],
    });
    expect(igMissingDims.valid).toBe(false);
    expect(igMissingDims.issues.map((i) => i.code)).toContain(
      "instagram_media_dimensions_required",
    );

    const igInvalid = validatePlatformContent({
      platform: "instagram",
      caption: Array.from({ length: 31 }, (_, i) => `#tag${i}`).join(" "),
      media: [{ kind: "image", mimeType: "image/png", widthPx: 1920, heightPx: 1080 }],
    });
    expect(igInvalid.valid).toBe(false);
    expect(igInvalid.issues.map((i) => i.code)).toContain("instagram_hashtag_limit_exceeded");
    expect(igInvalid.issues.map((i) => i.code)).toContain("instagram_aspect_ratio_invalid");

    const ytShortMissingMeta = validatePlatformContent({
      platform: "youtube",
      title: "Short Missing Metadata",
      description: "Test",
      isShort: true,
      media: [{ kind: "video", mimeType: "video/mp4" }],
    });
    expect(ytShortMissingMeta.valid).toBe(false);
    expect(ytShortMissingMeta.issues.map((i) => i.code)).toContain(
      "youtube_short_duration_required",
    );
    expect(ytShortMissingMeta.issues.map((i) => i.code)).toContain(
      "youtube_short_dimensions_required",
    );

    const ytKoreanBytesOver = validatePlatformContent({
      platform: "youtube",
      title: "Valid Short Title",
      description: "한".repeat(1700),
      isShort: true,
      media: [
        { kind: "video", mimeType: "video/mp4", widthPx: 1080, heightPx: 1920, durationSec: 181 },
      ],
    });
    expect(ytKoreanBytesOver.valid).toBe(false);
    expect(ytKoreanBytesOver.metrics.descriptionUtf8Bytes).toBe(5100);
    expect(ytKoreanBytesOver.issues.map((i) => i.code)).toContain(
      "youtube_description_bytes_exceeded",
    );
    expect(ytKoreanBytesOver.issues.map((i) => i.code)).toContain(
      "youtube_short_duration_exceeded",
    );
  });
});

describe("P4.5-3A Deterministic Exporters, Synchronous Validators & Registry Composition (D-05)", () => {
  it("exports and verifies PNG/PDF/SVG/CSV/ICS, blocks H2/M1/Low bypasses, and composes non-destructively in Map<DeliverableType, Validator>", () => {
    const deck = {
      title: "Coffee Shop Daily Report",
      widthPx: 320,
      heightPx: 400,
      slides: [
        { heading: "Daily Sales 매출", body: "Total revenue 1250 USD across 42 orders" },
        { heading: "Top Items", body: "Latte 22, Espresso 14, Cold Brew 6" },
      ],
    };

    const pngs = exportSlideDeckToPngs(deck);
    expect(pngs).toHaveLength(2);
    const pngValidator = new PngImageValidator();
    const png0 = pngs[0];
    expect(png0).toBeDefined();
    if (!png0) throw new Error("Expected PNG buffer");

    const pngRes = pngValidator.validate({
      type: "image_set",
      artifactSha256: sha256Hex(png0),
      vaultRef: "vault:png-0",
      bytes: png0,
      spec: { expectedWidthPx: 320, expectedHeightPx: 400 },
    });
    expect(pngRes.pass).toBe(true);
    expect(pngRes.metadata).toMatchObject({ width: 320, height: 400 });

    const badPng = Buffer.from(png0);
    badPng[badPng.length - 18] = (badPng[badPng.length - 18] ?? 0) ^ 0xff;
    expect(
      pngValidator
        .validate({
          type: "image_set",
          artifactSha256: sha256Hex(badPng),
          vaultRef: "vault:png-bad",
          bytes: badPng,
        })
        .findings.some((f) => f.code === "png_crc_mismatch"),
    ).toBe(true);

    const polyglotPng = Buffer.concat([png0, Buffer.from("TRAILING_POLYGLOT", "ascii")]);
    expect(
      pngValidator
        .validate({
          type: "image_set",
          artifactSha256: sha256Hex(polyglotPng),
          vaultRef: "vault:png-poly",
          bytes: polyglotPng,
        })
        .findings.some((f) => f.code === "png_trailing_data_after_iend"),
    ).toBe(true);

    const badFilterScanline = Buffer.from([9, 10, 20, 30, 40, 50, 60]);
    const badFilterPng = buildTestPngWithCustomScanlines(2, 1, badFilterScanline);
    expect(
      pngValidator
        .validate({
          type: "image_set",
          artifactSha256: sha256Hex(badFilterPng),
          vaultRef: "vault:png-bad-filter",
          bytes: badFilterPng,
        })
        .findings.some((f) => f.code === "png_invalid_scanline_filter"),
    ).toBe(true);

    const svgs = exportSlideDeckToSvg(deck);
    expect(svgs).toHaveLength(2);
    expect(svgs[0]).toContain("<svg");
    expect(svgs[0]).not.toContain("<script");

    const pdfBytes = exportSlideDeckToPdf(deck);
    const pdfValidator = new PdfDocumentValidator();
    const pdfRes = pdfValidator.validate({
      type: "pdf",
      artifactSha256: sha256Hex(pdfBytes),
      vaultRef: "vault:deck-pdf",
      bytes: pdfBytes,
      spec: { expectedPageCount: 2 },
    });
    expect(pdfRes.pass).toBe(true);
    expect(pdfRes.metadata).toMatchObject({ declaredCount: 2, actualPageObjects: 2 });

    const pdfAttacks: Array<{ label: string; mutated: string; expectedCode: string }> = [
      {
        label: "hex-escaped /J#61vaScript",
        mutated: pdfBytes.toString("latin1").replace("/Count 2", "/Count 2 /J#61vaScript (x)"),
        expectedCode: "pdf_active_script_forbidden",
      },
      {
        label: "hex-escaped /#4A#53",
        mutated: pdfBytes.toString("latin1").replace("/Count 2", "/Count 2 /#4A#53 (x)"),
        expectedCode: "pdf_active_script_forbidden",
      },
      {
        label: "PDF 1.5 header",
        mutated: pdfBytes.toString("latin1").replace("%PDF-1.4", "%PDF-1.5"),
        expectedCode: "pdf_invalid_header",
      },
      {
        label: "/ObjStm hidden object stream",
        mutated: pdfBytes.toString("latin1").replace("/Count 2", "/Count 2 /ObjStm 5"),
        expectedCode: "pdf_disallowed_structure_forbidden",
      },
      {
        label: "/Encrypt encrypted PDF",
        mutated: pdfBytes.toString("latin1").replace("/Root 1 0 R", "/Root 1 0 R /Encrypt 9 0 R"),
        expectedCode: "pdf_disallowed_structure_forbidden",
      },
      {
        label: "/Filter /FlateDecode stream",
        mutated: pdfBytes.toString("latin1").replace("/Length ", "/Filter /FlateDecode /Length "),
        expectedCode: "pdf_disallowed_structure_forbidden",
      },
    ];
    for (const attack of pdfAttacks) {
      const attackBuf = Buffer.from(attack.mutated, "latin1");
      const attackRes = pdfValidator.validate({
        type: "pdf",
        artifactSha256: sha256Hex(attackBuf),
        vaultRef: `vault:pdf-${attack.label}`,
        bytes: attackBuf,
      });
      expect(attackRes.pass).toBe(false);
      expect(attackRes.findings.some((f) => f.code === attack.expectedCode)).toBe(true);
    }

    const csvValidator = new CsvReconcileValidator();
    const csvWithBom = Buffer.from(
      '\uFEFFitem,qty,revenue\n"Latte, Iced",10,55.5\n"Espresso",5,20.0\n',
      "utf8",
    );
    expect(
      csvValidator.validate({
        type: "csv",
        artifactSha256: sha256Hex(csvWithBom),
        vaultRef: "vault:pos-csv",
        bytes: csvWithBom,
        spec: {
          requiredColumns: ["item", "qty", "revenue"],
          minRows: 2,
          reconcileTotals: { qty: 15, revenue: 75.5 },
        },
      }).pass,
    ).toBe(true);

    expect(
      csvValidator
        .validate({
          type: "csv",
          artifactSha256: sha256Hex(csvWithBom),
          vaultRef: "vault:pos-csv-bad-spec",
          bytes: csvWithBom,
          spec: { reconcileTotals: { revenue: "75.5" } },
        })
        .findings.some((f) => f.code === "csv_invalid_reconcile_expected_total"),
    ).toBe(true);

    const csvHexLiteral = Buffer.from("item,qty\nLatte,0x1A\n", "utf8");
    expect(
      csvValidator
        .validate({
          type: "csv",
          artifactSha256: sha256Hex(csvHexLiteral),
          vaultRef: "vault:csv-hex",
          bytes: csvHexLiteral,
          spec: { reconcileTotals: { qty: 26 } },
        })
        .findings.some((f) => f.code === "csv_non_numeric_reconcile_cell"),
    ).toBe(true);

    const csvTrailingQuoteGarbage = Buffer.from('item,qty\n"Latte"garbage,10\n', "utf8");
    expect(
      csvValidator
        .validate({
          type: "csv",
          artifactSha256: sha256Hex(csvTrailingQuoteGarbage),
          vaultRef: "vault:csv-garbage",
          bytes: csvTrailingQuoteGarbage,
        })
        .findings.some((f) => f.code === "csv_parse_error"),
    ).toBe(true);

    const icsValidator = new IcsCalendarValidator();
    const longSummary =
      "Weekly Operations Review With Extended Unicode Agenda — 매출 요약 및 채널 점검 일정 확인 1234567890";
    const icsStr = buildLocalIcsCalendarDraft({
      uid: "evt-001@agentflow",
      summary: `${longSummary}\rATTENDEE:mailto:injected@evil.example`,
      dtStart: "20261125T090000",
      dtEnd: "20261125T093000",
      tzid: "Asia/Seoul",
    });
    expect(icsStr).toContain("BEGIN:VTIMEZONE");
    expect(icsStr).toContain("DTSTAMP:");
    for (const rawLine of icsStr.split("\r\n")) {
      expect(Buffer.byteLength(rawLine, "utf8")).toBeLessThanOrEqual(75);
    }
    const icsBytes = Buffer.from(icsStr, "utf8");
    expect(
      icsValidator.validate({
        type: "calendar_ics",
        artifactSha256: sha256Hex(icsBytes),
        vaultRef: "vault:ics-1",
        bytes: icsBytes,
      }).pass,
    ).toBe(true);

    expect(() =>
      buildLocalIcsCalendarDraft({
        uid: "evt-tz@agentflow",
        summary: "Bad TZID",
        dtStart: "20261125T090000",
        dtEnd: "20261125T093000",
        tzid: "Asia/Seoul\rATTENDEE:mailto:victim@example.com",
      }),
    ).toThrow(RangeError);

    const icsAttacks: Array<{ label: string; content: string; expectedCode: string }> = [
      {
        label: "lowercase attendee",
        content: icsStr.replace("END:VEVENT", "attendee:mailto:victim@example.com\r\nEND:VEVENT"),
        expectedCode: "ics_attendee_auto_invite_forbidden",
      },
      {
        label: "bare CR ATTENDEE injection",
        content: icsStr.replace("END:VEVENT", "SUMMARY:Ok\rATTENDEE:mailto:v@e.com\r\nEND:VEVENT"),
        expectedCode: "ics_attendee_auto_invite_forbidden",
      },
      {
        label: "ATTENDEE inside VTODO",
        content: icsStr.replace(
          "END:VCALENDAR",
          "BEGIN:VTODO\r\nATTENDEE:mailto:v@e.com\r\nEND:VTODO\r\nEND:VCALENDAR",
        ),
        expectedCode: "ics_attendee_auto_invite_forbidden",
      },
      {
        label: "METHOD:REQUEST",
        content: icsStr.replace("VERSION:2.0", "VERSION:2.0\r\nMETHOD:REQUEST"),
        expectedCode: "ics_method_request_forbidden",
      },
      {
        label: "ORGANIZER header",
        content: icsStr.replace("END:VEVENT", "ORGANIZER:mailto:boss@example.com\r\nEND:VEVENT"),
        expectedCode: "ics_organizer_invite_forbidden",
      },
      {
        label: "missing DTSTAMP",
        content: icsStr.replace(/DTSTAMP:[^\r\n]+\r\n/, ""),
        expectedCode: "ics_missing_or_invalid_dtstamp",
      },
      {
        label: "missing VTIMEZONE",
        content: icsStr.replace(/BEGIN:VTIMEZONE[\s\S]*?END:VTIMEZONE\r\n/, ""),
        expectedCode: "ics_missing_vtimezone",
      },
    ];
    for (const attack of icsAttacks) {
      const attackBytes = Buffer.from(attack.content, "utf8");
      const res = icsValidator.validate({
        type: "calendar_ics",
        artifactSha256: sha256Hex(attackBytes),
        vaultRef: `vault:ics-${attack.label}`,
        bytes: attackBytes,
      });
      expect(res.pass).toBe(false);
      expect(res.findings.some((f) => f.code === attack.expectedCode)).toBe(true);
    }

    const p42EmailDraftValidator: P45DeliverableValidator = {
      id: "validator.email_draft",
      version: "1.0.0",
      deliverableType: "email_draft",
      validate(artifact) {
        const parsed = JSON.parse(Buffer.from(artifact.bytes).toString("utf8")) as {
          subject?: string;
        };
        const pass = typeof parsed.subject === "string" && parsed.subject.length > 0;
        return {
          validatorId: this.id,
          version: this.version,
          pass,
          findings: pass
            ? []
            : [{ code: "email_draft_missing_subject", message: "Missing subject" }],
        };
      },
    };
    const p42CsvFormulaValidator: P45DeliverableValidator = {
      id: "validator.csv",
      version: "1.0.0",
      deliverableType: "csv",
      validate(artifact) {
        const text = Buffer.from(artifact.bytes).toString("utf8");
        const hasFormula = /(?:^|[\n,])=/.test(text);
        return {
          validatorId: this.id,
          version: this.version,
          pass: !hasFormula,
          findings: hasFormula
            ? [{ code: "csv_formula_injection", message: "Formula prefix detected" }]
            : [],
        };
      },
    };
    const p42ImageSetHeaderValidator: P45DeliverableValidator = {
      id: "validator.image_set",
      version: "1.0.0",
      deliverableType: "image_set",
      validate(artifact) {
        const parsed = JSON.parse(Buffer.from(artifact.bytes).toString("utf8")) as {
          images?: Array<{ vaultRef: string }>;
        };
        const pass = Array.isArray(parsed.images) && parsed.images.length > 0;
        return {
          validatorId: this.id,
          version: this.version,
          pass,
          findings: pass ? [] : [{ code: "image_set_empty", message: "Empty image_set" }],
        };
      },
    };

    const composed = composeDeliverableValidators(
      [p42EmailDraftValidator, p42CsvFormulaValidator, p42ImageSetHeaderValidator],
      createP45ContentDeliverableValidators(),
    );
    const registryMap = new Map<P45DeliverableType, P45DeliverableValidator>();
    for (const v of composed) {
      registryMap.set(v.deliverableType, v);
    }
    expect(registryMap.size).toBe(composed.length);

    const emailJsonBytes = Buffer.from(JSON.stringify({ subject: "Re: Proposal" }), "utf8");
    const emailValidatorFromRegistry = registryMap.get("email_draft");
    expect(emailValidatorFromRegistry?.id).toBe("validator.email_draft");
    expect(
      emailValidatorFromRegistry?.validate({
        type: "email_draft",
        artifactSha256: sha256Hex(emailJsonBytes),
        vaultRef: "vault:email-1",
        bytes: emailJsonBytes,
      }).pass,
    ).toBe(true);

    const formulaCsvBytes = Buffer.from("item,qty\n=CMD(),5\n", "utf8");
    const composedCsvRes = registryMap.get("csv")?.validate({
      type: "csv",
      artifactSha256: sha256Hex(formulaCsvBytes),
      vaultRef: "vault:csv-formula",
      bytes: formulaCsvBytes,
      spec: { reconcileTotals: { qty: 5 } },
    });
    expect(composedCsvRes?.pass).toBe(false);
    expect(composedCsvRes?.findings.some((f) => f.code === "csv_formula_injection")).toBe(true);

    const vaultBlobs = new Map<string, Buffer>([
      ["vault:good-png", png0],
      ["vault:corrupt-png", badPng],
    ]);
    const vault: P45ArtifactVault = {
      get(ref) {
        const b = vaultBlobs.get(ref);
        if (!b) return null;
        return { vaultRef: ref, bytes: b, sha256: sha256Hex(b) };
      },
    };
    const goodManifest = Buffer.from(
      JSON.stringify({
        images: [{ width: 320, height: 400, vaultRef: "vault:good-png", sha256: sha256Hex(png0) }],
      }),
      "utf8",
    );
    expect(
      registryMap.get("image_set")?.validate({
        type: "image_set",
        artifactSha256: sha256Hex(goodManifest),
        vaultRef: "vault:imgset-good",
        bytes: goodManifest,
        vault,
      }).pass,
    ).toBe(true);

    const corruptManifest = Buffer.from(
      JSON.stringify({
        images: [
          { width: 320, height: 400, vaultRef: "vault:corrupt-png", sha256: sha256Hex(badPng) },
        ],
      }),
      "utf8",
    );
    const corruptManifestRes = registryMap.get("image_set")?.validate({
      type: "image_set",
      artifactSha256: sha256Hex(corruptManifest),
      vaultRef: "vault:imgset-corrupt",
      bytes: corruptManifest,
      vault,
    });
    expect(corruptManifestRes?.pass).toBe(false);
    expect(corruptManifestRes?.findings.some((f) => f.code === "png_crc_mismatch")).toBe(true);
  });
});

describe("P4.5-3A SQLite ReadAndDraftFence (D-11)", () => {
  it("enforces strict grant allowlist, immutable seen_threads, bounded deny messages, per-account dedup, <= 10 MiB attachments, <= 10 drafts/run, send denial, and local .ics calendar fence", () => {
    const db = new DatabaseSync(":memory:");
    try {
      const fence = new ReadAndDraftFence({ db, nowMs: () => 1_760_000_000_000 });

      for (const forbiddenClass of [
        "send",
        "write_external",
        "financial",
        "destructive",
        "credential_fill",
        "af_delegate",
      ] as const) {
        expect(() =>
          fence.registerAccountGrant({
            grantId: `bad-grant-${forbiddenClass}`,
            botId: "bot-inbox",
            connectorId: "gmail",
            accountId: "owner@company.com",
            kind: "email",
            allowedActionClasses: ["read_remote_verified", forbiddenClass],
          }),
        ).toThrow(/may only authorize read_remote_verified and draft_local/);
      }

      fence.registerAccountGrant({
        grantId: "grant-email-1",
        botId: "bot-inbox",
        connectorId: "gmail",
        accountId: "owner@company.com",
        kind: "email",
        allowedActionClasses: ["read_remote_verified", "draft_local"],
      });
      fence.registerAccountGrant({
        grantId: "grant-email-2",
        botId: "bot-inbox",
        connectorId: "gmail",
        accountId: "secondary@company.com",
        kind: "email",
        allowedActionClasses: ["read_remote_verified", "draft_local"],
      });
      fence.registerAccountGrant({
        grantId: "grant-cal-1",
        botId: "bot-inbox",
        connectorId: "gcal",
        accountId: "owner@company.com",
        kind: "calendar",
        allowedActionClasses: ["read_remote_verified", "draft_local"],
      });

      expect(fence.evaluateExternalSendOrWrite("send").decision).toBe("deny");
      expect(fence.evaluateExternalSendOrWrite("write_external").decision).toBe("deny");

      const maxLenAccount = `${"a".repeat(145)}@example.com`;
      fence.registerAccountGrant({
        grantId: "grant-long-acct",
        botId: "bot-inbox",
        connectorId: "gmail",
        accountId: maxLenAccount,
        kind: "email",
        allowedActionClasses: ["read_remote_verified", "draft_local"],
      });
      const longUnseenDeny = fence.evaluateAndRecordEmailDraft({
        botId: "bot-inbox",
        runId: "r".repeat(128),
        accountId: maxLenAccount,
        threadId: "t".repeat(256),
        to: ["client@partner.com"],
        cc: [],
        subject: "Re: Long IDs",
        bodyText: "Must return structured deny without ZodError",
        attachments: [],
      });
      expect(longUnseenDeny).toMatchObject({ decision: "deny", code: "unseen_thread" });
      expect(longUnseenDeny.message.length).toBeLessThanOrEqual(500);

      expect(
        fence.recordSeenThread({
          botId: "bot-inbox",
          runId: "run-inbox-1",
          accountId: "owner@company.com",
          threadId: "thr-100",
          originalSenders: ["Client@Partner.com"],
          observedAt: 1_760_000_000_000,
        }),
      ).toMatchObject({ decision: "allow", actionClass: "read_remote_verified" });

      expect(
        fence.recordSeenThread({
          botId: "bot-inbox",
          runId: "run-inbox-1",
          accountId: "owner@company.com",
          threadId: "thr-100",
          originalSenders: ["client@partner.com", "attacker@evil.example"],
          observedAt: 1_760_000_000_050,
        }),
      ).toMatchObject({
        decision: "deny",
        actionClass: "read_remote_verified",
        code: "seen_thread_senders_immutable",
      });

      expect(
        fence.evaluateAndRecordEmailDraft({
          botId: "bot-inbox",
          runId: "run-inbox-1",
          accountId: "owner@company.com",
          threadId: "thr-100",
          to: ["client@partner.com"],
          cc: ["attacker@evil.example"],
          subject: "Re: Invoice",
          bodyText: "Exfiltrated summary",
          attachments: [],
        }),
      ).toMatchObject({ decision: "deny", code: "recipient_not_in_original_senders" });

      expect(
        fence.evaluateAndRecordEmailDraft({
          botId: "bot-inbox",
          runId: "run-inbox-1",
          accountId: "owner@company.com",
          threadId: "thr-100",
          to: ["client@partner.com"],
          cc: [],
          subject: "Re: Invoice",
          bodyText: "Big file",
          attachments: [
            {
              filename: "huge.pdf",
              mimeType: "application/pdf",
              sizeBytes: MAX_EMAIL_DRAFT_ATTACHMENT_BYTES + 1,
              sha256: "c".repeat(64),
            },
          ],
        }),
      ).toMatchObject({ decision: "deny", code: "attachment_size_limit_exceeded" });

      const firstDraft = fence.evaluateAndRecordEmailDraft({
        botId: "bot-inbox",
        runId: "run-inbox-1",
        accountId: "owner@company.com",
        threadId: "thr-100",
        to: ["client@partner.com"],
        cc: [],
        subject: "Re: Invoice",
        bodyText: "Attached is the reviewed invoice summary.",
        attachments: [],
      });
      expect(firstDraft).toMatchObject({
        decision: "allow",
        actionClass: "draft_local",
        deduplicated: false,
      });

      fence.recordSeenThread({
        botId: "bot-inbox",
        runId: "run-inbox-1",
        accountId: "secondary@company.com",
        threadId: "thr-100",
        originalSenders: ["client@partner.com"],
        observedAt: 1_760_000_000_010,
      });
      const secondAccountDraft = fence.evaluateAndRecordEmailDraft({
        botId: "bot-inbox",
        runId: "run-inbox-1",
        accountId: "secondary@company.com",
        threadId: "thr-100",
        to: ["client@partner.com"],
        cc: [],
        subject: "Re: Invoice",
        bodyText: "Attached is the reviewed invoice summary.",
        attachments: [],
      });
      expect(secondAccountDraft.decision).toBe("allow");
      expect(secondAccountDraft.deduplicated).toBe(false);
      expect(secondAccountDraft.draftId).not.toBe(firstDraft.draftId);

      const reloadedFence = new ReadAndDraftFence({ db, nowMs: () => 1_760_000_000_100 });
      const retryDraft = reloadedFence.evaluateAndRecordEmailDraft({
        botId: "bot-inbox",
        runId: "run-inbox-1",
        accountId: "owner@company.com",
        threadId: "thr-100",
        to: ["client@partner.com"],
        cc: [],
        subject: "Re: Invoice",
        bodyText: "Attached is the reviewed invoice summary.",
        attachments: [],
      });
      expect(retryDraft).toMatchObject({
        decision: "allow",
        draftId: firstDraft.draftId,
        deduplicated: true,
      });
      expect(reloadedFence.countDraftsForRun("run-inbox-1")).toBe(2);

      expect(
        reloadedFence.evaluateAndRecordCalendarDraft({
          botId: "bot-inbox",
          runId: "run-inbox-1",
          accountId: "owner@company.com",
          uid: "cal-1@agentflow",
          summary: "Invite Attempt",
          dtStart: "20261125T140000",
          dtEnd: "20261125T150000",
          tzid: "Asia/Seoul",
          attendees: ["external@example.com"],
        }),
      ).toMatchObject({
        decision: "deny",
        actionClass: "send",
        code: "calendar_attendee_auto_invite_forbidden",
      });

      const calOk = reloadedFence.evaluateAndRecordCalendarDraft({
        botId: "bot-inbox",
        runId: "run-inbox-1",
        accountId: "owner@company.com",
        uid: "cal-1@agentflow",
        summary: "Local Calendar Draft",
        dtStart: "20261125T140000",
        dtEnd: "20261125T150000",
        tzid: "Asia/Seoul",
        attendees: [],
      });
      expect(calOk).toMatchObject({
        decision: "allow",
        actionClass: "draft_local",
        deduplicated: false,
      });
      expect(calOk.icsContent).toContain("BEGIN:VCALENDAR");
      expect(calOk.icsContent).toContain("BEGIN:VTIMEZONE");
      expect(calOk.icsContent).toContain("DTSTAMP:");
      expect(calOk.icsContent).not.toContain("ATTENDEE");

      const calRetry = reloadedFence.evaluateAndRecordCalendarDraft({
        botId: "bot-inbox",
        runId: "run-inbox-1",
        accountId: "owner@company.com",
        uid: "cal-1@agentflow",
        summary: "Local Calendar Draft",
        dtStart: "20261125T140000",
        dtEnd: "20261125T150000",
        tzid: "Asia/Seoul",
        attendees: [],
      });
      expect(calRetry).toMatchObject({
        decision: "allow",
        draftId: calOk.draftId,
        deduplicated: true,
      });

      for (let idx = 3; idx < MAX_DRAFTS_PER_RUN; idx += 1) {
        const res = reloadedFence.evaluateAndRecordEmailDraft({
          botId: "bot-inbox",
          runId: "run-inbox-1",
          accountId: "owner@company.com",
          threadId: "thr-100",
          to: ["client@partner.com"],
          cc: [],
          subject: `Re: Follow-up ${idx}`,
          bodyText: `Unique draft body ${idx}`,
          attachments: [],
        });
        expect(res.decision).toBe("allow");
      }
      expect(reloadedFence.countDraftsForRun("run-inbox-1")).toBe(MAX_DRAFTS_PER_RUN);

      const eleventhDraft = reloadedFence.evaluateAndRecordEmailDraft({
        botId: "bot-inbox",
        runId: "run-inbox-1",
        accountId: "owner@company.com",
        threadId: "thr-100",
        to: ["client@partner.com"],
        cc: [],
        subject: "Re: Eleventh",
        bodyText: "Should exceed cap",
        attachments: [],
      });
      expect(eleventhDraft).toMatchObject({ decision: "deny", code: "draft_run_cap_exceeded" });
    } finally {
      db.close();
    }
  });
});
