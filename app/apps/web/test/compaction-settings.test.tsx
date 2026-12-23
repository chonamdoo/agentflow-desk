import { SessionUsage } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ContextWindow } from "@/components/composer/context-window";
import { TooltipProvider } from "@/components/ui/tooltip";
import { mockUsageApi } from "@/components/usage/mock-data";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { COMPACTION_SETTINGS_ANCHOR } from "@/lib/compact-session";
import { enSettings } from "@/lib/i18n/messages/en-settings";
import { koSettings } from "@/lib/i18n/messages/ko-settings";
import { startRealtime } from "@/lib/realtime";
import { createAppRouter } from "@/router";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";
import "./focused-deeplink-setup";

let stop: (() => void) | undefined;

async function openSettings(client: CodeDenClient) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  stop = startRealtime(client, queryClient);
  const router = createAppRouter(createMemoryHistory({ initialEntries: ["/settings/general"] }));
  render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  await screen.findByTestId("global-compaction-setting", {}, { timeout: 10_000 });
}

function close() {
  cleanup();
  stop?.();
  stop = undefined;
}

const idleSwitch = () => screen.getByTestId("idle-compaction-switch");
const minInput = () => screen.getByTestId("idle-compaction-min-input") as HTMLInputElement;
const minApply = () => screen.getByTestId("idle-compaction-min-apply") as HTMLButtonElement;

beforeEach(() => {
  localStorage.clear();
  useLocaleStore.getState().setLanguage("en");
});

afterEach(() => {
  close();
  vi.restoreAllMocks();
});

describe("idle compaction settings", () => {
  it("saves the switch and the minimum usage, and shows them again after a reload", async () => {
    const client = createMockClient();
    const save = vi.spyOn(client, "updateSettings");
    await openSettings(client);

    expect(document.getElementById(COMPACTION_SETTINGS_ANCHOR)?.contains(idleSwitch())).toBe(true);
    expect(idleSwitch().getAttribute("aria-checked")).toBe("false");
    expect(screen.queryByTestId("idle-compaction-min-input")).toBeNull();

    fireEvent.click(idleSwitch());
    await waitFor(() => expect(idleSwitch().getAttribute("aria-checked")).toBe("true"));
    expect(save).toHaveBeenLastCalledWith({ compaction: { idleCompactEnabled: true } });
    expect(minInput().value).toBe("50");

    fireEvent.change(minInput(), { target: { value: "70" } });
    fireEvent.click(minApply());
    await waitFor(() =>
      expect(save).toHaveBeenLastCalledWith({ compaction: { idleCompactMinUsedPercent: 70 } }),
    );

    await waitFor(async () =>
      expect((await client.getSnapshot()).settings.compaction).toMatchObject({
        idleCompactEnabled: true,
        idleCompactMinUsedPercent: 70,
      }),
    );
    close();
    await openSettings(client);
    expect(idleSwitch().getAttribute("aria-checked")).toBe("true");
    expect(minInput().value).toBe("70");
  });

  it("refuses a minimum usage outside 40 to 90", async () => {
    const client = createMockClient();
    await openSettings(client);
    fireEvent.click(idleSwitch());
    await screen.findByTestId("idle-compaction-min-input");
    for (const value of ["39", "91", "55.5", ""]) {
      fireEvent.change(minInput(), { target: { value } });
      expect(minApply().disabled).toBe(true);
    }
    for (const value of ["40", "90"]) {
      fireEvent.change(minInput(), { target: { value } });
      expect(minApply().disabled).toBe(false);
    }
  });

  it("hides the idle setting when the server does not send it", async () => {
    const base = createMockClient();
    const client: CodeDenClient = {
      ...base,
      getSnapshot: async () => {
        const snapshot = await base.getSnapshot();
        const { autoCompactThresholdPercent } = snapshot.settings.compaction;
        return {
          ...snapshot,
          settings: { ...snapshot.settings, compaction: { autoCompactThresholdPercent } },
        };
      },
    };
    await openSettings(client);
    expect(screen.queryByTestId("idle-compaction-setting")).toBeNull();
    expect(screen.queryByTestId("idle-compaction-min-input")).toBeNull();
  });
});

describe("idle compaction wording", () => {
  it("names the cache condition and no provider", () => {
    for (const messages of [koSettings, enSettings]) {
      const help = messages["settings.compaction.idleHelp"];
      expect(help).toMatch(/캐시|cache/);
      expect(help).not.toMatch(/claude|codex|gemini/i);
    }
  });
});

describe("compaction in the usage window", () => {
  const session = makeSession({
    id: "s-compaction-window",
    projectId: "p-storefront",
    role: "agent",
    status: "idle",
    provider: "claude",
    model: "claude-sonnet-4-6",
    purpose: "Compaction window",
    workKey: "issue:2697",
  });

  function usage(
    idle?: { wouldTrigger: boolean | null; blockedReason: string | null } | null,
    costStatus: "estimated" | "no_data" = "estimated",
  ) {
    return SessionUsage.parse({
      sessionId: session.id,
      totals: {
        inputTokens: 100_000,
        outputTokens: 1_000,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        reasoningTokens: 0,
        totalTokens: 101_000,
        costUsd: 0.4,
        resolvedCostUsd: 0.4,
        costStatus,
        usageStatus: "observed",
        estimatedCostUsd: 0.4,
        unpricedTurns: 0,
        turns: 1,
        sessions: 1,
        cacheHitRate: null,
      },
      turns: 1,
      latestTurnContextTokens: 120_000,
      contextUsage: {
        model: "claude-sonnet-4-6",
        usageStatus: "observed",
        usedTokens: 120_000,
        remainingTokens: 80_000,
        contextWindowTokens: 200_000,
        usedPercent: 60,
        compaction: {
          owner: "user",
          source: "user_setting",
          inheritedFrom: null,
          thresholdPercent: 80,
          thresholdTokens: 160_000,
          wouldTrigger: false,
          autoCompactCount: 0,
          manualCompactCount: 0,
          totalCompactCount: 0,
          ...(idle === null && { idle }),
          ...(idle && {
            idle: {
              owner: "user",
              source: "user_idle_setting",
              minUsedPercent: 50,
              minUsedTokens: 100_000,
              cacheLifetimeMs: 3_600_000,
              idleCompactCount: 2,
              ...idle,
            },
          }),
        },
      },
    });
  }

  it("shows this conversation's own controls without opening anything", async () => {
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(usage());
    renderWithClient(<ContextWindow session={session} />, createMockClient(), { withRouter: true });

    const controls = await screen.findByTestId("session-compaction-controls");
    expect(controls.closest("details")).toBeNull();
    expect(screen.getByTestId("context-compaction-policy").closest("details")).toBeNull();
    expect(screen.queryByTestId("context-compaction-idle")).toBeNull();
    expect(screen.getByTestId("open-compaction-settings").getAttribute("href")).toBe(
      `/settings/general#${COMPACTION_SETTINGS_ANCHOR}`,
    );
  });

  it("says when the next message compacts first", async () => {
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(
      usage({ wouldTrigger: true, blockedReason: null }),
    );
    renderWithClient(<ContextWindow session={session} />, createMockClient(), {
      withRouter: true,
    });
    const line = await screen.findByTestId("context-compaction-idle");
    expect(line.textContent).toBe(
      "Compact idle conversations early · from 50% · 2 times · compacts before your next message",
    );

    cleanup();
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(
      usage({ wouldTrigger: false, blockedReason: "cache_alive" }),
    );
    renderWithClient(<ContextWindow session={session} />, createMockClient(), {
      withRouter: true,
    });
    expect((await screen.findByTestId("context-compaction-idle")).textContent).toBe(
      "Compact idle conversations early · from 50% · 2 times",
    );
  });

  it("keeps the usage window when the server sends an empty idle policy", async () => {
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(usage(null));
    renderWithClient(<ContextWindow session={session} />, createMockClient(), { withRouter: true });

    expect(await screen.findByTestId("session-compaction-controls")).toBeTruthy();
    expect(screen.queryByTestId("context-compaction-idle")).toBeNull();
  });

  it("gives an unseen local provider the same settings, without the button it cannot run", async () => {
    const unseen = makeSession({ ...session, provider: "unseen-local-llm", model: "local-model" });
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(
      usage({ wouldTrigger: true, blockedReason: null }, "no_data"),
    );
    const client = createMockClient();
    const { providers } = (await client.getSnapshot()).runner;
    expect(providers.some((p) => p.id === unseen.provider)).toBe(false);
    renderWithClient(<ContextWindow session={unseen} />, client, { withRouter: true });

    expect(await screen.findByTestId("session-compaction-controls")).toBeTruthy();
    expect(screen.getByTestId("context-compaction-policy").textContent).toContain("80%");
    expect(screen.getByTestId("context-compaction-idle").textContent).toContain("from 50%");
    expect(screen.getByTestId("open-compaction-settings").getAttribute("href")).toBe(
      `/settings/general#${COMPACTION_SETTINGS_ANCHOR}`,
    );
    expect(screen.queryByTestId("compact-now")).toBeNull();
  });
});
