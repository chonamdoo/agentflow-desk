import { describe, expect, it } from "vitest";
import { AccountQuotaSnapshot, AccountUsageMeta, CreateProviderAccountRequest } from "../src/index";

describe("provider-accounts and quota failover contracts", () => {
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
