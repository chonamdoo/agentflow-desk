import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  buildWebDiagnosticsPreview,
  mapBrowserNotificationPermission,
  PrivacySettings,
} from "@/components/settings/privacy-settings";
import { createMockClient } from "@/lib/api/mock";
import { platform } from "@/lib/platform";
import { renderWithClient } from "./utils";

describe("PrivacySettings", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("maps browser notification permissions without treating unsupported as denied", () => {
    expect(mapBrowserNotificationPermission("granted")).toBe("granted");
    expect(mapBrowserNotificationPermission("denied")).toBe("denied");
    expect(mapBrowserNotificationPermission("default")).toBe("prompt");
    expect(mapBrowserNotificationPermission("unsupported")).toBe("unsupported");
  });

  it("keeps diagnostics preview closed until requested, probes permissions on preview, and copies only on explicit click", async () => {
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

    try {
      renderWithClient(<PrivacySettings />, createMockClient(), { withRouter: true });

      const previewToggle = await screen.findByTestId("privacy-diagnostics-preview-toggle");
      expect(screen.queryByTestId("privacy-diagnostics-preview")).toBeNull();
      expect(screen.queryByRole("switch")).toBeNull();
      expect(reqPermission).not.toHaveBeenCalled();

      fireEvent.click(previewToggle);

      const jsonNode = await screen.findByTestId("privacy-diagnostics-json");
      const parsed = JSON.parse(jsonNode.textContent ?? "{}");
      expect(parsed.redacted).toBe(true);
      expect(parsed.autoSent).toBe(false);
      expect(parsed.usageTelemetry).toBe("not_collected");
      expect(parsed.permissions.notifications).toBe("granted");
      expect(parsed.permissions.microphone).toBe("granted");
      expect(parsed.permissions.camera).toBe("denied");
      expect(parsed.searchScope.perDeviceIndexingToggleSupported).toBe(false);
      expect(writeClipboard).not.toHaveBeenCalled();

      fireEvent.click(screen.getByTestId("privacy-diagnostics-copy-btn"));
      await waitFor(() => {
        expect(writeClipboard).toHaveBeenCalledTimes(1);
      });
      expect(screen.getByTestId("privacy-diagnostics-copy-status")).toBeTruthy();
    } finally {
      Object.defineProperty(navigator, "permissions", {
        configurable: true,
        value: originalPermissions,
      });
    }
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
