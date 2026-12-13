import type { UpdateStatus } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AttachmentStrip } from "@/components/composer/attachments";
import { ComposerBox } from "@/components/composer/composer-box";
import { PickerTrigger } from "@/components/composer/model-picker/trigger";
import { AutonomyPicker } from "@/components/composer/pickers";
import { WebUpdateCard, WebUpdateSection } from "@/components/settings/web-update-card";
import { SidebarUpdateNotice } from "@/components/shell/sidebar/sidebar-update-notice";
import { UpdateBanner } from "@/components/shell/update-banner";
import { createMockClient } from "@/lib/api/mock";
import {
  createUpdateCheckCoordinator,
  evaluateWebUpdate,
  extractReleaseNoteBullets,
  parseWebReleaseNotes,
  summarizeUnsavedWork,
  UPSTREAM_UPDATE_POLICY_DEPENDENCY,
  useUpdateNoticeStore,
} from "@/lib/web-update-policy";
import { useComposerStore } from "@/stores/composer";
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
  act(() => {
    useLocaleStore.getState().setLanguage("ko");
    useUpdateNoticeStore.setState({
      deferredVersion: null,
      lastSuccess: null,
      checkFailure: null,
      sidebarNoticeOwners: 0,
    });
    useComposerStore.setState({ drafts: {}, options: {}, focusToken: 0 });
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("web-update-policy", () => {
  it("separates web bundle version from server version and records #1044 dependency", () => {
    const behindWithoutFeed = evaluateWebUpdate({
      webBundleVersion: "0.7.10",
      status: makeStatus({ current: "0.7.14", latest: null, updateAvailable: false }),
    });
    expect(behindWithoutFeed.phase).toBe("error");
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

  it("never misclassifies unconfigured feed, disabled checks, offline, or errors as current", () => {
    const unconfigured = evaluateWebUpdate({
      webBundleVersion: "0.7.14",
      status: makeStatus({ current: "0.7.14", latest: null, updateAvailable: false }),
    });
    expect(unconfigured.phase).toBe("error");
    expect(unconfigured.canShowRefreshGuide).toBe(false);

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
    expect(offline.phase).toBe("error");
    expect(offline.lastKnownLatest).toBe("0.7.14");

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
      }),
    ).toEqual({ draftCount: 1, attachmentCount: 1, hasUnsavedWork: true });
  });
});

describe("WebUpdateCard, WebUpdateSection, and SidebarUpdateNotice", () => {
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

describe("Composer focus border, arrow padding, and alignment tokens", () => {
  it("keeps inner textarea borderless, outer focus ring intact, and model/permission chevrons spaced", () => {
    renderWithClient(
      <ComposerBox
        draftKey="compose-test"
        placeholder="답장을 입력하세요"
        onKeyDown={() => {}}
        options={
          <>
            <PickerTrigger
              providerId="codex"
              provider={undefined}
              resolved={{ model: undefined, followsDefault: true, missing: null }}
              modelId={null}
              effort={null}
              levels={[]}
              placeholder="기본 모델"
              ready
            />
            <AutonomyPicker value="read_only" onChange={() => {}} />
          </>
        }
      >
        <button type="button">보내기</button>
      </ComposerBox>,
    );

    const box = screen.getByTestId("composer-box");
    const textarea = screen.getByRole("textbox");
    expect(box.className).toContain("has-[textarea:focus-visible]:outline-2");
    expect(textarea.className).toContain("border-0");
    expect(textarea.className).toContain("focus-visible:outline-none");
    expect(textarea.className).toContain("focus-visible:ring-0");
    expect(textarea.className).toContain("px-[var(--s5u)]");
    expect(textarea.className).toContain("min-h-[76px]");

    const modelChevron = screen.getByTestId("model-picker-chevron");
    const modelBtn = modelChevron.closest("button");
    expect(modelBtn?.className).toContain("px-[10px]");
    expect(modelBtn?.className).toContain("border-0");

    const permChevron = screen.getByTestId("autonomy-picker-chevron");
    const permBtn = permChevron.closest("button");
    expect(permBtn?.className).toContain("px-[length:var(--s3u)]");
    expect(permBtn?.className).toContain("border-0");
    expect(modelBtn?.className).toContain("focus-visible:ring-0");
  });

  it("removes transition lag and double ring on attachment remove button focus-visible", () => {
    renderWithClient(
      <AttachmentStrip
        items={[{ id: "a1", type: "file", name: "login.ts", path: "app/login.ts" }]}
        onRemove={() => {}}
      />,
    );
    const removeBtn = screen.getByRole("button", { name: "Remove login.ts" });
    expect(removeBtn.className).toContain("focus-visible:opacity-100");
    expect(removeBtn.className).toContain("focus-visible:transition-none");
    expect(removeBtn.className).toContain("focus-visible:ring-0");
  });
});
