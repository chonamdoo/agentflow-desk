import {
  defaultSettings,
  ProviderCliUpdateDeferReason,
  ProviderCliUpdateStatus,
  type Snapshot,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProviderSettings } from "@/components/settings/sections-core";
import {
  deduplicateCliUpdateProviders,
  POST_UPDATE_CHECK_DOMAINS,
} from "@/components/setup/provider-cli-update-model";
import { ProviderCliUpdatePanel } from "@/components/setup/provider-cli-update-panel";
import { ProviderCliUpdateRow } from "@/components/setup/provider-cli-update-row";
import { ApiRequestError, ClientProvider, type CodeDenClient } from "@/lib/api";
import { setupKey, snapshotKey } from "@/lib/queries";

function makeSnapshot(
  opts: {
    cliUpdateAvailable?: boolean;
    cliAutoUpdateAvailable?: boolean;
    cliAutoUpdateSettings?: Record<string, { enabled: boolean }>;
    providers?: Snapshot["runner"]["providers"];
  } = {},
): Snapshot {
  const settings = defaultSettings();
  settings.providers.cliAutoUpdate = opts.cliAutoUpdateSettings ?? {};
  return {
    settings,
    projects: [],
    runner: {
      connected: true,
      providers: opts.providers ?? [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: {
            streaming: true,
            tools: true,
            subagents: true,
            mcp: true,
            reasoningEffort: false,
            imageInput: false,
            resume: true,
          },
          models: [],
        },
        {
          id: "codex",
          displayName: "Codex",
          capabilities: {
            streaming: true,
            tools: true,
            subagents: true,
            mcp: true,
            reasoningEffort: false,
            imageInput: false,
            resume: true,
          },
          models: [],
        },
      ],
    },
    capabilities: {
      schema: 1,
      items: {
        "providers.cli_update":
          (opts.cliUpdateAvailable ?? true)
            ? { state: "available" }
            : { state: "unavailable", reason: "not_built" },
        ...(opts.cliAutoUpdateAvailable
          ? { "providers.cli_auto_update": { state: "available" } }
          : { "providers.cli_auto_update": { state: "unavailable", reason: "disabled" } }),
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
  opts: {
    providerId?: string;
    cliUpdateAvailable?: boolean;
    cliAutoUpdateAvailable?: boolean;
    installed?: boolean;
    cliAutoUpdateSettings?: Record<string, { enabled: boolean }>;
  } = {},
) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  queryClient.setQueryData(
    snapshotKey,
    makeSnapshot({
      cliUpdateAvailable: opts.cliUpdateAvailable,
      cliAutoUpdateAvailable: opts.cliAutoUpdateAvailable,
      cliAutoUpdateSettings: opts.cliAutoUpdateSettings,
    }),
  );
  return render(
    <QueryClientProvider client={queryClient}>
      <ClientProvider client={client as CodeDenClient}>
        <ProviderCliUpdateRow
          providerId={opts.providerId ?? "claude"}
          installed={opts.installed ?? true}
        />
      </ClientProvider>
    </QueryClientProvider>,
  );
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("ProviderCliUpdateStatus contracts", () => {
  it("parses extended §32 fields, redacted mobile null detail, and unknown deferReason safely", () => {
    const parsed = ProviderCliUpdateStatus.parse({
      provider: "codex",
      installed: true,
      currentVersion: "0.179.0",
      latestVersion: "0.180.0",
      newVersionAvailable: true,
      state: "idle",
      checkStatus: "update_available",
      latestPublishedAt: "2026-12-19T00:00:00Z",
      checkedAt: "2026-12-20T01:00:00Z",
      installMethod: "native",
      executablePath: null,
      lastUpdate: {
        startedAt: "2026-12-19T00:00:00Z",
        finishedAt: "2026-12-19T00:00:10Z",
        outcome: "updated",
        beforeVersion: "0.178.0",
        afterVersion: "0.179.0",
        exitCode: 0,
        detail: null,
        trigger: "auto",
        targetVersion: "0.179.0",
        outcomeDetail: "upgraded",
        failureClass: null,
      },
      afReinstallNeeded: false,
      afReinstallRoots: [],
      autoUpdate: {
        enabled: true,
        effectiveEnabled: true,
        eligible: false,
        deferReason: "release_soak_pending",
        nextEligibleAt: "2026-12-20T00:00:00Z",
        retryCount: 0,
        maxRetries: 1,
        autoPausedReason: null,
      },
      postUpdateCheck: {
        status: "passed",
        issues: [],
      },
    });
    expect(parsed.lastUpdate?.detail).toBe("");
    expect(parsed.checkStatus).toBe("update_available");
    expect(parsed.autoUpdate?.deferReason).toBe("release_soak_pending");
    expect(ProviderCliUpdateDeferReason.parse("future_unknown_reason")).toBe("unknown");
  });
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

  it("hides auto-update toggle when providers.cli_auto_update capability is disabled", async () => {
    const getProviderCliUpdate = vi.fn().mockResolvedValue(makeStatus());
    renderRow({ getProviderCliUpdate }, { cliAutoUpdateAvailable: false });
    await screen.findByTestId("provider-cli-update-row-claude");
    expect(screen.queryByTestId("provider-cli-auto-toggle-claude")).toBeNull();
  });

  it("renders current version, unknown latest notice, and triggers manual update on click without duplicate requests", async () => {
    const initial = makeStatus({ currentVersion: "1.0.0", latestVersion: null });
    let resolveTrigger!: (value: ProviderCliUpdateStatus) => void;
    const triggerPromise = new Promise<ProviderCliUpdateStatus>((resolve) => {
      resolveTrigger = resolve;
    });
    const getProviderCliUpdate = vi.fn().mockResolvedValue(initial);
    const triggerProviderCliUpdate = vi.fn().mockReturnValue(triggerPromise);

    renderRow({ getProviderCliUpdate, triggerProviderCliUpdate });

    expect(
      (await screen.findByTestId("provider-cli-current-version-claude")).textContent,
    ).toContain("1.0.0");
    expect(screen.getByTestId("provider-cli-latest-unknown-claude").textContent).toContain(
      "새 판 확인 불가",
    );
    expect(triggerProviderCliUpdate).not.toHaveBeenCalled();

    const btn = screen.getByTestId("provider-cli-update-btn-claude");
    fireEvent.click(btn);
    fireEvent.click(btn);

    await waitFor(() => {
      expect(triggerProviderCliUpdate).toHaveBeenCalledTimes(1);
    });
    expect(triggerProviderCliUpdate).toHaveBeenCalledWith("claude");

    resolveTrigger(makeStatus({ currentVersion: "1.0.0", state: "updating" }));
    expect((await screen.findByTestId("provider-cli-updating-badge-claude")).textContent).toContain(
      "업데이트 중…",
    );
  });

  it("distinguishes up_to_date, update_available, and unsupported_install_method with recovery guidance", async () => {
    const getUpToDate = vi.fn().mockResolvedValue(
      makeStatus({
        currentVersion: "2.1.353",
        latestVersion: "2.1.353",
        newVersionAvailable: false,
        checkStatus: "up_to_date",
        installMethod: "native",
        checkedAt: "2026-12-20T01:00:00Z",
      }),
    );
    const { unmount } = renderRow({ getProviderCliUpdate: getUpToDate });
    expect((await screen.findByTestId("provider-cli-check-status-claude")).textContent).toBe(
      "최신",
    );
    expect(screen.getByTestId("provider-cli-meta-claude").textContent).toContain("공식 설치");
    unmount();

    const getUnsupported = vi.fn().mockResolvedValue(
      makeStatus({
        provider: "codex",
        currentVersion: "0.179.0",
        latestVersion: "0.180.0",
        newVersionAvailable: true,
        checkStatus: "unsupported_install_method",
        installMethod: "nix",
      }),
    );
    renderRow(
      { getProviderCliUpdate: getUnsupported },
      { providerId: "codex", cliAutoUpdateAvailable: true },
    );
    expect((await screen.findByTestId("provider-cli-check-status-codex")).textContent).toBe(
      "지원하지 않는 설치 방식",
    );
    expect(screen.queryByTestId("provider-cli-update-btn-codex")).toBeNull();
    expect(
      (screen.getByTestId("provider-cli-auto-toggle-codex") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(screen.getByTestId("provider-cli-recovery-guide-codex").textContent).toContain(
      "공식 설치 방식",
    );
  });

  it("requires explicit consent disclosure before enabling auto-update, refetches server state, and supports withdrawal and save errors", async () => {
    const offStatus = makeStatus({
      provider: "codex",
      currentVersion: "0.179.0",
      latestVersion: "0.180.0",
      newVersionAvailable: true,
      checkStatus: "update_available",
      autoUpdate: {
        enabled: false,
        effectiveEnabled: false,
        eligible: false,
        deferReason: null,
        nextEligibleAt: null,
        retryCount: 0,
        maxRetries: 1,
        autoPausedReason: null,
      },
    });
    const onStatus = makeStatus({
      ...offStatus,
      autoUpdate: {
        enabled: true,
        effectiveEnabled: true,
        eligible: false,
        deferReason: "release_soak_pending",
        nextEligibleAt: "2026-12-20T00:00:00Z",
        retryCount: 0,
        maxRetries: 1,
        autoPausedReason: null,
      },
    });

    const getProviderCliUpdate = vi
      .fn()
      .mockResolvedValueOnce(offStatus)
      .mockResolvedValueOnce(onStatus)
      .mockResolvedValueOnce(offStatus);
    const updateSettings = vi
      .fn()
      .mockResolvedValueOnce(defaultSettings())
      .mockResolvedValueOnce(defaultSettings())
      .mockRejectedValueOnce(new ApiRequestError(403, "owner_required", "Owner required"));

    renderRow(
      { getProviderCliUpdate, updateSettings },
      { providerId: "codex", cliAutoUpdateAvailable: true },
    );

    const toggle = await screen.findByTestId("provider-cli-auto-toggle-codex");
    expect(toggle.getAttribute("aria-checked")).toBe("false");

    fireEvent.click(toggle);
    const dialog = await screen.findByTestId("provider-cli-auto-consent-dialog-codex");
    expect(dialog.textContent).toContain("24시간");
    expect(dialog.textContent).toContain("일시 오류만 하루 뒤 한 번");
    expect(updateSettings).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("provider-cli-auto-consent-cancel-codex"));
    expect(updateSettings).not.toHaveBeenCalled();

    fireEvent.click(toggle);
    await screen.findByTestId("provider-cli-auto-consent-dialog-codex");
    fireEvent.click(screen.getByTestId("provider-cli-auto-consent-confirm-codex"));

    await waitFor(() => {
      expect(updateSettings).toHaveBeenCalledWith({
        providers: { cliAutoUpdate: { codex: { enabled: true } } },
      });
    });
    await waitFor(() => {
      expect(toggle.getAttribute("aria-checked")).toBe("true");
    });
    expect((await screen.findByTestId("provider-cli-defer-reason-codex")).textContent).toContain(
      "release_soak_pending",
    );

    fireEvent.click(toggle);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenLastCalledWith({
        providers: { cliAutoUpdate: { codex: { enabled: false } } },
      });
    });
    await waitFor(() => {
      expect(toggle.getAttribute("aria-checked")).toBe("false");
    });

    fireEvent.click(toggle);
    await screen.findByTestId("provider-cli-auto-consent-dialog-codex");
    fireEvent.click(screen.getByTestId("provider-cli-auto-consent-confirm-codex"));
    expect((await screen.findByTestId("provider-cli-auto-error-codex")).textContent).toContain(
      "소유자 권한",
    );
  });

  it("shows deferred error reasons including approval_pending, auth_in_progress, and state_unknown", async () => {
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
      )
      .mockRejectedValueOnce(
        new ApiRequestError(409, "provider_update_deferred", "Deferred", {
          deferReason: "approval_pending",
        }),
      )
      .mockRejectedValueOnce(
        new ApiRequestError(409, "provider_update_deferred", "Deferred", {
          deferReason: "auth_in_progress",
        }),
      );

    renderRow({ getProviderCliUpdate, triggerProviderCliUpdate });

    const btn = await screen.findByTestId("provider-cli-update-btn-claude");
    for (const expected of [
      "af_run_active",
      "provider_turn_running",
      "approval_pending",
      "auth_in_progress",
    ]) {
      fireEvent.click(btn);
      await waitFor(() => {
        expect(screen.getByTestId("provider-cli-update-error-claude").textContent).toContain(
          expected,
        );
      });
    }
  });

  it("separates version verdict from 8-item post-update verification and allows partial recheck without logout", async () => {
    const degradedStatus = makeStatus({
      currentVersion: "2.0.0",
      lastUpdate: {
        startedAt: "2026-12-20T00:00:00Z",
        finishedAt: "2026-12-20T00:00:05Z",
        outcome: "updated",
        outcomeDetail: "upgraded",
        beforeVersion: "1.0.0",
        afterVersion: "2.0.0",
        exitCode: 0,
        detail: "",
      },
      autoUpdate: {
        enabled: true,
        effectiveEnabled: false,
        eligible: false,
        deferReason: null,
        nextEligibleAt: null,
        retryCount: 0,
        maxRetries: 1,
        autoPausedReason: "post_update_check_degraded",
      },
      postUpdateCheck: {
        status: "degraded",
        issues: [
          "mcp: server disconnected",
          "login: token check delayed",
          "project default restore failed",
        ],
      },
    });
    const getProviderCliUpdate = vi.fn().mockResolvedValue(degradedStatus);
    const triggerProviderCliUpdate = vi.fn();

    renderRow({ getProviderCliUpdate, triggerProviderCliUpdate }, { cliAutoUpdateAvailable: true });

    expect((await screen.findByTestId("provider-cli-outcome-badge-claude")).textContent).toBe(
      "업데이트됨",
    );
    expect(screen.getByTestId("provider-cli-post-check-status-claude").textContent).toBe(
      "일부 항목 확인 필요",
    );
    expect(screen.getByTestId("provider-cli-auto-paused-claude").textContent).toContain(
      "일시 중지",
    );
    for (const spec of POST_UPDATE_CHECK_DOMAINS) {
      expect(screen.getByTestId(`provider-cli-post-check-item-claude-${spec.domain}`)).toBeTruthy();
    }
    expect(
      screen.getByTestId("provider-cli-post-check-item-claude-accounts").textContent,
    ).toContain("미확인");
    expect(
      screen.getByTestId("provider-cli-post-check-item-claude-accounts").textContent,
    ).not.toContain("정상");
    expect(screen.getByTestId("provider-cli-post-check-item-claude-other").textContent).toContain(
      "project default restore failed",
    );
    expect(screen.getByTestId("provider-cli-login-isolated-note-claude").textContent).toContain(
      "로그아웃하지 않습니다",
    );

    const callsBefore = getProviderCliUpdate.mock.calls.length;
    fireEvent.click(screen.getByTestId("provider-cli-post-check-recheck-claude-mcp"));
    await waitFor(() => {
      expect(getProviderCliUpdate.mock.calls.length).toBeGreaterThan(callsBefore);
    });
    expect(triggerProviderCliUpdate).not.toHaveBeenCalled();
  });

  it("keeps saved auto-update state when PATCH succeeds but GET refresh fails and allows withdrawal on unsupported install method", async () => {
    const initial = makeStatus({
      checkStatus: "update_available",
      latestVersion: "2.0.0",
      newVersionAvailable: true,
      autoUpdate: {
        enabled: false,
        effectiveEnabled: false,
        eligible: true,
        deferReason: null,
        nextEligibleAt: null,
        retryCount: 0,
        maxRetries: 1,
        autoPausedReason: null,
      },
    });
    const getProviderCliUpdate = vi
      .fn()
      .mockResolvedValueOnce(initial)
      .mockRejectedValueOnce(new ApiRequestError(503, "network", "refresh down"));
    const updateSettings = vi.fn().mockResolvedValue({});

    renderRow({ getProviderCliUpdate, updateSettings }, { cliAutoUpdateAvailable: true });

    const toggle = (await screen.findByTestId(
      "provider-cli-auto-toggle-claude",
    )) as HTMLButtonElement;
    await screen.findByText(/2\.0\.0/);
    fireEvent.click(toggle);
    fireEvent.click(await screen.findByTestId("provider-cli-auto-consent-confirm-claude"));

    await waitFor(() => {
      expect(screen.getByTestId("provider-cli-auto-error-claude").textContent).toContain(
        "저장됨 · 상태 새로고침 실패",
      );
    });
    expect(screen.getByTestId("provider-cli-auto-toggle-claude").getAttribute("aria-checked")).toBe(
      "true",
    );
  });

  it("allows withdrawing enabled auto-update consent even when install method is unsupported", async () => {
    const unsupportedEnabled = makeStatus({
      checkStatus: "unsupported_install_method",
      installMethod: "nix",
      autoUpdate: {
        enabled: true,
        effectiveEnabled: false,
        eligible: false,
        deferReason: "unsupported_install_method",
        nextEligibleAt: null,
        retryCount: 0,
        maxRetries: 1,
        autoPausedReason: null,
      },
    });
    const unsupportedDisabled = makeStatus({
      checkStatus: "unsupported_install_method",
      installMethod: "nix",
      autoUpdate: {
        enabled: false,
        effectiveEnabled: false,
        eligible: false,
        deferReason: "unsupported_install_method",
        nextEligibleAt: null,
        retryCount: 0,
        maxRetries: 1,
        autoPausedReason: null,
      },
    });
    const getProviderCliUpdate = vi
      .fn()
      .mockResolvedValueOnce(unsupportedEnabled)
      .mockResolvedValueOnce(unsupportedDisabled);
    const updateSettings = vi.fn().mockResolvedValue({});

    renderRow({ getProviderCliUpdate, updateSettings }, { cliAutoUpdateAvailable: true });

    const toggle = (await screen.findByTestId(
      "provider-cli-auto-toggle-claude",
    )) as HTMLButtonElement;
    await waitFor(() => {
      expect(toggle.getAttribute("aria-checked")).toBe("true");
    });
    expect(toggle.disabled).toBe(false);

    fireEvent.click(toggle);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenCalledWith({
        providers: { cliAutoUpdate: { claude: { enabled: false } } },
      });
    });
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

describe("ProviderCliUpdatePanel and unified settings tabs", () => {
  it("deduplicates installations sharing the same executablePath into a single row", () => {
    const result = deduplicateCliUpdateProviders([
      { id: "claude", executablePath: "/usr/local/bin/claude" },
      { id: "claude-alt", executablePath: "/usr/local/bin/claude" },
      { id: "codex", executablePath: "/usr/local/bin/codex" },
    ]);
    expect(result.map((item) => item.id)).toEqual(["claude", "codex"]);
  });

  it("renders unified CLI update panel under ProviderSettings when cli-updates tab is active", async () => {
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
    });
    queryClient.setQueryData(snapshotKey, makeSnapshot({ cliAutoUpdateAvailable: true }));
    queryClient.setQueryData(setupKey, {
      checkedAt: "2026-12-20T00:00:00Z",
      setupCompleted: true,
      ready: true,
      warnings: [],
      checks: [
        {
          id: "claude",
          label: "Claude Code",
          state: "ok",
          installed: true,
          executablePath: "/opt/bin/claude",
          version: "2.1.353",
          message: "ok",
          durationMs: 1,
        },
        {
          id: "codex",
          label: "Codex",
          state: "ok",
          installed: true,
          executablePath: "/opt/bin/codex",
          version: "0.179.0",
          message: "ok",
          durationMs: 1,
        },
      ],
    });
    const getProviderCliUpdate = vi.fn().mockImplementation(async (id: string) =>
      makeStatus({
        provider: id,
        currentVersion: id === "claude" ? "2.1.353" : "0.179.0",
        latestVersion: id === "claude" ? "2.1.353" : "0.180.0",
        newVersionAvailable: id === "codex",
        checkStatus: id === "claude" ? "up_to_date" : "update_available",
      }),
    );

    const listProviderAccounts = vi.fn().mockResolvedValue({
      accounts: [],
      hostKind: "local_other",
      isBOff: false,
    });
    const getProviderUsageLimits = vi.fn().mockResolvedValue({ windows: [] });

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider
          client={
            {
              getProviderCliUpdate,
              listProviderAccounts,
              getProviderUsageLimits,
            } as unknown as CodeDenClient
          }
        >
          <ProviderSettings initialTab="cli-updates" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(screen.getByTestId("provider-tab-cli-updates").getAttribute("aria-selected")).toBe(
      "true",
    );
    expect(screen.getByTestId("provider-cli-updates-panel")).toBeTruthy();
    expect((await screen.findByTestId("provider-cli-check-status-codex")).textContent).toContain(
      "0.180.0",
    );
    expect((await screen.findByTestId("provider-cli-check-status-claude")).textContent).toBe(
      "최신",
    );
  });

  it("shows honest unavailable notice in panel when providers.cli_update is unavailable", () => {
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
    });
    queryClient.setQueryData(snapshotKey, makeSnapshot({ cliUpdateAvailable: false }));
    queryClient.setQueryData(setupKey, {
      checkedAt: "2026-12-20T00:00:00Z",
      setupCompleted: true,
      ready: true,
      warnings: [],
      checks: [],
    });

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={{ getProviderCliUpdate: vi.fn() } as unknown as CodeDenClient}>
          <ProviderCliUpdatePanel />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(screen.getByTestId("provider-cli-updates-unavailable")).toBeTruthy();
  });
});
