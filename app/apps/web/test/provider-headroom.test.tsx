import type { NewTaskHeadroom, RateLimitsResponse, StartSessionResponse } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { createRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ProviderHeadroom,
  type ProviderHeadroomHandle,
} from "@/components/project/provider-headroom";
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
const OTHER_PROJECT = "p-billing";

function freshHeadroom(evaluatedMs = Date.now()): NewTaskHeadroom {
  const nowIso = new Date(evaluatedMs).toISOString();
  const measuredIso = new Date(evaluatedMs - 15_000).toISOString();
  const resetCodex = new Date(evaluatedMs + 72 * 3_600_000).toISOString();
  const resetClaude = new Date(evaluatedMs + 4 * 3_600_000).toISOString();
  return {
    state: "recommended",
    evaluatedAt: nowIso,
    recommendedProvider: "codex",
    candidates: [
      {
        provider: "codex",
        eligibility: "eligible",
        reason: null,
        limitingWindowId: "weekly",
        limitingRemainingPercent: 65,
        limitingResetsAt: resetCodex,
        limitingUsedPercentAt: measuredIso,
        earliestResetsAt: resetClaude,
        authGeneration: 3,
        validity: "fresh",
      },
      {
        provider: "claude",
        eligibility: "eligible",
        reason: null,
        limitingWindowId: "5h",
        limitingRemainingPercent: 22,
        limitingResetsAt: resetClaude,
        limitingUsedPercentAt: measuredIso,
        earliestResetsAt: resetClaude,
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
}

function limitsWithHeadroom(headroom?: NewTaskHeadroom | null): RateLimitsResponse {
  return {
    windows: [],
    warnPercent: 85,
    billing: { claude: "subscription", codex: "subscription" },
    ...(headroom !== undefined ? { headroom } : {}),
  };
}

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
  it("never fetches on mount, fetches once on Compare, keeps selection until Apply, and only creates a session on explicit Start", async () => {
    const recommended = freshHeadroom();
    const fetchHeadroom = vi
      .spyOn(mockUsageApi, "fetchNewTaskHeadroom")
      .mockResolvedValue(limitsWithHeadroom(recommended));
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

    fireEvent.click(await screen.findByTestId("compare-headroom-btn"));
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
    expect(within(panel).queryByTestId("headroom-keep-btn")).toBeNull();
    expect(within(panel).getByTestId("headroom-clear-btn")).toBeTruthy();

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
      limitingUsedPercentAt: recommended.candidates[0]?.limitingUsedPercentAt,
      authGeneration: 3,
      evaluatedAt: recommended.evaluatedAt,
    });
  });

  it("handles 409 headroom_changed and 400 invalid_headroom_selection while preserving draft and clears selection on project switch", async () => {
    vi.spyOn(mockUsageApi, "fetchNewTaskHeadroom").mockResolvedValue(
      limitsWithHeadroom(freshHeadroom()),
    );
    let callCount = 0;
    const startSession = vi.fn<CodeDenClient["startSession"]>(async () => {
      callCount += 1;
      if (callCount === 1) {
        throw new ApiRequestError(409, "headroom_changed", "Headroom changed");
      }
      if (callCount === 2) {
        throw new ApiRequestError(400, "invalid_headroom_selection", "Invalid selection");
      }
      return { status: "started", sessionId: "s-after-change" } satisfies StartSessionResponse;
    });
    const client: CodeDenClient = { ...createMockClient(), startSession };

    renderWithClient(<SwitchableNewSession />, client, {
      withRouter: true,
    });
    await screen.findByTestId("new-session");

    fireEvent.click(await screen.findByTestId("compare-headroom-btn"));
    const applyBtn = await screen.findByTestId("headroom-apply-btn");
    fireEvent.click(applyBtn);

    const box = screen.getByRole("combobox") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Keep this draft text" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const notice409 = await screen.findByTestId("new-session-start-notice");
    expect(notice409.getAttribute("data-notice-kind")).toBe("headroom_changed");
    expect(screen.queryByTestId("conflict-card")).toBeNull();
    expect(box.value).toBe("Keep this draft text");
    expect(useComposerStore.getState().drafts[newSessionDraftKey(PROJECT)]?.text).toBe(
      "Keep this draft text",
    );

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(2));
    expect(startSession.mock.calls[1]?.[0]?.headroomSelection).toBeUndefined();
    const notice400 = await screen.findByTestId("new-session-start-notice");
    expect(notice400.getAttribute("data-notice-kind")).toBe("invalid_headroom_selection");
    expect(box.value).toBe("Keep this draft text");

    fireEvent.click(screen.getByTestId("switch-project-btn"));
    await waitFor(() => expect(screen.queryByTestId("provider-headroom-panel")).toBeNull());
    const otherBox = screen.getByRole("combobox") as HTMLTextAreaElement;
    fireEvent.change(otherBox, { target: { value: "Other project task" } });
    fireEvent.keyDown(otherBox, { key: "Enter" });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(3));
    expect(startSession.mock.calls[2]?.[0]?.headroomSelection).toBeUndefined();
  });

  it("clears applied headroomSelection on clear-btn, re-Compare, expired freshness, and disables Apply when workKey is set", async () => {
    const spy = vi.spyOn(mockUsageApi, "fetchNewTaskHeadroom");
    const startSession = vi.fn<CodeDenClient["startSession"]>(async () => ({
      status: "started",
      sessionId: "s-cleared",
    }));
    const client: CodeDenClient = { ...createMockClient(), startSession };

    renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    spy.mockResolvedValueOnce(limitsWithHeadroom(freshHeadroom()));
    fireEvent.click(await screen.findByTestId("compare-headroom-btn"));
    fireEvent.click(await screen.findByTestId("headroom-apply-btn"));
    fireEvent.click(screen.getByTestId("headroom-clear-btn"));
    expect(screen.getByTestId("headroom-keep-btn")).toBeTruthy();

    const box = screen.getByRole("combobox");
    fireEvent.change(box, { target: { value: "Start after clear" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(1));
    expect(startSession.mock.calls[0]?.[0]?.headroomSelection).toBeUndefined();
  });

  it("blocks expired applied headroomSelection before submit without auto-refetch and disables Apply when workKey is set", async () => {
    const expiredHeadroom = freshHeadroom(Date.now() - 120_000);
    const spy = vi
      .spyOn(mockUsageApi, "fetchNewTaskHeadroom")
      .mockResolvedValue(limitsWithHeadroom(expiredHeadroom));
    const startSession = vi.fn<CodeDenClient["startSession"]>(async () => ({
      status: "started",
      sessionId: "s-never",
    }));
    const client: CodeDenClient = { ...createMockClient(), startSession };

    useNewSessionStore.getState().setWorkKey(PROJECT, "issue:2417");
    renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    fireEvent.click(await screen.findByTestId("compare-headroom-btn"));
    const blockedMsg = await screen.findByTestId("headroom-work-key-blocked");
    expect(blockedMsg).toBeTruthy();
    expect((screen.getByTestId("headroom-apply-btn") as HTMLButtonElement).disabled).toBe(true);

    useNewSessionStore.getState().setWorkKey(PROJECT, "");
    await waitFor(() =>
      expect((screen.getByTestId("headroom-apply-btn") as HTMLButtonElement).disabled).toBe(false),
    );
    fireEvent.click(screen.getByTestId("headroom-apply-btn"));

    const box = screen.getByRole("combobox") as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "Draft with expired headroom" } });
    fireEvent.keyDown(box, { key: "Enter" });

    const notice = await screen.findByTestId("new-session-start-notice");
    expect(notice.getAttribute("data-notice-kind")).toBe("headroom_changed");
    expect(startSession).not.toHaveBeenCalled();
    expect(spy).toHaveBeenCalledTimes(1);
    expect(box.value).toBe("Draft with expired headroom");
  });

  it("discards stale out-of-order headroom GET responses", async () => {
    const first = Promise.withResolvers<RateLimitsResponse>();
    const second = Promise.withResolvers<RateLimitsResponse>();
    let calls = 0;
    vi.spyOn(mockUsageApi, "fetchNewTaskHeadroom").mockImplementation(() => {
      calls += 1;
      return calls === 1 ? first.promise : second.promise;
    });
    const client = createMockClient();

    renderWithClient(<SwitchableNewSession />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    fireEvent.click(await screen.findByTestId("compare-headroom-btn"));
    fireEvent.click(screen.getByTestId("switch-project-btn"));
    await waitFor(() => expect(screen.queryByTestId("provider-headroom-panel")).toBeNull());

    first.resolve(limitsWithHeadroom(freshHeadroom()));
    await Promise.resolve();
    expect(screen.queryByTestId("provider-headroom-panel")).toBeNull();
  });

  it("discards stale overlapping same-project GET responses via requestSeqRef without remounting", async () => {
    const first = Promise.withResolvers<RateLimitsResponse>();
    const second = Promise.withResolvers<RateLimitsResponse>();
    let calls = 0;
    vi.spyOn(mockUsageApi, "fetchNewTaskHeadroom").mockImplementation(() => {
      calls += 1;
      return calls === 1 ? first.promise : second.promise;
    });
    const client = createMockClient();
    const handleRef = createRef<ProviderHeadroomHandle>();

    renderWithClient(
      <ProviderHeadroom
        ref={handleRef}
        projectId={PROJECT}
        providers={[]}
        currentAccountId={null}
        appliedSelection={null}
        onApply={vi.fn()}
        onClearSelection={vi.fn()}
        onKeepCurrent={vi.fn()}
      />,
      client,
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("compare-headroom-btn"));
    act(() => {
      handleRef.current?.recheck();
    });
    expect(calls).toBe(2);

    second.resolve(
      limitsWithHeadroom({
        state: "tie",
        evaluatedAt: new Date().toISOString(),
        recommendedProvider: null,
        candidates: [],
      }),
    );
    await waitFor(() =>
      expect(
        screen.getByTestId("provider-headroom-panel").getAttribute("data-headroom-state"),
      ).toBe("tie"),
    );

    first.resolve(limitsWithHeadroom(freshHeadroom()));
    await Promise.resolve();
    expect(screen.getByTestId("provider-headroom-panel").getAttribute("data-headroom-state")).toBe(
      "tie",
    );
  });

  it("clears applied headroomSelection when the user manually switches provider via DraftOptions", async () => {
    vi.spyOn(mockUsageApi, "fetchNewTaskHeadroom").mockResolvedValue(
      limitsWithHeadroom(freshHeadroom()),
    );
    const startSession = vi.fn<CodeDenClient["startSession"]>(async () => ({
      status: "started",
      sessionId: "s-manual-switch",
    }));
    const client: CodeDenClient = { ...createMockClient(), startSession };

    renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    fireEvent.click(await screen.findByTestId("compare-headroom-btn"));
    fireEvent.click(await screen.findByTestId("headroom-apply-btn"));
    expect(screen.getByTestId("headroom-applied-badge")).toBeTruthy();

    const pickerTrigger = screen.getByRole("button", { name: /제공자와 모델/ });
    fireEvent.click(pickerTrigger);
    const rail = await screen.findByRole("toolbar", { name: "Providers" });
    fireEvent.click(within(rail).getByRole("button", { name: /^Claude/i }));
    const modelButtons = await screen.findAllByRole("option");
    if (modelButtons[0]) {
      fireEvent.click(modelButtons[0]);
    }

    await waitFor(() => expect(screen.queryByTestId("headroom-applied-badge")).toBeNull());
    const box = screen.getByRole("combobox", { name: "메시지" });
    fireEvent.change(box, { target: { value: "Send after manual provider change" } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(1));
    expect(startSession.mock.calls[0]?.[0]?.provider).toBe("claude");
    expect(startSession.mock.calls[0]?.[0]?.headroomSelection).toBeUndefined();
  });
});
