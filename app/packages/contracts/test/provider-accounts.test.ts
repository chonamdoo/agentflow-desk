import { describe, expect, it } from "vitest";
import {
  AccountAuthState,
  AccountQuotaSnapshot,
  AccountUsageMeta,
  CreateProviderAccountRequest,
  EventEnvelope,
  ModelRef,
  ProviderAccount,
  ProviderAccountId,
  ProviderFailoverPayload,
  RouteSpec,
  Settings,
} from "../src/index";

describe("provider-accounts and quota failover contracts", () => {
  it("parses legacy Settings and ModelRef backward-compatibly", () => {
    const legacyRef = ModelRef.parse({ provider: "claude", model: "claude-sonnet-4-6" });
    expect(legacyRef.accountId).toBeUndefined();

    const parsedSettings = Settings.parse({});
    expect(parsedSettings.providers.autoSwitchOnLimit).toBe(false);
    expect(parsedSettings.providers.autoFailoverScopes).toEqual({
      bots: true,
      sessions: true,
    });
    expect(parsedSettings.providers.failoverCooldownMs).toBe(30 * 60_000);
    expect("failoverChain" in parsedSettings.providers).toBe(false);
    expect("returnOnReset" in parsedSettings.providers).toBe(false);

    const legacyParsed = Settings.parse({
      providers: {
        failoverChain: [{ provider: "claude", model: "claude-sonnet-4-6" }],
        returnOnReset: false,
        autoFailoverScopes: {
          roles: false,
          bots: false,
          sessions: true,
          afPreStart: false,
        },
      },
    });
    expect(legacyParsed.providers.autoFailoverScopes).toEqual({
      bots: false,
      sessions: true,
    });
    expect("failoverChain" in legacyParsed.providers).toBe(false);
    expect("returnOnReset" in legacyParsed.providers).toBe(false);
    expect("roles" in legacyParsed.providers.autoFailoverScopes).toBe(false);
    expect("afPreStart" in legacyParsed.providers.autoFailoverScopes).toBe(false);
  });

  it("accepts up to 6 fallback entries on RouteSpec and providers.fallbacks", () => {
    const refs = Array.from({ length: 6 }, (_, i) => ({
      provider: i % 2 === 0 ? "claude" : "codex",
      model: `model-${i}`,
      accountId: i % 2 === 0 ? `acct_01abc${i}` : `default:codex`,
    }));
    const spec = RouteSpec.parse({
      provider: "auto",
      fallback: refs,
    });
    expect(spec.fallback).toHaveLength(6);

    const settings = Settings.parse({
      providers: { fallbacks: { orchestrator: refs } },
    });
    expect(settings.providers.fallbacks.orchestrator).toHaveLength(6);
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

  it("validates ProviderAccount and provider.failover event payloads", () => {
    expect(AccountAuthState.parse("not_connected")).toBe("not_connected");
    const id = ProviderAccountId.parse("default:claude");
    const account = ProviderAccount.parse({
      id,
      providerKind: "claude",
      label: "Claude (기본)",
      authMode: "subscription_cli",
      profileIsolation: "host_default",
      profileDir: null,
      vaultSecretRef: null,
      endpointUrl: null,
      enabled: true,
      priority: 0,
      defaultModel: null,
      defaultEffort: null,
      createdAt: "2026-11-27T00:00:00.000Z",
      updatedAt: "2026-11-27T00:00:00.000Z",
      archivedAt: null,
    });
    expect(account.id).toBe("default:claude");

    const failover = ProviderFailoverPayload.parse({
      scope: "bot",
      reason: "usage_limit",
      from: {
        provider: "claude",
        accountId: "default:claude",
        accountLabel: "Claude 개인",
        model: "claude-opus-4-6",
      },
      to: {
        provider: "claude",
        accountId: "acct_work01",
        accountLabel: "Claude 회사",
        model: "claude-opus-4-6",
      },
      resetsAt: "2026-11-27T09:00:00.000Z",
      targetId: "bot-1",
      projectId: null,
    });
    const env = EventEnvelope.parse({
      seq: 1,
      ts: "2026-11-27T00:00:00.000Z",
      sessionId: null,
      type: "provider.failover",
      payload: failover,
    });
    expect(env.type).toBe("provider.failover");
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
