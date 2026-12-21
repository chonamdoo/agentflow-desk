import type { RateLimitsResponse, RateLimitWindow } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { UsageSettings } from "@/components/settings/usage-settings";
import { serverOrigin } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function setupOkPayload() {
  return {
    checkedAt: "2026-12-21T04:05:19.000Z",
    setupCompleted: true,
    ready: true,
    warnings: [],
    checks: [
      {
        id: "agy",
        label: "Antigravity (agy)",
        state: "ok",
        installed: true,
        version: "1.6.1",
        executablePath: "/usr/local/bin/agy",
        loggedIn: true,
        authMethod: "cli",
        account: null,
        loginExpiresAt: null,
        message: "Signed in",
        fix: null,
        durationMs: 12,
      },
    ],
  };
}

function reading(
  id: string,
  pct: number | null,
  overrides: Partial<RateLimitWindow> = {},
): RateLimitWindow {
  return {
    provider: "agy",
    windowId: id,
    label: id,
    status: "ok",
    usedPercent: pct,
    usedPercentAt: null,
    resetsAt: null,
    observedAt: "2026-12-21T04:05:19.000Z",
    stale: false,
    ...overrides,
  };
}

describe("UsageSettings host limit refresh", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    useLocaleStore.setState({ language: "en" });
  });

  it("retains last known limits on failed limits refetch after setup refresh and allows retry", async () => {
    const snapshot = await createMockClient().getSnapshot();
    const futureReset = new Date(Date.now() + 3_600_000).toISOString();
    const observedAt = new Date().toISOString();
    const makePayload = (fiveHourUsed: number, weeklyUsed: number): RateLimitsResponse => ({
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "agy",
            accountId: "default:agy",
            displayName: "Antigravity (agy)",
            accountLabel: null,
            source: "host",
            state: "available",
            remainingPercent: 100 - fiveHourUsed,
            observedAt,
            resetsAt: futureReset,
            windowId: "5h",
            validity: "fresh",
            unavailableReason: null,
            manualRefreshAllowed: true,
          },
          {
            provider: "claude",
            accountId: "default:claude",
            displayName: "Claude",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: null,
            manualRefreshAllowed: false,
          },
        ],
      },
      windows: [
        reading("5h", fiveHourUsed, {
          provider: "agy",
          accountId: "default:agy",
          label: "5h",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
        reading("weekly", weeklyUsed, {
          provider: "agy",
          accountId: "default:agy",
          label: "Weekly",
          observedAt,
          usedPercentAt: observedAt,
          resetsAt: futureReset,
        }),
      ],
      warnPercent: 85,
      billing: { agy: "subscription", claude: "subscription" },
    });

    const calls: string[] = [];
    let limitsCalls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        if (url.pathname === "/api/snapshot") return jsonResponse(snapshot);
        const method = (init?.method ?? "GET").toUpperCase();
        calls.push(`${method} ${url.pathname}${url.search}`);
        if (url.pathname === "/api/usage/limits") {
          limitsCalls += 1;
          if (limitsCalls === 1) return jsonResponse(makePayload(36, 37));
          if (limitsCalls === 2) {
            return jsonResponse({ error: { code: "internal", message: "limits failed" } }, 500);
          }
          return jsonResponse(makePayload(42, 43));
        }
        if (url.pathname === "/api/setup/status" && url.search === "?refresh=1") {
          return jsonResponse(setupOkPayload());
        }
        throw new Error(`Unexpected fetch: ${method} ${url.pathname}${url.search}`);
      }),
    );

    renderWithClient(<UsageSettings />, createHttpClient(serverOrigin), { withRouter: true });

    const section = within(await screen.findByTestId("settings-usage"));
    const refreshBtn = await section.findByRole("button", {
      name: "Refresh Antigravity (agy) host limits",
    });
    expect(section.getByText("64% left")).toBeTruthy();
    expect(section.getByText("63% left")).toBeTruthy();

    fireEvent.click(refreshBtn);

    const alert = await section.findByRole("alert");
    expect(alert.textContent).toBe("Could not refresh limits.");
    expect(section.queryByText("Usage unavailable")).toBeNull();
    expect(section.getByText("64% left")).toBeTruthy();
    expect(section.getByText("63% left")).toBeTruthy();
    expect(
      (
        section.getByRole("button", {
          name: "Refresh Antigravity (agy) host limits",
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(false);

    fireEvent.click(section.getByRole("button", { name: "Refresh Antigravity (agy) host limits" }));

    await waitFor(() => {
      expect(section.getByText("58% left")).toBeTruthy();
      expect(section.getByText("57% left")).toBeTruthy();
    });
    expect(section.queryByRole("alert")).toBeNull();
    expect(calls).toEqual([
      "GET /api/usage/limits",
      "GET /api/setup/status?refresh=1",
      "GET /api/usage/limits",
      "GET /api/setup/status?refresh=1",
      "GET /api/usage/limits",
    ]);
  });

  it("hides host refresh when only passive or unsupported hosts exist and shows unknown distinct from unsupported", async () => {
    const snapshot = await createMockClient().getSnapshot();
    const limitsPayload: RateLimitsResponse = {
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "claude",
            accountId: "default:claude",
            displayName: "Claude",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: null,
            manualRefreshAllowed: false,
          },
          {
            provider: "custom",
            accountId: "default:custom",
            displayName: "Custom",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "not_supported",
            manualRefreshAllowed: false,
          },
        ],
      },
      windows: [],
      warnPercent: 85,
      billing: { claude: "subscription" },
    };

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        if (url.pathname === "/api/snapshot") return jsonResponse(snapshot);
        if (url.pathname === "/api/usage/limits") return jsonResponse(limitsPayload);
        throw new Error(`Unexpected fetch: ${url.pathname}${url.search}`);
      }),
    );

    renderWithClient(<UsageSettings />, createHttpClient(serverOrigin), { withRouter: true });

    const section = within(await screen.findByTestId("settings-usage"));
    expect(await section.findByText("Limit unavailable")).toBeTruthy();
    expect(section.queryByRole("button", { name: /Refresh/ })).toBeNull();

    fireEvent.click(section.getByRole("button", { name: /Custom/ }));
    expect(section.getByText("Limit check not supported")).toBeTruthy();
  });

  it("shows initial load failure when no data exists", async () => {
    useLocaleStore.setState({ language: "ko" });
    const snapshot = await createMockClient().getSnapshot();

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        if (url.pathname === "/api/snapshot") return jsonResponse(snapshot);
        if (url.pathname === "/api/usage/limits") {
          return jsonResponse({ error: { code: "internal", message: "down" } }, 500);
        }
        throw new Error(`Unexpected fetch: ${url.pathname}${url.search}`);
      }),
    );

    renderWithClient(<UsageSettings />, createHttpClient(serverOrigin), { withRouter: true });

    const section = within(await screen.findByTestId("settings-usage"));
    const alert = await section.findByRole("alert");
    expect(alert.textContent).toBe("사용량 조회 실패");
  });

  it("supports Korean host-specific refresh label for old-server manual_only host fallback", async () => {
    useLocaleStore.setState({ language: "ko" });
    const snapshot = await createMockClient().getSnapshot();
    const limitsPayload: RateLimitsResponse = {
      summary: {
        refreshAfterSeconds: 300,
        entries: [
          {
            provider: "agy",
            accountId: "default:agy",
            displayName: "Antigravity (agy)",
            accountLabel: null,
            source: "host",
            state: "unknown",
            remainingPercent: null,
            observedAt: null,
            resetsAt: null,
            windowId: null,
            validity: "unavailable",
            unavailableReason: "manual_only",
          },
        ],
      },
      windows: [],
      warnPercent: 85,
      billing: { agy: "subscription" },
    };

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const rawUrl =
          typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
        const url = new URL(rawUrl, serverOrigin);
        if (url.pathname === "/api/snapshot") return jsonResponse(snapshot);
        if (url.pathname === "/api/usage/limits") return jsonResponse(limitsPayload);
        throw new Error(`Unexpected fetch: ${url.pathname}${url.search}`);
      }),
    );

    renderWithClient(<UsageSettings />, createHttpClient(serverOrigin), { withRouter: true });

    const section = within(await screen.findByTestId("settings-usage"));
    expect(
      await section.findByRole("button", {
        name: "Antigravity (agy) 기본 연결 한도 새로고침",
      }),
    ).toBeTruthy();
  });
});
