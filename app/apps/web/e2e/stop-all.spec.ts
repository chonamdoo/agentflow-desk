import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("stopping everything says what is on and what stops, on a phone too", async ({
  page,
}, info) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", {
      appearance: { language: "ko" },
      automations: { enabled: true },
    });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await api("PATCH", `/projects/${project.id}/automations/settings`, { enabled: true });
    await api("POST", "/automations", {
      name: "아침 정리",
      enabled: true,
      target: { type: "project", projectId: project.id },
      source: "database",
      trigger: { type: "cron", cron: "0 9 * * *" },
      action: { type: "start_session", prompt: "정리해 주세요." },
      guards: {
        overlapPolicy: "skip-if-running",
        maxConcurrent: 1,
        maxPerDay: 1,
        quietHours: null,
        catchUpMissed: false,
      },
    });
    await api("POST", "/bots", {
      botId: "writer",
      slug: "writer",
      displayName: "글 다듬기",
      role: "writer",
      instructionsMd: "짧게 답해요.",
    });
    const turnedOn = (await api("GET", "/bots")).bots.filter(
      (bot: { state: string }) => !["paused", "estopped", "archived"].includes(bot.state),
    ).length;
    const stopped = async () => (await api("GET", "/bots/status")).estop;

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/general`);
    await page.getByRole("button", { name: "열기", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "전체 봇 멈춤" });
    await expect(dialog).toContainText("아침 정리");
    await expect(dialog.getByRole("listitem").first()).toContainText(`봇${turnedOn}개 켜짐`);
    await expect(dialog).toContainText("직접 시작한 대화와 작업 세션의 답변도 바로 멈춰요.");
    await expect(dialog).toContainText("봇 답변과 진행 중인 대화가 도중에 멈춰요.");
    await page.screenshot({ path: info.outputPath("before.png"), animations: "disabled" });
    await page.setViewportSize({ width: 390, height: 844 });
    const stop = dialog.getByRole("button", { name: "전체 봇 멈춤" });
    await expect(stop).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: info.outputPath("before-narrow.png"), animations: "disabled" });
    expect(await stopped()).toBe(false);
    await stop.click();
    await expect(dialog).toHaveCount(0);
    expect(await stopped()).toBe(true);

    await page.getByRole("button", { name: "열기", exact: true }).click();
    const halted = page.getByRole("dialog", { name: "전체 봇 멈춤이 켜져 있어요" });
    await expect(halted).toContainText("에 멈췄어요.");
    await halted.getByRole("button", { name: "전체 봇 다시 켜기" }).click();
    await expect(halted).toContainText("다시 켜면 기다리던 작업이 바로 시작될 수 있어요.");
    expect(await stopped()).toBe(true);
    await page.screenshot({ path: info.outputPath("stopped-narrow.png"), animations: "disabled" });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.emulateMedia({ colorScheme: "dark" });
    await page.screenshot({ path: info.outputPath("stopped.png"), animations: "disabled" });
    await halted.getByRole("button", { name: "다시 켜기", exact: true }).click();
    await expect(halted).toHaveCount(0);
    expect(await stopped()).toBe(false);
    await page.screenshot({ path: info.outputPath("settings.png"), animations: "disabled" });
  } finally {
    await server.stop();
  }
});

const HELD_ANSWER = `#!${process.execPath}
const args = process.argv.slice(2);
const emit = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (args[0] === "--version") {
  process.stdout.write("2.1.353 (Claude Code)\\n");
} else if (args[0] === "auth") {
  emit({ loggedIn: true, authMethod: "claude.ai", apiProvider: "firstParty", apiKeySource: "none", subscriptionType: "max" });
} else if (args.includes("-p")) {
  emit({ type: "system", subtype: "init", session_id: "held" });
  setInterval(() => {}, 1000);
}
`;

test("an answer in progress and a running factory are named, then the answer stops", async ({
  page,
}, info) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const bin = join(base, "held-cli");
      mkdirSync(bin);
      writeFileSync(join(bin, "claude"), HELD_ANSWER, { mode: 0o755 });
      return { ...env, AFDESK_ISOLATED_BIN_DIR: bin };
    },
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", {
      appearance: { language: "ko" },
      factory: { enabled: true },
    });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await api("PUT", `/projects/${project.id}/vision`, { content: "# 목표\n\n소개 글을 쓴다.\n" });
    await api("PUT", `/projects/${project.id}/autonomy`, {
      mode: "software_factory",
      limits: { dailyBudgetUsd: 1 },
    });
    const { sessionId } = await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "claude",
      purpose: "소개 글 쓰기",
      workKey: "task:held-answer",
    });
    const status = async () => (await api("GET", `/sessions/${sessionId}`)).session.status;

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${sessionId}`);
    const message = page.getByRole("combobox", { name: "메시지" });
    await message.fill("소개 글을 써 줘");
    await message.press("Enter");
    const answering = page.getByRole("button", { name: "답변 멈추기" });
    await expect(answering).toBeVisible();
    expect(await status()).toBe("running");

    const actions = page.getByTestId("ambient-actions");
    await actions.click();
    await page.getByTestId("ambient-estop-btn").click();
    const dialog = page.getByRole("dialog", { name: "전체 봇 멈춤" });
    await expect(dialog.getByRole("button", { name: "취소" })).toBeFocused();
    await page.evaluate(
      () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
    );
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await expect(actions).toBeFocused();
    await actions.click();
    await page.getByTestId("ambient-estop-btn").click();
    await expect(dialog).toContainText("기다리던 승인");
    await expect(dialog.getByRole("listitem").filter({ hasText: "팩토리demo-repo" })).toBeVisible();
    await expect(dialog).toContainText("봇이 정해진 때에 하는 일도 함께 멈춰요.");
    await page.screenshot({ path: info.outputPath("running.png"), animations: "disabled" });
    await dialog.getByRole("button", { name: "전체 봇 멈춤" }).click();
    await expect(dialog).toHaveCount(0);
    await expect.poll(status).not.toBe("running");
    await expect(answering).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("answer-stopped.png"), animations: "disabled" });
  } finally {
    await server.stop();
  }
});

test("command palette opens the shared stop-all dialog and reflects stopped state", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const stopped = async () => (await api("GET", "/bots/status")).estop;

    await page.goto(server.launchUrl);
    const trigger = page.getByTestId("ambient-palette-trigger");
    await trigger.click();
    await page.getByTestId("palette-global-estop").click();
    const dialog = page.getByRole("dialog", { name: "전체 봇 멈춤" });
    await expect(dialog.getByRole("button", { name: "취소" })).toBeFocused();
    await page.evaluate(
      () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
    );
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);

    await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "claude",
      purpose: "팔레트를 닫은 사이에 생긴 대화",
      cwd: server.repo,
    });
    await trigger.click();
    await expect(
      page.getByRole("option", { name: /팔레트를 닫은 사이에 생긴 대화/ }).first(),
    ).toBeVisible();
    await page.getByTestId("palette-global-estop").click();
    await dialog.getByTestId("ambient-estop-confirm").click();
    await expect(dialog).toHaveCount(0);
    await expect(page.getByTestId("ambient-estop-latched")).toBeVisible();
    expect(await stopped()).toBe(true);

    await trigger.click();
    await page.getByTestId("palette-global-estop").click();
    const halted = page.getByRole("dialog", { name: "전체 봇 멈춤이 켜져 있어요" });
    await expect(halted).toContainText("에 멈췄어요.");
    await expect(halted.getByTestId("ambient-estop-step1")).toBeVisible();
    expect(await stopped()).toBe(true);
  } finally {
    await server.stop();
  }
});

test("command palette keeps rows under a scrolled view and opens the last session by keyboard", async ({
  page,
  browser,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    for (let i = 0; i < 160; i++) {
      await api("POST", "/sessions", {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: `chunked talk ${1000 + i}`,
        cwd: server.repo,
      });
    }
    const { sessions } = await api("GET", "/snapshot");
    const last = sessions.filter((s: { role: string }) => s.role === "agent").at(-1);

    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await expect(page.getByTestId("app-sidebar")).toBeVisible();
    await page.goto(`${server.url}/inbox`);
    await expect(page.getByTestId("app-sidebar")).toBeVisible();
    const openPalette = async (target: Page) => {
      const mac = await target.evaluate(() => {
        const nav = navigator as Navigator & { userAgentData?: { platform?: string } };
        return /Mac|iPhone|iPad|iPod/i.test(
          nav.userAgentData?.platform || nav.platform || nav.userAgent,
        );
      });
      await target.keyboard.press(mac ? "Meta+k" : "Control+k");
    };
    await openPalette(page);
    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeVisible();
    const input = dialog.getByRole("combobox");
    const list = page.locator("[cmdk-list]");
    const readPaletteBounds = (
      targetDialog: Locator,
      opts: { expectedTop?: number; maxBottom?: number; minInputHeight?: number } = {},
    ) =>
      targetDialog.evaluate((el, limits) => {
        const box = el.getBoundingClientRect();
        const inputGroup = el.querySelector('[data-slot="input-group"]')?.getBoundingClientRect();
        const inputEl = el.querySelector('[data-slot="command-input"]')?.getBoundingClientRect();
        const listEl = el.querySelector<HTMLElement>("[cmdk-list]");
        const listBox = listEl?.getBoundingClientRect();
        if (!inputGroup || !inputEl || !listEl || !listBox) return null;
        const limitBottom = limits.maxBottom ?? window.innerHeight;
        return {
          dialogInViewport:
            box.top >= -1 &&
            box.left >= -1 &&
            box.right <= window.innerWidth + 1 &&
            box.bottom <= limitBottom + 1,
          normalTopKept:
            limits.expectedTop !== undefined
              ? Math.abs(box.top - limits.expectedTop) <= 1
              : window.innerHeight < 900 || Math.abs(box.top - window.innerHeight / 3) <= 1,
          inputInDialog:
            inputGroup.top >= box.top - 1 &&
            inputGroup.bottom <= box.bottom + 1 &&
            inputGroup.height >= (limits.minInputHeight ?? 0),
          inputContainsField:
            inputEl.top >= inputGroup.top - 1 && inputEl.bottom <= inputGroup.bottom + 1,
          listInDialog:
            listBox.top >= inputGroup.bottom - 1 &&
            listBox.bottom <= box.bottom + 1 &&
            listBox.height > 0,
          scrollable: listEl.scrollHeight > listEl.clientHeight,
        };
      }, opts);
    const expectSelectedInView = (targetList: Locator, maxBottom?: number) =>
      expect
        .poll(() =>
          targetList.evaluate((el, limit) => {
            const box = el.closest('[data-slot="dialog-content"]')?.getBoundingClientRect();
            const view = el.getBoundingClientRect();
            const item = el.querySelector('[aria-selected="true"]')?.getBoundingClientRect();
            if (!box || !item) return false;
            return (
              item.top >= view.top - 1 &&
              item.bottom <= view.bottom + 1 &&
              view.bottom <= box.bottom + 1 &&
              box.bottom <= (limit ?? window.innerHeight) + 1
            );
          }, maxBottom),
        )
        .toBe(true);
    const allBoundsOk = {
      dialogInViewport: true,
      normalTopKept: true,
      inputInDialog: true,
      inputContainsField: true,
      listInDialog: true,
      scrollable: true,
    };
    for (const size of [
      { width: 500, height: 288 },
      { width: 320, height: 480 },
      { width: 568, height: 320 },
      { width: 1920, height: 1080 },
      { width: 1440, height: 900 },
    ]) {
      await page.setViewportSize(size);
      await expect
        .poll(() => readPaletteBounds(dialog), {
          message: `command palette bounds at ${size.width}x${size.height}`,
        })
        .toEqual(allBoundsOk);
      if (size.height === 288) {
        await list.evaluate((el) => el.scrollTo(0, 300));
        await expect.poll(() => list.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
        await input.press("End");
        await expectSelectedInView(list);
        await list.evaluate((el) => el.scrollTo(0, 0));
        await input.press("Home");
      }
    }
    const rowsInView = () =>
      list.evaluate((el) => {
        const view = el.getBoundingClientRect();
        return [...el.querySelectorAll("[cmdk-item]")].filter((row) => {
          const box = row.getBoundingClientRect();
          return box.bottom > view.top && box.top < view.bottom;
        }).length;
      });
    await input.fill("chun");
    await expect(list.getByRole("option").first()).toContainText("chunked talk");
    await list.evaluate((el) => el.scrollTo(0, 4500));
    await expect.poll(() => list.evaluate((el) => el.scrollTop)).toBeGreaterThan(4000);
    await input.press("k");
    await expect(input).toHaveValue("chunk");
    expect(await list.evaluate((el) => el.scrollTop)).toBeGreaterThan(4000);
    await expect.poll(rowsInView).toBeGreaterThan(8);

    await input.fill("");
    await input.press("End");
    const selected = list.locator('[aria-selected="true"]');
    const isLast = async () =>
      (await selected.getAttribute("data-value"))?.startsWith(`${last.purpose} `) ?? false;
    for (let i = 0; i < 60 && !(await isLast()); i++) await input.press("ArrowUp");
    expect(await isLast()).toBe(true);
    await expectSelectedInView(list);
    await input.press("Enter");
    await expect(page).toHaveURL(new RegExp(`/sessions/${last.id}`));

    const touchContext = await browser.newContext({
      viewport: { width: 667, height: 375 },
      hasTouch: true,
      isMobile: true,
      storageState: await page.context().storageState(),
    });
    try {
      const touchPage = await touchContext.newPage();
      await touchPage.goto(`${server.url}/inbox`);
      await expect(touchPage.locator('[data-e810-shell="true"]')).toBeVisible();
      expect(await touchPage.evaluate(() => window.matchMedia("(pointer: coarse)").matches)).toBe(
        true,
      );
      await openPalette(touchPage);
      const touchDialog = touchPage.getByRole("dialog");
      const touchInput = touchDialog.getByRole("combobox");
      const touchList = touchPage.locator("[cmdk-list]");
      await expect(touchDialog).toBeVisible();
      await expect(touchInput).toBeFocused();
      await expect
        .poll(() => readPaletteBounds(touchDialog, { expectedTop: 16, minInputHeight: 44 }), {
          message: "command palette touch bounds at 667x375",
        })
        .toEqual(allBoundsOk);

      await touchPage.evaluate(() => {
        const target = new EventTarget();
        const vv = {
          width: 667,
          height: 200,
          scale: 1,
          offsetTop: 24,
          offsetLeft: 0,
          pageTop: 24,
          pageLeft: 0,
          addEventListener: target.addEventListener.bind(target),
          removeEventListener: target.removeEventListener.bind(target),
          dispatchEvent: target.dispatchEvent.bind(target),
        };
        Object.defineProperty(window, "visualViewport", {
          configurable: true,
          get: () => vv,
        });
        vv.dispatchEvent(new Event("resize"));
        window.dispatchEvent(new Event("resize"));
      });
      await expect
        .poll(
          () =>
            readPaletteBounds(touchDialog, {
              expectedTop: 40,
              maxBottom: 208,
              minInputHeight: 44,
            }),
          { message: "command palette virtual viewport bounds at 667x200 offsetTop 24" },
        )
        .toEqual(allBoundsOk);
      await touchInput.fill("chunk");
      await expect(touchList.getByRole("option").first()).toContainText("chunked talk");
      await touchList.evaluate((el) => el.scrollTo(0, 300));
      await expect.poll(() => touchList.evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
      await touchInput.press("End");
      await expectSelectedInView(touchList, 208);
    } finally {
      await touchContext.close();
    }
  } finally {
    await server.stop();
  }
});
