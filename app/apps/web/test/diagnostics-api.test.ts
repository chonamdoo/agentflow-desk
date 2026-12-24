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
