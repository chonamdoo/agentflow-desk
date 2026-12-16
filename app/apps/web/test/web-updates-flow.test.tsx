import type { UpdateStatus } from "@codeden/contracts";
import { onlineManager } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { UpdateCheck } from "@/components/settings/update-check";
import { WebRefreshGuideDialog } from "@/components/settings/web-refresh-guide-dialog";
import { WebUpdateCard, WebUpdateSection } from "@/components/settings/web-update-card";
import { SidebarUpdateNotice } from "@/components/shell/sidebar/sidebar-update-notice";
import { UpdateBanner } from "@/components/shell/update-banner";
import { createMockClient } from "@/lib/api/mock";
import {
  createUpdateCheckCoordinator,
  evaluateWebUpdate,
  extractReleaseNoteBullets,
  isStrictSemver,
  parseWebReleaseNotes,
  resolveCurrentUnsavedWorkScope,
  summarizeUnsavedWork,
  UPSTREAM_UPDATE_POLICY_DEPENDENCY,
  useUpdateNoticeStore,
} from "@/lib/web-update-policy";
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
  it("separates web bundle version from server version and records #1044 dependency", () => {
    const behindWithoutFeed = evaluateWebUpdate({
      webBundleVersion: "0.7.10",
      status: makeStatus({ current: "0.7.14", latest: null, updateAvailable: false }),
    });
    expect(behindWithoutFeed.phase).toBe("unverified");
    expect(behindWithoutFeed.serverVersion).toBe("0.7.14");
    expect(behindWithoutFeed.webBundleVersion).toBe("0.7.10");
    expect(behindWithoutFeed.versionMismatch).toBe(true);
    expect(behindWithoutFeed.upstreamDependency).toBe(UPSTREAM_UPDATE_POLICY_DEPENDENCY);

    const withFeed = evaluateWebUpdate({
      webBundleVersion: "0.7.10",
      status: makeStatus({ current: "0.7.14", latest: "0.7.15", updateAvailable: true }),
    });
    expect(withFeed.phase).toBe("available");
    expect(withFeed.targetVersion).toBe("0.7.15");
    expect(withFeed.versionMismatch).toBe(true);

    const matchingFeed = evaluateWebUpdate({
      webBundleVersion: "0.7.10",
      status: makeStatus({ current: "0.7.14", latest: "0.7.10", updateAvailable: false }),
    });
    expect(matchingFeed.phase).toBe("current");
    expect(matchingFeed.versionMismatch).toBe(true);
    expect(matchingFeed.canShowRefreshGuide).toBe(false);
  });

  it("separates unverified, disabled, offline, and server error states without misclassifying as current", () => {
    const unconfigured = evaluateWebUpdate({
      webBundleVersion: "0.7.14",
      status: makeStatus({
        current: "0.7.14",
        checkedAt: null,
        latest: null,
        error: null,
        updateAvailable: false,
      }),
    });
    expect(unconfigured.phase).toBe("unverified");
    expect(unconfigured.sourceKind).toBe("unverified");
    expect(unconfigured.canShowRefreshGuide).toBe(false);
    expect(unconfigured.canShowSidebarNotice).toBe(false);

    const disabled = evaluateWebUpdate({
      webBundleVersion: "0.7.14",
      status: makeStatus({ enabled: false, mode: "off" }),
    });
    expect(disabled.phase).toBe("disabled");
    expect(disabled.canShowSidebarNotice).toBe(false);

    const disabledByToggle = evaluateWebUpdate({
      webBundleVersion: "0.7.14",
      status: makeStatus({ enabled: true, mode: "notify", latest: "0.7.15" }),
      noticesEnabled: false,
    });
    expect(disabledByToggle.phase).toBe("disabled");
    expect(disabledByToggle.canShowSidebarNotice).toBe(false);

    const offline = evaluateWebUpdate({
      webBundleVersion: "0.7.14",
      status: makeStatus({ current: "0.7.14", latest: "0.7.14", updateAvailable: false }),
      online: false,
      lastSuccess: {
        latest: "0.7.14",
        checkedAt: "2026-12-13T02:00:00.000Z",
        serverVersion: "0.7.14",
      },
    });
    expect(offline.phase).toBe("offline");
    expect(offline.lastKnownLatest).toBe("0.7.14");
    expect(offline.lastCheckedAt).toBe("2026-12-13T02:00:00.000Z");

    const statusFallbackError = evaluateWebUpdate({
      webBundleVersion: "0.7.14",
      status: makeStatus({
        current: "0.7.14",
        latest: "0.7.15",
        updateAvailable: false,
        error: "timeout",
      }),
    });
    expect(statusFallbackError.phase).toBe("error");
    expect(statusFallbackError.lastKnownLatest).toBe("0.7.15");

    const clearedFailure = evaluateWebUpdate({
      webBundleVersion: "0.7.14",
      status: makeStatus({
        current: "0.7.14",
        latest: "0.7.15",
        checkedAt: "2026-12-13T04:00:00.000Z",
      }),
      checkFailure: {
        message: "old network error",
        atCheckedAt: "2026-12-13T03:00:00.000Z",
      },
    });
    expect(clearedFailure.phase).toBe("available");
    expect(clearedFailure.errorMessage).toBeNull();
  });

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

  it("extracts release note bullets from markdown or notes array and summarizes unsaved work", () => {
    expect(extractReleaseNoteBullets("## 0.7.15\n- 첫 번째 변경\n* 두 번째 변경\n")).toEqual([
      "첫 번째 변경",
      "두 번째 변경",
    ]);
    const parsed = parseWebReleaseNotes(
      {
        version: "0.7.15",
        body: null,
        notes: ["답장 칸 개선", "사이드바 정리"],
        url: "",
      },
      "0.7.15",
    );
    expect(parsed.notes).toEqual(["답장 칸 개선", "사이드바 정리"]);
    expect(extractReleaseNoteBullets(parsed.body, parsed.notes)).toEqual([
      "답장 칸 개선",
      "사이드바 정리",
    ]);
    expect(
      summarizeUnsavedWork({
        s1: {
          text: "초안",
          attachments: [{ id: "a1", type: "file", name: "a.ts", path: "a.ts" }],
        },
        s2: { text: "   ", attachments: [] },
        s3: { text: "", attachments: [] },
      }),
    ).toEqual({ draftCount: 2, attachmentCount: 1, hasUnsavedWork: true });
  });
});

describe("WebUpdateCard, WebUpdateSection, and SidebarUpdateNotice", () => {
  it("uses shared information and focus colors without recoloring the refresh action", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getUpdates").mockResolvedValue(makeStatus());
    vi.spyOn(client.updates, "notes").mockResolvedValue({
      version: "0.7.15",
      body: "",
      url: "https://example.invalid/releases/v0.7.15",
    });
    renderWithClient(
      <>
        <SidebarUpdateNotice compact webBundleVersion="0.7.14" />
        <WebUpdateCard webBundleVersion="0.7.14" />
      </>,
      client,
      { withRouter: true },
    );

    const rail = await screen.findByTestId("sidebar-rail-update-notice");
    for (const tile of [rail, screen.getByTestId("web-update-mark")]) {
      expect(tile.classList.contains("bg-[var(--tile-bg)]")).toBe(true);
      expect(tile.classList.contains("text-[var(--tile-fg)]")).toBe(true);
    }
    const summary = screen.getByText("변경 내용");
    expect(rail.classList.contains("focus-visible:outline-[var(--ring)]")).toBe(true);
    expect(
      summary.closest("summary")?.classList.contains("focus-visible:outline-[var(--ring)]"),
    ).toBe(true);
    expect(screen.getByTestId("web-update-guide-btn").dataset.variant).toBe("action");
    expect(screen.getByText("0.7.15").classList.contains("text-[var(--tile-fg)]")).toBe(true);
    fireEvent.click(summary);
    const notes = await screen.findByRole("link", { name: "릴리스 페이지 보기" });
    expect(notes.classList.contains("text-[var(--tile-fg)]")).toBe(true);
    expect(notes.classList.contains("focus-visible:outline-[var(--ring)]")).toBe(true);
  });

  it("supports notice -> release notes -> explicit refresh guide without auto-reload, plus defer/undo", async () => {
    const client = createMockClient();
    const status = makeStatus({ current: "0.7.14", latest: "0.7.15", updateAvailable: true });
    vi.spyOn(client, "getUpdates").mockResolvedValue(status);
    vi.spyOn(client.updates, "notes").mockResolvedValue({
      version: "0.7.15",
      body: "- 답장 칸 바깥 테두리만 강조됩니다.\n- 프로젝트 대화 목록을 펼칠 수 있습니다.",
      url: "https://example.invalid/releases/v0.7.15",
    });

    act(() => {
      useComposerStore.getState().setText("s-draft", "보관해야 할 초안");
      useComposerStore
        .getState()
        .addAttachments("s-draft", [
          { id: "att-1", type: "file", name: "login.ts", path: "app/login.ts" },
        ]);
    });

    renderWithClient(
      <>
        <SidebarUpdateNotice webBundleVersion="0.7.14" />
        <WebUpdateSection />
      </>,
      client,
      { withRouter: true },
    );

    const notice = await screen.findByTestId("sidebar-update-notice");
    expect(notice.textContent).toContain("새 버전 0.7.15");
    expect(notice.classList.contains("bg-[var(--tile-bg)]")).toBe(true);
    expect(notice.classList.contains("text-[var(--tile-fg)]")).toBe(true);
    expect(notice.classList.contains("focus-visible:outline-[var(--ring)]")).toBe(true);

    const card = screen.getByTestId("web-update-card");
    expect(card.dataset.phase).toBe("available");
    expect(card.dataset.upstreamDep).toBe("UP0-1044");
    expect(screen.getByTestId("web-update-title").textContent).toBe("새 버전이 있습니다");

    const summary = screen.getByText("변경 내용");
    fireEvent.click(summary);
    await waitFor(() => {
      expect(screen.getByTestId("web-update-notes-list").textContent).toContain(
        "답장 칸 바깥 테두리만 강조됩니다.",
      );
    });

    fireEvent.click(screen.getByTestId("web-update-guide-btn"));
    const dialog = await screen.findByTestId("web-refresh-guide-dialog");
    expect(dialog.textContent).toContain("웹 브라우저 · 0.7.15");
    expect(screen.getByTestId("web-refresh-guide-unsaved").textContent).toContain("1");

    fireEvent.click(screen.getByTestId("web-refresh-guide-confirm"));
    await waitFor(() => {
      expect(screen.queryByTestId("web-refresh-guide-dialog")).toBeNull();
    });

    expect(useComposerStore.getState().drafts["s-draft"]?.text).toBe("보관해야 할 초안");
    expect(useComposerStore.getState().drafts["s-draft"]?.attachments).toHaveLength(1);

    fireEvent.click(screen.getByTestId("web-update-later-btn"));
    expect(screen.queryByTestId("sidebar-update-notice")).toBeNull();
    expect(screen.getByTestId("web-update-deferred-note").textContent).toContain("알림을 숨겼어요");
    expect(screen.getByTestId("web-update-later-btn").textContent).toBe("알림 숨기기 취소");

    fireEvent.click(screen.getByTestId("web-update-later-btn"));
    expect(await screen.findByTestId("sidebar-update-notice")).toBeTruthy();
  });

  it("shows no apply button when up to date, blocks concurrent checks, and recovers from error", async () => {
    const client = createMockClient();
    let resolveRefresh: ((value: UpdateStatus) => void) | null = null;
    const getUpdatesSpy = vi
      .spyOn(client, "getUpdates")
      .mockResolvedValueOnce(
        makeStatus({
          current: "0.7.14",
          latest: null,
          updateAvailable: false,
          error: "네트워크 오류",
        }),
      )
      .mockImplementationOnce(
        () =>
          new Promise<UpdateStatus>((resolve) => {
            resolveRefresh = resolve;
          }),
      );

    renderWithClient(<WebUpdateCard webBundleVersion="0.7.14" />, client, { withRouter: true });

    await waitFor(() => {
      expect(screen.getByTestId("web-update-card").dataset.phase).toBe("error");
      const mark = screen.getByTestId("web-update-mark");
      expect(mark.classList.contains("bg-[var(--s2,var(--muted))]")).toBe(true);
      expect(mark.classList.contains("bg-[var(--tile-bg)]")).toBe(false);
      expect(mark.classList.contains("text-[var(--tile-fg)]")).toBe(false);
    });
    expect(screen.getByTestId("web-update-title").textContent).toBe("버전을 확인하지 못했어요");
    expect(screen.queryByTestId("web-update-guide-btn")).toBeNull();

    const retryBtn = screen.getByTestId("web-update-check-btn");
    expect(retryBtn.textContent).toBe("다시 시도");
    fireEvent.click(retryBtn);

    expect(await screen.findByTestId("web-update-checking")).toBeTruthy();
    expect(getUpdatesSpy).toHaveBeenCalledTimes(2);

    await act(async () => {
      resolveRefresh?.(
        makeStatus({
          current: "0.7.14",
          latest: "0.7.14",
          updateAvailable: false,
          error: null,
        }),
      );
    });

    await waitFor(() => {
      expect(screen.getByTestId("web-update-card").dataset.phase).toBe("current");
    });
    expect(screen.getByTestId("web-update-title").textContent).toBe("최신 버전입니다");
    expect(screen.queryByTestId("web-update-guide-btn")).toBeNull();
    expect(screen.getByTestId("web-update-check-btn").textContent).toBe("업데이트 확인");
  });

  it("invalidates updates query when toggling notices back on from disabled", async () => {
    const client = createMockClient();
    const initialSnapshot = await client.getSnapshot();
    const disabledSnapshot = {
      ...initialSnapshot,
      settings: {
        ...initialSnapshot.settings,
        updates: { ...initialSnapshot.settings.updates, mode: "off" as const },
      },
    };
    let currentMode: "off" | "notify" = "off";
    vi.spyOn(client, "getSnapshot").mockImplementation(async () => ({
      ...disabledSnapshot,
      settings: {
        ...disabledSnapshot.settings,
        updates: { ...disabledSnapshot.settings.updates, mode: currentMode },
      },
    }));
    vi.spyOn(client, "updateSettings").mockImplementation(async (patch) => {
      if (patch.updates?.mode === "notify" || patch.updates?.mode === "off") {
        currentMode = patch.updates.mode;
      }
      return {
        ...disabledSnapshot.settings,
        updates: { ...disabledSnapshot.settings.updates, mode: currentMode },
      };
    });
    const getUpdatesSpy = vi
      .spyOn(client, "getUpdates")
      .mockImplementation(async () =>
        currentMode === "off"
          ? makeStatus({ enabled: false, mode: "off", latest: null, updateAvailable: false })
          : makeStatus({ enabled: true, mode: "notify", latest: "0.7.15", updateAvailable: true }),
      );

    renderWithClient(
      <>
        <SidebarUpdateNotice webBundleVersion="0.7.14" />
        <WebUpdateSection />
      </>,
      client,
      { withRouter: true },
    );

    await waitFor(() => {
      expect(screen.getByTestId("web-update-card").dataset.phase).toBe("disabled");
    });
    expect(screen.queryByTestId("sidebar-update-notice")).toBeNull();
    const toggle = screen.getByTestId("web-update-notice-toggle");
    expect(toggle.getAttribute("aria-checked")).toBe("false");

    fireEvent.click(toggle);

    await waitFor(() => {
      expect(screen.getByTestId("web-update-card").dataset.phase).toBe("available");
    });
    expect(getUpdatesSpy.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect(await screen.findByTestId("sidebar-update-notice")).toBeTruthy();
  });

  it("shows checking while initial updates query is pending and suppresses duplicate UpdateBanner when sidebar notice is mounted", async () => {
    const client = createMockClient();
    let resolveInitial: ((value: UpdateStatus) => void) | null = null;
    vi.spyOn(client, "getUpdates").mockImplementationOnce(
      () =>
        new Promise<UpdateStatus>((resolve) => {
          resolveInitial = resolve;
        }),
    );

    renderWithClient(
      <>
        <UpdateBanner />
        <SidebarUpdateNotice webBundleVersion="0.7.14" />
        <WebUpdateCard webBundleVersion="0.7.14" />
      </>,
      client,
      { withRouter: true },
    );

    const pendingCard = await screen.findByTestId("web-update-card");
    expect(pendingCard.dataset.phase).toBe("checking");
    expect(screen.getByTestId("web-update-checking")).toBeTruthy();

    await act(async () => {
      resolveInitial?.(makeStatus({ current: "0.7.14", latest: "0.7.15", updateAvailable: true }));
    });

    await waitFor(() => {
      expect(screen.getByTestId("web-update-card").dataset.phase).toBe("available");
    });
    expect(screen.getByTestId("sidebar-update-notice")).toBeTruthy();
    expect(screen.queryByTestId("update-banner")).toBeNull();
  });

  it("hides SidebarUpdateNotice when browser is offline", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getUpdates").mockResolvedValue(
      makeStatus({ current: "0.7.14", latest: "0.7.15", updateAvailable: true }),
    );
    const onLineSpy = vi.spyOn(window.navigator, "onLine", "get").mockReturnValue(false);
    try {
      renderWithClient(<SidebarUpdateNotice webBundleVersion="0.7.14" />, client, {
        withRouter: true,
      });
      await waitFor(() => {
        expect(screen.queryByTestId("sidebar-update-notice")).toBeNull();
      });
    } finally {
      onLineSpy.mockRestore();
    }
  });

  it("hides SidebarUpdateNotice when updates query fails with queryError", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getUpdates").mockRejectedValue(new Error("network failed"));
    renderWithClient(<SidebarUpdateNotice webBundleVersion="0.7.14" />, client, {
      withRouter: true,
    });
    await waitFor(() => {
      expect(screen.queryByTestId("sidebar-update-notice")).toBeNull();
    });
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

  it("renders error/retry instead of spinning forever when initial updates query is paused offline", async () => {
    const client = createMockClient();
    const getUpdatesSpy = vi
      .spyOn(client, "getUpdates")
      .mockResolvedValue(
        makeStatus({ current: "0.7.14", latest: "0.7.15", updateAvailable: true }),
      );
    onlineManager.setOnline(false);
    const onLineSpy = vi.spyOn(window.navigator, "onLine", "get").mockReturnValue(false);
    try {
      renderWithClient(
        <>
          <SidebarUpdateNotice webBundleVersion="0.7.14" />
          <WebUpdateCard webBundleVersion="0.7.14" />
        </>,
        client,
        { withRouter: true },
      );

      const card = await screen.findByTestId("web-update-card");
      expect(card.dataset.phase).toBe("offline");
      expect(screen.getByTestId("web-update-title").textContent).toBe("오프라인 상태예요");
      expect(screen.getByTestId("web-update-copy").textContent).toContain("네트워크 연결을 확인");
      expect(screen.queryByTestId("web-update-checking")).toBeNull();
      expect(screen.getByTestId("web-update-check-btn").textContent).toBe("다시 시도");
      expect(screen.queryByTestId("sidebar-update-notice")).toBeNull();
      expect(getUpdatesSpy).not.toHaveBeenCalled();
    } finally {
      onLineSpy.mockRestore();
      onlineManager.setOnline(true);
    }
  });

  it("ignores non-SemVer versions in recordSuccess/lastKnownLatest and aligns uppercase V/+build compareVersions", () => {
    useUpdateNoticeStore.getState().recordSuccess({
      latest: "dev",
      checkedAt: "2026-12-15T00:00:00.000Z",
      serverVersion: "0.7.14",
    });
    expect(useUpdateNoticeStore.getState().lastSuccess?.latest).toBeNull();
    const res = evaluateWebUpdate({
      webBundleVersion: "0.7.14",
      status: makeStatus({ current: "0.7.14", latest: "dev", updateAvailable: false }),
      lastSuccess: {
        latest: "dev",
        checkedAt: "2026-12-15T00:00:00.000Z",
        serverVersion: "0.7.14",
      },
    });
    expect(res.lastKnownLatest).toBeNull();
    const sameWithMeta = evaluateWebUpdate({
      webBundleVersion: "0.7.14",
      status: makeStatus({ current: "0.7.14", latest: "V0.7.14+20261215", updateAvailable: false }),
    });
    expect(sameWithMeta.phase).toBe("current");
    const newerUpperV = evaluateWebUpdate({
      webBundleVersion: "0.7.14",
      status: makeStatus({ current: "0.7.14", latest: "V0.7.15+build.1", updateAvailable: true }),
    });
    expect(newerUpperV.phase).toBe("available");
    expect(newerUpperV.targetVersion).toBe("V0.7.15+build.1");
  });

  it("localizes UpdateCheck user prose in Korean while keeping CLI command verbatim", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getUpdates").mockResolvedValue(
      makeStatus({
        enabled: false,
        source: "source",
        command: "git pull && pnpm build",
        current: "0.7.14",
        latest: null,
        updateAvailable: false,
      }),
    );
    renderWithClient(<UpdateCheck />, client);
    const check = await screen.findByTestId("update-check");
    expect(check.textContent).toContain("업데이트 확인이 꺼져 있습니다 (설정 > 일반).");
    expect(check.textContent).toContain("소스 빌드를 업데이트하려면");
    expect(check.textContent).toContain("git pull && pnpm build");
    expect(check.textContent).not.toContain("Update checks are off");
    expect(check.textContent).not.toContain("Update this source build");
  });

  it("separates unchecked initial entry, server error without offline wording, prior-success preservation, disabled, and offline across WebUpdateCard and UpdateCheck", async () => {
    const client = createMockClient();
    const initialUnchecked = makeStatus({
      current: "0.7.14",
      checkedAt: null,
      latest: null,
      error: null,
      updateAvailable: false,
      source: "source",
    });
    const manualUnconfiguredError = makeStatus({
      current: "0.7.14",
      checkedAt: null,
      latest: null,
      error:
        "원격 업데이트 피드(AFDESK_UPDATE_CHECK_URL)가 설정되지 않았습니다; 소스 빌드는 git pull로 업데이트하세요",
      updateAvailable: false,
      source: "source",
    });
    const priorSuccessWithError = makeStatus({
      current: "0.7.14",
      checkedAt: "2026-12-14T10:00:00.000Z",
      latest: "0.7.15",
      error: "HTTP 503",
      updateAvailable: false,
      source: "packaged",
    });

    vi.spyOn(client, "getUpdates")
      .mockResolvedValueOnce(initialUnchecked)
      .mockResolvedValueOnce(manualUnconfiguredError);

    const view = renderWithClient(
      <>
        <WebUpdateCard webBundleVersion="0.7.10" />
        <UpdateCheck webBundleVersion="0.7.10" />
      </>,
      client,
      { withRouter: true },
    );

    await waitFor(() => {
      expect(screen.getByTestId("web-update-card").dataset.phase).toBe("unverified");
      expect(screen.getByTestId("update-check").dataset.phase).toBe("unverified");
    });
    expect(screen.getByTestId("web-update-title").textContent).toBe(
      "아직 버전을 확인하지 않았어요",
    );
    expect(screen.getByTestId("web-update-copy").textContent).not.toContain("연결을 확인");
    expect(screen.getByTestId("web-update-check-btn").textContent).toBe("업데이트 확인");
    expect(screen.getByTestId("update-check-status-text").textContent).toBe(
      "아직 확인하지 않았습니다.",
    );

    fireEvent.click(screen.getByTestId("web-update-check-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("web-update-card").dataset.phase).toBe("error");
      expect(screen.getByTestId("update-check").dataset.phase).toBe("error");
    });
    expect(screen.getByTestId("web-update-copy").textContent).not.toContain("연결을 확인");
    expect(screen.getByTestId("web-update-error-detail").textContent).toContain(
      "AFDESK_UPDATE_CHECK_URL",
    );
    expect(screen.getByTestId("update-check-status-text").textContent).toContain(
      "AFDESK_UPDATE_CHECK_URL",
    );
    expect(screen.queryByTestId("web-update-guide-btn")).toBeNull();

    view.unmount();

    const priorClient = createMockClient();
    vi.spyOn(priorClient, "getUpdates").mockResolvedValue(priorSuccessWithError);
    const priorView = renderWithClient(
      <>
        <WebUpdateCard webBundleVersion="0.7.14" />
        <UpdateCheck webBundleVersion="0.7.14" />
      </>,
      priorClient,
      { withRouter: true },
    );

    await waitFor(() => {
      expect(screen.getByTestId("web-update-card").dataset.phase).toBe("error");
      expect(screen.getByTestId("update-check").dataset.phase).toBe("error");
    });
    expect(screen.getByTestId("web-update-last-success").textContent).toContain("0.7.15");
    expect(screen.getByTestId("update-check-last-success").textContent).toContain("0.7.15");
    expect(screen.queryByTestId("web-update-guide-btn")).toBeNull();

    priorView.unmount();

    const offlineClient = createMockClient();
    vi.spyOn(offlineClient, "getUpdates").mockResolvedValue(
      makeStatus({ current: "0.7.14", latest: "0.7.15", updateAvailable: true }),
    );
    onlineManager.setOnline(false);
    const onLineSpy = vi.spyOn(window.navigator, "onLine", "get").mockReturnValue(false);
    try {
      const offlineView = renderWithClient(
        <>
          <WebUpdateCard webBundleVersion="0.7.14" />
          <UpdateCheck webBundleVersion="0.7.14" />
        </>,
        offlineClient,
        { withRouter: true },
      );

      await waitFor(() => {
        expect(screen.getByTestId("web-update-card").dataset.phase).toBe("offline");
        expect(screen.getByTestId("update-check").dataset.phase).toBe("offline");
      });
      expect(screen.getByTestId("web-update-copy").textContent).toContain("네트워크 연결을 확인");
      expect(screen.getByTestId("update-check-status-text").textContent).toContain(
        "오프라인 상태예요",
      );
      offlineView.unmount();
    } finally {
      onLineSpy.mockRestore();
      onlineManager.setOnline(true);
    }
  });
});
