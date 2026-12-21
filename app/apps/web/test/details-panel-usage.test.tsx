import {
  type Session,
  SessionUsage,
  Settings,
  UpdateSessionRequest,
  type Usage,
  type UsageTotals,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ComposerContextToolsButton } from "@/components/composer/context-window";
import { GeneralSettings } from "@/components/settings/sections-core";
import { createHttpUsageApi, usageKeys } from "@/components/usage/api";
import { mockUsageApi } from "@/components/usage/mock-data";
import { SessionCostChip } from "@/components/usage/session-cost";
import { DetailsPanel } from "@/components/workbench/details-panel";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { emptyTranscript } from "@/lib/transcript/reducer";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

const ID = "s-usage";

const session = (over: Partial<Session> = {}): Session =>
  makeSession({
    id: ID,
    projectId: "p-storefront",
    role: "agent",
    status: "idle",
    provider: "codex",
    model: "default",
    purpose: "Check the usage figures",
    workKey: "issue:144",
    ...over,
  });

/** What the provider last reported live (the transcript store's `usage`). */
function liveUsage(usage: Usage | null) {
  useTranscriptsStore.setState({ byId: { [ID]: { ...emptyTranscript(ID), usage } } });
}

/** The session's ledger figures, as `GET /api/usage/sessions/:id` returns them. */
function ledger(totals: Partial<UsageTotals>, billing: SessionUsage["billing"] = "api") {
  vi.spyOn(mockUsageApi, "session").mockResolvedValue({
    sessionId: ID,
    billing,
    turns: [],
    subagents: [],
    totals: {
      inputTokens: 0,
      outputTokens: 0,
      cacheReadTokens: 0,
      cacheWriteTokens: 0,
      reasoningTokens: 0,
      costUsd: 0,
      estimatedCostUsd: 0,
      unpricedTurns: 0,
      turns: 0,
      sessions: 1,
      cacheHitRate: null,
      ...totals,
    },
  });
}

afterEach(() => {
  useTranscriptsStore.setState({ byId: {} });
  vi.restoreAllMocks();
});

/** The Context window section: its text and bar width (null when there is no bar). */
async function contextWindow(expected: string) {
  const heading = await screen.findByText("Context window");
  const section = heading.closest("section") as HTMLElement;
  await waitFor(() => expect(section.textContent).toContain(expected));
  const bar = section.querySelector<HTMLElement>(".bg-primary");
  return { text: section.textContent ?? "", barWidth: bar?.style.width ?? null };
}

function render(over: Partial<Session> = {}) {
  renderWithClient(<DetailsPanel session={session(over)} />, undefined, { withRouter: true });
}

const MADE_UP = ["68k", "200k", "$1.84"];

function CompactionSwitchHarness({ sessionA, sessionB }: { sessionA: Session; sessionB: Session }) {
  const [active, setActive] = useState<Session>(sessionA);
  return (
    <>
      <button type="button" data-testid="switch-to-a" onClick={() => setActive(sessionA)}>
        A
      </button>
      <button type="button" data-testid="switch-to-b" onClick={() => setActive(sessionB)}>
        B
      </button>
      <DetailsPanel session={active} />
      <GeneralSettings />
    </>
  );
}

describe("DetailsPanel context window (§12.6: cost sources are labelled honestly)", () => {
  it("shows no figures for a session that has not reported usage yet", async () => {
    ledger({ turns: 0 });
    render();
    const { text, barWidth } = await contextWindow("No usage yet");
    for (const figure of MADE_UP) expect(text).not.toContain(figure);
    expect(text).toContain("—");
    expect(barWidth).toBeNull();
  });

  it("shows a Codex session's estimated ledger cost when the provider reports none", async () => {
    liveUsage({ contextTokens: 12_000, contextWindow: 272_000, inputTokens: 9_000 });
    ledger({ turns: 2, costUsd: 0.12, estimatedCostUsd: 0.12 });
    render();
    const { text, barWidth } = await contextWindow("≈ $0.12 this session");
    expect(text).toContain("12K / 272K tokens");
    for (const figure of MADE_UP) expect(text).not.toContain(figure);
    expect(Number.parseFloat(barWidth ?? "")).toBeCloseTo((12_000 / 272_000) * 100);
  });

  it("labels a subscription's cost as API-equivalent and shows no bar without a window", async () => {
    liveUsage({ contextTokens: 50_000, costUsd: 0.05 });
    ledger({ turns: 3, costUsd: 0.42 }, "subscription");
    render({ provider: "claude", model: "opus" });
    const { text, barWidth } = await contextWindow("$0.42 API-equivalent");
    expect(text).toContain("50K / — tokens");
    expect(text).not.toContain("$0.05");
    for (const figure of MADE_UP) expect(text).not.toContain(figure);
    expect(barWidth).toBeNull();
  });

  it("says a session is not priced instead of showing a cost, like the header chip", async () => {
    liveUsage({ inputTokens: 4_000 });
    ledger({ turns: 2, unpricedTurns: 2, inputTokens: 4_000 });
    renderWithClient(
      <>
        <SessionCostChip sessionId={ID} />
        <DetailsPanel session={session()} />
      </>,
      undefined,
      { withRouter: true },
    );
    const { text, barWidth } = await contextWindow("Not priced");
    expect(text).not.toContain("$");
    for (const figure of MADE_UP) expect(text).not.toContain(figure);
    expect(barWidth).toBeNull();
    expect((await screen.findByTestId("session-cost")).textContent).toBe("Not priced·4k tok");
  });

  it("hydrates unknown context usage from live Rust REST wire JSON without showing false 0%", async () => {
    const parsed = SessionUsage.parse({
      sessionId: ID,
      totals: {
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        reasoningTokens: 0,
        totalTokens: 0,
        costUsd: 0,
        resolvedCostUsd: null,
        costStatus: "no_data",
        usageStatus: "no_data",
        estimatedCostUsd: 0,
        unpricedTurns: 0,
        turns: 0,
        sessions: 0,
        cacheHitRate: null,
      },
      turns: 0,
      contextUsage: {
        model: "claude-sonnet-4-6",
        usageStatus: "unknown",
        usedTokens: null,
        remainingTokens: null,
        contextWindowTokens: 200_000,
        usedPercent: null,
        compaction: {
          owner: "provider",
          source: "provider_default",
          inheritedFrom: "provider",
          thresholdPercent: null,
          thresholdTokens: null,
          wouldTrigger: null,
          autoCompactCount: 0,
          manualCompactCount: 0,
          totalCompactCount: 0,
        },
      },
    });
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(parsed);
    renderWithClient(
      <>
        <SessionCostChip sessionId={ID} />
        <DetailsPanel session={session({ provider: "claude", model: "claude-sonnet-4-6" })} />
      </>,
      undefined,
      { withRouter: true },
    );
    const { text, barWidth } = await contextWindow("No usage yet");
    const reading = await screen.findByTestId("context-window-reading");
    expect(reading.textContent).toBe("— / 200K tokens");
    expect(reading.getAttribute("data-usage-status")).toBe("unknown");
    expect(text).not.toMatch(/\b0%/);
    expect(text).not.toMatch(/\b0\s*\/\s*\d/);
    expect(barWidth).toBeNull();
    expect(screen.queryByTestId("session-cost")).toBeNull();
  });

  it("hydrates observed 0 tokens from live Rust REST wire JSON distinctly from unknown", async () => {
    const parsed = SessionUsage.parse({
      sessionId: ID,
      totals: {
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        reasoningTokens: 0,
        totalTokens: 0,
        costUsd: 0,
        resolvedCostUsd: 0,
        costStatus: "reported",
        usageStatus: "observed",
        estimatedCostUsd: 0,
        unpricedTurns: 0,
        turns: 1,
        sessions: 1,
        cacheHitRate: null,
      },
      turns: 1,
      contextUsage: {
        model: "claude-sonnet-4-6",
        usageStatus: "observed",
        usedTokens: 0,
        remainingTokens: 200_000,
        contextWindowTokens: 200_000,
        usedPercent: 0,
        compaction: {
          owner: "provider",
          source: "provider_default",
          inheritedFrom: "provider",
          thresholdPercent: null,
          thresholdTokens: null,
          wouldTrigger: null,
          autoCompactCount: 0,
          manualCompactCount: 0,
          totalCompactCount: 0,
        },
      },
    });
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(parsed);
    renderWithClient(
      <>
        <SessionCostChip sessionId={ID} />
        <DetailsPanel session={session({ provider: "claude", model: "claude-sonnet-4-6" })} />
      </>,
      undefined,
      { withRouter: true },
    );
    const { text, barWidth } = await contextWindow("$0.00 this session");
    const reading = await screen.findByTestId("context-window-reading");
    expect(reading.textContent).toBe("0 / 200K tokens · 0%");
    expect(reading.getAttribute("data-usage-status")).toBe("observed");
    expect(text).not.toContain("No usage yet");
    expect(barWidth).toBe("0%");
    expect((await screen.findByTestId("session-cost")).textContent).toBe("$0.00·0 tok");
  });

  function observedUsage() {
    return SessionUsage.parse({
      sessionId: ID,
      totals: {
        inputTokens: 140_000,
        outputTokens: 10_000,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        reasoningTokens: 0,
        totalTokens: 150_000,
        costUsd: 0.85,
        resolvedCostUsd: 0.85,
        costStatus: "estimated",
        usageStatus: "observed",
        estimatedCostUsd: 0.85,
        unpricedTurns: 0,
        turns: 2,
        sessions: 1,
        cacheHitRate: null,
      },
      turns: 2,
      latestTurnContextTokens: 150_000,
      contextUsage: {
        model: "claude-opus-4-6",
        usageStatus: "observed",
        usedTokens: 150_000,
        remainingTokens: 50_000,
        contextWindowTokens: 200_000,
        usedPercent: 75,
        compaction: {
          owner: "user",
          source: "user_setting",
          inheritedFrom: "global",
          thresholdPercent: 70,
          thresholdTokens: 140_000,
          wouldTrigger: true,
          autoCompactCount: 1,
          manualCompactCount: 0,
          totalCompactCount: 1,
        },
      },
    });
  }

  it("keeps only the observed context on a null reading and clears both warnings after recovery", async () => {
    const initial = observedUsage();
    const recovered = SessionUsage.parse({
      ...initial,
      contextUsage: {
        ...initial.contextUsage,
        usedTokens: 0,
        remainingTokens: 200_000,
        usedPercent: 0,
      },
    });
    const ledgerOnly = {
      ...initial,
      totals: { ...initial.totals, turns: 3, costUsd: 1.25, totalTokens: 160_000 },
      contextUsage: null,
    };
    const http = createHttpUsageApi("http://localhost");
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(Response.json(initial))
      .mockResolvedValueOnce(Response.json(ledgerOnly))
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce(Response.json(recovered));
    vi.spyOn(mockUsageApi, "session").mockImplementation(http.session);
    const { queryClient } = renderWithClient(<DetailsPanel session={session()} />, undefined, {
      withRouter: true,
    });
    const refresh = () =>
      act(() => queryClient.refetchQueries({ queryKey: usageKeys.session(ID) }));
    await contextWindow("150K / 200K tokens · 75%");
    await refresh();
    await screen.findByText("Showing the last reported context usage.");
    expect(screen.getByTestId("context-window-reading").textContent).toContain("75%");
    expect(screen.getByTestId("details-cost").textContent).toContain("$1.25");
    expect(screen.getByTestId("details-total-tokens").textContent).toBe("160k tok · 3 turns");
    await refresh();
    await screen.findByText("Could not refresh. Showing previous usage.");
    expect(screen.getByTestId("context-window-reading").textContent).toContain("75%");
    await refresh();
    await contextWindow("0 / 200K tokens · 0%");
    expect(screen.queryByText(/Showing (the last reported context|previous) usage/)).toBeNull();
  });

  it.each(["bot:demo", "room:demo"] as const)(
    "keeps the %s meter open on missing context and respects a fresh unknown reading",
    async (sessionId) => {
      const initial = { ...observedUsage(), sessionId };
      const read = vi
        .spyOn(mockUsageApi, "session")
        .mockResolvedValueOnce(initial)
        .mockResolvedValue({ ...initial, contextUsage: undefined });
      const { queryClient } = renderWithClient(
        <ComposerContextToolsButton
          source={{ usageSessionId: sessionId, refreshKey: "ready" }}
          onAttach={vi.fn()}
        />,
      );
      const trigger = await screen.findByRole("button", { name: "Input tools" });
      await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
      fireEvent.keyDown(trigger, { key: "Enter" });
      const menuItem = await screen.findByRole("menuitem", { name: /Context .*75%/ });
      expect(read).toHaveBeenCalledTimes(1);
      expect(menuItem.getAttribute("aria-label")).not.toContain("Previous usage");
      fireEvent.click(menuItem);
      await screen.findByText("Showing the last reported context usage.");
      expect(screen.getByTestId("context-window-reading").textContent).toContain("75%");
      expect(read).toHaveBeenCalledTimes(2);
      const staleDialog = await screen.findByRole("dialog", { name: "Context" });
      fireEvent.keyDown(staleDialog, { key: "Escape" });
      await waitFor(() => {
        expect(screen.queryByRole("dialog", { name: "Context" })).toBeNull();
        expect(document.activeElement).toBe(trigger);
      });
      fireEvent.keyDown(trigger, { key: "Enter" });
      const staleMenuItem = await screen.findByRole("menuitem", { name: /Context .*75%/ });
      expect(staleMenuItem.getAttribute("aria-label")).toContain("Previous usage");
      expect(read).toHaveBeenCalledTimes(2);
      fireEvent.click(staleMenuItem);
      await screen.findByText("Showing the last reported context usage.");
      expect(read).toHaveBeenCalledTimes(3);
      read.mockResolvedValue(
        SessionUsage.parse({
          ...initial,
          contextUsage: {
            ...initial.contextUsage,
            usageStatus: "unknown",
            usedTokens: null,
            remainingTokens: null,
            usedPercent: null,
          },
        }),
      );
      await act(() => queryClient.refetchQueries({ queryKey: usageKeys.session(sessionId) }));
      await contextWindow("— / 200K tokens");
      expect(screen.queryByText(/Showing the last reported context usage/)).toBeNull();
      read.mockResolvedValue({ ...initial, contextUsage: undefined });
      await act(() => queryClient.refetchQueries({ queryKey: usageKeys.session(sessionId) }));
      await screen.findByText("Showing the last reported context usage.");
      await contextWindow("— / 200K tokens");
      read.mockResolvedValue(initial);
      await act(() => queryClient.refetchQueries({ queryKey: usageKeys.session(sessionId) }));
      await contextWindow("150K / 200K tokens · 75%");
      expect(screen.queryByText(/Showing the last reported context usage/)).toBeNull();
      const callsBeforeRefreshMenu = read.mock.calls.length;
      fireEvent.keyDown(trigger, { key: "Enter" });
      const refreshedItem = await screen.findByRole("menuitem", { name: /Context .*75%/ });
      expect(refreshedItem.getAttribute("aria-label")).not.toContain("Previous usage");
      expect(read.mock.calls.length).toBe(callsBeforeRefreshMenu);
    },
  );

  it("never displays another conversation's reading or reuses its context on an empty response", async () => {
    const a = observedUsage();
    const b = { ...a, sessionId: "s-other", contextUsage: undefined };
    const read = vi.spyOn(mockUsageApi, "session").mockResolvedValue(a);
    const { queryClient } = renderWithClient(
      <CompactionSwitchHarness sessionA={session()} sessionB={session({ id: b.sessionId })} />,
      undefined,
      { withRouter: true },
    );
    await contextWindow("150K / 200K tokens · 75%");
    fireEvent.click(screen.getByTestId("switch-to-b"));
    const queryKey = usageKeys.session(b.sessionId);
    await waitFor(() => expect(queryClient.getQueryState(queryKey)?.status).toBe("error"));
    expect(screen.getByTestId("context-window-reading").textContent).toBe("—");
    expect(screen.queryByTestId("details-cost")).toBeNull();
    read.mockResolvedValue(b);
    await act(() => queryClient.refetchQueries({ queryKey }));
    await screen.findByTestId("details-cost");
    expect(screen.getByTestId("context-window-reading").textContent).toBe("—");
    expect(screen.queryByText(/Showing the last reported context usage/)).toBeNull();
    fireEvent.click(screen.getByTestId("switch-to-a"));
    await contextWindow("150K / 200K tokens · 75%");
  });

  it("hydrates observed positive tokens and compaction policy after model switch", async () => {
    const parsed = observedUsage();
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(parsed);
    renderWithClient(
      <>
        <SessionCostChip sessionId={ID} />
        <DetailsPanel session={session({ provider: "claude", model: "claude-opus-4-6" })} />
      </>,
      undefined,
      { withRouter: true },
    );
    const { barWidth } = await contextWindow("≈ $0.85 this session");
    const reading = await screen.findByTestId("context-window-reading");
    expect(reading.textContent).toBe("150K / 200K tokens · 75%");
    expect(reading.getAttribute("data-usage-status")).toBe("observed");
    expect(barWidth).toBe("75%");
    const policy = await screen.findByTestId("context-compaction-policy");
    expect(policy.textContent).toBe("Auto-compact at 70% (140K tokens) · threshold reached");
    expect((await screen.findByTestId("session-cost")).textContent).toBe("≈ $0.85·150k tok");
    expect((await screen.findByTestId("details-total-tokens")).textContent).toBe(
      "150k tok · 2 turns",
    );
  });

  it("surfaces cumulative totalTokens separately from context window and wires compaction override + release (#860)", async () => {
    expect(
      UpdateSessionRequest.parse({ autoCompactMode: "custom", autoCompactThresholdPercent: 50 }),
    ).toEqual({ autoCompactMode: "custom", autoCompactThresholdPercent: 50 });
    expect(UpdateSessionRequest.parse({ autoCompactMode: "provider" })).toEqual({
      autoCompactMode: "provider",
    });
    expect(UpdateSessionRequest.parse({ autoCompactMode: "inherit" })).toEqual({
      autoCompactMode: "inherit",
    });
    expect(
      Settings.parse({ compaction: { autoCompactThresholdPercent: 50 } }).compaction
        .autoCompactThresholdPercent,
    ).toBe(50);

    const parsed = SessionUsage.parse({
      sessionId: ID,
      totals: {
        inputTokens: 280_000,
        outputTokens: 3_500,
        cacheReadTokens: 70_000,
        cacheWriteTokens: 0,
        reasoningTokens: 500,
        totalTokens: 354_000,
        costUsd: 1.42,
        resolvedCostUsd: 1.42,
        costStatus: "estimated",
        usageStatus: "observed",
        estimatedCostUsd: 1.42,
        unpricedTurns: 0,
        turns: 2,
        sessions: 1,
        cacheHitRate: 0.2,
      },
      turns: 2,
      latestTurnContextTokens: 162_000,
      contextUsage: {
        model: "claude-sonnet-4-6",
        usageStatus: "observed",
        usedTokens: 162_000,
        remainingTokens: 38_000,
        contextWindowTokens: 200_000,
        usedPercent: 81,
        compaction: {
          owner: "session",
          source: "session_override",
          inheritedFrom: null,
          thresholdPercent: 50,
          thresholdTokens: 100_000,
          wouldTrigger: true,
          autoCompactCount: 2,
          manualCompactCount: 1,
          totalCompactCount: 3,
        },
      },
    });
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(parsed);
    const client = createMockClient();
    const updateSpy = vi.spyOn(client, "updateSession").mockResolvedValue(session());

    renderWithClient(
      <DetailsPanel session={session({ provider: "claude", model: "claude-sonnet-4-6" })} />,
      client,
      { withRouter: true },
    );

    await contextWindow("354k tok · 2 turns");
    expect(screen.getByTestId("context-window-reading").textContent).toBe(
      "162K / 200K tokens · 81%",
    );
    expect(screen.getByTestId("details-total-tokens").textContent).toBe("354k tok · 2 turns");
    expect(screen.getByTestId("context-compaction-source").textContent).toBe("Session override");
    expect(screen.getByTestId("context-compaction-counts").textContent).toBe(
      "Compactions · Auto 2 · Manual 1 · Total 3",
    );

    fireEvent.change(screen.getByTestId("compaction-threshold-input"), { target: { value: "65" } });
    fireEvent.click(screen.getByTestId("compaction-apply-custom"));
    await waitFor(() =>
      expect(updateSpy).toHaveBeenCalledWith(ID, {
        autoCompactMode: "custom",
        autoCompactThresholdPercent: 65,
      }),
    );
    await waitFor(() =>
      expect(
        (screen.getByTestId("compaction-delegate-provider") as HTMLButtonElement).disabled,
      ).toBe(false),
    );

    fireEvent.click(screen.getByTestId("compaction-delegate-provider"));
    await waitFor(() =>
      expect(updateSpy).toHaveBeenCalledWith(ID, { autoCompactMode: "provider" }),
    );
    await waitFor(() =>
      expect(
        (screen.getByTestId("compaction-release-override") as HTMLButtonElement).disabled,
      ).toBe(false),
    );

    const releaseBtn = screen.getByTestId("compaction-release-override") as HTMLButtonElement;
    expect(releaseBtn.disabled).toBe(false);
    fireEvent.click(releaseBtn);
    await waitFor(() => expect(updateSpy).toHaveBeenCalledWith(ID, { autoCompactMode: "inherit" }));
  });

  it("resets threshold draft across cached session switches (65% -> 80%) and rejects 1e2 and 65.9 in session and global controls (#1185)", async () => {
    const makeUsage = (sessionId: string, thresholdPercent: number) =>
      SessionUsage.parse({
        sessionId,
        totals: {
          inputTokens: 100_000,
          outputTokens: 1_000,
          cacheReadTokens: 0,
          cacheWriteTokens: 0,
          reasoningTokens: 0,
          totalTokens: 101_000,
          costUsd: 0.4,
          resolvedCostUsd: 0.4,
          costStatus: "estimated",
          usageStatus: "observed",
          estimatedCostUsd: 0.4,
          unpricedTurns: 0,
          turns: 1,
          sessions: 1,
          cacheHitRate: null,
        },
        turns: 1,
        latestTurnContextTokens: 101_000,
        contextUsage: {
          model: "claude-sonnet-4-6",
          usageStatus: "observed",
          usedTokens: 101_000,
          remainingTokens: 99_000,
          contextWindowTokens: 200_000,
          usedPercent: 51,
          compaction: {
            owner: "session",
            source: "session_override",
            inheritedFrom: null,
            thresholdPercent,
            thresholdTokens: thresholdPercent * 2_000,
            wouldTrigger: false,
            autoCompactCount: 0,
            manualCompactCount: 0,
            totalCompactCount: 0,
          },
        },
      });

    vi.spyOn(mockUsageApi, "session").mockImplementation(async (sessionId: string) =>
      sessionId === "s-a" ? makeUsage("s-a", 65) : makeUsage("s-b", 80),
    );
    const client = createMockClient();
    const updateSessionSpy = vi
      .spyOn(client, "updateSession")
      .mockImplementation(async (id) => session({ id }));
    const updateSettingsSpy = vi.spyOn(client, "updateSettings");

    const sessionA = session({ id: "s-a", provider: "claude", model: "claude-sonnet-4-6" });
    const sessionB = session({ id: "s-b", provider: "claude", model: "claude-sonnet-4-6" });

    renderWithClient(<CompactionSwitchHarness sessionA={sessionA} sessionB={sessionB} />, client, {
      withRouter: true,
    });

    await waitFor(() =>
      expect((screen.getByTestId("compaction-threshold-input") as HTMLInputElement).value).toBe(
        "65",
      ),
    );

    fireEvent.click(screen.getByTestId("switch-to-b"));
    await waitFor(() =>
      expect((screen.getByTestId("compaction-threshold-input") as HTMLInputElement).value).toBe(
        "80",
      ),
    );

    fireEvent.click(screen.getByTestId("switch-to-a"));
    await waitFor(() =>
      expect((screen.getByTestId("compaction-threshold-input") as HTMLInputElement).value).toBe(
        "65",
      ),
    );

    fireEvent.click(screen.getByTestId("switch-to-b"));
    await waitFor(() =>
      expect((screen.getByTestId("compaction-threshold-input") as HTMLInputElement).value).toBe(
        "80",
      ),
    );

    fireEvent.click(screen.getByTestId("compaction-apply-custom"));
    await waitFor(() =>
      expect(updateSessionSpy).toHaveBeenCalledWith("s-b", {
        autoCompactMode: "custom",
        autoCompactThresholdPercent: 80,
      }),
    );
    expect(updateSessionSpy).not.toHaveBeenCalledWith("s-b", {
      autoCompactMode: "custom",
      autoCompactThresholdPercent: 65,
    });
    updateSessionSpy.mockClear();

    for (const invalid of ["1e2", "65.9", "0", "101", "-5"]) {
      const input = screen.getByTestId("compaction-threshold-input") as HTMLInputElement;
      const applyBtn = screen.getByTestId("compaction-apply-custom") as HTMLButtonElement;
      fireEvent.change(input, { target: { value: invalid } });
      expect(applyBtn.disabled).toBe(true);
      fireEvent.click(applyBtn);

      const globalInput = screen.getByTestId("global-compaction-input") as HTMLInputElement;
      const globalApply = screen.getByTestId("global-compaction-apply") as HTMLButtonElement;
      fireEvent.change(globalInput, { target: { value: invalid } });
      expect(globalApply.disabled).toBe(true);
      fireEvent.click(globalApply);
    }

    expect(updateSessionSpy).not.toHaveBeenCalled();
    expect(updateSettingsSpy).not.toHaveBeenCalled();
  });
});

describe("manual compaction", () => {
  const originalLanguage = useLocaleStore.getState().language;
  afterEach(() => {
    useLocaleStore.setState({ language: originalLanguage });
  });

  it("confirms the active conversation in Korean and never submits a cancelled request", async () => {
    useLocaleStore.setState({ language: "ko" });
    const client = createMockClient();
    const compact = vi
      .spyOn(client, "compactSession")
      .mockImplementation(() => new Promise(() => {}));
    renderWithClient(
      <DetailsPanel session={session({ provider: "claude", resumeToken: "ready" })} />,
      client,
      { withRouter: true },
    );
    expect(await screen.findByText("대화 문맥")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "문맥 압축" }));
    fireEvent.click(await screen.findByRole("button", { name: "취소" }));
    expect(compact).not.toHaveBeenCalled();
    fireEvent.click(await screen.findByRole("button", { name: "문맥 압축" }));
    fireEvent.click(await screen.findByRole("button", { name: "지금 압축" }));
    await waitFor(() => expect(compact).toHaveBeenCalledTimes(1));
    expect(compact).toHaveBeenCalledWith(ID);
    expect(((await screen.findByTestId("compact-now")) as HTMLButtonElement).disabled).toBe(true);
  });

  it("closes the confirmation on session switch and blocks a running turn", async () => {
    const client = createMockClient();
    const compact = vi.spyOn(client, "compactSession");
    const a = session({ provider: "claude", resumeToken: "ready" });
    renderWithClient(
      <CompactionSwitchHarness
        sessionA={a}
        sessionB={{ ...a, id: "s-other", status: "running" }}
      />,
      client,
      { withRouter: true },
    );
    fireEvent.click(await screen.findByTestId("compact-now"));
    expect(await screen.findByRole("dialog")).toBeTruthy();
    fireEvent.click(screen.getByTestId("switch-to-b"));
    expect(screen.queryByRole("dialog")).toBeNull();
    const button = (await screen.findByTestId("compact-now")) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    const reason = document.getElementById(button.getAttribute("aria-describedby") ?? "");
    expect(reason?.textContent).toBeTruthy();
    expect(reason?.textContent).toBe(button.title);
    expect(compact).not.toHaveBeenCalled();
  });
});

it.each(["room:demo", "bot:demo"])(
  "keeps the usage key and rejects unrelated data for %s",
  async (id) => {
    ledger({});
    const data = await mockUsageApi.session(ID);
    const fetcher = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(Response.json(data))
      .mockResolvedValueOnce(Response.json({ ...data, sessionId: id }));
    const api = createHttpUsageApi("http://localhost");
    await expect(api.session(id)).rejects.toThrow("session_usage_id_mismatch");
    expect(fetcher.mock.calls[0]?.[0]).toBe(`http://localhost/api/usage/sessions/${id}`);
    await expect(api.session(id)).resolves.toMatchObject({ sessionId: id });
  },
);

it("renders Desk bot window policy, split counts, and scopes query by conversationId (#1896)", async () => {
  const botUsage = SessionUsage.parse({
    sessionId: "bot:demo",
    totals: {
      inputTokens: 12_000,
      outputTokens: 400,
      cacheReadTokens: 0,
      cacheWriteTokens: 0,
      reasoningTokens: 0,
      totalTokens: 12_400,
      costUsd: 0.05,
      resolvedCostUsd: 0.05,
      costStatus: "estimated",
      usageStatus: "observed",
      estimatedCostUsd: 0.05,
      unpricedTurns: 0,
      turns: 12,
      sessions: 1,
      cacheHitRate: null,
    },
    turns: 12,
    latestTurnContextTokens: 12_000,
    contextUsage: {
      model: "claude-sonnet-4-6",
      usageStatus: "observed",
      usedTokens: 12_000,
      remainingTokens: 188_000,
      contextWindowTokens: 200_000,
      usedPercent: 6,
      compaction: {
        owner: "desk",
        source: "desk_bot_window",
        inheritedFrom: null,
        thresholdPercent: null,
        thresholdTokens: null,
        wouldTrigger: null,
        recentMessagesWindow: 20,
        scope: "conversation",
        conversationId: "conv-a",
        autoCompactCount: 3,
        manualCompactCount: 0,
        totalCompactCount: 3,
        deskCompactCount: 2,
        providerCompactCount: 1,
        countStatus: "exact",
      },
    },
  });
  const spy = vi.spyOn(mockUsageApi, "session").mockResolvedValue(botUsage);
  renderWithClient(
    <ComposerContextToolsButton
      source={{ usageSessionId: "bot:demo", conversationId: "conv-a", refreshKey: "m-12" }}
      onAttach={vi.fn()}
    />,
  );
  const trigger = await screen.findByRole("button", { name: "Input tools" });
  expect(spy).toHaveBeenCalledWith("bot:demo", "conv-a");
  fireEvent.keyDown(trigger, { key: "Enter" });
  const meter = await screen.findByRole("menuitem", { name: /Context .*6%/ });
  fireEvent.click(meter);
  expect((await screen.findByTestId("context-compaction-policy")).textContent).toBe(
    "Last 20 messages · Global user threshold not applied",
  );
  expect(screen.getByTestId("context-compaction-source").textContent).toBe(
    "Desk direct summary (last 20 messages)",
  );
  expect(screen.getByTestId("context-compaction-counts").textContent).toBe(
    "Compactions · Desk 2 · Provider 1 · Total 3",
  );
  expect(screen.queryByTestId("session-compaction-controls")).toBeNull();
});
