import type { NewTaskHeadroom, RateLimitsResponse, StartSessionResponse } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createHttpUsageApi } from "@/components/usage/api";
import { mockUsageApi } from "@/components/usage/mock-data";
import { ApiRequestError } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { NewSessionPage } from "@/routes/new-session";
import { newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import { useNewSessionStore } from "@/stores/new-session";
import { renderWithClient } from "./utils";

const PROJECT = "p-storefront";
const OTHER_PROJECT = "p-api";
const NOW = "2026-12-22T10:00:00.000Z";
const MEASURED = "2026-12-22T09:59:45.000Z";
const RESET_CODEX = "2026-12-25T18:00:00.000Z";
const RESET_CLAUDE = "2026-12-22T20:00:00.000Z";

function limitsWithHeadroom(headroom: NewTaskHeadroom): RateLimitsResponse {
  return {
    windows: [],
    warnPercent: 85,
    billing: { claude: "subscription", codex: "subscription" },
    headroom,
  };
}

const recommendedHeadroom: NewTaskHeadroom = {
  state: "recommended",
  evaluatedAt: NOW,
  recommendedProvider: "codex",
  candidates: [
    {
      provider: "codex",
      eligibility: "eligible",
      reason: null,
      limitingWindowId: "weekly",
      limitingRemainingPercent: 65,
      limitingResetsAt: RESET_CODEX,
      limitingUsedPercentAt: MEASURED,
      earliestResetsAt: RESET_CLAUDE,
      authGeneration: 3,
      validity: "fresh",
    },
    {
      provider: "claude",
      eligibility: "eligible",
      reason: null,
      limitingWindowId: "5h",
      limitingRemainingPercent: 22,
      limitingResetsAt: RESET_CLAUDE,
      limitingUsedPercentAt: MEASURED,
      earliestResetsAt: RESET_CLAUDE,
      authGeneration: 2,
      validity: "fresh",
    },
    {
      provider: "agy",
      eligibility: "unknown",
      reason: "identity_unverified",
      limitingWindowId: null,
      limitingRemainingPercent: null,
      limitingResetsAt: null,
      limitingUsedPercentAt: null,
      earliestResetsAt: null,
      authGeneration: null,
      validity: "unavailable",
    },
  ],
};

function SwitchableNewSession() {
  const [pid, setPid] = useState(PROJECT);
  return (
    <>
      <button type="button" data-testid="switch-project-btn" onClick={() => setPid(OTHER_PROJECT)}>
        switch
      </button>
      <NewSessionPage projectId={pid} />
    </>
  );
}

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  useLocaleStore.getState().setLanguage("ko");
  useComposerStore.setState({ drafts: {} });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("ProviderHeadroom on NewSessionPage (#2417)", () => {
  it("calls GET /api/usage/limits?headroom=new_task&projectId=<id> via createHttpUsageApi", async () => {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValue(
        new Response(JSON.stringify(limitsWithHeadroom(recommendedHeadroom)), { status: 200 }),
      );
    const api = createHttpUsageApi("http://localhost:4318");
    const response = await api.fetchNewTaskHeadroom("proj/1");
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(String(fetchSpy.mock.calls[0]?.[0])).toBe(
      "http://localhost:4318/api/usage/limits?headroom=new_task&projectId=proj%2F1",
    );
    expect(response.headroom?.state).toBe("recommended");
    expect(response.headroom?.recommendedProvider).toBe("codex");
  });

  it("never fetches on mount, fetches once on Compare, keeps selection until Apply, and only creates a session on explicit Start", async () => {
    const fetchHeadroom = vi
      .spyOn(mockUsageApi, "fetchNewTaskHeadroom")
      .mockResolvedValue(limitsWithHeadroom(recommendedHeadroom));
    const startSession = vi.fn<CodeDenClient["startSession"]>(async () => ({
      status: "started",
      sessionId: "s-headroom-1",
    }));
    const updateSettings = vi.fn();
    const updateProject = vi.fn();
    const client: CodeDenClient = {
      ...createMockClient(),
      startSession,
      updateSettings,
      updateProject,
    };

    useNewSessionStore.getState().setChoice(PROJECT, {
      provider: "claude",
      accountId: "cl-acc-1",
      model: "claude-opus-5-5",
      effort: "high",
    });

    renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    expect(fetchHeadroom).not.toHaveBeenCalled();
    expect(startSession).not.toHaveBeenCalled();
    expect(screen.queryByTestId("provider-headroom-panel")).toBeNull();

    fireEvent.click(screen.getByTestId("compare-headroom-btn"));
    await waitFor(() => expect(fetchHeadroom).toHaveBeenCalledTimes(1));
    expect(fetchHeadroom).toHaveBeenCalledWith(PROJECT);
    expect(startSession).not.toHaveBeenCalled();

    const panel = await screen.findByTestId("provider-headroom-panel");
    expect(panel.getAttribute("data-headroom-state")).toBe("recommended");
    expect(within(panel).getByTestId("headroom-candidate-codex").textContent).toContain(
      "남은 사용량 65%",
    );
    expect(within(panel).getByTestId("headroom-candidate-codex").textContent).toContain(
      "주간 한도",
    );
    expect(within(panel).getByTestId("headroom-candidate-claude").textContent).toContain(
      "남은 사용량 22%",
    );
    expect(within(panel).getByTestId("headroom-reason-agy").textContent).toContain(
      "신원을 확인할 수 없어 비교에서 제외했습니다.",
    );
    expect(within(panel).getByTestId("headroom-account-clear-warning")).toBeTruthy();

    expect(useNewSessionStore.getState().drafts[PROJECT]?.choice.provider).toBe("claude");
    expect(useNewSessionStore.getState().drafts[PROJECT]?.choice.accountId).toBe("cl-acc-1");

    const storageSnapshotBeforeApply = Object.keys(localStorage).sort();
    fireEvent.click(within(panel).getByTestId("headroom-apply-btn"));
    expect(startSession).not.toHaveBeenCalled();
    expect(updateSettings).not.toHaveBeenCalled();
    expect(updateProject).not.toHaveBeenCalled();
    expect(Object.keys(localStorage).sort()).toEqual(storageSnapshotBeforeApply);

    const updatedChoice = useNewSessionStore.getState().drafts[PROJECT]?.choice;
    expect(updatedChoice?.provider).toBe("codex");
    expect(updatedChoice?.accountId).toBeUndefined();
    expect(updatedChoice?.model).toBeNull();
    expect(updatedChoice?.effort).toBeNull();

    const box = screen.getByRole("combobox");
    fireEvent.change(box, { target: { value: "Run with recommended headroom" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(1));
    const req = startSession.mock.calls[0]?.[0];
    expect(req?.provider).toBe("codex");
    expect(req?.accountId).toBeUndefined();
    expect(req?.headroomSelection).toEqual({
      provider: "codex",
      limitingWindowId: "weekly",
      limitingUsedPercentAt: MEASURED,
      authGeneration: 3,
      evaluatedAt: NOW,
    });
  });

  it("shows plain-language notices with zero auto-apply for insufficient_data, tie, and unavailable", async () => {
    const spy = vi.spyOn(mockUsageApi, "fetchNewTaskHeadroom");
    const client = createMockClient();

    useNewSessionStore.getState().setChoice(PROJECT, { provider: "claude" });
    renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    spy.mockResolvedValueOnce(
      limitsWithHeadroom({
        state: "insufficient_data",
        evaluatedAt: NOW,
        recommendedProvider: null,
        candidates: [
          {
            provider: "claude",
            eligibility: "unknown",
            reason: "not_tracked",
            limitingWindowId: null,
            limitingRemainingPercent: null,
            limitingResetsAt: null,
            limitingUsedPercentAt: null,
            earliestResetsAt: null,
            authGeneration: null,
            validity: "unavailable",
          },
        ],
      }),
    );
    fireEvent.click(screen.getByTestId("compare-headroom-btn"));
    const insufficientMsg = await screen.findByTestId("headroom-state-message");
    expect(insufficientMsg.textContent).toContain(
      "신원과 최신 사용량을 확인한 제공자가 두 개 이상 필요합니다.",
    );
    expect(screen.queryByTestId("headroom-apply-btn")).toBeNull();
    expect(useNewSessionStore.getState().drafts[PROJECT]?.choice.provider).toBe("claude");

    spy.mockResolvedValueOnce(
      limitsWithHeadroom({
        state: "tie",
        evaluatedAt: NOW,
        recommendedProvider: null,
        candidates: [
          {
            provider: "claude",
            eligibility: "eligible",
            reason: null,
            limitingWindowId: "5h",
            limitingRemainingPercent: 50,
            limitingResetsAt: RESET_CLAUDE,
            limitingUsedPercentAt: MEASURED,
            earliestResetsAt: RESET_CLAUDE,
            authGeneration: 1,
            validity: "fresh",
          },
          {
            provider: "codex",
            eligibility: "eligible",
            reason: null,
            limitingWindowId: "weekly",
            limitingRemainingPercent: 50,
            limitingResetsAt: RESET_CODEX,
            limitingUsedPercentAt: MEASURED,
            earliestResetsAt: RESET_CLAUDE,
            authGeneration: 1,
            validity: "fresh",
          },
        ],
      }),
    );
    fireEvent.click(screen.getByTestId("compare-headroom-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("headroom-state-message").textContent).toContain("동률"),
    );
    expect(screen.queryByTestId("headroom-apply-btn")).toBeNull();
    expect(useNewSessionStore.getState().drafts[PROJECT]?.choice.provider).toBe("claude");

    spy.mockResolvedValueOnce(
      limitsWithHeadroom({
        state: "unavailable",
        evaluatedAt: NOW,
        recommendedProvider: null,
        candidates: [],
      }),
    );
    fireEvent.click(screen.getByTestId("compare-headroom-btn"));
    await waitFor(() =>
      expect(screen.getByTestId("headroom-state-message").textContent).toContain(
        "비교할 수 없습니다",
      ),
    );
    expect(screen.queryByTestId("headroom-apply-btn")).toBeNull();
  });

  it("clears headroom results and selection immediately on project change and keeps draft on 409 headroom_changed", async () => {
    vi.spyOn(mockUsageApi, "fetchNewTaskHeadroom").mockResolvedValue(
      limitsWithHeadroom(recommendedHeadroom),
    );
    let callCount = 0;
    const startSession = vi.fn<CodeDenClient["startSession"]>(async () => {
      callCount += 1;
      if (callCount === 1) {
        throw new ApiRequestError(409, "headroom_changed", "Headroom changed");
      }
      return { status: "started", sessionId: "s-after-change" } satisfies StartSessionResponse;
    });
    const client: CodeDenClient = { ...createMockClient(), startSession };

    renderWithClient(<SwitchableNewSession />, client, {
      withRouter: true,
    });
    await screen.findByTestId("new-session");
    useNewSessionStore.getState().setWorkKey(PROJECT, "issue:2417");

    fireEvent.click(screen.getByTestId("compare-headroom-btn"));
    const applyBtn = await screen.findByTestId("headroom-apply-btn");
    fireEvent.click(applyBtn);

    const box = screen.getByRole("combobox") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Keep this draft text" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const notice = await screen.findByTestId("new-session-start-notice");
    expect(notice.getAttribute("data-notice-kind")).toBe("headroom_changed");
    expect(screen.queryByTestId("conflict-card")).toBeNull();
    expect(box.value).toBe("Keep this draft text");
    expect(useNewSessionStore.getState().drafts[PROJECT]?.workKey).toBe("issue:2417");
    expect(useComposerStore.getState().drafts[newSessionDraftKey(PROJECT)]?.text).toBe(
      "Keep this draft text",
    );

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(2));
    expect(startSession.mock.calls[1]?.[0]?.headroomSelection).toBeUndefined();

    fireEvent.click(screen.getByTestId("switch-project-btn"));
    await waitFor(() => expect(screen.queryByTestId("provider-headroom-panel")).toBeNull());
  });

  it("keeps current provider and creates zero sessions when clicking keep current selection", async () => {
    vi.spyOn(mockUsageApi, "fetchNewTaskHeadroom").mockResolvedValue(
      limitsWithHeadroom(recommendedHeadroom),
    );
    const startSession = vi.fn<CodeDenClient["startSession"]>();
    const client: CodeDenClient = { ...createMockClient(), startSession };
    useNewSessionStore.getState().setChoice(PROJECT, { provider: "claude", accountId: "cl-1" });

    renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    fireEvent.click(screen.getByTestId("compare-headroom-btn"));
    const keepBtn = await screen.findByTestId("headroom-keep-btn");
    fireEvent.click(keepBtn);

    expect(screen.queryByTestId("provider-headroom-panel")).toBeNull();
    expect(useNewSessionStore.getState().drafts[PROJECT]?.choice.provider).toBe("claude");
    expect(useNewSessionStore.getState().drafts[PROJECT]?.choice.accountId).toBe("cl-1");
    expect(startSession).not.toHaveBeenCalled();
  });
});
