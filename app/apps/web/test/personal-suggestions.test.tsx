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
  evaluatePersonalSuggestion,
  getPersonalPreferences,
  isSuggestionDeviceConflict,
  isSuggestionExpiredError,
  markPersonalSuggestionShown,
  optInPersonalSuggestions,
  type PersonalPreferences,
  type PersonalSuggestion,
  type SuggestionNoneReason,
  submitPersonalSuggestionFeedback,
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
  it("handles preferences, opt-in, evaluate show/reused and all 7 none reasons, shown, and feedback", async () => {
    const noneReasons: SuggestionNoneReason[] = [
      "already_claimed",
      "opted_out",
      "cooldown",
      "style_exists",
      "unknown_request",
      "insufficient_signals",
      "daily_cap",
    ];
    let evalIndex = 0;
    const suggestion = makeSuggestion();
    const fetchMock = vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input));
      if (url.pathname === "/api/personal-assist/context") {
        return jsonResponse(OWNER);
      }
      if (url.pathname === "/api/personal-assist/preferences") {
        expect(url.searchParams.get("accountId")).toBe("acct-1");
        return jsonResponse({ preferences: ACTIVE_PREFS });
      }
      if (url.pathname === "/api/personal-assist/preferences/opt-in") {
        expect(JSON.parse(String(init?.body))).toEqual({ accountId: "acct-1" });
        return jsonResponse({ preferences: { ...ACTIVE_PREFS, optedOut: false } });
      }
      if (url.pathname === "/api/personal-assist/suggestions/evaluate") {
        if (evalIndex < noneReasons.length) {
          const reason = noneReasons[evalIndex++];
          return jsonResponse({ decision: "none", reason });
        }
        return jsonResponse({ decision: "show", reused: true, suggestion });
      }
      if (url.pathname === "/api/personal-assist/suggestions/sug-1/shown") {
        expect(JSON.parse(String(init?.body))).toEqual({ deviceId: "dev-1" });
        return jsonResponse({
          suggestion: { ...suggestion, status: "shown", shownAtMs: Date.now() },
        });
      }
      if (url.pathname === "/api/personal-assist/suggestions/sug-1/feedback") {
        const body = JSON.parse(String(init?.body)) as { action: string };
        return jsonResponse({
          preferences: {
            ...ACTIVE_PREFS,
            optedOut: body.action === "opt_out",
            snoozedUntilMs: body.action === "dismiss" ? Date.now() + 86400_000 : null,
          },
        });
      }
      return jsonResponse({ error: { code: "not_found" } }, 404);
    });

    const controller = new AbortController();
    const session = await openPersonalContext(controller.signal);
    try {
      const prefs = await getPersonalPreferences(session);
      expect(prefs.optedOut).toBe(false);

      const optedIn = await optInPersonalSuggestions(session);
      expect(optedIn.optedOut).toBe(false);

      for (const expectedReason of noneReasons) {
        const res = await evaluatePersonalSuggestion(session, "req-1");
        expect(res).toEqual({ decision: "none", reason: expectedReason });
      }

      const show = await evaluatePersonalSuggestion(session, "req-1");
      expect(show.decision).toBe("show");
      if (show.decision === "show") {
        expect(show.reused).toBe(true);
        expect(show.suggestion.suggestionId).toBe("sug-1");
      }

      const marked = await markPersonalSuggestionShown(session, "sug-1");
      expect(marked.status).toBe("shown");

      const dismissed = await submitPersonalSuggestionFeedback(session, "sug-1", "dismiss");
      expect(dismissed.snoozedUntilMs).not.toBeNull();

      const optedOut = await submitPersonalSuggestionFeedback(session, "sug-1", "opt_out");
      expect(optedOut.optedOut).toBe(true);
    } finally {
      session.dispose();
    }
    expect(fetchMock).toHaveBeenCalled();
  });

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
  it("loads preferences, shows card once, submits opt_out, and re-enables with opt-in", async () => {
    const suggestion = makeSuggestion();
    let shownCount = 0;
    let prefs: PersonalPreferences = { ...ACTIVE_PREFS };

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = new URL(String(input));
      if (url.pathname === "/api/personal-assist/context") return jsonResponse(OWNER);
      if (url.pathname === "/api/personal-assist/preferences") {
        return jsonResponse({ preferences: prefs });
      }
      if (url.pathname === "/api/personal-assist/suggestions/evaluate") {
        return jsonResponse({ decision: "show", reused: false, suggestion });
      }
      if (url.pathname === "/api/personal-assist/suggestions/sug-1/shown") {
        shownCount += 1;
        return jsonResponse({
          suggestion: { ...suggestion, status: "shown", shownAtMs: Date.now() },
        });
      }
      if (url.pathname === "/api/personal-assist/suggestions/sug-1/feedback") {
        const body = JSON.parse(String(init?.body)) as { action: string };
        prefs = { ...prefs, optedOut: body.action === "opt_out" };
        return jsonResponse({ preferences: prefs });
      }
      if (url.pathname === "/api/personal-assist/preferences/opt-in") {
        prefs = { ...prefs, optedOut: false };
        return jsonResponse({ preferences: prefs });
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
      expect(screen.getByTestId("personal-suggestions-status").textContent).toContain(
        "Suggestions are active",
      );
    });

    fireEvent.click(screen.getByTestId("trigger-eval"));
    await waitFor(() => {
      expect(screen.getByTestId("personal-suggestion-card")).toBeTruthy();
    });
    await waitFor(() => {
      expect(shownCount).toBe(1);
    });

    fireEvent.click(screen.getByTestId("personal-suggestion-opt-out"));
    await waitFor(() => {
      expect(screen.queryByTestId("personal-suggestion-card")).toBeNull();
      expect(screen.getByTestId("personal-suggestions-opt-in")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("personal-suggestions-opt-in"));
    await waitFor(() => {
      expect(screen.getByTestId("personal-suggestions-status").textContent).toContain(
        "Suggestions are active",
      );
    });
    expect(shownCount).toBe(1);
  });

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
