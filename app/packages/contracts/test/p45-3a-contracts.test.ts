import { describe, expect, it } from "vitest";
import { AF_DELEGATION_REQUEST_ID_NAMESPACE, BotRecordSchema } from "../src/bots";
import {
  CalendarDraftRequestSchema,
  ConnectorDraftGrantSchema,
  EmailDraftRequestSchema,
  ExternalEffectKeyInputSchema,
  ExternalEffectRecordSchema,
  PlatformContentPayloadSchema,
  SlideDeckSpecSchema,
} from "../src/p45-content-media";

describe("P4.5-3A Content, Media & Draft Fence Contracts", () => {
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
