import { SessionUsage } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ContextWindow } from "@/components/composer/context-window";
import { CompactionSettings } from "@/components/settings/compaction-settings";
import { mockUsageApi } from "@/components/usage/mock-data";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { COMPACTION_SETTINGS_ANCHOR } from "@/lib/compact-session";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";
import "./focused-deeplink-setup";

let stop: (() => void) | undefined;

function close() {
  cleanup();
  stop?.();
  stop = undefined;
}

beforeEach(() => {
  localStorage.clear();
  useLocaleStore.getState().setLanguage("en");
});

afterEach(() => {
  close();
  vi.restoreAllMocks();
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

  it("gives an unseen local provider the same settings, without the button it cannot run", async () => {
    const unseen = makeSession({ ...session, provider: "unseen-local-llm", model: "local-model" });
    vi.spyOn(mockUsageApi, "session").mockResolvedValue(
      usage({ wouldTrigger: true, blockedReason: null }, "no_data"),
    );
    const client = createMockClient();
    const { providers } = (await client.getSnapshot()).runner;
    expect(providers.some((p) => p.id === unseen.provider)).toBe(false);
    renderWithClient(<ContextWindow session={unseen} />, client, { withRouter: true });

    const toggle = await screen.findByTestId("session-compaction-toggle");
    const controls = screen.getByTestId("session-compaction-controls");
    const details = toggle.closest("details") as HTMLDetailsElement | null;
    expect(details).not.toBeNull();
    expect(details?.open).toBe(false);
    expect(details?.contains(controls)).toBe(true);
    expect(screen.getByTestId("context-compaction-policy").textContent).toContain("80%");
    expect(screen.getByTestId("context-compaction-idle").textContent).toContain("from 50%");
    expect(screen.getByTestId("open-compaction-settings").getAttribute("href")).toBe(
      `/settings/general#${COMPACTION_SETTINGS_ANCHOR}`,
    );
    expect(screen.queryByTestId("compact-now")).toBeNull();
  });
});

describe("idle compaction settings", () => {
  it("hides when omitted and saves switch and 40–90% threshold across remount", async () => {
    const omittedClient = createMockClient();
    const baseSnapshot = await omittedClient.getSnapshot();
    const omittedCompaction = { ...baseSnapshot.settings.compaction };
    delete omittedCompaction.idleCompactEnabled;
    delete omittedCompaction.idleCompactMinUsedPercent;
    vi.spyOn(omittedClient, "getSnapshot").mockResolvedValue({
      ...baseSnapshot,
      settings: { ...baseSnapshot.settings, compaction: omittedCompaction },
    });
    renderWithClient(<CompactionSettings />, omittedClient);
    await screen.findByTestId("global-compaction-setting");
    expect(screen.queryByTestId("idle-compaction-setting")).toBeNull();
    expect(screen.queryByTestId("idle-compaction-min-input")).toBeNull();
    cleanup();

    const client = createMockClient();
    const save = vi.spyOn(client, "updateSettings");
    renderWithClient(<CompactionSettings />, client);
    const idleSwitch = await screen.findByTestId("idle-compaction-switch");
    expect(idleSwitch.getAttribute("aria-checked")).toBe("false");
    expect(screen.queryByTestId("idle-compaction-min-input")).toBeNull();

    fireEvent.click(idleSwitch);
    await waitFor(() => expect(idleSwitch.getAttribute("aria-checked")).toBe("true"));
    expect(save).toHaveBeenLastCalledWith({ compaction: { idleCompactEnabled: true } });

    const minInput = (await screen.findByTestId("idle-compaction-min-input")) as HTMLInputElement;
    const minApply = screen.getByTestId("idle-compaction-min-apply") as HTMLButtonElement;
    expect(minInput.value).toBe("50");
    for (const invalid of ["39", "91", "55.5", ""]) {
      fireEvent.change(minInput, { target: { value: invalid } });
      expect(minApply.disabled).toBe(true);
    }

    fireEvent.change(minInput, { target: { value: "70" } });
    await waitFor(() => expect(minApply.disabled).toBe(false));
    fireEvent.click(minApply);
    await waitFor(() =>
      expect(save).toHaveBeenLastCalledWith({ compaction: { idleCompactMinUsedPercent: 70 } }),
    );
    await waitFor(async () =>
      expect((await client.getSnapshot()).settings.compaction).toMatchObject({
        idleCompactEnabled: true,
        idleCompactMinUsedPercent: 70,
      }),
    );

    cleanup();
    renderWithClient(<CompactionSettings />, client);
    await waitFor(() =>
      expect(screen.getByTestId("idle-compaction-switch").getAttribute("aria-checked")).toBe(
        "true",
      ),
    );
    expect((screen.getByTestId("idle-compaction-min-input") as HTMLInputElement).value).toBe("70");
  });

  it("keeps the typed threshold on save failure and blocks double clicks while saving", async () => {
    const client = createMockClient();
    const initial = await client.getSnapshot();
    await client.updateSettings({ compaction: { idleCompactEnabled: true } });
    const toastError = vi.spyOn(toast, "error").mockImplementation(() => "");
    let rejectSave!: (err: Error) => void;
    const save = vi.spyOn(client, "updateSettings").mockImplementation(
      () =>
        new Promise<typeof initial.settings>((_resolve, reject) => {
          rejectSave = reject;
        }),
    );

    renderWithClient(<CompactionSettings />, client);
    const minInput = (await screen.findByTestId("idle-compaction-min-input")) as HTMLInputElement;
    const minApply = screen.getByTestId("idle-compaction-min-apply") as HTMLButtonElement;
    fireEvent.change(minInput, { target: { value: "72" } });
    fireEvent.click(minApply);
    await waitFor(() => expect(minApply.disabled).toBe(true));
    fireEvent.click(minApply);
    expect(save).toHaveBeenCalledTimes(1);

    rejectSave(new Error("offline"));
    await waitFor(() =>
      expect(toastError).toHaveBeenCalledWith("Setting not saved", {
        description: "offline",
      }),
    );
    expect(minInput.value).toBe("72");
    await waitFor(() => expect(minApply.disabled).toBe(false));
  });
});
