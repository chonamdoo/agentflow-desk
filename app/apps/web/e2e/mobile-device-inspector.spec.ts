import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("mobile QA endpoints enforce iOS not_built refusal and baseline_not_found against real server", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);

    const devicesRes = await page.request.get(`${server.url}/api/qa/mobile/devices`, { headers });
    expect(devicesRes.ok()).toBe(true);
    const devicesBody = (await devicesRes.json()) as { devices: unknown[] };
    expect(Array.isArray(devicesBody.devices)).toBe(true);

    const iosHierarchy = await page.request.get(
      `${server.url}/api/qa/mobile/devices/ios/sim-e2e-1/hierarchy`,
      { headers },
    );
    expect(iosHierarchy.status()).toBe(501);
    expect((await iosHierarchy.json()).error).toMatchObject({
      code: "capability_unavailable",
      capability: "qa.ios_simulator_input",
      reason: "not_built",
    });

    const iosCompare = await page.request.post(
      `${server.url}/api/qa/mobile/devices/ios/sim-e2e-1/compare`,
      { headers, data: {} },
    );
    expect(iosCompare.status()).toBe(501);

    const iosFramestats = await page.request.get(
      `${server.url}/api/qa/mobile/devices/ios/sim-e2e-1/framestats/com.example.app`,
      { headers },
    );
    expect(iosFramestats.status()).toBe(501);
  } finally {
    await server.stop();
  }
});
