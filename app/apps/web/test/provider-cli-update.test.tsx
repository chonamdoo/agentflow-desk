import { defaultSettings, type ProviderCliUpdateStatus, type Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProviderCliUpdateRow } from "@/components/setup/provider-cli-update-row";
import { ApiRequestError, ClientProvider, type CodeDenClient } from "@/lib/api";
import { snapshotKey } from "@/lib/queries";

function makeSnapshot(
  opts: {
    cliUpdateAvailable?: boolean;
    cliAutoUpdateAvailable?: boolean;
    optInAutoUpdate?: boolean;
    latestVersionCheck?: boolean;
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
            latestVersionCheck: opts.latestVersionCheck ?? true,
            optInAutoUpdate: opts.optInAutoUpdate ?? false,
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
            latestVersionCheck: opts.latestVersionCheck ?? true,
            optInAutoUpdate: opts.optInAutoUpdate ?? false,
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
    optInAutoUpdate?: boolean;
    latestVersionCheck?: boolean;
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
      optInAutoUpdate: opts.optInAutoUpdate,
      latestVersionCheck: opts.latestVersionCheck,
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

describe("ProviderCliUpdateRow", () => {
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
    expect(triggerProviderCliUpdate).not.toHaveBeenCalled();

    const dialog = "provider-cli-confirm-install-dialog-claude";
    expect(await screen.findByTestId(dialog)).toBeTruthy();
    try {
      vi.stubGlobal("innerWidth", 344);
      fireEvent(window, new Event("resize"));
      expect(screen.queryByTestId(dialog)).toBeNull();
      expect(screen.queryByTestId("provider-cli-update-btn-claude")).toBeNull();
      expect(screen.getByTestId("provider-cli-current-version-claude").textContent).toBe("1.0.0");
    } finally {
      vi.unstubAllGlobals();
      fireEvent(window, new Event("resize"));
    }
    expect(screen.queryByTestId(dialog)).toBeNull();
    expect(triggerProviderCliUpdate).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("provider-cli-update-btn-claude"));
    const confirmBtn = await screen.findByTestId("provider-cli-confirm-install-confirm-claude");
    fireEvent.click(confirmBtn);
    fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(triggerProviderCliUpdate).toHaveBeenCalledTimes(1);
    });
    expect(triggerProviderCliUpdate).toHaveBeenCalledWith("claude");

    resolveTrigger(makeStatus({ currentVersion: "1.0.0", state: "updating" }));
    expect((await screen.findByTestId("provider-cli-updating-badge-claude")).textContent).toContain(
      "업데이트 중…",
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
      { providerId: "codex", cliAutoUpdateAvailable: true, optInAutoUpdate: true },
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

    renderRow(
      { getProviderCliUpdate, updateSettings },
      { cliAutoUpdateAvailable: true, optInAutoUpdate: true },
    );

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

  it("hides unsupported auto-update toggle and locks refresh and install when lookup is unsupported", async () => {
    const getProviderCliUpdate = vi.fn().mockResolvedValue(
      makeStatus({
        provider: "claude",
        currentVersion: "1.0.0",
        latestVersion: null,
        checkStatus: "unavailable",
      }),
    );

    renderRow(
      { getProviderCliUpdate },
      { cliAutoUpdateAvailable: true, optInAutoUpdate: false, latestVersionCheck: false },
    );

    expect(
      (await screen.findByTestId("provider-cli-lookup-unsupported-claude")).textContent,
    ).toContain("최신 버전 조회 미지원");
    expect(screen.queryByTestId("provider-cli-auto-toggle-claude")).toBeNull();
    expect(
      (screen.getByTestId("provider-cli-refresh-btn-claude") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByTestId("provider-cli-update-btn-claude") as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("hides auto-update toggle when provider descriptor reports optInAutoUpdate false", async () => {
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
    });
    queryClient.setQueryData(snapshotKey, {
      ...makeSnapshot({ cliAutoUpdateAvailable: true }),
      providers: [
        {
          id: "claude",
          displayName: "Claude",
          capabilities: { optInAutoUpdate: false },
        },
      ],
    });
    const getProviderCliUpdate = vi.fn().mockResolvedValue(makeStatus());
    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={{ getProviderCliUpdate } as unknown as CodeDenClient}>
          <ProviderCliUpdateRow providerId="claude" providerLabel="Claude" installed />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(await screen.findByTestId("provider-cli-auto-unsupported-claude")).toBeTruthy();
    expect(screen.queryByTestId("provider-cli-auto-toggle-claude")).toBeNull();
  });
});
