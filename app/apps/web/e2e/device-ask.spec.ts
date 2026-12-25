import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({ pinPath: true });
});

test.afterAll(async () => {
  await server?.stop();
});

async function api<T>(
  method: string,
  path: string,
  data?: unknown,
  token = server.token,
): Promise<T> {
  const port = /:(\d+)/.exec(server.url.replace(/^https?:/, ""))?.[1];
  const res = await fetch(`http://127.0.0.1:${port}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
    ...(data === undefined ? {} : { body: JSON.stringify(data) }),
  });
  const text = await res.text();
  expect(res.ok, `${method} ${path} ${res.status} ${text}`).toBe(true);
  return JSON.parse(text) as T;
}

type Pending = {
  deviceId: string;
  requests: { requestId: string; permissionVersion: number; scope: Record<string, unknown> }[];
};

async function pendingOnPhone(token: string): Promise<Pending> {
  let found: Pending | undefined;
  await expect(async () => {
    found = await api<Pending>("GET", "/personal-connections/device/pending", undefined, token);
    expect(found.requests).toHaveLength(1);
  }).toPass({ timeout: 10_000 });
  return found as Pending;
}

async function reply(token: string, decision: "accepted" | "denied", payload?: unknown) {
  const { deviceId, requests } = await pendingOnPhone(token);
  const [request] = requests;
  await api(
    "POST",
    "/personal-connections/device/respond",
    {
      requestId: request?.requestId,
      deviceId,
      permissionVersion: request?.permissionVersion,
      decision,
      ...(payload ? { payload } : {}),
    },
    token,
  );
  return request;
}

const presence = (token: string, supportedKinds: string[]) =>
  api(
    "PUT",
    "/personal-connections/device-presence",
    { online: true, supportedKinds, ttlSecs: 60 },
    token,
  );

async function deviceQueryFlag() {
  const snapshot = await api<{ capabilities: { items: Record<string, { state: string }> } }>(
    "GET",
    "/snapshot",
  );
  return snapshot.capabilities.items["personal_assist.device_query"]?.state;
}

async function openAsk(page: Page) {
  await page.goto(`${server.url}/channels`);
  await page.getByTestId("channels-tab-connectors").click();
  const ask = page.getByTestId("device-ask");
  await expect(ask).toBeVisible({ timeout: 15_000 });
  return ask;
}

test("asks a paired phone once and keeps the answer on this screen only", async ({ page }) => {
  test.setTimeout(120_000);
  await page.goto(server.launchUrl);
  await api("POST", "/setup/complete", {});
  await api("PATCH", "/settings", { appearance: { language: "ko" } });
  await api("POST", "/bots", {
    displayName: "비서",
    slug: "aide",
    role: "engineer",
    agentHarness: "codex",
    model: "offline-model",
    writeMode: "read_only",
  });

  const asked: string[] = [];
  page.on("request", (request) => {
    const { pathname } = new URL(request.url());
    if (pathname.startsWith("/api/personal-connections/device/")) asked.push(pathname);
  });
  const empty = await openAsk(page);
  await expect(empty.getByRole("link", { name: "휴대폰 연결하기" })).toBeVisible();

  const { code } = await api<{ code: string }>("POST", "/network/mobile-pair", {
    scope: "mobile:standard",
    allowLoopback: true,
  });
  const { sessionToken } = await api<{ sessionToken: string }>("POST", "/auth/pair/exchange", {
    code,
    deviceName: "내 휴대폰",
    scope: "mobile:standard",
  });

  const ask = await openAsk(page);
  const calendar = page.getByTestId("device-ask-calendar_busy");
  const contact = page.getByTestId("device-ask-contact_selected");
  await expect(contact.getByRole("button", { name: "켜기" })).toBeVisible();
  await expect(ask.getByRole("button", { name: "물어보기" })).toHaveCount(0);
  expect(await deviceQueryFlag()).toBe("unavailable");
  expect(asked).toEqual([]);
  await calendar.getByRole("button", { name: "켜기" }).click();
  await expect(page.getByTestId("device-ask-prepare")).toBeVisible();
  await expect(calendar.getByRole("button", { name: "물어보기" })).toHaveCount(0);
  await contact.getByRole("button", { name: "켜기" }).click();
  await expect(contact.getByRole("button", { name: "끄기" })).toBeVisible();

  await presence(sessionToken, ["contact_selected"]);
  await expect(calendar).toContainText("휴대폰 권한 필요", { timeout: 10_000 });
  await presence(sessionToken, ["calendar_busy", "contact_selected"]);
  await expect(calendar.getByRole("button", { name: "물어보기" })).toBeVisible({ timeout: 10_000 });
  expect(await deviceQueryFlag()).toBe("available");
  expect(asked).toContain("/api/personal-connections/device/discovery");
  await calendar.getByRole("button", { name: "물어보기" }).click({ timeout: 10_000 });
  await expect(calendar).toContainText("휴대폰에서 확인 중");
  const { requests } = await pendingOnPhone(sessionToken);
  const start = String(requests[0]?.scope.start);
  const at = (hours: number) =>
    new Date(new Date(start).getTime() + hours * 3_600_000).toISOString();
  await reply(sessionToken, "accepted", { busy: [{ start: at(10), end: at(11) }] });
  const answer = page.getByTestId("device-ask-answer-calendar_busy");
  await expect(answer).toContainText("10:00");

  await contact.getByRole("button", { name: "물어보기" }).click();
  await reply(sessionToken, "denied");
  await expect(contact.getByRole("alert")).toHaveText("휴대폰에서 거절했어요.");
  await contact.getByRole("button", { name: "물어보기" }).click();
  await expect(contact.getByRole("alert")).toHaveCount(0);
  await reply(sessionToken, "accepted", {
    contact: { displayName: "김하늘", phone: "010-0000-0000" },
  });
  await expect(page.getByTestId("device-ask-answer-contact_selected")).toContainText("김하늘");

  await page.setViewportSize({ width: 390, height: 844 });
  expect(await ask.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
  await page.setViewportSize({ width: 1440, height: 900 });

  await contact.getByRole("button", { name: "물어보기" }).click();
  await pendingOnPhone(sessionToken);
  await contact.getByRole("button", { name: "그만 물어보기" }).click();
  await expect(async () => {
    const left = await api<Pending>(
      "GET",
      "/personal-connections/device/pending",
      undefined,
      sessionToken,
    );
    expect(left.requests).toHaveLength(0);
  }).toPass({ timeout: 10_000 });

  await page.goto(`${server.url}/settings/network`);
  await expect(page.getByTestId("device-discovery-check")).toBeVisible();
  await openAsk(page);
  await expect(calendar.getByRole("button", { name: "물어보기" })).toBeVisible();
  await expect(answer).toHaveCount(0);
  await calendar.getByRole("button", { name: "끄기" }).click();
  await expect(calendar.getByRole("button", { name: "켜기" })).toBeVisible();
  await contact.getByRole("button", { name: "끄기" }).click();
  await expect(contact.getByRole("button", { name: "켜기" })).toBeVisible();
  await expect(page.getByTestId("device-ask-prepare")).toHaveCount(0);
  await expect(ask.getByRole("button", { name: "물어보기" })).toHaveCount(0);
  expect(await deviceQueryFlag()).toBe("unavailable");
  await expect(
    page.waitForRequest(/\/api\/personal-connections\/device\/(discovery|query)$/, {
      timeout: 7_000,
    }),
  ).rejects.toThrow();
});
