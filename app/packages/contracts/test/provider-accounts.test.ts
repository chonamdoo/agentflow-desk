import { describe, expect, it } from "vitest";
import {
  AccountQuotaSnapshot,
  AccountUsageMeta,
  CreateProviderAccountRequest,
  EventEnvelope,
  OwnerAutoRotatePolicy,
  ProviderAccountsListResponse,
  supportsProviderMultiAccount,
} from "../src/index";

describe("provider-accounts and quota failover contracts", () => {
  it("reads the owner auto-rotate policy strictly and never promotes the legacy flag", () => {
    const off = { ownerAutoRotate: false, proactiveSwitchRemainingPct: null };
    expect(OwnerAutoRotatePolicy.parse({})).toEqual(off);
    expect(OwnerAutoRotatePolicy.parse({ autoSwitchOnLimit: true })).toEqual(off);
    expect(OwnerAutoRotatePolicy.parse({ ownerAutoRotate: "true" })).toEqual(off);
    for (const [wire, read] of [
      [1, 1],
      [50, 50],
      [0, null],
      [51, null],
      [12.5, null],
      ["15", null],
      [null, null],
    ]) {
      expect(
        OwnerAutoRotatePolicy.parse({ ownerAutoRotate: true, proactiveSwitchRemainingPct: wire }),
      ).toEqual({ ownerAutoRotate: true, proactiveSwitchRemainingPct: read });
    }
  });

  it("keeps the served account capabilities of a provider it has never heard of", () => {
    const list = ProviderAccountsListResponse.parse({
      accounts: [],
      hostKind: "local_mac",
      isBOff: false,
      accountCapabilitiesByProvider: {
        fourth_cli: { officialLogin: true, identityVerification: true, isolatedMultiProfile: true },
        other: { officialLogin: true },
      },
    });
    const served = Object.entries(list.accountCapabilitiesByProvider ?? {});
    expect(served.map(([id, caps]) => [id, supportsProviderMultiAccount(caps)])).toEqual([
      ["fourth_cli", true],
      ["other", false],
    ]);
  });

  it("accepts the failover event the server really sends", () => {
    const event = {
      seq: 9,
      sessionId: null,
      ts: "2026-12-28T00:00:00.000Z",
      type: "provider.failover",
      payload: {
        scope: "session",
        reason: "usage_limit_reached",
        from: { provider: "claude", accountId: "acc-work", accountLabel: "업무 계정", model: null },
        to: { provider: "claude", accountId: null, accountLabel: null, model: null },
        resetsAt: null,
        targetId: "s-1",
        projectId: null,
        title: "title",
        body: "body",
      },
    };
    expect(EventEnvelope.safeParse(event).success).toBe(true);
    const exhausted = { ...event.payload, reason: "all_exhausted", to: null };
    for (const resetsAt of [null, "2026-12-28T05:00:00Z", "5pm (UTC)", "Apr 1 at 3pm (UTC)"]) {
      const payload = { ...exhausted, resetsAt };
      expect(EventEnvelope.safeParse({ ...event, payload }).success).toBe(true);
    }
  });

  it("validates CreateProviderAccountRequest apiKey rules", () => {
    expect(() =>
      CreateProviderAccountRequest.parse({
        providerKind: "claude",
        label: "Claude API",
        authMode: "api_key",
      }),
    ).toThrow();

    expect(() =>
      CreateProviderAccountRequest.parse({
        providerKind: "claude",
        label: "Claude Work",
        authMode: "subscription_cli",
        apiKey: "sk-ant-123",
      }),
    ).toThrow();

    const okApi = CreateProviderAccountRequest.parse({
      providerKind: "claude",
      label: "Claude API",
      authMode: "api_key",
      apiKey: "sk-ant-test-key",
    });
    expect(okApi.authMode).toBe("api_key");
  });

  it("parses legacy and paired limiting-window fields on AccountUsageMeta and AccountQuotaSnapshot", () => {
    const legacyMeta = AccountUsageMeta.parse({
      dataSource: "official_cli",
      fetchedAt: "2026-12-22T10:00:00Z",
      resetsAt: "2026-12-25T09:00:00Z",
      validity: "fresh",
    });
    expect(legacyMeta.limitingWindowId).toBeUndefined();

    const extendedMeta = AccountUsageMeta.parse({
      dataSource: "official_cli",
      fetchedAt: "2026-12-22T10:00:00Z",
      resetsAt: "2026-12-25T09:00:00Z",
      validity: "fresh",
      limitingWindowId: "weekly",
      limitingRemainingPercent: 10.25,
      limitingResetsAt: "2026-12-25T09:00:00Z",
      limitingUsedPercentAt: "2026-12-22T09:59:45Z",
      earliestResetsAt: "2026-12-22T15:00:00Z",
      authGeneration: 2,
    });
    expect(extendedMeta.limitingRemainingPercent).toBe(10.25);

    expect(
      AccountUsageMeta.safeParse({
        dataSource: "official_cli",
        validity: "fresh",
        limitingWindowId: "weekly",
        limitingRemainingPercent: null,
      }).success,
    ).toBe(false);

    const legacySnapshot = AccountQuotaSnapshot.parse({
      windows: [],
      worstRemainingPercent: null,
      status: "unknown",
      resetsAt: null,
    });
    expect(legacySnapshot.limitingWindowId).toBeUndefined();

    for (const status of [
      "ok",
      "warning",
      "limited",
      "restricted",
      "stale",
      "expired",
      "unknown",
      "manual_only",
    ] as const) {
      const snapshot = AccountQuotaSnapshot.parse({
        windows: [],
        worstRemainingPercent: 0,
        status,
        resetsAt: "2026-12-22T18:00:00Z",
        limitingWindowId: "5h",
        limitingRemainingPercent: 0,
        limitingResetsAt: "2026-12-22T18:00:00Z",
        limitingUsedPercentAt: "2026-12-22T17:42:00Z",
        earliestResetsAt: "2026-12-22T18:00:00Z",
        authGeneration: 1,
      });
      expect(snapshot.status).toBe(status);
      expect(snapshot.limitingRemainingPercent).toBe(0);
    }

    expect(
      AccountQuotaSnapshot.safeParse({
        windows: [],
        worstRemainingPercent: 40,
        status: "ok",
        resetsAt: "2026-12-22T18:00:00Z",
        limitingWindowId: null,
        limitingRemainingPercent: 40,
      }).success,
    ).toBe(false);
  });
});
