import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { QaLocalSessionsPanel } from "@/components/qa/qa-local-sessions-panel";
import { createMockClient } from "@/lib/api/mock";
import type { QaLocalBrowserSession } from "@/lib/api/qa-api";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function makeQaClient(opts: {
  headlessCap: boolean;
  mobileCap: boolean;
  iosInputCap: boolean;
  browserAvailable: boolean;
}) {
  const base = createMockClient();
  const baseSnap = base.getSnapshot.bind(base);

  let sessions: QaLocalBrowserSession[] = [
    {
      sessionId: "sess-1",
      url: "http://127.0.0.1:5173",
      title: "App",
      preset: "desktop",
      width: 1280,
      height: 800,
      isMobile: false,
      consoleErrorCount: 0,
      networkErrorCount: 0,
      frameSeq: 1,
    },
  ];

  const createBrowserSession = vi.fn(async () => {
    const created: QaLocalBrowserSession = {
      sessionId: "sess-2",
      url: "http://127.0.0.1:4173",
      title: "New Session",
      preset: "iphone",
      width: 390,
      height: 844,
      isMobile: true,
      consoleErrorCount: 0,
      networkErrorCount: 0,
      frameSeq: 1,
    };
    sessions = [...sessions, created];
    return { session: created };
  });

  const closeBrowserSession = vi.fn(async (sessionId: string) => {
    sessions = sessions.filter((s) => s.sessionId !== sessionId);
    return { closed: true as const, sessionId };
  });

  const client = {
    ...base,
    getSnapshot: async () => {
      const snap = await baseSnap();
      return {
        ...snap,
        capabilities: {
          schema: 1 as const,
          generatedAt: new Date().toISOString(),
          items: {
            "qa.headless_browser": opts.headlessCap
              ? { state: "available" as const }
              : { state: "unavailable" as const, reason: "disabled" as const },
            "qa.mobile_tooling": opts.mobileCap
              ? { state: "available" as const }
              : { state: "unavailable" as const, reason: "disabled" as const },
            "qa.ios_simulator_input": opts.iosInputCap
              ? { state: "available" as const }
              : { state: "unavailable" as const, reason: "disabled" as const },
          },
        },
      };
    },
    qa: {
      ...base.qa,
      listBrowserSessions: vi.fn(async () => ({
        browserAvailable: opts.browserAvailable,
        browserPath: opts.browserAvailable ? "/usr/bin/chromium" : null,
        sessions,
      })),
      createBrowserSession,
      closeBrowserSession,
      listMobileDevices: vi.fn(async () => ({
        devices: [
          {
            platform: "ios" as const,
            deviceId: "sim-1",
            name: "iPhone 16",
            state: "Booted",
            canTouch: true,
            touchBlockedReason: "idb_missing",
          },
        ],
      })),
    },
  };

  return { client, qa: client.qa, createBrowserSession, closeBrowserSession };
}

describe("QaLocalSessionsPanel", () => {
  it("lists, creates, and closes local QA browser sessions and shows local mobile devices", async () => {
    const { client, createBrowserSession, closeBrowserSession } = makeQaClient({
      headlessCap: true,
      mobileCap: true,
      iosInputCap: true,
      browserAvailable: true,
    });

    renderWithClient(<QaLocalSessionsPanel projectId="proj-1" canMutate />, client);
    await screen.findByTestId("qa-local-browser-session-sess-1");
    await screen.findByTestId("qa-local-device-ios-sim-1");
    await waitFor(() =>
      expect(screen.getByTestId("qa-local-browser-readiness").textContent).toContain(
        "cap=true · available=true",
      ),
    );

    fireEvent.change(screen.getByTestId("qa-local-browser-url-input"), {
      target: { value: "http://127.0.0.1:4173" },
    });
    fireEvent.change(screen.getByTestId("qa-local-browser-preset-select"), {
      target: { value: "iphone" },
    });
    fireEvent.click(screen.getByTestId("qa-local-browser-create-btn"));
    await waitFor(() => expect(createBrowserSession).toHaveBeenCalledTimes(1));
    await screen.findByTestId("qa-local-browser-session-sess-2");

    fireEvent.click(screen.getByTestId("qa-local-browser-close-sess-1"));
    await waitFor(() => expect(closeBrowserSession).toHaveBeenCalledWith("sess-1"));
  });

  it("requests only the list whose capability is available", async () => {
    const devicesOnly = makeQaClient({
      headlessCap: false,
      mobileCap: true,
      iosInputCap: false,
      browserAvailable: true,
    });
    const first = renderWithClient(
      <QaLocalSessionsPanel projectId="proj-1" canMutate />,
      devicesOnly.client,
    );
    await screen.findByTestId("qa-local-device-ios-sim-1");
    expect(devicesOnly.qa.listMobileDevices).toHaveBeenCalledTimes(1);
    expect(devicesOnly.qa.listBrowserSessions).not.toHaveBeenCalled();
    expect(screen.queryByTestId("qa-local-browser-session-sess-1")).toBeNull();
    first.unmount();

    const browserOnly = makeQaClient({
      headlessCap: true,
      mobileCap: false,
      iosInputCap: false,
      browserAvailable: true,
    });
    renderWithClient(<QaLocalSessionsPanel projectId="proj-1" canMutate />, browserOnly.client);
    await screen.findByTestId("qa-local-browser-session-sess-1");
    expect(browserOnly.qa.listBrowserSessions).toHaveBeenCalledTimes(1);
    expect(browserOnly.qa.listMobileDevices).not.toHaveBeenCalled();
    expect(screen.queryByTestId("qa-local-device-ios-sim-1")).toBeNull();
  });
});
