import type { PersonalAssistContext } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  PersonalSuggestionsSection,
  usePersonalSuggestionController,
} from "@/components/settings/personal-suggestions";
import { openPersonalContext } from "@/lib/api/personal-reply-style";
import {
  isSuggestionDeviceConflict,
  isSuggestionExpiredError,
  markPersonalSuggestionShown,
  type PersonalPreferences,
  type PersonalSuggestion,
} from "@/lib/api/personal-suggestions";
import {
  blockPersonalAssistCapability,
  resetPersonalAssistAuthority,
} from "@/lib/personal-assist-authority";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";

const OWNER: PersonalAssistContext = {
  accountId: "acct-1",
  deviceId: "dev-1",
};

const ACTIVE_PREFS: PersonalPreferences = {
  accountId: "acct-1",
  feature: "reply_style",
  optedOut: false,
  snoozedUntilMs: null,
  dismissedAtMs: null,
};

function makeSuggestion(overrides: Partial<PersonalSuggestion> = {}): PersonalSuggestion {
  const now = Date.now();
  return {
    suggestionId: "sug-1",
    accountId: "acct-1",
    feature: "reply_style",
    requestId: "req-1",
    deviceId: "dev-1",
    status: "reserved",
    completedCount: 3,
    windowDays: 7,
    claimedAtMs: now - 1000,
    leaseExpiresAtMs: now + 600_000,
    shownAtMs: null,
    ...overrides,
  };
}

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function Harness({
  shown = true,
  onAccessLost = () => {},
}: {
  shown?: boolean;
  onAccessLost?: () => void;
}) {
  const controller = usePersonalSuggestionController({
    owner: OWNER,
    scope: "scope-1",
    onAccessLost,
  });
  return (
    <div>
      <button
        type="button"
        data-testid="trigger-eval"
        onClick={() => controller.evaluateDraft("req-1")}
      >
        Eval
      </button>
      <PersonalSuggestionsSection controller={controller} shown={shown} />
    </div>
  );
}

beforeEach(() => {
  resetPersonalAssistAuthority();
  useLocaleStore.setState({ language: "en" });
  useConnectionStore.setState({
    auth: "ok",
    checkingDrafts: false,
    accountScope: "acct-1",
    hostInstanceId: "host-1",
    socket: "open",
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  resetPersonalAssistAuthority();
});

describe("personal-suggestions API contract", () => {
  it("classifies 403 device_mismatch, 409 suggestion_claimed_by_other_device, and 410 suggestion_expired", async () => {
    let shownCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input));
      if (url.pathname === "/api/personal-assist/context") {
        return jsonResponse(OWNER);
      }
      if (url.pathname === "/api/personal-assist/suggestions/sug-1/shown") {
        shownCalls += 1;
        if (shownCalls === 1) {
          return jsonResponse({ error: { code: "device_mismatch" } }, 403);
        }
        if (shownCalls === 2) {
          return jsonResponse({ error: { code: "suggestion_claimed_by_other_device" } }, 409);
        }
        return jsonResponse({ error: { code: "suggestion_expired" } }, 410);
      }
      return jsonResponse({}, 404);
    });

    const controller = new AbortController();
    const session = await openPersonalContext(controller.signal);
    try {
      await expect(markPersonalSuggestionShown(session, "sug-1")).rejects.toSatisfy(
        isSuggestionDeviceConflict,
      );
      await expect(markPersonalSuggestionShown(session, "sug-1")).rejects.toSatisfy(
        isSuggestionDeviceConflict,
      );
      await expect(markPersonalSuggestionShown(session, "sug-1")).rejects.toSatisfy(
        isSuggestionExpiredError,
      );
    } finally {
      session.dispose();
    }
  });
});

describe("PersonalSuggestionsSection UI lifecycle", () => {
  it("discards active suggestion immediately on capability block", async () => {
    const suggestion = makeSuggestion();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input));
      if (url.pathname === "/api/personal-assist/context") return jsonResponse(OWNER);
      if (url.pathname === "/api/personal-assist/preferences") {
        return jsonResponse({ preferences: ACTIVE_PREFS });
      }
      if (url.pathname === "/api/personal-assist/suggestions/evaluate") {
        return jsonResponse({ decision: "show", reused: false, suggestion });
      }
      if (url.pathname === "/api/personal-assist/suggestions/sug-1/shown") {
        return jsonResponse({
          suggestion: { ...suggestion, status: "shown", shownAtMs: Date.now() },
        });
      }
      return jsonResponse({}, 404);
    });

    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={qc}>
        <Harness />
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("personal-suggestions-status")).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId("trigger-eval"));
    await waitFor(() => {
      expect(screen.getByTestId("personal-suggestion-card")).toBeTruthy();
    });

    act(() => {
      blockPersonalAssistCapability();
    });

    await waitFor(() => {
      expect(screen.queryByTestId("personal-suggestion-card")).toBeNull();
    });
  });

  it("calls POST .../shown at most once when the server returns 500 internal_error", async () => {
    const suggestion = makeSuggestion();
    let shownCalls = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input));
      if (url.pathname === "/api/personal-assist/context") return jsonResponse(OWNER);
      if (url.pathname === "/api/personal-assist/preferences") {
        return jsonResponse({ preferences: ACTIVE_PREFS });
      }
      if (url.pathname === "/api/personal-assist/suggestions/evaluate") {
        return jsonResponse({ decision: "show", reused: false, suggestion });
      }
      if (url.pathname === "/api/personal-assist/suggestions/sug-1/shown") {
        shownCalls += 1;
        return jsonResponse({ error: { code: "internal_error", message: "boom" } }, 500);
      }
      return jsonResponse({}, 404);
    });

    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={qc}>
        <Harness />
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("personal-suggestions-status")).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId("trigger-eval"));
    await waitFor(() => {
      expect(screen.getByTestId("personal-suggestion-card")).toBeTruthy();
    });
    await waitFor(() => {
      expect(shownCalls).toBe(1);
    });
    await new Promise((resolve) => setTimeout(resolve, 150));
    expect(shownCalls).toBe(1);
  });
});
