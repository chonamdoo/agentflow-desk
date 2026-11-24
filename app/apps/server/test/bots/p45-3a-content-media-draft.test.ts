import { createHash } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { describe, expect, it } from "vitest";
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

describe("P4.5-3A Cross-Run MediaSlotLedger & MediaRecovery (D-12)", () => {
  it("enforces cross-run external_effect_id idempotency, pending_cost_micros ceiling, slot caps, SAVEPOINT nesting, and zero auto-repost on uncertain crash/restore", async () => {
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

      const recovery = new MediaRecovery(ledger);
      const afterCrash = await recovery.reconcileInFlightEffects({
        botId: "bot-studio",
        readbackPort: {
          async queryEffectStatus() {
            throw new Error("network timeout");
          },
        },
      });
      expect(afterCrash.autoRepostedCount).toBe(0);
      expect(afterCrash.heldUncertainIds).toEqual([expectedId]);
      expect(afterCrash.needsYouCards).toHaveLength(1);
      expect(afterCrash.needsYouCards[0]?.autoRepostAllowed).toBe(false);
      expect(ledger.getEffect(expectedId)?.state).toBe("uncertain");
      expect(ledger.getBudgetUsage("bot-studio").pendingCostMicros).toBe(600_000);

      const postRestore = recovery.reconcileAfterRestore({ botId: "bot-studio" });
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

      const resolved = await recovery.reconcileInFlightEffects({
        botId: "bot-studio",
        readbackPort: {
          async queryEffectStatus(q) {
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

      db.exec("BEGIN IMMEDIATE");
      try {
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
    } finally {
      db.close();
    }
  });
});

describe("P4.5-3A 5-Platform Content Validators (D-12)", () => {
  it("enforces exact rules for X, Threads, LinkedIn, Instagram, and YouTube (incl. UTF-8 byte description & Shorts)", () => {
    const longUrl = ["https:", "", "example.com", "very", "long", "path", "a".repeat(80)].join("/");
    expect(computeXWeightedLength(`Check ${longUrl}`)).toBe(6 + 23);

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

    const igInvalid = validatePlatformContent({
      platform: "instagram",
      caption: Array.from({ length: 31 }, (_, i) => `#tag${i}`).join(" "),
      media: [{ kind: "image", mimeType: "image/png", widthPx: 1920, heightPx: 1080 }],
    });
    expect(igInvalid.valid).toBe(false);
    expect(igInvalid.issues.map((i) => i.code)).toContain("instagram_hashtag_limit_exceeded");
    expect(igInvalid.issues.map((i) => i.code)).toContain("instagram_aspect_ratio_invalid");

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

describe("P4.5-3A Deterministic Exporters & Synchronous DeliverableValidators (D-05)", () => {
  it("exports real PNG, multi-page PDF, SVG, CSV, and ICS artifacts and verifies them with independent byte-level decoders", () => {
    const deck = {
      title: "Coffee Shop Daily Report",
      widthPx: 320,
      heightPx: 400,
      slides: [
        { heading: "Daily Sales", body: "Total revenue 1250 USD across 42 orders" },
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
    const badPngRes = pngValidator.validate({
      type: "image_set",
      artifactSha256: sha256Hex(badPng),
      vaultRef: "vault:png-bad",
      bytes: badPng,
    });
    expect(badPngRes.pass).toBe(false);
    expect(badPngRes.findings.some((f) => f.code === "png_crc_mismatch")).toBe(true);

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

    const poisonedPdf = Buffer.from(
      pdfBytes.toString("latin1").replace("/Count 2", "/Count 2 /JavaScript (alert(1))"),
      "latin1",
    );
    const poisonedPdfRes = pdfValidator.validate({
      type: "pdf",
      artifactSha256: sha256Hex(poisonedPdf),
      vaultRef: "vault:pdf-bad",
      bytes: poisonedPdf,
    });
    expect(poisonedPdfRes.pass).toBe(false);
    expect(poisonedPdfRes.findings.some((f) => f.code === "pdf_active_script_forbidden")).toBe(
      true,
    );

    const csvValidator = new CsvReconcileValidator();
    const csvBytes = Buffer.from(
      'item,qty,revenue\n"Latte, Iced",10,55.5\n"Espresso",5,20.0\n',
      "utf8",
    );
    expect(
      csvValidator.validate({
        type: "csv",
        artifactSha256: sha256Hex(csvBytes),
        vaultRef: "vault:pos-csv",
        bytes: csvBytes,
        spec: {
          requiredColumns: ["item", "qty", "revenue"],
          minRows: 2,
          reconcileTotals: { qty: 15, revenue: 75.5 },
        },
      }).pass,
    ).toBe(true);

    expect(
      csvValidator.validate({
        type: "csv",
        artifactSha256: sha256Hex(csvBytes),
        vaultRef: "vault:pos-csv",
        bytes: csvBytes,
        spec: { reconcileTotals: { revenue: 999 } },
      }).pass,
    ).toBe(false);

    const icsValidator = new IcsCalendarValidator();
    const icsStr = buildLocalIcsCalendarDraft({
      uid: "evt-001@agentflow",
      summary: "Weekly Ops Review",
      dtStart: "20261125T090000",
      dtEnd: "20261125T093000",
      tzid: "Asia/Seoul",
    });
    const icsBytes = Buffer.from(icsStr, "utf8");
    expect(
      icsValidator.validate({
        type: "email_draft",
        artifactSha256: sha256Hex(icsBytes),
        vaultRef: "vault:ics-1",
        bytes: icsBytes,
      }).pass,
    ).toBe(true);

    const icsWithAttendee = Buffer.from(
      icsStr.replace("END:VEVENT", "ATTENDEE:mailto:victim@example.com\r\nEND:VEVENT"),
      "utf8",
    );
    const attendeeRes = icsValidator.validate({
      type: "email_draft",
      artifactSha256: sha256Hex(icsWithAttendee),
      vaultRef: "vault:ics-bad",
      bytes: icsWithAttendee,
    });
    expect(attendeeRes.pass).toBe(false);
    expect(attendeeRes.findings.some((f) => f.code === "ics_attendee_auto_invite_forbidden")).toBe(
      true,
    );

    const existingDefaults = [{ id: "p42.default-csv" }];
    const composed = composeDeliverableValidators(
      existingDefaults,
      createP45ContentDeliverableValidators(),
    );
    expect(composed.map((v) => v.id)).toEqual([
      "p42.default-csv",
      "p45.png-decoder",
      "p45.pdf-decoder",
      "p45.csv-reconcile",
      "p45.ics-calendar",
    ]);
  });
});

describe("P4.5-3A SQLite ReadAndDraftFence (D-11)", () => {
  it("enforces accountId grants, seen_threads, originalSender subset, attachment <= 10 MiB, <= 10 drafts/run, idempotent dedup, send denial, and local .ics calendar fence", () => {
    const db = new DatabaseSync(":memory:");
    try {
      const fence = new ReadAndDraftFence({ db, nowMs: () => 1_760_000_000_000 });

      expect(() =>
        fence.registerAccountGrant({
          grantId: "bad-grant",
          botId: "bot-inbox",
          connectorId: "gmail",
          accountId: "owner@company.com",
          kind: "email",
          allowedActionClasses: ["read_remote_verified", "send"],
        }),
      ).toThrow(/cannot authorize send/);

      fence.registerAccountGrant({
        grantId: "grant-email-1",
        botId: "bot-inbox",
        connectorId: "gmail",
        accountId: "owner@company.com",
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

      expect(
        fence.evaluateAndRecordEmailDraft({
          botId: "bot-inbox",
          runId: "run-inbox-1",
          accountId: "owner@company.com",
          threadId: "thr-unseen",
          to: ["client@partner.com"],
          cc: [],
          subject: "Re: Invoice",
          bodyText: "Draft text",
          attachments: [],
        }),
      ).toMatchObject({ decision: "deny", code: "unseen_thread", actionClass: "draft_local" });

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
      expect(reloadedFence.countDraftsForRun("run-inbox-1")).toBe(1);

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
      expect(calOk.icsContent).not.toContain("ATTENDEE");

      for (let idx = 2; idx < MAX_DRAFTS_PER_RUN; idx += 1) {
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
