import type { ProviderCliUpdateStatus, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProviderCliUpdateRow } from "@/components/setup/provider-cli-update-row";
import { ApiRequestError, ClientProvider, type CodeDenClient } from "@/lib/api";
import { snapshotKey } from "@/lib/queries";

function makeSnapshot(cliUpdateAvailable: boolean): Snapshot {
  return {
    capabilities: {
      schema: 1,
      items: {
        "providers.cli_update": cliUpdateAvailable
          ? { state: "available" }
          : { state: "unavailable", reason: "not_built" },
      },
    },
  } as unknown as Snapshot;
}

function makeStatus(overrides: Partial<ProviderCliUpdateStatus> = {}): ProviderCliUpdateStatus {
  return {
    provider: "claude",
    installed: true,
    currentVersion: "1.0.0",
    latestVersion: null,
    newVersionAvailable: null,
    state: "idle",
    lastUpdate: null,
    afReinstallNeeded: false,
    afReinstallRoots: [],
    ...overrides,
  };
}

function renderRow(
  client: Partial<CodeDenClient>,
  opts: { cliUpdateAvailable?: boolean; installed?: boolean } = {},
) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  queryClient.setQueryData(snapshotKey, makeSnapshot(opts.cliUpdateAvailable ?? true));
  return render(
    <QueryClientProvider client={queryClient}>
      <ClientProvider client={client as CodeDenClient}>
        <ProviderCliUpdateRow providerId="claude" installed={opts.installed ?? true} />
      </ClientProvider>
    </QueryClientProvider>,
  );
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("ProviderCliUpdateRow", () => {
  it("hides when providers.cli_update capability is unavailable or provider is not installed", () => {
    const getProviderCliUpdate = vi.fn();
    const { container: c1 } = renderRow(
      { getProviderCliUpdate },
      { cliUpdateAvailable: false, installed: true },
    );
    expect(c1.innerHTML).toBe("");
    expect(getProviderCliUpdate).not.toHaveBeenCalled();

    const { container: c2 } = renderRow(
      { getProviderCliUpdate },
      { cliUpdateAvailable: true, installed: false },
    );
    expect(c2.innerHTML).toBe("");
    expect(getProviderCliUpdate).not.toHaveBeenCalled();
  });

  it("renders current version, unknown latest notice, and triggers manual update on click", async () => {
    const initial = makeStatus({ currentVersion: "1.0.0", latestVersion: null });
    const updating = makeStatus({ currentVersion: "1.0.0", state: "updating" });
    const getProviderCliUpdate = vi.fn().mockResolvedValue(initial);
    const triggerProviderCliUpdate = vi.fn().mockResolvedValue(updating);

    renderRow({ getProviderCliUpdate, triggerProviderCliUpdate });

    expect(
      (await screen.findByTestId("provider-cli-current-version-claude")).textContent,
    ).toContain("1.0.0");
    expect(screen.getByTestId("provider-cli-latest-unknown-claude").textContent).toContain(
      "새 판 확인 불가",
    );
    expect(triggerProviderCliUpdate).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("provider-cli-update-btn-claude"));

    await waitFor(() => {
      expect(triggerProviderCliUpdate).toHaveBeenCalledWith("claude");
    });
    expect((await screen.findByTestId("provider-cli-updating-badge-claude")).textContent).toContain(
      "업데이트 중…",
    );
  });

  it("shows deferred error reason for af_run_active and provider_turn_running", async () => {
    const getProviderCliUpdate = vi.fn().mockResolvedValue(makeStatus());
    const triggerProviderCliUpdate = vi
      .fn()
      .mockRejectedValueOnce(
        new ApiRequestError(409, "provider_update_deferred", "Deferred", {
          deferReason: "af_run_active",
        }),
      )
      .mockRejectedValueOnce(
        new ApiRequestError(409, "provider_update_deferred", "Deferred", {
          deferReason: "provider_turn_running",
        }),
      );

    renderRow({ getProviderCliUpdate, triggerProviderCliUpdate });

    const btn = await screen.findByTestId("provider-cli-update-btn-claude");
    fireEvent.click(btn);
    expect((await screen.findByTestId("provider-cli-update-error-claude")).textContent).toContain(
      "af_run_active",
    );

    fireEvent.click(btn);
    expect((await screen.findByTestId("provider-cli-update-error-claude")).textContent).toContain(
      "provider_turn_running",
    );
  });

  it("shows afReinstallNeeded notice and invokes POST /api/af/install only on button click", async () => {
    const status = makeStatus({
      currentVersion: "2.0.0",
      lastUpdate: {
        startedAt: "2026-12-12T00:00:00Z",
        finishedAt: "2026-12-12T00:00:05Z",
        outcome: "updated",
        beforeVersion: "1.0.0",
        afterVersion: "2.0.0",
        exitCode: 0,
        detail: "",
      },
      afReinstallNeeded: true,
      afReinstallRoots: ["/tmp/repo-a", "/tmp/repo-b"],
    });
    const getProviderCliUpdate = vi.fn().mockResolvedValue(status);
    const afOp = vi.fn().mockResolvedValue({ code: 0, stdout: "", stderr: "", timedOut: false });

    renderRow({ getProviderCliUpdate, afOp });

    expect(
      (await screen.findByTestId("provider-cli-reinstall-notice-claude")).textContent,
    ).toContain("이 프로바이더를 쓰는 af 프로젝트는 재설치가 필요합니다");
    expect(screen.getByTestId("provider-cli-version-transition-claude").textContent).toContain(
      "1.0.0 → 2.0.0",
    );
    expect(afOp).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("provider-cli-reinstall-btn-claude-0"));

    await waitFor(() => {
      expect(afOp).toHaveBeenCalledWith("install", { path: "/tmp/repo-a" });
    });
    expect(afOp).toHaveBeenCalledTimes(1);
  });
});
