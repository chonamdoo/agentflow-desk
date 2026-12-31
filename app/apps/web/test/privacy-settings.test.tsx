import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  buildWebDiagnosticsPreview,
  mapBrowserNotificationPermission,
  PrivacySettings,
} from "@/components/settings/privacy-settings";
import { createMockClient } from "@/lib/api/mock";
import { platform } from "@/lib/platform";
import { setSnapshotHost } from "@/lib/snapshot-inbox";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

describe("PrivacySettings", () => {
  afterEach(() => {
    act(() => {
      useConnectionStore.setState({
        disconnected: false,
        hostOriginExpired: false,
        hostInstanceId: null,
      });
      useLocaleStore.getState().setLanguage("ko");
    });
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("maps browser notification permissions without treating unsupported as denied", () => {
    expect(mapBrowserNotificationPermission("granted")).toBe("granted");
    expect(mapBrowserNotificationPermission("denied")).toBe("denied");
    expect(mapBrowserNotificationPermission("default")).toBe("prompt");
    expect(mapBrowserNotificationPermission("unsupported")).toBe("unsupported");
  });

  it("requires confirmation before copying diagnostics, writes 0 times on cancel, excludes synthetic private markers, and makes 0 external requests", async () => {
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);
    const writeClipboard = vi.spyOn(platform, "writeClipboard").mockResolvedValue(true);
    const reqPermission = vi.spyOn(platform, "requestNotificationPermission");
    vi.spyOn(platform, "notificationPermission").mockReturnValue("granted");
    const originalPermissions = navigator.permissions;
    const queryMock = vi.fn(async ({ name }: { name: PermissionName }) => {
      if (name === "microphone") return { state: "granted" } as PermissionStatus;
      if (name === "camera") return { state: "denied" } as PermissionStatus;
      return { state: "prompt" } as PermissionStatus;
    });
    Object.defineProperty(navigator, "permissions", {
      configurable: true,
      value: { query: queryMock },
    });

    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    const syntheticAccount = "synth.owner@example.invalid";
    const syntheticMessage = "SYNTH_CONVERSATION_BODY_772";
    const syntheticSecret = "SYNTH_SECRET_TOKEN_991";
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...baseSnapshot,
      serverVersion: "0.7.14",
      sessions: baseSnapshot.sessions.map((session, idx) =>
        idx === 0 ? { ...session, title: `${syntheticMessage} ${syntheticSecret}` } : session,
      ),
    });
    act(() => {
      useConnectionStore.setState({
        accountScope: syntheticAccount,
        hostInstanceId: "host-privacy-a",
      });
    });

    try {
      const { queryClient } = renderWithClient(<PrivacySettings />, client, { withRouter: true });
      setSnapshotHost(queryClient, "host-privacy-a");

      const previewToggle = await screen.findByTestId("privacy-diagnostics-preview-toggle");
      expect(screen.queryByTestId("privacy-diagnostics-preview")).toBeNull();
      expect(screen.queryByRole("switch")).toBeNull();
      expect(reqPermission).not.toHaveBeenCalled();
      expect(screen.getByTestId("privacy-policy-url-status").textContent).toMatch(
        /미확인|Unverified/,
      );
      expect(screen.getByTestId("privacy-go-about").getAttribute("href")).toBe("/settings/about");
      expect(screen.getByTestId("privacy-go-incidents").getAttribute("href")).toBe("/incidents");

      fireEvent.click(previewToggle);

      const jsonNode = await screen.findByTestId("privacy-diagnostics-json");
      const rawText = jsonNode.textContent ?? "";
      expect(rawText).not.toContain(syntheticAccount);
      expect(rawText).not.toContain(syntheticMessage);
      expect(rawText).not.toContain(syntheticSecret);

      const parsed = JSON.parse(rawText);
      expect(parsed.redacted).toBe(true);
      expect(parsed.autoSent).toBe(false);
      expect(parsed.usageTelemetry).toBe("not_collected");
      expect(parsed.serverVersion).toBe("0.7.14");
      expect(parsed.permissions.notifications).toBe("granted");
      expect(parsed.permissions.microphone).toBe("granted");
      expect(parsed.permissions.camera).toBe("denied");
      expect(parsed.searchScope.perDeviceIndexingToggleSupported).toBe(false);
      expect(writeClipboard).not.toHaveBeenCalled();

      fireEvent.click(screen.getByTestId("privacy-diagnostics-copy-btn"));
      expect(screen.getByTestId("privacy-diagnostics-copy-confirm-bar")).toBeTruthy();
      expect(writeClipboard).not.toHaveBeenCalled();

      fireEvent.click(screen.getByTestId("privacy-diagnostics-copy-cancel"));
      expect(writeClipboard).not.toHaveBeenCalled();
      expect(screen.getByTestId("privacy-diagnostics-copy-status").textContent).toMatch(
        /취소|Cancel/i,
      );

      fireEvent.click(screen.getByTestId("privacy-diagnostics-copy-btn"));
      fireEvent.click(screen.getByTestId("privacy-diagnostics-copy-confirm"));
      await waitFor(() => {
        expect(writeClipboard).toHaveBeenCalledTimes(1);
      });
      const copiedText = String(writeClipboard.mock.calls[0]?.[0] ?? "");
      expect(copiedText).not.toContain(syntheticAccount);
      expect(copiedText).not.toContain(syntheticMessage);
      expect(copiedText).not.toContain(syntheticSecret);
      expect(fetchSpy).not.toHaveBeenCalled();
    } finally {
      Object.defineProperty(navigator, "permissions", {
        configurable: true,
        value: originalPermissions,
      });
    }
  });

  it("omits previous server version from diagnostics preview when offline or server is replaced", async () => {
    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...baseSnapshot,
      serverVersion: "0.7.14",
    });
    act(() => {
      useConnectionStore.setState({
        disconnected: false,
        hostInstanceId: "host-old",
      });
    });

    const { queryClient } = renderWithClient(<PrivacySettings />, client, { withRouter: true });
    await waitFor(() => {
      expect(queryClient.getQueryData(["snapshot"])).toBeTruthy();
    });
    setSnapshotHost(queryClient, "host-old");

    act(() => {
      useConnectionStore.setState({ hostInstanceId: "host-new" });
    });

    fireEvent.click(await screen.findByTestId("privacy-diagnostics-preview-toggle"));
    const jsonNode = await screen.findByTestId("privacy-diagnostics-json");
    const parsed = JSON.parse(jsonNode.textContent ?? "{}");
    expect(parsed.serverVersion).toBeNull();

    setSnapshotHost(queryClient, null);
    fireEvent.click(screen.getByTestId("privacy-diagnostics-preview-toggle"));
    fireEvent.click(await screen.findByTestId("privacy-diagnostics-preview-toggle"));
    const clearedNode = await screen.findByTestId("privacy-diagnostics-json");
    const clearedParsed = JSON.parse(clearedNode.textContent ?? "{}");
    expect(clearedParsed.serverVersion).toBeNull();
  });

  it("distinguishes unverifiable and unsupported browser permissions without fake controls", async () => {
    vi.spyOn(platform, "notificationPermission").mockReturnValue("unsupported");
    renderWithClient(<PrivacySettings />, createMockClient(), { withRouter: true });

    fireEvent.click(await screen.findByTestId("privacy-permissions-toggle"));

    expect((await screen.findByTestId("privacy-perm-state-notifications")).textContent).toMatch(
      /Unsupported|브라우저 미지원/,
    );
    expect(screen.getByTestId("privacy-perm-state-screen_recording").textContent).toMatch(
      /Unsupported|브라우저 미지원/,
    );
    expect(screen.queryByTestId("privacy-perm-request-notifications")).toBeNull();
  });

  it("builds redacted preview JSON excluding private fields", () => {
    const out = buildWebDiagnosticsPreview({
      serverVersion: "0.7.14",
      capabilitiesLoaded: true,
      permissions: [
        {
          id: "notifications",
          labelKo: "알림",
          labelEn: "Notifications",
          detailKo: "",
          detailEn: "",
          state: "granted",
          requestable: false,
        },
      ],
    });
    const parsed = JSON.parse(out);
    expect(parsed.platform).toBe("web");
    expect(parsed.redacted).toBe(true);
    expect(parsed.autoSent).toBe(false);
    expect(parsed.excluded).toContain("conversation_content");
    expect(parsed.permissions.notifications).toBe("granted");
  });
});
