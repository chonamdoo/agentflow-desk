import { writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

async function allocateLoopbackPort(): Promise<number> {
  return await new Promise((resolve, reject) => {
    const srv = createServer();
    srv.unref();
    srv.once("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      if (!addr || typeof addr === "string") {
        srv.close(() => reject(new Error("failed to allocate loopback port")));
        return;
      }
      const { port } = addr;
      srv.close((err) => {
        if (err) {
          reject(err);
        } else {
          resolve(port);
        }
      });
    });
  });
}

async function fetchJson<T>(
  baseUrl: string,
  method: string,
  path: string,
  body?: unknown,
  token: string | null = null,
  extraHeaders: Record<string, string> = {},
): Promise<{ status: number; json: T }> {
  const headers: Record<string, string> = { ...extraHeaders };
  if (token) {
    headers.authorization = `Bearer ${token}`;
  }
  if (body !== undefined) {
    headers["content-type"] = "application/json";
  }
  const res = await fetch(`${baseUrl}/api${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const json = (await res.json().catch(() => null)) as T;
  return { status: res.status, json };
}

test("real-server Settings Network classifies platform:null mobile and desktop:attach devices and revokes via UI", async ({
  browser,
}) => {
  const attachPort = await allocateLoopbackPort();
  const server: E2eServer = await startE2eServer({
    useAfStub: true,
    env: (base, env) => {
      const hostModeFile = join(base, "host-mode");
      writeFileSync(hostModeFile, "normal\n", "utf8");
      return {
        ...env,
        AFDESK_HEADLESS_HOST: "1",
        AFDESK_HOST_MODE_FILE: hostModeFile,
        AFDESK_SSH_ATTACH_PORT: String(attachPort),
      };
    },
  });
  const ctx = await browser.newContext({
    viewport: { width: 1280, height: 800 },
    deviceScaleFactor: 1,
    locale: "ko-KR",
  });
  const page = await ctx.newPage();

  try {
    await page.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "domcontentloaded",
    });
    const setupRes = await fetchJson(server.url, "POST", "/setup/complete", {}, server.token);
    expect(setupRes.status).toBeLessThan(300);

    const netInit = await fetchJson<{
      enabled: boolean;
      hasPassword?: boolean;
      listening: string;
      remote: boolean;
    }>(server.url, "GET", "/network", undefined, server.token);
    expect(netInit.status).toBe(200);
    expect(netInit.json.enabled).toBe(false);
    expect(netInit.json.hasPassword).toBe(false);
    expect(netInit.json.listening).toBe("loopback");
    expect(netInit.json.remote).toBe(false);

    const langRes = await fetchJson(
      server.url,
      "PATCH",
      "/settings",
      { appearance: { language: "ko" } },
      server.token,
    );
    expect(langRes.status).toBe(200);

    const pair1 = await fetchJson<{ code: string; environmentId: string }>(
      server.url,
      "POST",
      "/network/mobile-pair",
      { allowLoopback: true },
      server.token,
    );
    expect(pair1.status).toBe(200);

    const exch1 = await fetchJson<{
      sessionId: string;
      sessionToken: string;
      boundHost: string;
    }>(server.url, "POST", "/auth/pair/exchange", {
      code: pair1.json.code,
      deviceName: "Null Platform Phone",
      env: pair1.json.environmentId,
    });
    expect(exch1.status).toBe(200);
    const nullPlatformId = exch1.json.sessionId;
    const nullPlatformToken = exch1.json.sessionToken;
    const nullPlatformBaseUrl = `http://${exch1.json.boundHost}`;
    expect(nullPlatformId.length).toBeGreaterThan(0);
    expect(nullPlatformToken.length).toBeGreaterThan(0);

    const pair2 = await fetchJson<{ code: string; environmentId: string }>(
      server.url,
      "POST",
      "/network/mobile-pair",
      { allowLoopback: true },
      server.token,
    );
    expect(pair2.status).toBe(200);

    const exch2 = await fetchJson<{
      sessionId: string;
      sessionToken: string;
      boundHost: string;
    }>(server.url, "POST", "/auth/pair/exchange", {
      code: pair2.json.code,
      deviceName: "iOS Review Phone",
      platform: "ios",
      env: pair2.json.environmentId,
    });
    expect(exch2.status).toBe(200);
    const iosDeviceId = exch2.json.sessionId;
    const iosDeviceToken = exch2.json.sessionToken;
    const iosBaseUrl = `http://${exch2.json.boundHost}`;
    expect(iosDeviceId.length).toBeGreaterThan(0);
    expect(iosDeviceToken.length).toBeGreaterThan(0);

    const attachIssue = await fetchJson<{ code: string; instanceId: string }>(
      server.url,
      "POST",
      "/auth/device/issue",
      { label: "MacBook GPUI" },
      server.token,
    );
    expect(attachIssue.status).toBe(200);
    const attachBaseUrl = `http://127.0.0.1:${attachPort}`;
    const attachExch = await fetchJson<{ sessionId: string }>(
      attachBaseUrl,
      "POST",
      "/auth/device/exchange",
      {
        code: attachIssue.json.code,
        deviceLabel: "MacBook GPUI",
        instanceId: attachIssue.json.instanceId,
      },
      null,
      { origin: attachBaseUrl },
    );
    expect(attachExch.status).toBe(200);
    const attachDeviceId = attachExch.json.sessionId;
    expect(attachDeviceId.length).toBeGreaterThan(0);

    const rawBefore = await fetchJson<{
      hasPassword?: boolean;
      devices: Array<{
        id: string;
        platform?: string | null;
        scope?: string | null;
        is_current?: boolean;
      }>;
    }>(server.url, "GET", "/network", undefined, server.token);
    expect(rawBefore.status).toBe(200);
    expect(typeof rawBefore.json.hasPassword).toBe("boolean");
    const wireNullDevice = rawBefore.json.devices.find((d) => d.id === nullPlatformId);
    expect(wireNullDevice).toBeTruthy();
    expect(wireNullDevice?.platform).toBeNull();
    expect(wireNullDevice?.is_current).toBe(false);
    const wireAttachDevice = rawBefore.json.devices.find((d) => d.id === attachDeviceId);
    expect(wireAttachDevice?.scope).toBe("desktop:attach");

    const beforeAuthCheck = await fetchJson(
      nullPlatformBaseUrl,
      "GET",
      "/snapshot",
      undefined,
      nullPlatformToken,
    );
    expect(beforeAuthCheck.status).toBe(200);

    await page.goto(`${server.url}/settings/network`, { waitUntil: "domcontentloaded" });
    await expect(page.getByTestId("network-settings")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("tailscale-mobile-section")).toBeVisible({ timeout: 15_000 });

    const mobileRows = page.getByTestId("tailscale-mobile-device");
    await expect(mobileRows).toHaveCount(2, { timeout: 15_000 });

    const nullRow = mobileRows.filter({ hasText: "Null Platform Phone" });
    await expect(nullRow).toBeVisible();
    await expect(nullRow).not.toContainText("NaN");
    await expect(nullRow).not.toContainText("Invalid Date");

    const iosRow = mobileRows.filter({ hasText: "iOS Review Phone" });
    await expect(iosRow).toBeVisible();

    const sshAttachRows = page.getByTestId("ssh-attach-device");
    await expect(sshAttachRows).toHaveCount(1);
    const attachRow = sshAttachRows.filter({ hasText: "MacBook GPUI" });
    await expect(attachRow).toBeVisible();
    await expect(attachRow).toContainText("desktop:attach");
    await expect(attachRow).toContainText("미상");

    const revokeResponsePromise = page.waitForResponse(
      (res) =>
        res.request().method() === "DELETE" &&
        res.url().includes(`/api/network/devices/${encodeURIComponent(nullPlatformId)}`),
    );
    const refetchNetworkPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "GET" &&
        new URL(res.url()).pathname === "/api/network" &&
        res.status() === 200,
    );
    await nullRow.getByTestId("tailscale-revoke-device").click();
    const revokeResp = await revokeResponsePromise;
    expect(revokeResp.status()).toBe(200);
    const revokeBody = (await revokeResp.json()) as {
      ok: boolean;
      revoked: boolean;
      id: string;
    };
    expect(revokeBody).toEqual({ ok: true, revoked: true, id: nullPlatformId });
    await refetchNetworkPromise;

    await expect(mobileRows).toHaveCount(1, { timeout: 15_000 });
    await expect(nullRow).toHaveCount(0);
    await expect(iosRow).toBeVisible();
    await expect(sshAttachRows).toHaveCount(1);
    await expect(attachRow).toBeVisible();

    const rawAfter = await fetchJson<{ devices: Array<{ id: string }> }>(
      server.url,
      "GET",
      "/network",
      undefined,
      server.token,
    );
    expect(rawAfter.status).toBe(200);
    expect(rawAfter.json.devices.some((d) => d.id === nullPlatformId)).toBe(false);
    expect(rawAfter.json.devices.some((d) => d.id === iosDeviceId)).toBe(true);
    expect(rawAfter.json.devices.some((d) => d.id === attachDeviceId)).toBe(true);

    const revokedTokenCheck = await fetchJson(
      nullPlatformBaseUrl,
      "GET",
      "/snapshot",
      undefined,
      nullPlatformToken,
    );
    expect(revokedTokenCheck.status).toBe(401);

    const survivingTokenCheck = await fetchJson(
      iosBaseUrl,
      "GET",
      "/snapshot",
      undefined,
      iosDeviceToken,
    );
    expect(survivingTokenCheck.status).toBe(200);
  } finally {
    await ctx.close();
    await server.stop();
  }
});
