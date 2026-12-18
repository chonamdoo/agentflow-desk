import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { type APIRequestContext, type Browser, expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

const SEND_REASON = "보기만 권한에서는 메시지를 보낼 수 없습니다.";
const CHANGE_REASON = "보기만 권한에서는 변경할 수 없습니다.";
const RAW_REFUSAL = "This endpoint is not permitted";

async function setup(request: APIRequestContext) {
  let runs = "";
  const server = await startE2eServer({
    env: (base, env) => {
      runs = join(base, "runs");
      writeFileSync(runs, "");
      const script = join(base, "provider.mjs");
      writeFileSync(
        script,
        `import { appendFileSync } from "node:fs";
appendFileSync(${JSON.stringify(runs)}, "x");
const out = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
out({ type: "result", subtype: "success", session_id: "s", result: "REPLY", usage: { input_tokens: 10, output_tokens: 2 } });
`,
      );
      const bin = join(base, "af-bin", "provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  const api = async (method: string, path: string, data?: object) => {
    const response = await request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    const text = await response.text();
    expect(response.ok(), `${method} ${path}: ${text}`).toBe(true);
    return text ? JSON.parse(text) : null;
  };
  await api("POST", "/setup/complete", {});
  await api("PATCH", "/settings", {
    providers: { allowlist: [{ provider: "claude", account: "default", model: discoveredModel }] },
  });
  await api("POST", "/bots", {
    botId: "idle",
    slug: "idle",
    displayName: "idle",
    role: "assistant",
    agentHarness: "claude",
    model: discoveredModel,
  });
  await api("POST", "/bots/idle/routines", {
    title: "Morning",
    scheduleMode: "daily",
    timeOfDay: "09:00",
    timezone: "Asia/Seoul",
    promptMd: "x",
    paused: true,
  });
  const block = (blockId: string, content: object) =>
    api("POST", "/bots/idle/genui", { blockId, ...content, content });
  await block("pick", {
    kind: "choice_list",
    title: "Pick",
    options: [
      { id: "x", title: "OptX" },
      { id: "y", title: "OptY" },
    ],
  });
  await block("details", {
    kind: "form",
    title: "Details",
    fields: [{ id: "n", label: "Name", type: "text" }],
  });
  return { server, api, runCount: () => readFileSync(runs, "utf8").length };
}

type Setup = Awaited<ReturnType<typeof setup>>;

async function openDevice(
  browser: Browser,
  request: APIRequestContext,
  { server, api }: Setup,
  scope: string,
  width = 1440,
) {
  const pair = await api("POST", "/network/mobile-pair", { scope, allowLoopback: true });
  const exchanged = await request.post(`${server.url}/api/auth/pair/exchange`, {
    data: { code: pair.code, deviceName: scope, scope, env: pair.environmentId },
  });
  const device = await exchanged.json();
  const context = await browser.newContext({
    viewport: { width, height: 1000 },
    extraHTTPHeaders: { authorization: `Bearer ${device.sessionToken}` },
  });
  const page = await context.newPage();
  const writes: string[] = [];
  page.on("response", (response) => {
    const method = response.request().method();
    if (method === "GET" || method === "HEAD") return;
    writes.push(`${method} ${new URL(response.url()).pathname} ${response.status()}`);
  });
  let dropSocket = async () => {};
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    socket.connectToServer();
    dropSocket = () => socket.close({ code: 1012 });
  });
  const open = async (botId: string) => {
    await page.goto(`http://${device.boundHost}/bots/${botId}`);
    await expect(composer(page)).toBeVisible();
    writes.length = 0;
  };
  return { context, page, writes, open, reconnect: () => dropSocket() };
}

const composer = (page: Page) => page.getByTestId("bot-run-prompt-input");
const notice = (page: Page) => page.getByTestId("bot-view-only-notice");

async function openSettings(page: Page) {
  await page.getByLabel("운영 상태 더보기").click();
  await page.getByTestId("toggle-inspector-btn").click();
  await page.getByTestId("inspector-disclosure-routines").locator("summary").click();
}

async function expectLocked(page: Page) {
  const cards = page.getByTestId("bot-genui-mount");
  for (const control of [
    composer(page),
    page.getByTestId("bot-run-submit-btn"),
    page.getByTestId("bot-attach-btn"),
    cards.getByRole("button", { name: /OptX/ }),
    cards.locator('[data-slot="genui-form"] input'),
    cards.locator('[data-slot="genui-form"] button[type="submit"]'),
    page.getByTestId("inspector-toggle-bot-state"),
    page.getByTestId("inspector-archive-bot"),
    page.getByTestId("estop-toggle-btn"),
    page.getByTestId("routine-create-btn"),
    page.locator('[data-testid^="routine-edit-btn-"]'),
    page.locator('[data-testid^="routine-toggle-"]'),
    page.locator('[data-testid^="routine-delete-btn-"]'),
  ]) {
    await expect(control).toBeVisible();
    await expect(control).toBeDisabled();
  }
  await expect(notice(page)).toHaveText(SEND_REASON);
  await expect(page.getByTestId("inspector-view-only-notice")).toHaveText(CHANGE_REASON);
  await expect(page.locator("body")).not.toContainText(RAW_REFUSAL);
}

for (const width of [1440, 390]) {
  test(`a view-only device keeps its draft and sees locked controls at ${width}px`, async ({
    browser,
    request,
  }) => {
    test.setTimeout(90_000);
    const setupResult = await setup(request);
    try {
      const device = await openDevice(browser, request, setupResult, "mobile:readonly", width);
      const { page, writes } = device;
      await device.open("idle");
      await openSettings(page);
      await composer(page).fill("keep this text");
      await page.getByTestId("bot-run-submit-btn").click();
      await expect(notice(page)).toBeVisible();
      await expectLocked(page);
      await expect(composer(page)).toHaveValue("keep this text");
      expect(writes).toEqual(["POST /api/bots/idle/messages 403"]);
      expect(setupResult.runCount()).toBe(0);

      await device.reconnect();
      await expect(notice(page)).toHaveCount(0, { timeout: 30_000 });
      await expect(page.getByText(SEND_REASON)).toHaveCount(0);
      await expect(composer(page)).toBeEnabled();
      await expect(composer(page)).toHaveValue("keep this text");
      await page.getByTestId("bot-run-submit-btn").click();
      await expect(notice(page)).toBeVisible();
      expect(setupResult.runCount()).toBe(0);
      await device.context.close();
    } finally {
      await setupResult.server.stop();
    }
  });
}

test("every refused bot action locks the page with a Korean reason", async ({
  browser,
  request,
}) => {
  test.setTimeout(120_000);
  const setupResult = await setup(request);
  try {
    const device = await openDevice(browser, request, setupResult, "mobile:readonly");
    const { page, writes } = device;
    const stored = async () => ({
      bot: (await setupResult.api("GET", "/bots/idle")).bot,
      routines: (await setupResult.api("GET", "/bots/idle/routines")).routines,
      cards: (await setupResult.api("GET", "/bots/idle/genui")).blocks,
    });
    const before = await stored();
    const routine = (action: string) => page.locator(`[data-testid^="routine-${action}-"]`).first();
    const actions: Array<[string, () => Promise<void>]> = [
      [
        "POST /api/bots/idle/genui/details/submit 403",
        async () => {
          const form = page.locator('[data-slot="genui-form"]');
          await form.locator("input").fill("v");
          await form.locator('button[type="submit"]').click();
        },
      ],
      ["DELETE /api/bots/idle 403", () => page.getByTestId("inspector-archive-bot").click()],
      [
        "PATCH /api/bots/idle 403",
        async () => {
          await page.getByTestId("inspector-toggle-bot-state").click();
          await page.getByRole("dialog").getByRole("button", { name: "멈추기" }).click();
        },
      ],
      ["PATCH /api/bots/idle/routines/ID 403", () => routine("toggle").click()],
      [
        "DELETE /api/bots/idle/routines/ID 403",
        async () => {
          await routine("delete-btn").click();
          await routine("confirm-delete").click();
        },
      ],
      [
        "PATCH /api/bots/idle/routines/ID 403",
        async () => {
          await routine("edit-btn").click();
          await page.getByTestId("routine-save-btn").click();
        },
      ],
    ];
    for (const [expected, act] of actions) {
      await device.open("idle");
      await openSettings(page);
      await act();
      await expect(notice(page)).toBeVisible();
      await expectLocked(page);
      expect(writes.map((line) => line.replace(/routines\/\S+/, "routines/ID"))).toEqual([
        expected,
      ]);
    }
    const after = await stored();
    expect(after).toEqual(before);
    expect(after.routines).toHaveLength(1);
    expect(setupResult.runCount()).toBe(0);

    await device.context.close();
  } finally {
    await setupResult.server.stop();
  }
});

test("an action closed to every device does not lock a standard device", async ({
  browser,
  request,
}) => {
  test.setTimeout(90_000);
  const setupResult = await setup(request);
  try {
    const device = await openDevice(browser, request, setupResult, "mobile:standard");
    const { page } = device;
    await device.open("idle");
    await page.getByTestId("install-pack-btn-research_watch").click();
    await expect(page.locator("body")).toContainText("연결된 기기에서는 할 수 없는 작업입니다.");
    await expect(notice(page)).toHaveCount(0);
    await expect(composer(page)).toBeEnabled();
    await composer(page).fill("hello");
    await composer(page).press("Enter");
    await expect(page.getByTestId("bot-runs-list")).toContainText("REPLY");
    expect(setupResult.runCount()).toBe(1);
    await device.context.close();
  } finally {
    await setupResult.server.stop();
  }
});
