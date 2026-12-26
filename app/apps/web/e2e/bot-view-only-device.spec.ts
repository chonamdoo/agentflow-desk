import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  type APIRequestContext,
  type Browser,
  expect,
  type Locator,
  type Page,
  test,
} from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { proxyPageTraffic } from "./support/proxied-server";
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
  const sent: string[] = [];
  page.on("request", (outgoing) => {
    const method = outgoing.method();
    if (method === "GET" || method === "HEAD") return;
    sent.push(`${method} ${new URL(outgoing.url()).pathname}`);
  });
  page.on("response", (response) => {
    const method = response.request().method();
    if (method === "GET" || method === "HEAD") return;
    writes.push(`${method} ${new URL(response.url()).pathname} ${response.status()}`);
  });
  let socketGate = Promise.resolve();
  const holdSocket = () => {
    let release = () => {};
    socketGate = new Promise((resolve) => {
      release = resolve;
    });
    return release;
  };
  const directHost = `127.0.0.1:${new URL(server.url).port}`;
  expect(device.boundHost).toBe(directHost);
  const traffic = await proxyPageTraffic(`http://${directHost}`, {
    onUpgrade: async () => {
      await socketGate;
      return undefined;
    },
  });
  context.on("close", () => void traffic.proxy.close());
  const open = async (botId: string) => {
    await page.goto(`${traffic.proxy.url}/bots/${botId}`);
    await expect(composer(page)).toBeVisible();
    writes.length = 0;
    sent.length = 0;
  };
  const reconnect = () => traffic.proxy.closeWebSockets({ code: 1012 });
  return {
    context,
    page,
    traffic,
    writes,
    sent,
    token: device.sessionToken as string,
    open,
    holdSocket,
    reconnect,
  };
}

const composer = (page: Page) => page.getByTestId("bot-run-prompt-input");
const notice = (page: Page) => page.getByTestId("bot-view-only-notice");

async function openSettings(page: Page) {
  await page.getByLabel("운영 상태 더보기").click();
  await page.getByTestId("toggle-inspector-btn").click();
  await page.getByTestId("inspector-disclosure-routines").locator("summary").click();
}

async function expectLockedAttachmentControl(page: Page, trigger: Locator, fileInput: Locator) {
  await expect(fileInput).toBeDisabled();
  await expect(trigger).toBeVisible();
  await expect(trigger).toHaveAttribute("aria-haspopup", "menu");
  await expect(trigger).toHaveAttribute("aria-label", /^(입력 도구|Input tools)$/);
  let fileChooserOpened = false;
  const onFileChooser = () => {
    fileChooserOpened = true;
  };
  page.on("filechooser", onFileChooser);
  try {
    await expect(trigger).toBeEnabled();
    await trigger.click();
    const menu = page.getByRole("menu");
    await expect(menu).toBeVisible();
    await expect(menu.getByRole("menuitem")).toHaveCount(2);
    await expect(menu.locator('[role="separator"]')).toHaveCount(1);

    const attachItem = menu.getByRole("menuitem", { name: /^(파일 첨부|Attach files)$/ });
    await expect(attachItem).toBeVisible();
    await expect(attachItem).toBeDisabled();
    await expect(attachItem).toHaveAttribute("aria-disabled", "true");

    const box = await attachItem.boundingBox();
    expect(box).not.toBeNull();
    if (!box) throw new Error("Missing attachment menuitem bounds");
    expect(box.width).toBeGreaterThan(0);
    expect(box.height).toBeGreaterThan(0);
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    await expect(menu).toBeVisible();
    await expect(attachItem).not.toBeFocused();

    await page.keyboard.press("Enter");
    await expect(menu).toBeVisible();
    await page.keyboard.press("Space");
    await expect(menu).toBeVisible();

    const contextItem = menu.locator('[data-composer-picker="context"]');
    await expect(contextItem).toBeVisible();
    await expect(contextItem).toBeEnabled();
    await page.keyboard.press("ArrowDown");
    await expect(attachItem).not.toBeFocused();
    await expect(contextItem).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(menu).toBeHidden();

    const contextDialog = page.getByRole("dialog", { name: /컨텍스트|Context/ });
    await expect(contextDialog).toBeVisible();
    await expect(contextDialog.getByTestId("context-window-reading")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(contextDialog).toBeHidden();
    await expect(trigger).toBeFocused();
    expect(fileChooserOpened).toBe(false);
  } finally {
    page.off("filechooser", onFileChooser);
  }
}

async function expectLocked(page: Page) {
  const cards = page.getByTestId("bot-genui-mount");
  for (const control of [
    composer(page),
    page.getByTestId("bot-run-submit-btn"),
    cards.getByRole("button", { name: /OptX/ }),
    cards.locator('[data-slot="genui-choice-confirm"]'),
    cards.locator('[data-slot="genui-form"] input'),
    cards.locator('[data-slot="genui-form"] button[type="submit"]'),
    page.getByTestId("edit-bot-avatar"),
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
  await expectLockedAttachmentControl(
    page,
    page.getByTestId("bot-attach-btn"),
    page.getByTestId("bot-attach-input"),
  );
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
      const { page, writes, sent } = device;
      await device.open("idle");
      await openSettings(page);
      await composer(page).fill("keep this text");
      await page.getByTestId("bot-run-submit-btn").click();
      await expect(notice(page)).toBeVisible();
      await expectLocked(page);
      await expect(composer(page)).toHaveValue("keep this text");
      expect(writes).toEqual(["POST /api/bots/idle/messages 403"]);
      expect(sent).toEqual(["POST /api/bots/idle/messages"]);
      expect(setupResult.runCount()).toBe(0);

      device.reconnect();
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
    const { page, writes, sent } = device;
    const stored = async () => ({
      bot: (await setupResult.api("GET", "/bots/idle")).bot,
      routines: (await setupResult.api("GET", "/bots/idle/routines")).routines,
      cards: (await setupResult.api("GET", "/bots/idle/genui")).blocks,
    });
    const before = await stored();
    const routinePath = `/api/bots/idle/routines/${encodeURIComponent(before.routines[0].routineId)}`;
    const routine = (action: string) => page.locator(`[data-testid^="routine-${action}-"]`).first();
    const actions: Array<[string, () => Promise<void>, (() => Promise<void>)?]> = [
      [
        "POST /api/bots/idle/genui/details/submit",
        async () => {
          const form = page.locator('[data-slot="genui-form"]');
          await form.locator("input").fill("v");
          await form.locator('button[type="submit"]').click();
        },
      ],
      [
        "POST /api/bots/idle/genui/pick/submit",
        async () => {
          const card = page.getByTestId("bot-genui-mount");
          await card.getByRole("button", { name: /OptX/ }).click();
          await card.locator('[data-slot="genui-choice-confirm"]').click();
        },
        () =>
          expect(
            page.getByTestId("bot-genui-mount").getByRole("button", { name: /OptX/ }),
          ).toHaveAttribute("aria-pressed", "true"),
      ],
      ["DELETE /api/bots/idle", () => page.getByTestId("inspector-archive-bot").click()],
      [
        "PATCH /api/bots/idle",
        async () => {
          await page.getByTestId("inspector-toggle-bot-state").click();
          await page.getByRole("dialog").getByRole("button", { name: "멈추기" }).click();
        },
      ],
      [`PATCH ${routinePath}`, () => routine("toggle").click()],
      [
        `DELETE ${routinePath}`,
        async () => {
          await routine("delete-btn").click();
          await routine("confirm-delete").click();
        },
        async () => {
          await expect(routine("confirm-delete")).toBeDisabled();
          await page.getByRole("button", { name: "취소", exact: true }).click();
          await expect(routine("confirm-delete")).toHaveCount(0);
        },
      ],
      [
        `PATCH ${routinePath}`,
        async () => {
          await routine("edit-btn").click();
          await page.getByTestId("routine-save-btn").click();
        },
        async () => {
          await expect(page.getByTestId("routine-save-btn")).toBeDisabled();
          await expect(page.getByTestId("routine-title-input")).toBeDisabled();
          await page.getByRole("button", { name: "취소", exact: true }).click();
          await expect(page.getByTestId("routine-save-btn")).toHaveCount(0);
        },
      ],
      [
        "POST /api/schedules/parse",
        async () => {
          await page.getByTestId("routine-create-btn").click();
          await page.getByTestId("routine-say-input").fill("매일 9시 점검");
          await page.getByTestId("routine-say-fill").click();
        },
        async () => {
          await expect(page.getByTestId("routine-say-error")).toHaveText(CHANGE_REASON);
          await expect(page.getByTestId("routine-say-input")).toBeDisabled();
          await page.getByRole("button", { name: "취소", exact: true }).click();
          await expect(page.getByTestId("routine-save-btn")).toHaveCount(0);
        },
      ],
    ];
    for (const [expected, act, closeForm] of actions) {
      await device.open("idle");
      await openSettings(page);
      await act();
      await expect(notice(page)).toBeVisible();
      await closeForm?.();
      await expectLocked(page);
      expect(sent).toEqual([expected]);
      expect(writes).toEqual([`${expected} 403`]);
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

test("a refusal before the first socket opens keeps the page locked", async ({
  browser,
  request,
}) => {
  test.setTimeout(90_000);
  const setupResult = await setup(request);
  try {
    const device = await openDevice(browser, request, setupResult, "mobile:readonly");
    const { page } = device;
    const releaseSocket = device.holdSocket();
    await device.open("idle");
    await openSettings(page);
    await page.getByTestId("inspector-archive-bot").click();
    await expect(notice(page)).toBeVisible();
    await expect(page.getByText("연결됨", { exact: true })).toHaveCount(0);
    releaseSocket();
    await expect(page.getByText("연결됨", { exact: true })).toBeVisible();
    await expectLocked(page);
    await device.context.close();
  } finally {
    await setupResult.server.stop();
  }
});

test("a late refusal of the lost connection does not lock the new one", async ({
  browser,
  request,
}) => {
  test.setTimeout(90_000);
  const setupResult = await setup(request);
  try {
    const device = await openDevice(browser, request, setupResult, "mobile:readonly");
    const { page } = device;
    let releaseAnswer = () => {};
    const answerGate = new Promise<void>((resolve) => {
      releaseAnswer = resolve;
    });
    let refused = false;
    device.traffic.onPageRequest("/api/bots/idle", async (ctx) => {
      if (ctx.method !== "DELETE") return undefined;
      const response = await ctx.forward();
      refused = response.status === 403;
      await answerGate;
      return response;
    });
    await device.open("idle");
    await openSettings(page);
    await expect(page.getByText("연결됨", { exact: true })).toBeVisible();
    await page.getByTestId("inspector-archive-bot").click();
    await expect.poll(() => refused).toBe(true);
    device.reconnect();
    await expect(page.getByText("연결됨", { exact: true })).toHaveCount(0);
    await expect(page.getByText("연결됨", { exact: true })).toBeVisible({ timeout: 30_000 });
    const answered = page.waitForResponse((response) => response.request().method() === "DELETE");
    releaseAnswer();
    await (await answered).finished();
    await page.waitForTimeout(1_000);
    await expect(notice(page)).toHaveCount(0);
    await expect(composer(page)).toBeEnabled();
    await device.context.close();
  } finally {
    await setupResult.server.stop();
  }
});

test("a refused group message keeps the draft and locks the group composer", async ({
  browser,
  request,
}) => {
  test.setTimeout(60_000);
  const setupResult = await setup(request);
  try {
    const { api } = setupResult;
    const { roomId } = await api("POST", "/bots/rooms", { title: "Room", memberBotIds: ["idle"] });
    const messages = `POST /api/bots/rooms/${roomId}/messages`;
    const roomUsageSessionId = `room:${roomId}`;
    const device = await openDevice(browser, request, setupResult, "mobile:readonly");
    const { page, sent, writes } = device;
    await device.open("idle");
    const roomUsageReady = page.waitForResponse((response) => {
      if (response.request().method() !== "GET" || !response.ok()) return false;
      const pathname = new URL(response.url()).pathname;
      return (
        pathname === `/api/usage/sessions/${roomUsageSessionId}` ||
        pathname === `/api/usage/sessions/${encodeURIComponent(roomUsageSessionId)}`
      );
    });
    await page.goto(`${new URL(page.url()).origin}/bots?room=${encodeURIComponent(roomId)}`);
    await (await roomUsageReady).finished();
    const input = page.getByTestId("room-composer-input");
    const submit = page.getByTestId("room-composer-submit-btn");
    const roomAttach = page.getByTestId("room-attach-btn");
    await expect(roomAttach).toBeVisible();
    await expect(roomAttach).toBeEnabled();
    await expect(roomAttach).toHaveAttribute("aria-haspopup", "menu");
    await expect(roomAttach).toHaveAttribute("aria-label", /^(입력 도구|Input tools)$/);
    await roomAttach.click();
    const initialMenu = page.getByRole("menu");
    await expect(initialMenu).toBeVisible();
    await expect(initialMenu.getByRole("menuitem")).toHaveCount(2);
    await expect(
      initialMenu.getByRole("menuitem", { name: /^(파일 첨부|Attach files)$/ }),
    ).toBeEnabled();
    const initialContext = initialMenu.locator('[data-composer-picker="context"]');
    await expect(initialContext).toHaveCount(1);
    await expect(initialContext).toBeVisible();
    await expect(initialContext).toBeEnabled();
    await expect(initialMenu.locator('[role="separator"]')).toHaveCount(1);
    await page.keyboard.press("Escape");
    await expect(initialMenu).toBeHidden();
    await expect(roomAttach).toBeFocused();
    await input.fill("room draft");
    sent.length = 0;
    writes.length = 0;
    await submit.click();
    await expect(page.getByTestId("room-view-only-notice")).toHaveText(SEND_REASON);
    await expect(page.getByTestId("room-composer-error")).toHaveCount(0);
    await expect(input).toHaveValue("room draft");
    for (const control of [input, submit]) {
      await expect(control).toBeDisabled();
    }
    await expectLockedAttachmentControl(page, roomAttach, page.getByTestId("room-file-input"));
    await submit.click({ force: true });
    await input.press("Enter", { timeout: 1_000 }).catch(() => undefined);
    await expect(page.locator("body")).not.toContainText(RAW_REFUSAL);
    expect(sent).toEqual([messages]);
    expect(writes).toEqual([`${messages} 403`]);
    expect((await api("GET", `/bots/rooms/${roomId}/messages`)).messages).toEqual([]);
    expect(setupResult.runCount()).toBe(0);
    await device.context.close();
  } finally {
    await setupResult.server.stop();
  }
});

test("mobile:readonly createFetcher refusal locks the add-project dialog cleanly across themes and viewports", async ({
  browser,
  request,
}) => {
  test.setTimeout(90_000);
  const setupResult = await setup(request);
  try {
    await setupResult.api("PATCH", "/settings", { appearance: { language: "ko", theme: "light" } });
    const device = await openDevice(browser, request, setupResult, "mobile:readonly", 1440);
    const { page, writes } = device;
    const evidenceDir = process.env.AF_EVIDENCE_DIR;
    if (evidenceDir) mkdirSync(evidenceDir, { recursive: true });

    const triggerEmptyProjectRefusal = async (expectedTheme: "light" | "dark") => {
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.goto(`${device.traffic.proxy.url}/`);
      if (expectedTheme === "dark") {
        await expect(page.locator("html")).toHaveClass(/dark/);
      } else {
        await expect(page.locator("html")).not.toHaveClass(/dark/);
      }
      await page
        .getByRole("button", { name: /^(Add project|프로젝트 추가)$/ })
        .first()
        .click();
      const dialog = page.getByRole("dialog");
      await expect(dialog).toBeVisible();
      await expect(dialog.getByTestId("add-project-view-only")).toHaveCount(0);
      await dialog.getByTestId("empty-project-name-input").fill("readonly-blocked");
      writes.length = 0;
      const refused = page.waitForResponse(
        (response) =>
          response.request().method() === "POST" &&
          new URL(response.url()).pathname === "/api/projects/empty",
      );
      await dialog.getByTestId("create-empty-project-submit").click();
      const refusedResponse = await refused;
      expect(refusedResponse.status()).toBe(403);
      expect(await refusedResponse.text()).toContain(RAW_REFUSAL);
      await expect(dialog.getByTestId("add-project-view-only")).toBeVisible();
      await expect(dialog.getByTestId("add-project-view-only")).toHaveText(
        "보기 전용 연결이에요. 컴퓨터의 앱에서 프로젝트를 추가해 주세요.",
      );
      await expect(dialog.getByTestId("create-empty-project-submit")).toBeDisabled();
      expect(writes).toEqual(["POST /api/projects/empty 403"]);
      return dialog;
    };

    const assertViewportLayout = async (
      dialog: Locator,
      width: 1440 | 320,
      theme: "light" | "dark",
    ) => {
      const height = width === 320 ? 844 : 900;
      await page.setViewportSize({ width, height });
      await expect(dialog.getByTestId("add-project-view-only")).toBeVisible();
      const pageOverflow = await page.evaluate(
        () => document.documentElement.scrollWidth - window.innerWidth,
      );
      const dialogOverflow = await dialog.evaluate((el) => el.scrollWidth - el.clientWidth);
      expect(pageOverflow, `${theme}-${width} page overflow`).toBeLessThanOrEqual(0);
      expect(dialogOverflow, `${theme}-${width} dialog overflow`).toBeLessThanOrEqual(0);
      if (evidenceDir) {
        await page.screenshot({ path: join(evidenceDir, `readonly-${theme}-${width}.png`) });
      }
    };

    const lightDialog = await triggerEmptyProjectRefusal("light");
    await assertViewportLayout(lightDialog, 1440, "light");
    await assertViewportLayout(lightDialog, 320, "light");

    await setupResult.api("PATCH", "/settings", { appearance: { language: "ko", theme: "dark" } });
    const darkDialog = await triggerEmptyProjectRefusal("dark");
    await assertViewportLayout(darkDialog, 1440, "dark");
    await assertViewportLayout(darkDialog, 320, "dark");

    expect(setupResult.runCount()).toBe(0);
    await device.context.close();
  } finally {
    await setupResult.server.stop();
  }
});

test("mobile:readonly GitHub clone refusal via createFetcher locks the add-project dialog", async ({
  browser,
  request,
}) => {
  test.setTimeout(90_000);
  const setupResult = await setup(request);
  try {
    await setupResult.api("PATCH", "/settings", { appearance: { language: "ko", theme: "light" } });
    const device = await openDevice(browser, request, setupResult, "mobile:readonly", 1440);
    const { page, writes } = device;
    await page.goto(`${device.traffic.proxy.url}/`);
    await page
      .getByRole("button", { name: /^(Add project|프로젝트 추가)$/ })
      .first()
      .click();
    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByTestId("add-project-view-only")).toHaveCount(0);
    await dialog.getByRole("button", { name: /GitHub에서 클론|Clone from GitHub/ }).click();
    await dialog
      .getByPlaceholder("https://github.com/owner/repo")
      .fill("https://github.com/example/readonly-clone");
    writes.length = 0;
    const refused = page.waitForResponse(
      (response) =>
        response.request().method() === "POST" &&
        new URL(response.url()).pathname === "/api/projects/clone",
    );
    await dialog.getByTestId("add-project-submit").click();
    const refusedResponse = await refused;
    expect(refusedResponse.status()).toBe(403);
    expect(await refusedResponse.text()).toContain(RAW_REFUSAL);
    await expect(dialog.getByTestId("add-project-view-only")).toBeVisible();
    await expect(dialog.getByTestId("add-project-submit")).toBeDisabled();
    expect(writes).toEqual(["POST /api/projects/clone 403"]);
    expect(setupResult.runCount()).toBe(0);
    await device.context.close();
  } finally {
    await setupResult.server.stop();
  }
});
