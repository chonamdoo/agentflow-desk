import { afterEach, describe, expect, it, vi } from "vitest";
import {
  fetchOriginRunnerStatus,
  httpDiagnosticsApi,
  sanitizeActiveEnvResponse,
} from "@/lib/api/diagnostics-api";
import { ApiRequestError, createFetcher } from "@/lib/api/http";
import { useConnectionStore } from "@/stores/connection";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function makeContract(id: string) {
  return {
    id,
    aliases: [`${id}-cli`],
    class: "official_cli",
    enabled: true,
    disabled: false,
    invariantsValid: true,
    chatTurnAllowed: true,
    supportsChatTurns: true,
    readOnlySupported: true,
    auth: {
      allowsCliLogin: true,
      allowsApiKey: true,
      allowsUnauthenticatedLocal: false,
      allowsCredentialForwarding: false,
      requiresTlsForRemoteCredentials: true,
      forbidsTcpOnlyProbe: true,
    },
    modelEffort: {
      supportsReasoningEffort: true,
      forbidsImplicitSubstitution: true,
    },
    context: {
      supportsCompactionReporting: true,
      supportsResponseStylePresets: true,
      unknownUsageDistinctFromZero: true,
    },
    events: {
      supportsTurnStream: true,
      forbidsCompletionSpoofing: true,
    },
    checklist: {
      liveTodoStream: true,
      checklistIsCompletionTruth: false,
    },
    delegation: {
      afCodingDelegation: true,
      liveSubagentStream: true,
      parentOwnershipEnforced: true,
      childCannotEscalateParent: true,
    },
    cancelRecovery: {
      supportsTurnCancel: true,
      supportsIsolatedResume: true,
      disabledProviderForbidsResume: true,
    },
    usage: {
      unknownDistinctFromZero: true,
      deduplicatesReplayedEvents: true,
    },
    skillDelivery: {
      transport: "host",
      hostBodyAndEventVerified: true,
      supported: true,
    },
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("diagnostics-api", () => {
  it("sanitizes GET /api/provider-accounts/active-env at the API boundary without exposing agyHome or env", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      expect(url).toBe(
        "http://127.0.0.1:4318/api/provider-accounts/active-env?provider=agy&accountId=acct-1",
      );
      return jsonResponse({
        provider: "agy",
        accountId: "acct-1",
        agyHome: "/Users/secret/.agy/isolated",
        env: {
          AGY_HOME: "/Users/secret/.agy/isolated",
          SECRET_TOKEN: "super-secret-value-12345",
        },
        legacyFallbackUsed: false,
      });
    });
    vi.stubGlobal("fetch", fetchMock);

    const api = httpDiagnosticsApi(
      createFetcher("http://127.0.0.1:4318"),
      "http://127.0.0.1:4318",
      async () => ({
        ok: true,
        expiresInSec: 60,
        expiresAt: new Date(Date.now() + 60_000).toISOString(),
        latencyMs: 5,
      }),
    );

    const summary = await api.getActiveEnvSummary({ provider: "agy", accountId: "acct-1" });
    expect(summary).toEqual({
      provider: "agy",
      accountMatched: true,
      isolatedHomeConfigured: true,
      environmentEntryCount: 2,
      legacyFallbackUsed: false,
    });
    const serialized = JSON.stringify(summary);
    expect(serialized).not.toContain("/Users/secret");
    expect(serialized).not.toContain("super-secret-value-12345");
    expect(serialized).not.toContain("SECRET_TOKEN");
    expect(serialized).not.toContain("AGY_HOME");
  });

  it("handles non-agy provider with null agyHome and empty env", () => {
    const summary = sanitizeActiveEnvResponse({
      provider: "claude",
      accountId: null,
      agyHome: null,
      env: {},
      legacyFallbackUsed: false,
    });
    expect(summary).toEqual({
      provider: "claude",
      accountMatched: false,
      isolatedHomeConfigured: false,
      environmentEntryCount: 0,
      legacyFallbackUsed: false,
    });
  });

  it("throws generic invalid_active_env without leaking env key names on malformed payload", () => {
    let caught: unknown;
    try {
      sanitizeActiveEnvResponse({
        provider: "agy",
        accountId: "acct-1",
        agyHome: "/tmp/home",
        env: { TOP_SECRET_KEY_NAME: 12345 },
        legacyFallbackUsed: false,
      });
    } catch (err) {
      caught = err;
    }
    expect(caught).toBeInstanceOf(ApiRequestError);
    expect((caught as ApiRequestError).code).toBe("invalid_active_env");
    expect((caught as ApiRequestError).message).not.toContain("TOP_SECRET_KEY_NAME");
  });

  it("validates GET /api/providers/contracts full schema", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      expect(String(input)).toBe("http://127.0.0.1:4318/api/providers/contracts");
      return jsonResponse({
        contracts: [makeContract("claude"), makeContract("agy")],
        knownProviderIds: ["claude", "codex", "agy"],
        defaultSkillTransport: "host",
      });
    });
    vi.stubGlobal("fetch", fetchMock);

    const api = httpDiagnosticsApi(
      createFetcher("http://127.0.0.1:4318"),
      "http://127.0.0.1:4318",
      async () => ({
        ok: true,
        expiresInSec: 60,
        expiresAt: new Date(Date.now() + 60_000).toISOString(),
        latencyMs: 5,
      }),
    );

    const res = await api.getProviderContracts();
    expect(res.defaultSkillTransport).toBe("host");
    expect(res.contracts).toHaveLength(2);
    expect(res.contracts[0]?.skillDelivery.transport).toBe("host");
    expect(res.knownProviderIds).toEqual(["claude", "codex", "agy"]);
  });

  it("calls GET /runner/status without /api prefix and parses ready state, arbitrary backend, and nullable runner fields", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      expect(String(input)).toBe("http://127.0.0.1:4318/runner/status");
      return jsonResponse({
        runners: [
          {
            id: "home",
            backend: "embedded",
            home: true,
            runnerId: "runner-ready-1",
            sandboxRef: null,
            projectId: null,
            sessionId: null,
            state: "ready",
            version: "0.2.0",
            imageVersion: null,
            createdAt: "2026-12-01T00:00:00.000Z",
            lastSeenAt: "2026-12-01T00:01:00.000Z",
            lastError: null,
          },
          {
            id: "sandbox-starting",
            backend: "local",
            home: false,
            runnerId: null,
            sandboxRef: null,
            projectId: null,
            sessionId: null,
            state: "starting",
            version: null,
            imageVersion: null,
            createdAt: "2026-12-01T00:00:00.000Z",
            lastSeenAt: null,
            lastError: "waiting for handshake",
          },
        ],
      });
    });
    vi.stubGlobal("fetch", fetchMock);

    const res = await fetchOriginRunnerStatus("http://127.0.0.1:4318");
    expect(res.runners).toHaveLength(2);
    expect(res.runners[0]?.state).toBe("ready");
    expect(res.runners[0]?.backend).toBe("embedded");
    expect(res.runners[1]?.runnerId).toBeNull();
    expect(res.runners[1]?.lastError).toBe("waiting for handshake");
  });

  it("throws ApiRequestError when /runner/status returns 500 database_error", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse({ error: { code: "database_error", message: "db down" } }, 500),
      ),
    );
    await expect(fetchOriginRunnerStatus("http://127.0.0.1:4318")).rejects.toMatchObject({
      name: "ApiRequestError",
      status: 500,
      code: "database_error",
    });
  });

  it("rejects malformed runner status payloads with ZodError", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => jsonResponse({ runners: [{ id: 123 }] }, 200)),
    );
    await expect(fetchOriginRunnerStatus("http://127.0.0.1:4318")).rejects.toThrow();
  });

  it("preserves ApiRequestError when /runner/status returns 403 forbidden for remote/SSH", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => jsonResponse({ error: { code: "forbidden", message: "denied" } }, 403)),
    );
    await expect(fetchOriginRunnerStatus("http://127.0.0.1:4318")).rejects.toBeInstanceOf(
      ApiRequestError,
    );
  });

  it("triggers 401 auth-loss handling in fetchOriginRunnerStatus matching createFetcher", async () => {
    useConnectionStore.getState().setAuth("ok");
    const onUnauthorized = vi.fn();
    const onAuthLoss = vi.fn();
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse({ error: { code: "sign_in_required", message: "Sign in required" } }, 401),
      ),
    );
    await expect(
      fetchOriginRunnerStatus("http://127.0.0.1:4318", { onUnauthorized, onAuthLoss }),
    ).rejects.toMatchObject({ status: 401, code: "sign_in_required" });
    expect(useConnectionStore.getState().auth).toBe("unauthorized");
    expect(onAuthLoss).toHaveBeenCalledWith(401);
    expect(onUnauthorized).toHaveBeenCalledWith("sign_in_required");
    useConnectionStore.getState().setAuth("ok");
  });
});
