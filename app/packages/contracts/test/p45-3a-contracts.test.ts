import { describe, expect, it } from "vitest";
import { AF_DELEGATION_REQUEST_ID_NAMESPACE, BotRecordSchema } from "../src/bots";
import {
  BrandDictionarySchema,
  CalendarDraftRequestSchema,
  ConnectorDraftGrantSchema,
  EmailDraftRequestSchema,
  ExternalEffectKeyInputSchema,
  ExternalEffectRecordSchema,
  MAX_BRAND_DICTIONARY_ENTRIES,
  P45_CANONICAL_ACTION_CLASSES,
  P45_PLATFORM_VALIDATOR_IDS,
  P45ActionClassSchema,
  PlatformContentPayloadSchema,
  PlatformValidatorIdSchema,
  SlideDeckSpecSchema,
  THREADS_RULE_TABLE_DATA,
} from "../src/p45-content-media";

describe("P4.5-3A Content, Media & Draft Fence Contracts", () => {
  it("enforces the exact 12 canonical ActionClass values, 5 closed PlatformValidatorId values, and rejects invented classes", () => {
    expect(P45_CANONICAL_ACTION_CLASSES).toHaveLength(12);
    for (const actionClass of P45_CANONICAL_ACTION_CLASSES) {
      expect(P45ActionClassSchema.safeParse(actionClass).success).toBe(true);
    }
    expect(P45ActionClassSchema.safeParse("draft_create").success).toBe(false);
    expect(P45ActionClassSchema.safeParse("other").success).toBe(false);
    expect(P45ActionClassSchema.safeParse("calendar_invite").success).toBe(false);

    expect(P45_PLATFORM_VALIDATOR_IDS).toEqual([
      "x_thread",
      "linkedin",
      "instagram_carousel",
      "youtube_shorts",
      "blog_article",
    ]);
    for (const id of P45_PLATFORM_VALIDATOR_IDS) {
      expect(PlatformValidatorIdSchema.safeParse(id).success).toBe(true);
    }
    expect(PlatformValidatorIdSchema.safeParse("threads").success).toBe(false);
    expect(THREADS_RULE_TABLE_DATA).toEqual({
      platform: "threads",
      maxBodyChars: 500,
      carouselMinItems: 2,
      carouselMaxItems: 20,
      maxTextAttachmentChars: 10_000,
    });
    expect(MAX_BRAND_DICTIONARY_ENTRIES).toBe(2_000);
    expect(
      BrandDictionarySchema.safeParse({
        dictSha256: "a".repeat(64),
        forbiddenTerms: Array.from({ length: 2_001 }, (_, i) => `term-${i}`),
      }).success,
    ).toBe(false);
  });

  it("validates strict external effect, platform content, slide deck, and draft fence schemas", () => {
    const sha = "a".repeat(64);
    expect(
      ExternalEffectKeyInputSchema.safeParse({
        accountId: "acct-x-1",
        targetChannelOrRecipient: "@agentflow",
        approvedIntentSha256: sha,
        artifactSha256: "b".repeat(64),
      }).success,
    ).toBe(true);

    expect(
      ExternalEffectRecordSchema.safeParse({
        effectId: sha,
        botId: "bot-content",
        runId: "run-1",
        slotIndex: 8,
        kind: "post",
        state: "reserved",
        accountId: "acct-1",
        targetChannelOrRecipient: "@handle",
        approvedIntentSha256: sha,
        artifactSha256: sha,
        estimatedCostMicros: 100,
        pendingCostMicros: 100,
        confirmedCostMicros: 0,
        remoteJobId: null,
        remoteReceiptId: null,
        updatedAt: 1000,
      }).success,
    ).toBe(false);

    expect(
      PlatformContentPayloadSchema.safeParse({
        platform: "youtube",
        title: "Demo Short",
        description: "Short clip",
        isShort: true,
        media: [
          { kind: "video", mimeType: "video/mp4", widthPx: 1080, heightPx: 1920, durationSec: 45 },
        ],
      }).success,
    ).toBe(true);

    expect(
      SlideDeckSpecSchema.safeParse({
        title: "Q4 Launch",
        slides: [{ heading: "Overview", body: "Key highlights" }],
      }).success,
    ).toBe(true);

    expect(
      SlideDeckSpecSchema.safeParse({
        title: "Empty",
        slides: [],
      }).success,
    ).toBe(false);

    expect(
      ConnectorDraftGrantSchema.safeParse({
        grantId: "g-1",
        botId: "bot-inbox",
        connectorId: "gmail",
        accountId: "alice@example.com",
        kind: "email",
        allowedActionClasses: ["read_remote_verified", "draft_local"],
      }).success,
    ).toBe(true);

    expect(
      EmailDraftRequestSchema.safeParse({
        botId: "bot-inbox",
        runId: "run-1",
        accountId: "alice@example.com",
        threadId: "thr-1",
        to: ["bob@example.com"],
        subject: "Re: Proposal",
        bodyText: "Thanks!",
      }).success,
    ).toBe(true);

    expect(
      CalendarDraftRequestSchema.safeParse({
        botId: "bot-inbox",
        runId: "run-1",
        accountId: "alice@example.com",
        uid: "evt-1@agentflow",
        summary: "Design Sync",
        dtStart: "20261125T090000",
        dtEnd: "20261125T100000",
        tzid: "Asia/Seoul",
      }).success,
    ).toBe(true);

    expect(
      CalendarDraftRequestSchema.safeParse({
        botId: "bot-inbox",
        runId: "run-1",
        accountId: "alice@example.com",
        uid: "evt-2@agentflow",
        summary: "Header Injection",
        dtStart: "20261125T090000",
        dtEnd: "20261125T100000",
        tzid: "Asia/Seoul\rATTENDEE:mailto:victim@example.com",
      }).success,
    ).toBe(false);

    expect(AF_DELEGATION_REQUEST_ID_NAMESPACE).toBe("7c9e6679-7425-40de-944b-e07fc1f90ae7");
    expect(
      BotRecordSchema.safeParse({
        botId: "bot-unbound",
        slug: "bot-unbound",
        displayName: "Unbound Pack Bot",
        kind: "specialist",
        role: "Unbound newly installed pack",
        soulSha256: sha,
        autonomyLevel: 0,
        execTier: 1,
        bindingId: null,
        policyEpoch: 1,
        state: "paused",
        parentBotId: null,
        expiresAt: null,
        createdAt: 1000,
        updatedAt: 1000,
      }).success,
    ).toBe(true);
    expect(
      BotRecordSchema.safeParse({
        botId: "bot-empty-binding",
        slug: "bot-empty-binding",
        displayName: "Bad Binding",
        kind: "specialist",
        role: "Empty string binding must fail",
        soulSha256: sha,
        autonomyLevel: 0,
        execTier: 1,
        bindingId: "",
        policyEpoch: 1,
        state: "paused",
        parentBotId: null,
        expiresAt: null,
        createdAt: 1000,
        updatedAt: 1000,
      }).success,
    ).toBe(false);
  });
});
