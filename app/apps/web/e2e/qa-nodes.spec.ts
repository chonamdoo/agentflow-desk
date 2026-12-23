import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";
import { withTailscaleStub } from "./support/tailscale-stub";

async function call<T>(server: E2eServer, method: string, path: string, body?: unknown) {
  const res = await fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}`, "content-type": "application/json" },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  expect(res.status, `${method} ${path}`).toBeLessThan(300);
  return (await res.json()) as T;
}

async function pair(server: E2eServer, deviceName: string, grant: Record<string, unknown>) {
  const issued = await call<{ code: string; environmentId: string }>(
    server,
    "POST",
    "/network/mobile-pair",
    { allowLoopback: true, ...grant },
  );
  return await call<{ sessionId: string; sessionToken: string; boundHost: string }>(
    server,
    "POST",
    "/auth/pair/exchange",
    { code: issued.code, deviceName, env: issued.environmentId },
  );
}

test("a device test computer is listed apart from phones and can be disconnected", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  try {
    await call(server, "POST", "/setup/complete", {});
    await call(server, "PATCH", "/settings", { appearance: { language: "ko" } });

    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.goto(`${server.url}/settings/network`, { waitUntil: "domcontentloaded" });
    await expect(page.getByTestId("network-settings")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByText("기기 시험용 컴퓨터")).toHaveCount(0);

    const phone = await pair(server, "내 휴대폰", {});
    const node = await pair(server, "스튜디오 맥", {
      scope: "qa:node",
      nodeId: "studio-mac",
      platforms: ["android"],
    });
    expect(phone.sessionId).not.toBe(node.sessionId);

    await page.reload({ waitUntil: "domcontentloaded" });
    const row = page.getByTestId("qa-node-row");
    await expect(row).toHaveCount(1, { timeout: 15_000 });
    await expect(row).toContainText("스튜디오 맥");
    await expect(row).toContainText("Android · 마지막 연결 방금 전");
    const phones = page.getByTestId("tailscale-mobile-device");
    await expect(phones).toHaveCount(1);
    await expect(phones).toContainText("내 휴대폰");
    await expect(page.getByTestId("network-device")).toHaveCount(0);

    await page.getByRole("button", { name: "스튜디오 맥 연결 끊기" }).click();
    await expect(page.getByText("스튜디오 맥 연결을 끊었어요.")).toBeVisible();
    await expect(row).toHaveCount(0);
    await expect(phones).toHaveCount(1);

    const { nodes } = await call<{ nodes: Array<{ nodeId: string; state: string }> }>(
      server,
      "GET",
      "/qa/nodes",
    );
    expect(nodes.map((n) => [n.nodeId, n.state])).toEqual([["studio-mac", "revoked"]]);
    const refused = await fetch(`http://${node.boundHost}/api/qa/nodes`, {
      headers: { authorization: `Bearer ${node.sessionToken}` },
    });
    expect(refused.status).toBe(401);
  } finally {
    await server.stop();
  }
});

test("the command made in settings connects a device test computer, once", async ({ page }) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, env) => withTailscaleStub(base, env).env,
  });
  try {
    await call(server, "POST", "/setup/complete", {});
    await call(server, "PATCH", "/settings", { appearance: { language: "ko" } });
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.goto(`${server.url}/settings/network`, { waitUntil: "domcontentloaded" });
    await page.getByTestId("tailscale-toggle").click();
    await page.getByTestId("tailscale-pair-scope").selectOption({ label: "기기 시험용 컴퓨터" });
    await page.getByRole("button", { name: "연결 명령 만들기" }).click();
    const card = page.getByTestId("tailscale-pairing-card");
    await expect(card).toContainText("시험용 컴퓨터에서 실행하세요");
    await expect(card.getByTestId("qr-code")).toHaveCount(0);
    const command = (await card.getByTestId("tailscale-pair-uri").textContent()) ?? "";
    const [, url, code, nodeId] =
      command.match(/^qa-node pair --url (\S+) --code (\S+) --node-id (\S+) --device-name /) ?? [];
    expect(url).toMatch(/^https:\/\/desk\.example-tailnet\.ts\.net/);

    const exchange = (id: string | undefined) =>
      fetch(`${server.url}/api/auth/pair/exchange`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ code, scope: "qa:node", nodeId: id, deviceName: "거실 맥" }),
      });
    expect((await exchange("another-computer")).status).toBe(403);
    const joined = await exchange(nodeId);
    expect(joined.status, await joined.clone().text()).toBe(200);
    expect(await joined.json()).toMatchObject({ scope: "qa:node", nodeId });
    expect((await exchange(nodeId)).status).toBe(401);

    await page.reload({ waitUntil: "domcontentloaded" });
    const row = page.getByTestId("qa-node-row");
    await expect(row).toHaveCount(1);
    await expect(row).toContainText("거실 맥");
    await expect(row).toContainText("Android · iOS");
    await expect(page.getByTestId("network-device")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
