import type { EventEnvelope } from "@codeden/contracts";
import { act, cleanup, fireEvent, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AmbientStatusFooter } from "@/components/shell/ambient-bar";
import { localTzOffsetMinutes } from "@/components/usage/format";
import { mockUsageApi } from "@/components/usage/mock-data";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const liveListeners = vi.hoisted(() => new Set<(env: EventEnvelope) => void>());

vi.mock("@/lib/realtime", async () => {
  const actual = await vi.importActual<typeof import("@/lib/realtime")>("@/lib/realtime");
  return {
    ...actual,
    onLiveEvent: (listener: (env: EventEnvelope) => void) => {
      liveListeners.add(listener);
      return () => {
        liveListeners.delete(listener);
      };
    },
  };
});

afterEach(() => {
  cleanup();
  liveListeners.clear();
  vi.useRealTimers();
  vi.restoreAllMocks();
  useLocaleStore.getState().setLanguage("en");
});

describe("#1042 shared web shell parity (real routes and controls)", () => {
  it("sends non-UTC tzOffsetMinutes (+540 KST) and recomputes offset on focus/visibility return", async () => {
    const baseLimits = await mockUsageApi.limits();
    const baseReport = await mockUsageApi.report({ from: "2026-12-15", to: "2026-12-15" });
    let fakeGetTzOffset = -540;
    const tzSpy = vi
      .spyOn(Date.prototype, "getTimezoneOffset")
      .mockImplementation(() => fakeGetTzOffset);
    const seenQueries: Array<{ from?: string; to?: string; tzOffsetMinutes?: number }> = [];
    vi.spyOn(mockUsageApi, "limits").mockResolvedValue({ ...baseLimits, windows: [] });
    vi.spyOn(mockUsageApi, "report").mockImplementation(async (params) => {
      seenQueries.push({
        from: params?.from,
        to: params?.to,
        tzOffsetMinutes: params?.tzOffsetMinutes,
      });
      return {
        ...baseReport,
        totals: {
          ...baseReport.totals,
          turns: 2,
          costUsd: 0.42,
          resolvedCostUsd: 0.42,
          costStatus: "reported",
          estimatedCostUsd: 0,
          unpricedTurns: 0,
        },
      };
    });

    try {
      expect(localTzOffsetMinutes(new Date())).toBe(540);
      renderWithClient(<AmbientStatusFooter enableLiveQuota />, createMockClient(), {
        withRouter: true,
      });
      await waitFor(() => {
        expect(seenQueries.some((q) => q.tzOffsetMinutes === 540)).toBe(true);
      });

      fakeGetTzOffset = 300;
      await act(async () => {
        fireEvent.focus(window);
      });
      await waitFor(() => {
        expect(seenQueries.some((q) => q.tzOffsetMinutes === -300)).toBe(true);
      });
    } finally {
      tzSpy.mockRestore();
    }
  });
});
