import { type Session, SessionUsage, type UsageTotals } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { GeneralSettings } from "@/components/settings/sections-core";
import { createHttpUsageApi, usageKeys } from "@/components/usage/api";
import { mockUsageApi } from "@/components/usage/mock-data";
import { SessionCostChip } from "@/components/usage/session-cost";
import { DetailsPanel } from "@/components/workbench/details-panel";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { offlineActionErrorMessage } from "@/lib/offline-guard";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useCompactionStatusStore } from "@/stores/compaction-status";
import { useConnectionStore } from "@/stores/connection";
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
      displayOutputTokens: 0,
      totalTokens: 0,
      unknownTokenTurns: 0,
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
  useCompactionStatusStore.getState().resetAll();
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
  it("hydrates unknown context usage from live Rust REST wire JSON without showing false 0%", async () => {
    const parsed = SessionUsage.parse({
      sessionId: ID,
      totals: {
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        reasoningTokens: 0,
        displayOutputTokens: 0,
        totalTokens: 0,
        unknownTokenTurns: 0,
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

  function observedUsage() {
    return SessionUsage.parse({
      sessionId: ID,
      totals: {
        inputTokens: 140_000,
        outputTokens: 10_000,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        reasoningTokens: 0,
        displayOutputTokens: 10_000,
        totalTokens: 150_000,
        unknownTokenTurns: 0,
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

  it("never displays another conversation's reading or reuses its context on an empty response", async () => {
    const a = observedUsage();
    const b = { ...a, sessionId: "s-other", contextUsage: undefined, usageComplete: false };
    const read = vi.spyOn(mockUsageApi, "session").mockResolvedValue(a);
    const { queryClient } = renderWithClient(
      <CompactionSwitchHarness sessionA={session()} sessionB={session({ id: b.sessionId })} />,
      undefined,
      { withRouter: true },
    );
    await contextWindow("150K / 200K tokens · 75%");
    expect(screen.getByTestId("details-total-tokens").textContent).toBe("150k tok · 2 turns");
    fireEvent.click(screen.getByTestId("switch-to-b"));
    const queryKey = usageKeys.session(b.sessionId);
    await waitFor(() => expect(queryClient.getQueryState(queryKey)?.status).toBe("error"));
    expect(screen.getByTestId("context-window-reading").textContent).toBe("—");
    expect(screen.queryByTestId("details-cost")).toBeNull();
    read.mockResolvedValue(b);
    await act(() => queryClient.refetchQueries({ queryKey }));
    await screen.findByTestId("details-cost");
    expect(screen.getByTestId("details-total-tokens").textContent).toBe("~150k tok · 2 turns");
    expect(screen.getByTestId("context-window-reading").textContent).toBe("—");
    expect(screen.queryByText(/Showing the last reported context usage/)).toBeNull();
    fireEvent.click(screen.getByTestId("switch-to-a"));
    await contextWindow("150K / 200K tokens · 75%");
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
          displayOutputTokens: 1000,
          totalTokens: 101_000,
          unknownTokenTurns: 0,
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
    useConnectionStore.getState().resetHostConnection();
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
    fireEvent.click(await screen.findByRole("button", { name: "지금 압축" }));
    fireEvent.click(await screen.findByRole("button", { name: "취소" }));
    expect(compact).not.toHaveBeenCalled();
    fireEvent.click(await screen.findByRole("button", { name: "지금 압축" }));
    fireEvent.click(await screen.findByRole("button", { name: "지금 압축" }));
    await waitFor(() => expect(compact).toHaveBeenCalledTimes(1));
    expect(compact).toHaveBeenCalledWith(ID);
    expect(((await screen.findByTestId("compact-now")) as HTMLButtonElement).disabled).toBe(true);
  });

  it("closes the confirmation on session switch and warns that a running turn will stop", async () => {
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
    fireEvent.click(await screen.findByTestId("compact-now"));
    expect((await screen.findByRole("dialog")).textContent).toMatch(
      /Stop the running turn|실행 중인 답변을 멈추고/,
    );
    expect(compact).not.toHaveBeenCalled();
  });

  it.each(["claude", "acme-local"])(
    "allows running and queued compaction when %s reports capabilities.compact=true and hides the button when false",
    async (providerId) => {
      useLocaleStore.setState({ language: "en" });
      const makeProviderClient = (canCompact: boolean) => {
        const client = createMockClient();
        const origSnapshot = client.getSnapshot.bind(client);
        vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
          const snap = await origSnapshot();
          const template = snap.runner.providers[0];
          if (!template) throw new Error("expected provider template in mock snapshot");
          const entry = {
            ...template,
            id: providerId,
            displayName: providerId,
            capabilities: { ...template.capabilities, compact: canCompact },
          };
          const providers = snap.runner.providers.some((p) => p.id === providerId)
            ? snap.runner.providers.map((p) => (p.id === providerId ? entry : p))
            : [...snap.runner.providers, entry];
          return { ...snap, runner: { ...snap.runner, providers } };
        });
        return client;
      };

      const clientTrue = makeProviderClient(true);
      const compactSpy = vi.spyOn(clientTrue, "compactSession");
      const runningView = renderWithClient(
        <DetailsPanel
          session={session({ provider: providerId, resumeToken: "ready", status: "running" })}
        />,
        clientTrue,
        { withRouter: true },
      );
      const runningBtn = (await screen.findByTestId("compact-now")) as HTMLButtonElement;
      expect(runningBtn.disabled).toBe(false);
      fireEvent.click(runningBtn);
      const runningDialog = await screen.findByRole("dialog");
      expect(runningDialog.textContent).toContain("Stop the running turn");
      fireEvent.click(within(runningDialog).getByRole("button", { name: "Cancel" }));
      runningView.unmount();

      const queuedView = renderWithClient(
        <DetailsPanel
          session={session({ provider: providerId, resumeToken: "ready", status: "queued" })}
        />,
        clientTrue,
        { withRouter: true },
      );
      const queuedBtn = (await screen.findByTestId("compact-now")) as HTMLButtonElement;
      expect(queuedBtn.disabled).toBe(false);
      fireEvent.click(queuedBtn);
      const queuedDialog = await screen.findByRole("dialog");
      expect(queuedDialog.textContent).toContain("keeping waiting messages");
      fireEvent.click(within(queuedDialog).getByRole("button", { name: "Cancel" }));
      expect(compactSpy).not.toHaveBeenCalled();
      queuedView.unmount();

      const clientFalse = makeProviderClient(false);
      renderWithClient(
        <DetailsPanel
          session={session({ provider: providerId, resumeToken: "ready", status: "running" })}
        />,
        clientFalse,
        { withRouter: true },
      );
      await screen.findByText("Context window");
      expect(screen.queryByTestId("compact-now")).toBeNull();
    },
  );

  it("blocks compact and disables an open confirm dialog when view-only or disconnected", async () => {
    useLocaleStore.setState({ language: "en" });
    const client = createMockClient();
    const compactSpy = vi.spyOn(client, "compactSession");
    renderWithClient(
      <DetailsPanel
        session={session({ provider: "claude", resumeToken: "ready", status: "running" })}
      />,
      client,
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("compact-now"));
    const dialog = await screen.findByRole("dialog");
    const confirmBtn = within(dialog).getByRole("button", {
      name: "Confirm compaction",
    }) as HTMLButtonElement;
    expect(confirmBtn.disabled).toBe(false);

    act(() => {
      useConnectionStore.getState().setViewOnly(useConnectionStore.getState().connectionPeriod);
    });
    expect(confirmBtn.disabled).toBe(true);
    expect(dialog.textContent).toContain(VIEW_ONLY_CHANGE_REASON);
    fireEvent.click(confirmBtn);

    act(() => {
      useConnectionStore.getState().resetHostConnection();
      useConnectionStore.getState().markDisconnected(Date.now());
    });
    expect(confirmBtn.disabled).toBe(true);
    expect(dialog.textContent).toContain(offlineActionErrorMessage("en"));
    fireEvent.click(confirmBtn);
    expect(compactSpy).not.toHaveBeenCalled();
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
