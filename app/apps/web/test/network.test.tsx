import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { qrPath } from "@/components/common/qr-code";
import { NetworkPassword } from "@/components/settings/network-password";
import { deviceName, NetworkSettings } from "@/components/settings/sections-network";
import type { CodeDenClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { httpAuthApi, httpNetworkApi, mockAuthApi } from "@/lib/api/network-api";
import { messageTimestamp } from "@/lib/format";
import { viewportFrom } from "@/lib/viewport";
import { renderWithClient } from "./utils";

const isDisabled = (el: Element) => (el as HTMLButtonElement).disabled;

describe("Settings › Network access", () => {
  it("keeps password access off and says why", async () => {
    renderWithClient(<NetworkSettings />);
    const toggle = await screen.findByTestId("network-toggle");
    expect(isDisabled(toggle)).toBe(true);
    expect(toggle.getAttribute("data-state")).toBe("unchecked");
    expect(screen.getAllByText(/Password access is turned off/).length).toBeGreaterThan(0);
    expect(isDisabled(screen.getByTestId("network-password-input"))).toBe(true);
    expect(isDisabled(screen.getByRole("button", { name: /Set password/ }))).toBe(true);
    expect(isDisabled(screen.getByRole("button", { name: /Generate/ }))).toBe(true);
  });

  it("shows a generated password once, with a copy button", async () => {
    const user = userEvent.setup();
    renderWithClient(<NetworkPassword passwordSet={false} />);
    await user.click(await screen.findByRole("button", { name: /Generate/ }));
    const box = await screen.findByTestId("generated-password");
    expect(box.querySelector("code")?.textContent).toMatch(/^[a-z]+(-[a-z]+){4}$/);
    expect(within(box).getByRole("button", { name: /Copy/ })).toBeTruthy();
    await user.click(within(box).getByRole("button", { name: /saved it/ }));
    expect(screen.queryByTestId("generated-password")).toBeNull();
  });

  it("signs out one device or all of them", async () => {
    const user = userEvent.setup();
    const client = createMockClient();
    renderWithClient(<NetworkSettings />, client);
    const device = await screen.findByTestId("network-device");
    expect(device.textContent).toMatch("iPhone · Safari");
    await user.click(within(device).getByRole("button", { name: /Sign out/ }));
    await screen.findByText("No devices signed in.");
  });

  it("is read-only on a remote device", async () => {
    const client = createMockClient();
    const status = await client.network.status();
    const tsStatusSpy = vi.fn(client.network.tailscale.status);
    const remote: CodeDenClient = {
      ...client,
      network: {
        ...client.network,
        status: async () => ({ ...status, remote: true }),
        tailscale: { ...client.network.tailscale, status: tsStatusSpy },
      },
    };
    renderWithClient(<NetworkSettings />, remote);
    expect(
      await screen.findByText("Password access is turned off. Connect your phone over Tailscale."),
    ).toBeTruthy();
    expect(screen.getByTestId("tailscale-remote-readonly").textContent).toContain(
      "Manage Tailscale pairing locally",
    );
    expect(tsStatusSpy).not.toHaveBeenCalled();
    expect(isDisabled(screen.getByTestId("network-toggle"))).toBe(true);
    expect(screen.queryByTestId("network-password-input")).toBeNull();
  });

  it("names devices from their user agent", () => {
    expect(deviceName("Mozilla/5.0 (Linux; Android 15; Pixel 9) Chrome/140 Mobile Safari")).toBe(
      "Android phone · Chrome",
    );
    expect(deviceName("Mozilla/5.0 (iPad; CPU OS 19_0 like Mac OS X) Safari/605")).toBe(
      "iPad · Safari",
    );
    expect(deviceName("curl/8.0")).toBe("Device");
  });

  it("enables Tailscale mobile pairing, generates a pairing QR/URI, and disables cleanly", async () => {
    const user = userEvent.setup();
    renderWithClient(<NetworkSettings />);
    expect((await screen.findByTestId("tailscale-state")).textContent).toBe("Off");
    expect(screen.queryByTestId("tailscale-pair-button")).toBeNull();

    await user.click(screen.getByTestId("tailscale-toggle"));
    await waitFor(() =>
      expect(screen.getByTestId("tailscale-toggle").getAttribute("data-state")).toBe("checked"),
    );
    expect(screen.getByTestId("tailscale-state").textContent).toBe("Ready");

    await user.selectOptions(screen.getByTestId("tailscale-pair-scope"), "mobile:readonly");
    await user.click(screen.getByTestId("tailscale-pair-button"));

    const card = await screen.findByTestId("tailscale-pairing-card");
    const uri = within(card).getByTestId("tailscale-pair-uri").textContent ?? "";
    expect(uri).toMatch(/^afdesk-pair:\/\/v1\?/);
    expect(uri).toContain("scope=mobile%3Areadonly");
    const deepLink = within(card).getByTestId("tailscale-mobile-deeplink").textContent ?? "";
    expect(deepLink).toMatch(/^agentflow:\/\/pair\?/);
    expect(deepLink).toContain("scope=mobile%3Areadonly");
    const qr = within(card).getByTestId("qr-code");
    expect(qr.getAttribute("data-value")).toBe(uri);

    await user.click(within(card).getByTestId("tailscale-dismiss-pairing"));
    expect(screen.queryByTestId("tailscale-pairing-card")).toBeNull();

    await user.click(screen.getByTestId("tailscale-toggle"));
    await waitFor(() =>
      expect(screen.getByTestId("tailscale-toggle").getAttribute("data-state")).toBe("unchecked"),
    );
    expect(screen.getByTestId("tailscale-state").textContent).toBe("Off");
  });

  it("says how long a pairing code works and takes it away when it stops working", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
      const client = createMockClient();
      await client.network.tailscale.enable();
      const first = await client.network.tailscale.pair({ scope: "mobile:standard" });
      const codes = [5, 10].map((minutes, index) => ({
        ...first,
        qrUri: `${first.qrUri}&n=${index}`,
        expiresAt: new Date(Date.now() + minutes * 60_000).toISOString(),
      }));
      const until = messageTimestamp(codes[0]?.expiresAt ?? "", "en");
      const pair = vi.fn(async () => codes.shift() ?? first);
      const status = vi.fn(client.network.tailscale.status);
      client.network.tailscale.pair = pair;
      client.network.tailscale.status = status;
      renderWithClient(<NetworkSettings />, client);

      await user.click(await screen.findByTestId("tailscale-pair-button"));
      expect((await screen.findByTestId("tailscale-pair-expiry")).textContent).toContain(until);
      await act(async () => void vi.advanceTimersByTime(4 * 60_000));
      expect(screen.getByTestId("tailscale-pair-uri")).toBeTruthy();
      await act(async () => void vi.advanceTimersByTime(61_000));
      expect(screen.queryByTestId("tailscale-pair-uri")).toBeNull();
      expect(screen.queryByTestId("tailscale-pairing-card")).toBeNull();
      const expired = screen.getByTestId("tailscale-pairing-expired");
      await user.click(within(expired).getByRole("button", { name: "Make a new one" }));
      expect((await screen.findByTestId("tailscale-pair-uri")).textContent).toContain("n=1");

      const before = status.mock.calls.length;
      await user.click(screen.getByTestId("tailscale-recheck"));
      expect(status.mock.calls.length).toBe(before + 1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("lists and revokes paired Tailscale mobile devices without touching LAN devices", async () => {
    const user = userEvent.setup();
    const client = createMockClient();
    const baseStatus = await client.network.status();
    let devices = [
      ...baseStatus.devices,
      {
        id: "ts-mobile-1",
        label: "iPhone 16 Pro",
        address: "tailscale-serve",
        createdAt: new Date(Date.now() - 3_600_000).toISOString(),
        lastSeenAt: new Date(Date.now() - 60_000).toISOString(),
        expiresAt: new Date(Date.now() + 29 * 86_400_000).toISOString(),
        current: false,
      },
    ];
    const signOutDevice = vi.fn(async (id: string) => {
      devices = devices.filter((d) => d.id !== id);
      return { ok: true as const, revoked: true, id };
    });
    const customClient: CodeDenClient = {
      ...client,
      network: {
        ...client.network,
        status: async () => ({ ...baseStatus, devices }),
        signOutDevice,
      },
    };

    renderWithClient(<NetworkSettings />, customClient);
    const mobileRow = await screen.findByTestId("tailscale-mobile-device");
    expect(mobileRow.textContent).toContain("iPhone 16 Pro");
    expect(screen.getAllByTestId("network-device")).toHaveLength(1);

    await user.click(within(mobileRow).getByTestId("tailscale-revoke-device"));
    expect(signOutDevice).toHaveBeenCalledWith("ts-mobile-1");
    await screen.findByText("No mobile devices paired.");
    expect(screen.getAllByTestId("network-device")).toHaveLength(1);
  });

  it("separates address-less paired mobile and desktop:attach devices with unknown lastSeenAt", async () => {
    const client = createMockClient();
    const baseStatus = await client.network.status();
    const customClient: CodeDenClient = {
      ...client,
      network: {
        ...client.network,
        status: async () => ({
          ...baseStatus,
          devices: [
            ...baseStatus.devices,
            {
              id: "mob-ios-1",
              label: "iPhone 16e",
              address: null,
              scope: "mobile:standard",
              platform: "ios",
              boundHost: "https://desk.tailnet.ts.net",
              createdAt: new Date(Date.now() - 3_600_000).toISOString(),
              lastSeenAt: new Date(Date.now() - 120_000).toISOString(),
              expiresAt: new Date(Date.now() + 29 * 86_400_000).toISOString(),
              current: false,
            },
            {
              id: "ssh-attach-1",
              label: "MacBook Pro",
              address: null,
              scope: "desktop:attach",
              boundHost: "http://127.0.0.1:54321",
              createdAt: new Date(Date.now() - 1_800_000).toISOString(),
              lastSeenAt: null,
              expiresAt: new Date(Date.now() + 12 * 3_600_000).toISOString(),
              current: true,
            },
          ],
        }),
      },
    };

    renderWithClient(<NetworkSettings />, customClient);
    const mobileRow = await screen.findByTestId("tailscale-mobile-device");
    expect(mobileRow.textContent).toContain("iPhone 16e");
    const sshRow = await screen.findByTestId("ssh-attach-device");
    expect(sshRow.textContent).toContain("MacBook Pro");
    expect(sshRow.textContent).toContain("desktop:attach");
    expect(screen.getAllByTestId("network-device")).toHaveLength(1);
  });

  it("syncs device lists on revoked:false without treating it or mismatched id as success", async () => {
    const user = userEvent.setup();
    const client = createMockClient();
    const baseStatus = await client.network.status();
    let statusCalls = 0;
    const signOutDevice = vi
      .fn()
      .mockResolvedValueOnce({ ok: true, revoked: false, id: "mob-1" })
      .mockResolvedValueOnce({ ok: true, revoked: true, id: "other-id" });
    const customClient: CodeDenClient = {
      ...client,
      network: {
        ...client.network,
        status: async () => {
          statusCalls += 1;
          return {
            ...baseStatus,
            devices: [
              {
                id: "mob-1",
                label: "iPhone 16e",
                address: null,
                scope: "mobile:standard",
                platform: "ios",
                boundHost: "https://desk.tailnet.ts.net",
                createdAt: new Date(Date.now() - 3_600_000).toISOString(),
                lastSeenAt: null,
                expiresAt: new Date(Date.now() + 29 * 86_400_000).toISOString(),
                current: false,
              },
            ],
          };
        },
        signOutDevice,
      },
    };

    renderWithClient(<NetworkSettings />, customClient);
    const mobileRow = await screen.findByTestId("tailscale-mobile-device");
    const callsBefore = statusCalls;
    await user.click(within(mobileRow).getByTestId("tailscale-revoke-device"));
    await waitFor(() => expect(signOutDevice).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(statusCalls).toBe(callsBefore + 1));

    const callsAfterAlreadyRevoked = statusCalls;
    await user.click(within(mobileRow).getByTestId("tailscale-revoke-device"));
    await waitFor(() => expect(signOutDevice).toHaveBeenCalledTimes(2));
    expect(statusCalls).toBe(callsAfterAlreadyRevoked);
    expect(screen.getByTestId("tailscale-mobile-device")).toBeTruthy();
  });

  it("allows Tailscale pairing on ssh-attach while keeping device revocation disabled", async () => {
    const fetchSpy = vi.fn(async () => {
      return new Response(
        JSON.stringify({
          authenticated: true,
          signedIn: true,
          remote: true,
          mode: "ssh-attach",
          scope: "desktop:attach",
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    });
    vi.stubGlobal("fetch", fetchSpy);
    try {
      const client = createMockClient();
      const baseStatus = await client.network.status();
      const mobileOnly = {
        id: "mob-ssh-1",
        label: "iPhone 16 Pro",
        address: null,
        scope: "mobile:standard" as const,
        platform: "ios" as const,
        boundHost: "https://desk.tailnet.ts.net",
        createdAt: new Date(Date.now() - 3_600_000).toISOString(),
        lastSeenAt: null,
        expiresAt: new Date(Date.now() + 29 * 86_400_000).toISOString(),
        current: false,
      };
      const sshClient: CodeDenClient = {
        ...client,
        draftIdentity: {
          origin: "http://127.0.0.1:4327",
          read: vi.fn(async () => null),
        },
        network: {
          ...client.network,
          status: async () => ({ ...baseStatus, remote: true, devices: [mobileOnly] }),
        },
      };

      renderWithClient(<NetworkSettings />, sshClient);
      expect(await screen.findByTestId("tailscale-mobile-section")).toBeTruthy();
      expect(screen.queryByTestId("tailscale-remote-readonly")).toBeNull();
      expect((screen.getByTestId("tailscale-revoke-device") as HTMLButtonElement).disabled).toBe(
        true,
      );
      expect(screen.getByTestId("tailscale-revoke-readonly-notice")).toBeTruthy();
      expect(
        (screen.getByRole("button", { name: /Sign out all/i }) as HTMLButtonElement).disabled,
      ).toBe(true);
      expect(screen.getByTestId("network-revoke-readonly-notice")).toBeTruthy();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("displays server pairUri and verificationCode and keeps Sign out all visible for mobile-only devices", async () => {
    const user = userEvent.setup();
    const client = createMockClient();
    await client.network.tailscale.enable();
    const baseStatus = await client.network.status();
    const basePair = await client.network.tailscale.pair({ scope: "mobile:standard" });
    const serverPairUri =
      "agentflow://pair?host=https%3A%2F%2Fdesk.ts.net&code=abc&scope=mobile%3Astandard";
    const mobileOnly = {
      id: "mob-only-1",
      label: "iPhone 16 Pro",
      address: null,
      scope: "mobile:standard" as const,
      platform: "ios" as const,
      boundHost: "https://desk.tailnet.ts.net",
      createdAt: new Date(Date.now() - 3_600_000).toISOString(),
      lastSeenAt: null,
      expiresAt: new Date(Date.now() + 29 * 86_400_000).toISOString(),
      current: false,
    };
    const customClient: CodeDenClient = {
      ...client,
      network: {
        ...client.network,
        status: async () => ({ ...baseStatus, devices: [mobileOnly] }),
        tailscale: {
          ...client.network.tailscale,
          pair: async () => ({
            ...basePair,
            pairUri: serverPairUri,
            verificationCode: "9ED — CA4",
            verificationVersion: 1,
          }),
        },
      },
    };

    renderWithClient(<NetworkSettings />, customClient);
    await user.click(await screen.findByTestId("tailscale-pair-button"));
    const card = await screen.findByTestId("tailscale-pairing-card");
    expect(within(card).getByTestId("tailscale-mobile-deeplink").textContent).toBe(serverPairUri);
    expect(within(card).getByTestId("tailscale-verification-code").textContent).toBe("9ED — CA4");
    expect(
      (screen.getByRole("button", { name: /Sign out all/i }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it("does not treat signOutAll ok:false as successful sign-out", async () => {
    const user = userEvent.setup();
    const client = createMockClient();
    const baseStatus = await client.network.status();
    let statusCalls = 0;
    const signOutAll = vi.fn(async () => ({ ok: false as unknown as true }));
    const customClient: CodeDenClient = {
      ...client,
      network: {
        ...client.network,
        status: async () => {
          statusCalls += 1;
          return baseStatus;
        },
        signOutAll,
      },
    };

    renderWithClient(<NetworkSettings />, customClient);
    await screen.findByTestId("network-device");
    const callsBefore = statusCalls;
    await user.click(screen.getByRole("button", { name: /Sign out all/i }));
    await waitFor(() => expect(signOutAll).toHaveBeenCalledTimes(1));
    expect(statusCalls).toBe(callsBefore);
    expect(screen.getByTestId("network-device")).toBeTruthy();
  });

  it("explains how to enable Tailscale mobile pairing when the feature flag is off", async () => {
    const client = createMockClient();
    const disabledClient: CodeDenClient = {
      ...client,
      network: {
        ...client.network,
        tailscale: {
          ...client.network.tailscale,
          status: async () => {
            throw new ApiRequestError(
              404,
              "feature_disabled",
              'Feature "tailscaleMobile" is disabled',
            );
          },
        },
      },
    };

    renderWithClient(<NetworkSettings />, disabledClient);
    const notice = await screen.findByTestId("tailscale-disabled-notice");
    expect(notice.textContent).toContain("AFDESK_TAILSCALE_MOBILE=1");
    expect(notice.textContent).toContain("--tailscale-mobile");
  });
});

describe("QR codes", () => {
  it("encode an address into a square of dark modules", () => {
    const { d, size } = qrPath("http://192.168.1.20:4317");
    // Version 2 (25 modules) plus a 2-module quiet zone on each side.
    expect(size).toBe(29);
    expect(d).toMatch(/^M\d+ \d+h1v1h-1z/);
    // The top-left finder pattern starts right after the quiet zone.
    expect(d.startsWith("M2 2h1v1h-1z")).toBe(true);
    expect(qrPath("http://100.101.102.103:4317").d).not.toBe(d);
  });
});

describe("remote auth api", () => {
  it("offers no password sign-in", () => {
    expect(Object.keys(httpAuthApi("http://127.0.0.1:4317")).sort()).toEqual(["signOut", "status"]);
    expect(Object.keys(mockAuthApi()).sort()).toEqual(["signOut", "status"]);
  });

  it("validates strict revoke responses without accepting NetworkStatus union", async () => {
    const responses: unknown[] = [
      { ok: true, revoked: true, id: "dev-1" },
      {
        enabled: false,
        passwordSet: false,
        passwordSetAt: null,
        addresses: [],
        candidates: [],
        devices: [],
        remote: false,
      },
      { ok: true },
      {
        enabled: false,
        passwordSet: false,
        passwordSetAt: null,
        addresses: [],
        candidates: [],
        devices: [],
        remote: false,
      },
    ];
    const fetcher = {
      get: vi.fn(),
      post: vi.fn(),
      patch: vi.fn(),
      del: vi.fn(),
      call: vi.fn(
        async (_method: string, _path: string, _body: unknown, parse: (v: unknown) => unknown) =>
          parse(responses.shift()),
      ),
    };
    const api = httpNetworkApi(fetcher as unknown as Parameters<typeof httpNetworkApi>[0]);

    await expect(api.signOutDevice("dev-1")).resolves.toEqual({
      ok: true,
      revoked: true,
      id: "dev-1",
    });
    await expect(api.signOutDevice("dev-1")).rejects.toThrow();
    await expect(api.signOutAll()).resolves.toEqual({ ok: true });
    await expect(api.signOutAll()).rejects.toThrow();
  });
});

describe("responsive layout modes", () => {
  it("uses a drawer below 1024 px and a rail on touch tablets in landscape", () => {
    const phone = viewportFrom({ phone: true, narrow: true, medium: true, coarse: true });
    expect(phone).toEqual({ phone: true, drawerNav: true, railNav: false, sheetPanels: true });
    const portrait = viewportFrom({ phone: false, narrow: true, medium: true, coarse: true });
    expect(portrait).toMatchObject({ drawerNav: true, sheetPanels: true });
    const landscape = viewportFrom({ phone: false, narrow: false, medium: true, coarse: true });
    expect(landscape).toMatchObject({ drawerNav: false, railNav: true, sheetPanels: true });
    // Narrow desktop windows with a mouse keep the desktop layout.
    for (const narrow of [true, false]) {
      const desktop = viewportFrom({ phone: false, narrow, medium: true, coarse: false });
      expect(desktop).toMatchObject({ drawerNav: false, railNav: false, sheetPanels: false });
    }
  });
});
