import { Settings, type UpdateMode, type UpdateStatus } from "@codeden/contracts";
import { onlineManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { WebRefreshGuideDialog } from "@/components/settings/web-refresh-guide-dialog";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import {
  collectConfirmedToolUpdates,
  createUpdateCheckCoordinator,
  evaluateWebUpdate,
  isStrictSemver,
  parseWebReleaseNotes,
  resolveCurrentUnsavedWorkScope,
  summarizeConfirmedUpdateNotice,
  summarizeUnsavedWork,
  useUpdateNoticeStore,
} from "@/lib/web-update-policy";
import { SettingsPage } from "@/routes/settings";
import { useBotDraftStore } from "@/stores/bot-drafts";
import { useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function makeStatus(over: Partial<UpdateStatus> = {}): UpdateStatus {
  return {
    current: "0.7.14",
    latest: "0.7.15",
    updateAvailable: true,
    enabled: true,
    mode: "notify",
    checkedAt: "2026-12-13T03:00:00.000Z",
    error: null,
    command: "npm i -g agentflow-desk@latest",
    source: "packaged",
    state: "idle",
    target: null,
    progress: null,
    installError: null,
    canRestart: false,
    restartCommand: "agentflow-desk",
    installed: [],
    rollbackTo: null,
    canRollback: false,
    warning: null,
    ...over,
  };
}

beforeEach(() => {
  localStorage.clear();
  onlineManager.setOnline(true);
  act(() => {
    useLocaleStore.getState().setLanguage("ko");
    useUpdateNoticeStore.setState({
      deferredVersion: null,
      lastSuccess: null,
      checkFailure: null,
      sidebarNoticeOwners: 0,
    });
    useComposerStore.setState({ drafts: {}, options: {}, focusToken: 0 });
    useBotDraftStore.getState().purgeAll();
    useConnectionStore.setState({
      auth: "ok",
      socket: "open",
      disconnected: false,
      viewOnly: false,
      checkingDrafts: false,
      hostInstanceId: "host-a",
      accountScope: "acct-a",
    });
  });
});

afterEach(() => {
  onlineManager.setOnline(true);
  vi.restoreAllMocks();
});

describe("web-update-policy", () => {
  it("blocks duplicate concurrent checks and drops stale responses", () => {
    const coord = createUpdateCheckCoordinator();
    const first = coord.start();
    expect(first).toBe(1);
    expect(coord.isInFlight()).toBe(true);
    expect(coord.start()).toBeNull();
    coord.invalidate();
    expect(coord.finish(first as number)).toBe(false);
    const second = coord.start();
    expect(second).toBe(3);
    expect(coord.finish(second as number)).toBe(true);
    expect(coord.isInFlight()).toBe(false);
  });
});

describe("summarizeUnsavedWork raw whitespace, attachment, bot-draft, and scope protection", () => {
  it("counts whitespace-only drafts and attachment-only drafts as unsaved work", () => {
    expect(
      summarizeUnsavedWork({
        empty: { text: "", attachments: [] },
      }),
    ).toEqual({ draftCount: 0, attachmentCount: 0, hasUnsavedWork: false });

    expect(
      summarizeUnsavedWork({
        ws: { text: "   \n  ", attachments: [] },
      }),
    ).toEqual({ draftCount: 1, attachmentCount: 0, hasUnsavedWork: true });

    expect(
      summarizeUnsavedWork({
        att: {
          text: "",
          attachments: [{ id: "a1", type: "file", name: "login.ts", path: "app/login.ts" }],
        },
      }),
    ).toEqual({ draftCount: 1, attachmentCount: 1, hasUnsavedWork: true });
  });

  it("aggregates bot-only and mixed drafts strictly within current host+account scope and blocks locked/unauthorized leakage", () => {
    const scopeA = resolveCurrentUnsavedWorkScope(
      { auth: "ok", checkingDrafts: false, hostInstanceId: "host-a", accountScope: "acct-a" },
      "https://desk.local",
    );
    const botEntries = {
      [JSON.stringify(["https://desk.local|host-a", "acct-a", "bot:b1"])]: {
        text: "  \n ",
        attachments: [],
      },
      [JSON.stringify(["https://desk.local|host-a", "acct-a", "bot:b2"])]: {
        text: "",
        attachments: [{ type: "file" as const, id: "spec.md", name: "spec.md", path: "spec.md" }],
      },
      [JSON.stringify(["https://desk.local|host-b", "acct-a", "bot:other-host"])]: {
        text: "foreign host secret",
        attachments: [{ type: "file" as const, id: "x.ts", name: "x.ts", path: "x.ts" }],
      },
      [JSON.stringify(["https://desk.local|host-a", "acct-b", "bot:other-acct"])]: {
        text: "foreign account secret",
        attachments: [{ type: "file" as const, id: "y.ts", name: "y.ts", path: "y.ts" }],
      },
      "malformed-key": {
        text: "bad key",
        attachments: [],
      },
    };

    expect(summarizeUnsavedWork({}, botEntries, scopeA)).toEqual({
      draftCount: 2,
      attachmentCount: 1,
      hasUnsavedWork: true,
    });

    expect(
      summarizeUnsavedWork(
        {
          s1: {
            text: "세션 초안",
            attachments: [{ id: "a1", type: "file", name: "a.ts", path: "a.ts" }],
          },
        },
        botEntries,
        scopeA,
      ),
    ).toEqual({
      draftCount: 3,
      attachmentCount: 2,
      hasUnsavedWork: true,
    });

    const unauthorizedScope = resolveCurrentUnsavedWorkScope(
      {
        auth: "unauthorized",
        checkingDrafts: false,
        hostInstanceId: "host-a",
        accountScope: "acct-a",
      },
      "https://desk.local",
    );
    expect(
      summarizeUnsavedWork(
        { s1: { text: "locked", attachments: [] } },
        botEntries,
        unauthorizedScope,
      ),
    ).toEqual({ draftCount: 0, attachmentCount: 0, hasUnsavedWork: false });

    const checkingScope = resolveCurrentUnsavedWorkScope(
      { auth: "ok", checkingDrafts: true, hostInstanceId: "host-a", accountScope: "acct-a" },
      "https://desk.local",
    );
    expect(
      summarizeUnsavedWork(
        { s1: { text: "checking", attachments: [] } },
        botEntries,
        checkingScope,
      ),
    ).toEqual({ draftCount: 0, attachmentCount: 0, hasUnsavedWork: false });
  });

  it("renders WebRefreshGuideDialog warning for bot-only, mixed, empty, and preserves both stores on confirm/close", async () => {
    const client = createMockClient();
    const onOpenChange = vi.fn();

    const emptyRender = renderWithClient(
      <WebRefreshGuideDialog version="0.7.15" open onOpenChange={onOpenChange} />,
      client,
      { withRouter: true },
    );
    await screen.findByTestId("web-refresh-guide-dialog");
    expect(screen.queryByTestId("web-refresh-guide-unsaved")).toBeNull();
    emptyRender.unmount();

    const handle = useBotDraftStore.getState().issueHandle("bot-alpha");
    expect(handle).not.toBeNull();
    act(() => {
      useBotDraftStore.getState().writeDraft(handle, "  \n  ", 5);
    });

    const botOnlyRender = renderWithClient(
      <WebRefreshGuideDialog version="0.7.15" open onOpenChange={onOpenChange} />,
      client,
      { withRouter: true },
    );
    expect((await screen.findByTestId("web-refresh-guide-unsaved")).textContent).toContain(
      "초안 1건",
    );
    fireEvent.click(screen.getByTestId("web-refresh-guide-close"));
    expect(useBotDraftStore.getState().readDraft(handle)?.text).toBe("  \n  ");
    botOnlyRender.unmount();

    act(() => {
      useComposerStore.getState().setText("s-mix", "");
      useComposerStore
        .getState()
        .addAttachments("s-mix", [
          { id: "att-mix", type: "file", name: "notes.md", path: "notes.md" },
        ]);
    });

    renderWithClient(
      <WebRefreshGuideDialog version="0.7.15" open onOpenChange={onOpenChange} />,
      client,
      { withRouter: true },
    );
    const mixedBanner = await screen.findByTestId("web-refresh-guide-unsaved");
    expect(mixedBanner.textContent).toContain("초안 2건");
    expect(mixedBanner.textContent).toContain("첨부 1개");
    fireEvent.click(screen.getByTestId("web-refresh-guide-confirm"));
    expect(useBotDraftStore.getState().readDraft(handle)?.text).toBe("  \n  ");
    expect(useComposerStore.getState().drafts["s-mix"]?.attachments).toHaveLength(1);
  });
});

describe("strict SemVer validation, release URL sanitization, and offline paused query handling", () => {
  it("fails closed on non-SemVer versions in evaluateWebUpdate per CONTRACTS §38.4", () => {
    expect(isStrictSemver("0.7.15")).toBe(true);
    expect(isStrictSemver("v0.7.15-rc.1+20261215")).toBe(true);
    expect(isStrictSemver("1.2")).toBe(true);

    for (const bad of ["", "dev", "unknown", "0.7.15+", "0.7.15-", "1.2.3.4", "v", "0.7.15-!"]) {
      expect(isStrictSemver(bad)).toBe(false);
      const res = evaluateWebUpdate({
        webBundleVersion: "0.7.14",
        status: makeStatus({ current: "0.7.14", latest: bad, updateAvailable: true }),
      });
      expect(res.phase).toBe("unverified");
      expect(res.sourceKind).toBe("unverified");
      expect(res.targetVersion).toBeNull();
      expect(res.canShowRefreshGuide).toBe(false);
      expect(res.canShowSidebarNotice).toBe(false);
    }

    const badBundle = evaluateWebUpdate({
      webBundleVersion: "dev",
      status: makeStatus({ current: "0.7.14", latest: "0.7.15", updateAvailable: true }),
    });
    expect(badBundle.phase).toBe("unverified");
    expect(badBundle.sourceKind).toBe("unverified");
    expect(badBundle.canShowRefreshGuide).toBe(false);
    expect(badBundle.canShowSidebarNotice).toBe(false);
  });

  it("sanitizes release note URLs to allow only http and https schemes", () => {
    expect(
      parseWebReleaseNotes({ url: "https://example.invalid/releases/v0.7.15" }, "0.7.15").url,
    ).toBe("https://example.invalid/releases/v0.7.15");
    expect(parseWebReleaseNotes({ url: "http://127.0.0.1:8080/notes" }, "0.7.15").url).toBe(
      "http://127.0.0.1:8080/notes",
    );
    expect(parseWebReleaseNotes({ url: "javascript:alert(1)" }, "0.7.15").url).toBe("");
    expect(parseWebReleaseNotes({ url: "data:text/html,<script>1</script>" }, "0.7.15").url).toBe(
      "",
    );
    expect(parseWebReleaseNotes({ url: "/relative/path" }, "0.7.15").url).toBe("");
  });

  it("computes single confirmed dot across app, tools, deferral, next version, offline, and non-latest states", () => {
    const appAvail = evaluateWebUpdate({
      webBundleVersion: "0.7.14",
      status: makeStatus({ current: "0.7.14", latest: "0.7.15", updateAvailable: true }),
    });
    const appCurrent = evaluateWebUpdate({
      webBundleVersion: "0.7.15",
      status: makeStatus({ current: "0.7.15", latest: "0.7.15", updateAvailable: false }),
    });
    const toolAvailStatus = makeStatus({
      current: "0.7.15",
      latest: "0.7.15",
      updateAvailable: false,
      cliUpdateSummary: [
        {
          provider: "claude",
          currentVersion: "1.0.0",
          latestVersion: "1.1.0",
          displayState: "update_available",
          checkedAt: null,
        },
        {
          provider: "codex",
          currentVersion: "0.9.0",
          latestVersion: null,
          displayState: "unavailable",
          checkedAt: null,
        },
        {
          provider: "agy",
          currentVersion: "0.1.0",
          latestVersion: null,
          displayState: "unsupported_install_method",
          checkedAt: null,
        },
        {
          provider: "grok",
          currentVersion: "0.1.0",
          latestVersion: "0.2.0",
          displayState: "updating",
          checkedAt: null,
        },
      ],
    });

    expect(
      summarizeConfirmedUpdateNotice({
        evaluation: appCurrent,
        status: makeStatus({ current: "0.7.15", latest: "0.7.15", updateAvailable: false }),
        deferredByItem: {},
        noticesEnabled: true,
        online: true,
      }).hasUpdate,
    ).toBe(false);

    expect(
      summarizeConfirmedUpdateNotice({
        evaluation: appAvail,
        status: makeStatus({ current: "0.7.14", latest: "0.7.15", updateAvailable: true }),
        deferredByItem: {},
        noticesEnabled: true,
        online: true,
      }).hasUpdate,
    ).toBe(true);

    const toolsOnly = summarizeConfirmedUpdateNotice({
      evaluation: appCurrent,
      status: toolAvailStatus,
      deferredByItem: {},
      noticesEnabled: true,
      online: true,
    });
    expect(toolsOnly.hasUpdate).toBe(true);
    expect(toolsOnly.appVersion).toBeNull();
    expect(toolsOnly.toolUpdates.map((item) => item.provider)).toEqual(["claude"]);

    expect(
      summarizeConfirmedUpdateNotice({
        evaluation: appCurrent,
        status: toolAvailStatus,
        deferredByItem: { "cli:claude": "1.1.0" },
        noticesEnabled: true,
        online: true,
      }).hasUpdate,
    ).toBe(false);

    expect(
      collectConfirmedToolUpdates(
        [
          {
            provider: "claude",
            currentVersion: "1.0.0",
            latestVersion: "1.2.0",
            displayState: "update_available",
            checkedAt: null,
          },
        ],
        { "cli:claude": "1.1.0" },
      ).map((item) => item.latestVersion),
    ).toEqual(["1.2.0"]);

    expect(
      summarizeConfirmedUpdateNotice({
        evaluation: appAvail,
        status: toolAvailStatus,
        deferredByItem: { app: "0.7.15" },
        noticesEnabled: true,
        online: true,
      }).hasUpdate,
    ).toBe(true);

    expect(
      summarizeConfirmedUpdateNotice({
        evaluation: appAvail,
        status: toolAvailStatus,
        deferredByItem: {},
        noticesEnabled: true,
        online: false,
      }).hasUpdate,
    ).toBe(false);

    expect(
      summarizeConfirmedUpdateNotice({
        evaluation: appAvail,
        status: toolAvailStatus,
        deferredByItem: {},
        noticesEnabled: false,
        online: true,
      }).hasUpdate,
    ).toBe(false);

    useUpdateNoticeStore.getState().deferItem("cli:claude", "1.1.0");
    expect(useUpdateNoticeStore.getState().deferredByItem["cli:claude"]).toBe("1.1.0");
    useUpdateNoticeStore.getState().clearItemDeferral("cli:claude");
    expect(useUpdateNoticeStore.getState().deferredByItem["cli:claude"]).toBeUndefined();
  });

  it("persists deferrals per host and account scope without leaking across hosts, accounts, or unauthorized state", () => {
    act(() => {
      useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a", accountScope: "acct-a" });
      useUpdateNoticeStore.getState().deferItem("host-a|cli:claude", "1.1.0");
      useUpdateNoticeStore.getState().deferVersion("0.7.15");
    });

    act(() => {
      useUpdateNoticeStore.setState({
        activeHostKey: null,
        activeStorageKey: null,
        deferredVersion: null,
        deferredByItem: {},
      });
      useUpdateNoticeStore.getState().ensureHost("host-a");
    });
    expect(useUpdateNoticeStore.getState().deferredByItem["host-a|cli:claude"]).toBe("1.1.0");
    expect(useUpdateNoticeStore.getState().deferredVersion).toBe("0.7.15");

    act(() => {
      useConnectionStore.setState({ hostInstanceId: "host-b" });
    });
    expect(useUpdateNoticeStore.getState().deferredByItem["host-a|cli:claude"]).toBeUndefined();
    expect(useUpdateNoticeStore.getState().deferredVersion).toBeNull();

    act(() => {
      useConnectionStore.setState({ hostInstanceId: "host-a", accountScope: "acct-b" });
    });
    expect(useUpdateNoticeStore.getState().deferredByItem["host-a|cli:claude"]).toBeUndefined();
    expect(useUpdateNoticeStore.getState().deferredVersion).toBeNull();

    act(() => {
      useConnectionStore.setState({ auth: "unauthorized" });
    });
    expect(useUpdateNoticeStore.getState().deferredByItem).toEqual({});
    expect(useUpdateNoticeStore.getState().deferredVersion).toBeNull();

    act(() => {
      useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a", accountScope: "acct-a" });
    });
    expect(useUpdateNoticeStore.getState().deferredByItem["host-a|cli:claude"]).toBe("1.1.0");
    expect(useUpdateNoticeStore.getState().deferredVersion).toBe("0.7.15");
  });
});

function renderSettingsRoute(
  client: ReturnType<typeof createMockClient>,
  initialPath: "/settings/general" | "/settings/updates" | "/settings/about",
) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  const root = createRootRoute({ component: () => <Outlet /> });
  const homeRoute = createRoute({
    getParentRoute: () => root,
    path: "/",
    component: () => <div data-testid="home-surface">Home</div>,
  });
  const settingsRoute = createRoute({
    getParentRoute: () => root,
    path: "/settings/$section",
    component: function SettingsSectionRoute() {
      const { section } = settingsRoute.useParams();
      return <SettingsPage section={section} />;
    },
  });
  const router = createRouter({
    routeTree: root.addChildren([homeRoute, settingsRoute]),
    history: createMemoryHistory({ initialEntries: [initialPath], initialIndex: 0 }),
  });
  const view = render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  return { ...view, queryClient, router };
}

describe("unified update mode edit location (#4727)", () => {
  it("parses legacy check=false as off while preserving explicit auto and notify", () => {
    expect(Settings.parse({ updates: { check: false } }).updates.mode).toBe("off");
    expect(Settings.parse({ updates: { mode: "auto", check: false } }).updates.mode).toBe("auto");
    expect(Settings.parse({ updates: { mode: "notify", check: false } }).updates.mode).toBe(
      "notify",
    );
    expect(Settings.parse({}).updates.mode).toBe("notify");
  });

  it.each([
    {
      mode: "off" as UpdateMode,
      lang: "ko" as const,
      label: "끄기",
      link: "업데이트 화면에서 변경",
    },
    {
      mode: "notify" as UpdateMode,
      lang: "ko" as const,
      label: "알림 받기",
      link: "업데이트 화면에서 변경",
    },
    {
      mode: "auto" as UpdateMode,
      lang: "ko" as const,
      label: "버전 확인",
      link: "업데이트 화면에서 변경",
    },
    {
      mode: "auto" as UpdateMode,
      lang: "en" as const,
      label: "Check for updates",
      link: "Change in Updates",
    },
  ])(
    "shows read-only $mode in general/about ($lang) and navigates to updates without auto-saving",
    async ({ mode, lang, label, link }) => {
      const client = createMockClient();
      await client.updateSettings({ appearance: { language: lang }, updates: { mode } });
      act(() => {
        useLocaleStore.getState().setLanguage(lang);
      });
      const updateSpy = vi.spyOn(client, "updateSettings");

      const view = renderSettingsRoute(client, "/settings/general");
      await waitFor(() => {
        expect(screen.getByTestId("update-mode-readonly-value").textContent).toBe(label);
      });
      expect(screen.queryByTestId("update-mode")).toBeNull();
      expect(screen.queryByTestId("web-update-notice-toggle")).toBeNull();

      fireEvent.click(screen.getByRole("link", { name: link }));
      await waitFor(() => {
        expect(
          within(screen.getByTestId("update-mode"))
            .getByRole("button", { name: label })
            .getAttribute("aria-pressed"),
        ).toBe("true");
      });
      expect(screen.queryByTestId("web-update-notice-toggle")).toBeNull();

      await view.queryClient.refetchQueries({ queryKey: snapshotKey });
      expect(updateSpy).not.toHaveBeenCalled();
      expect(
        within(screen.getByTestId("update-mode"))
          .getByRole("button", { name: label })
          .getAttribute("aria-pressed"),
      ).toBe("true");
      view.unmount();

      const aboutView = renderSettingsRoute(client, "/settings/about");
      await waitFor(() => {
        expect(screen.getByTestId("update-mode-readonly-value").textContent).toBe(label);
      });
      expect(screen.queryByTestId("update-mode")).toBeNull();
      if (mode === "notify") {
        act(() => useConnectionStore.setState({ disconnected: true, socket: "closed" }));
        await waitFor(() => {
          expect(screen.getByTestId("update-check").getAttribute("data-phase")).toBe("offline");
        });
        act(() => useConnectionStore.setState({ disconnected: false, socket: "open" }));
        await waitFor(() => {
          expect(screen.getByTestId("update-check").getAttribute("data-phase")).not.toBe("offline");
        });
      }
      fireEvent.click(screen.getByRole("link", { name: link }));
      await screen.findByTestId("update-mode");
      expect(updateSpy).not.toHaveBeenCalled();
      aboutView.unmount();
    },
  );

  it("preserves all three modes on updates screen and restores confirmed mode on save rejection", async () => {
    const client = createMockClient();
    await client.updateSettings({ appearance: { language: "ko" }, updates: { mode: "auto" } });
    const updateSpy = vi.spyOn(client, "updateSettings");

    const view = renderSettingsRoute(client, "/settings/updates");
    const modeEditor = await screen.findByTestId("update-mode");
    const offBtn = within(modeEditor).getByRole("button", { name: "끄기" });
    const notifyBtn = within(modeEditor).getByRole("button", { name: "알림 받기" });
    const autoBtn = within(modeEditor).getByRole("button", { name: "버전 확인" });
    await waitFor(() => {
      expect(autoBtn.getAttribute("aria-pressed")).toBe("true");
    });

    for (const lock of [{ viewOnly: true }, { disconnected: true }]) {
      act(() => useConnectionStore.setState(lock));
      expect((offBtn as HTMLButtonElement).disabled).toBe(true);
      fireEvent.click(offBtn);
      act(() => useConnectionStore.setState({ disconnected: false, viewOnly: false }));
      expect((offBtn as HTMLButtonElement).disabled).toBe(false);
    }
    fireEvent.click(autoBtn);
    expect(updateSpy).not.toHaveBeenCalled();

    fireEvent.click(offBtn);
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({ updates: { mode: "off" } });
      expect(offBtn.getAttribute("aria-pressed")).toBe("true");
      expect(screen.getByTestId("web-update-card").getAttribute("data-phase")).toBe("disabled");
      expect((autoBtn as HTMLButtonElement).disabled).toBe(false);
    });

    fireEvent.click(autoBtn);
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({ updates: { mode: "auto" } });
      expect(autoBtn.getAttribute("aria-pressed")).toBe("true");
      expect((notifyBtn as HTMLButtonElement).disabled).toBe(false);
    });

    updateSpy.mockRejectedValueOnce(new Error("rejected"));
    fireEvent.click(notifyBtn);
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({ updates: { mode: "notify" } });
    });
    await waitFor(() => {
      expect(autoBtn.getAttribute("aria-pressed")).toBe("true");
      expect(notifyBtn.getAttribute("aria-pressed")).toBe("false");
      expect((notifyBtn as HTMLButtonElement).disabled).toBe(false);
    });
    expect(screen.queryByRole("button", { name: "지금 업데이트" })).toBeNull();
    view.unmount();
  });
});
