import { expect, type Locator, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startProxiedServer } from "./support/proxied-server";
import { startE2eServer } from "./support/server";

async function expectPresetImage(container: Locator, index: number, theme: "light" | "dark") {
  const visibleImage = container.locator("image:visible");
  await expect(visibleImage).toHaveCount(1);
  const href = await visibleImage.getAttribute("href");
  expect(href).toContain(`/preset-${index}${theme === "dark" ? "-dark" : ""}-`);
  if (theme === "light") expect(href).not.toContain(`/preset-${index}-dark-`);
  expect(
    await visibleImage.evaluate(async (el) => {
      const image = new Image();
      image.src = el.getAttribute("href") ?? "";
      await image.decode();
      return image.naturalWidth;
    }),
  ).toBe(100);
}

test("all 16 bot presets persist across real server reads, theme changes and compact navigation", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({ useAfStub: true });
  try {
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl, { waitUntil: "networkidle" });

    for (const [theme, start] of [
      ["light", 8],
      ["dark", 0],
    ] as const) {
      await page.goto(`${server.url}/settings/general`);
      const toggle = page.getByRole("button", {
        name: theme === "light" ? /^(라이트|Light)$/i : /^(다크|Dark)$/i,
      });
      await toggle.click();
      await expect
        .poll(async () => {
          const response = await page.request.get(`${server.url}/api/settings`, {
            headers: { authorization: `Bearer ${server.token}` },
          });
          return (await response.json()).appearance?.theme;
        })
        .toBe(theme);
      await page.goto(`${server.url}/bots`);
      await page.getByTestId("open-create-bot-btn").click();
      const modal = page.getByTestId("bot-create-modal");
      const options = modal.locator('button[aria-label^="아바타 "]');
      await expect(options).toHaveCount(16);
      for (const width of [320, 360, 1280]) {
        await page.setViewportSize({ width, height: 800 });
        const rects = await options.evaluateAll((buttons) =>
          buttons.map((button) => {
            const r = button.getBoundingClientRect();
            return { x: r.x, y: r.y, w: r.width, h: r.height };
          }),
        );
        expect(new Set(rects.map((r) => r.x)).size).toBe(width === 1280 ? 8 : 4);
        for (const r of rects) {
          expect(r.w).toBeGreaterThanOrEqual(44);
          expect(r.h).toBeGreaterThanOrEqual(44);
          expect(r.x).toBeGreaterThanOrEqual(0);
          expect(r.x + r.w).toBeLessThanOrEqual(width);
        }
        const nlInput = modal.getByLabel("한 문장 설명");
        const nlButton = modal.getByTestId("bot-nl-draft-btn");
        await expect(nlInput).toBeVisible();
        await expect(nlButton).toBeVisible();
        const [inBox, btnBox, rowBox] = await Promise.all([
          nlInput.boundingBox(),
          nlButton.boundingBox(),
          nlButton.locator("..").boundingBox(),
        ]);
        expect(inBox && btnBox && rowBox).toBeTruthy();
        if (inBox && btnBox && rowBox) {
          expect(inBox.width).toBeGreaterThanOrEqual(40);
          expect(inBox.height).toBeGreaterThan(0);
          expect(btnBox.x).toBeGreaterThanOrEqual(inBox.x + inBox.width);
          expect(btnBox.x).toBeGreaterThanOrEqual(rowBox.x - 1);
          expect(btnBox.x + btnBox.width).toBeLessThanOrEqual(rowBox.x + rowBox.width + 1);
        }
        await options.nth(start + 7).click();
        await modal.getByRole("group", { name: "기본 아바타" }).screenshot({
          path: info.outputPath(`profiles-${width}-${theme}.png`),
          animations: "disabled",
        });
      }
      for (let n = 0; n < 16; n++) {
        const item = options.nth(n);
        await item.click();
        await expect(item).toHaveAttribute("aria-pressed", "true");
        await expectPresetImage(item, n, theme);
      }
      for (let index = start; index < start + 8; index++) {
        if (index > start) await page.getByTestId("open-create-bot-btn").click();
        const seed = `preset:${index}`;
        await options.nth(index).click();
        await modal.getByLabel("Bot display name").fill(`보존 확인 ${index}`);
        await modal.getByLabel("Bot role").fill("초안을 확인합니다");
        await expect(modal.locator('[data-slot="bot-character"]').first()).toHaveAttribute(
          "data-preset",
          seed,
        );
        const response = page.waitForResponse(
          (r) => new URL(r.url()).pathname === "/api/bots" && r.request().method() === "POST",
        );
        await modal.getByRole("button", { name: "Create Bot", exact: true }).click();
        const res = await response;
        expect(res.ok()).toBe(true);
        expect(res.request().postDataJSON().avatarSeed).toBe(seed);
        const { bot } = await res.json();
        expect(bot.avatarSeed).toBe(seed);
        await expect(modal).toBeHidden();
        await page.goto(`${server.url}/bots/${bot.botId}`);
        const responseList = await page.request.get(`${server.url}/api/bots`, {
          headers: { authorization: `Bearer ${server.token}` },
        });
        expect((await responseList.json()).bots).toContainEqual(
          expect.objectContaining({ botId: bot.botId, avatarSeed: seed }),
        );
        const header = page.getByTestId(`bot-header-avatar-${bot.botId}`);
        await expect(header).toHaveAttribute("data-preset", seed);
        await expectPresetImage(header, index, theme);
        const sidebar = page.getByTestId("sidebar-bots-section").locator(`[data-preset="${seed}"]`);
        await expect(sidebar).toBeVisible();
        await expectPresetImage(sidebar, index, theme);
        await page.setViewportSize({ width: 360, height: 740 });
        await page.goto(`${server.url}/bots`);
        const row = page.getByTestId(`mobile-bot-row-${bot.botId}`);
        await expect(row.locator('[data-slot="bot-character"]')).toHaveAttribute(
          "data-preset",
          seed,
        );
        await expectPresetImage(row.locator('[data-slot="bot-character"]'), index, theme);
        await page.setViewportSize({ width: 1280, height: 800 });
      }
    }
  } finally {
    await server.stop();
  }
});

test("PATCH avatarSeed updates only existing synthetic bot", async ({ page }, info) => {
  const s = await startProxiedServer({ pinPath: true, env: withClaudeDiscovery });
  try {
    const req = async (method: string, path: string, data?: object) => {
      const r = await page.request.fetch(`${s.url}/api/${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${s.token}` },
      });
      expect(r.ok(), `${method} ${path}: ${r.status()}`).toBe(true);
      return r.json();
    };
    await req("POST", "setup/complete", {});
    await req("PATCH", "settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
      appearance: { language: "ko", theme: "light" },
    });
    const seed = "preset:1";
    const botId = "profile";
    await req("POST", "bots", {
      botId,
      slug: botId,
      displayName: "딥 드릴",
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
      avatarSeed: seed,
    });
    await page.goto(s.launchUrl);

    const writes: unknown[] = [];
    page.on("request", (r) => {
      if (r.method() === "PATCH" && r.url().endsWith("/api/bots/profile"))
        writes.push(r.postDataJSON());
    });
    const inspect = page.getByTestId("toggle-inspector-btn");
    const edit = page.getByTestId("edit-bot-avatar");
    const modal = page.getByRole("dialog", { name: "봇 프로필 편집" });
    const options = modal.locator('button[aria-label^="아바타 "]');
    const apply = modal.getByRole("button", { name: "적용", exact: true });
    const current = async () => {
      const row = (await req("GET", "bots")).bots.find((x: { botId: string }) => x.botId === botId);
      expect(row).toMatchObject({ displayName: "딥 드릴", role: "assistant" });
      return row.avatarSeed;
    };
    for (const theme of ["light", "dark"] as const) {
      await req("PATCH", "settings", { appearance: { theme, language: "ko" } });
      for (const [width, height] of [
        [360, 740],
        [390, 844],
        [1280, 800],
        [1440, 900],
      ] as const) {
        await page.setViewportSize({ width, height });
        await page.goto(`${s.url}/bots/profile`);
        await expectPresetImage(page.getByTestId("bot-header-avatar-profile"), 1, theme);
        await inspect.click();
        await edit.click();
        await expect(options).toHaveCount(16);
        const sizes = await options.evaluateAll((nodes) =>
          nodes.map((node) => {
            const r = node.getBoundingClientRect();
            return [r.width, r.height, r.left, r.right];
          }),
        );
        for (const [w, h, x, r] of sizes) {
          expect(w).toBeGreaterThanOrEqual(44);
          expect(h).toBeGreaterThanOrEqual(44);
          expect(x).toBeGreaterThanOrEqual(0);
          expect(r).toBeLessThanOrEqual(width);
        }
        await expect(options.nth(1)).toHaveAttribute("aria-pressed", "true");
        await expect(apply).toBeDisabled();
        await options.nth(0).click();
        await expect(apply).toBeEnabled();
        await page.screenshot({
          path: info.outputPath(`edit-${theme}-${width}.png`),
          animations: "disabled",
        });
        await modal.getByRole("button", { name: "취소", exact: true }).click();
        await expect(edit).toBeFocused();
      }
    }
    expect(writes).toEqual([]);
    expect(await current()).toBe(seed);
    await edit.click();
    await options.nth(0).click();
    const allowSave = s.onPageRequest("/api/bots/profile", ({ method }) =>
      method === "PATCH" ? { status: 503, json: { error: "Unavailable" } } : undefined,
    );
    await apply.click();
    await expect(modal.getByRole("alert")).toBeVisible();
    expect(await current()).toBe(seed);
    allowSave();
    await apply.click();
    await expect(modal).toHaveCount(0);
    await expect(
      page.getByTestId("bot-header-avatar-profile").locator("image:visible"),
    ).toHaveAttribute("href", /\/preset-0-dark-/);
    await expectPresetImage(page.getByTestId("bot-header-avatar-profile"), 0, "dark");
    await expectPresetImage(page.getByTestId("inspector-bot-avatar"), 0, "dark");
    await expect(page.locator('a[href="/bots/profile"] image:visible').first()).toHaveAttribute(
      "href",
      /\/preset-0-dark-/,
    );
    await expect(edit).toBeFocused();
    expect(await current()).toBe("preset:0");
    expect(writes).toEqual([{ avatarSeed: "preset:0" }, { avatarSeed: "preset:0" }]);
    await page.reload();
    await expectPresetImage(page.getByTestId("bot-header-avatar-profile"), 0, "dark");
    await inspect.click();
    await edit.click();
    await expect(options.nth(0)).toHaveAttribute("aria-pressed", "true");
    await page.screenshot({ path: info.outputPath("reopened.png"), animations: "disabled" });
    await options.nth(3).click();
    await req("PATCH", "bots/profile", { avatarSeed: "preset:2" });
    await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
    await expect(
      page.getByTestId("bot-header-avatar-profile").locator("image:visible"),
    ).toHaveAttribute("href", /\/preset-2-dark-/);
    await expect(modal).toBeVisible();
    await expect(options.nth(3)).toHaveAttribute("aria-pressed", "true");
    await modal.getByRole("button", { name: "취소", exact: true }).click();
    await expect(edit).toBeFocused();
    await edit.click();
    await expect(options.nth(2)).toHaveAttribute("aria-pressed", "true");
    expect(writes).toHaveLength(2);
  } finally {
    await s.stop();
  }
});
