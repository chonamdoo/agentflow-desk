import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const EVIDENCE = process.env.AF_EVIDENCE_DIR ?? "";

let server: E2eServer;

async function capture(page: Page, name: string) {
  if (!EVIDENCE) return;
  mkdirSync(EVIDENCE, { recursive: true });
  await page.screenshot({ path: join(EVIDENCE, `${name}.png`), animations: "disabled" });
}

async function savedOnServer(): Promise<boolean> {
  const res = await fetch(`${server.url}/api/setup/status`, {
    headers: { authorization: `Bearer ${server.token}` },
  });
  expect(res.status).toBe(200);
  return ((await res.json()) as { setupCompleted: boolean }).setupCompleted;
}

async function setLanguage(language: "ko" | "en") {
  const res = await fetch(`${server.url}/api/settings`, {
    method: "PATCH",
    headers: { authorization: `Bearer ${server.token}`, "content-type": "application/json" },
    body: JSON.stringify({ appearance: { language, theme: "system" } }),
  });
  expect(res.status).toBe(200);
}

const SIZES = [
  [500, 288],
  [1440, 900],
  [1920, 1080],
  [390, 844],
  [320, 480],
  [568, 320],
] as const;

async function expectFits(page: Page, stage: string) {
  for (const theme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: theme });
    for (const [width, height] of SIZES) {
      await page.setViewportSize({ width, height });
      const issues = await page.getByTestId("setup-wizard").evaluate((root) => {
        const out: string[] = [];
        const footer = root.querySelector('[data-testid="setup-footer"]');
        const footerBox = footer?.getBoundingClientRect();
        if (!footerBox || footerBox.bottom > innerHeight + 1) out.push("footer outside window");
        for (const el of footer?.querySelectorAll("button") ?? []) {
          const box = el.getBoundingClientRect();
          if (box.left < 0 || box.right > innerWidth || box.bottom > innerHeight)
            out.push(`outside: ${el.textContent}`);
        }
        if (document.documentElement.scrollWidth > innerWidth) out.push("page scrolls sideways");
        for (const el of root.querySelectorAll<HTMLElement>("h1,p,button,code,li,div,span")) {
          if (el.children.length > 0 || !el.textContent?.trim()) continue;
          if (el.clientWidth && el.scrollWidth > el.clientWidth + 1)
            out.push(`clipped: ${el.textContent}`);
          const box = el.getBoundingClientRect();
          if (box.width && (box.left < 0 || box.right > innerWidth))
            out.push(`outside sideways: ${el.textContent}`);
        }
        for (const el of root.querySelectorAll('[data-testid="setup-stepper"] > li')) {
          if (el.scrollWidth > el.clientWidth + 1) out.push(`steps overlap: ${el.textContent}`);
        }
        return out;
      });
      expect(issues, `${stage} ${width}x${height} ${theme}`).toEqual([]);
      await capture(page, `web-${width}x${height}-${stage}-${theme}`);
    }
  }
  await page.setViewportSize({ width: 1440, height: 900 });
}

async function tabTo(page: Page, testId: string) {
  const target = page.getByTestId(testId).first();
  for (let i = 0; i < 40; i += 1) {
    if (await target.evaluate((el) => el === document.activeElement)) return;
    await page.keyboard.press("Tab");
  }
  throw new Error(`Tab never reached ${testId}`);
}

test.describe("setup save failure", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      builtin: true,
      env: (base, env) => {
        const bin = join(base, "setup-bin");
        mkdirSync(bin, { recursive: true });
        writeFileSync(
          join(bin, "codex"),
          '#!/bin/sh\nif [ "$1" = login ]; then echo "Logged in using ChatGPT"; else echo codex-cli 0.160.0; fi\n',
          { mode: 0o755 },
        );
        return {
          ...env,
          AFDESK_TEST: "1",
          AFDESK_ISOLATED_BIN_DIR: bin,
          AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
        };
      },
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("walks every step by keyboard, keeps a failed save, and never returns once saved", async ({
    page,
  }) => {
    const acceptedSaves: number[] = [];
    const setupPatches: string[] = [];
    page.on("response", (res) => {
      const req = res.request();
      if (req.method() === "POST" && new URL(req.url()).pathname === "/api/setup/complete") {
        acceptedSaves.push(res.status());
      }
    });
    page.on("request", (req) => {
      if (req.method() !== "PATCH" || new URL(req.url()).pathname !== "/api/settings") return;
      const body = req.postData() ?? "";
      if (body.includes('"setup"')) setupPatches.push(body);
    });

    await setLanguage("ko");
    await page.goto(server.launchUrl);
    await expect(page).toHaveURL(/\/setup$/);
    await expect(page.getByTestId("setup-wizard")).toBeVisible();
    await expect(page.locator('[data-status="checking"]')).toHaveCount(0, { timeout: 60_000 });
    expect(await savedOnServer()).toBe(false);

    const shell = page.locator("aside, nav");
    await expect(shell).toHaveCount(0);
    for (const key of ["ControlOrMeta+k", "ControlOrMeta+n", "ControlOrMeta+,"]) {
      await page.keyboard.press(key);
    }
    await expect(page).toHaveURL(/\/setup$/);
    await expect(page.getByRole("dialog")).toHaveCount(0);

    await expect(page.locator("[data-check]").first()).toHaveAttribute("data-status", "ready");
    await expectFits(page, "tools");
    await tabTo(page, "setup-tool-toggle");
    await page.keyboard.press("Tab");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("setup-tool-command")).toBeVisible();
    await expectFits(page, "tools-open");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("setup-tool-panel")).toHaveCount(0);

    const primary = page.getByTestId("setup-primary");
    await tabTo(page, "setup-primary");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("setup-voice-list")).toBeVisible();
    await expectFits(page, "extras");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("setup-project")).toBeVisible();
    await expectFits(page, "project");
    await tabTo(page, "setup-back");
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("setup-voice-list")).toBeVisible();
    await expect(primary).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(primary).toHaveText("프로젝트 추가");

    const failure = page.getByTestId("setup-save-error");
    await page.context().setOffline(true);
    try {
      await tabTo(page, "setup-skip");
      await page.keyboard.press("Enter");
      await expect(failure).toContainText("설정을 저장하지 못했어요");
      await expect(page).toHaveURL(/\/setup$/);
      expect(await savedOnServer()).toBe(false);
      expect(acceptedSaves).toEqual([]);
      await expectFits(page, "save-failed");
    } finally {
      await page.context().setOffline(false);
    }

    expect(acceptedSaves).toEqual([]);
    await tabTo(page, "setup-save-retry");
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(`${server.url}/new`);
    await expect(page.getByTestId("new-session-projectless-page")).toBeVisible();
    await expect(page.getByTestId("home-target-bar")).toHaveCount(0);
    await expect(failure).toHaveCount(0);
    expect(await savedOnServer()).toBe(true);
    expect(acceptedSaves).toEqual([200]);
    expect(setupPatches).toEqual([]);
    await page.goto(`${server.url}/`);
    await expect(page.getByTestId("first-project")).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("setup-wizard")).toHaveCount(0);

    await page.getByTestId("first-project-new-chat").click();
    const draft = page.getByTestId("new-session-projectless-page").getByRole("textbox");
    await draft.fill("이어서 쓸 내용");
    await setLanguage("en");
    await page.locator('a[href="/settings"]').first().click();
    await page.locator('a[href="/setup"]').first().click();
    await expect(page.getByTestId("setup-wizard")).toBeVisible();
    await expect(page.getByTestId("setup-skip")).toHaveCount(0);
    await expect(primary).toHaveText("Continue");
    await expectFits(page, "reopened");
    await primary.click();
    await expect(page.getByTestId("setup-voice-list")).toBeVisible();
    await expectFits(page, "reopened-extras");
    await primary.click();
    await expect(page.getByTestId("setup-project")).toBeVisible();
    await expectFits(page, "reopened-project");
    const steps = page.getByTestId("setup-stepper").getByRole("button");
    await steps.nth(1).focus();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("setup-voice-list")).toBeVisible();
    await expect(steps.nth(2)).toBeDisabled();
    await steps.nth(0).click();
    await expect(page.getByTestId("setup-checklist")).toBeVisible();
    await expect(steps.nth(0)).toHaveAttribute("aria-current", "step");
    await primary.click();
    await primary.click();
    await expect(page.getByTestId("setup-project")).toBeVisible();
    await primary.click();
    await expect(page.getByRole("dialog")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(page.getByTestId("setup-wizard")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(/\/settings/);
    await page.goBack();
    await expect(draft).toHaveText("이어서 쓸 내용");
    expect(acceptedSaves).toEqual([200]);
    expect(setupPatches).toEqual([]);
  });
});
