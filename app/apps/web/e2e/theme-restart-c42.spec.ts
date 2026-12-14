import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

async function apiJson<T>(
  baseUrl: string,
  method: string,
  path: string,
  token: string,
  body?: unknown,
): Promise<T> {
  const headers: Record<string, string> = { authorization: `Bearer ${token}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${baseUrl}/api${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  if (!res.ok) throw new Error(`${method} ${path} -> ${res.status}`);
  return (await res.json()) as T;
}

test("C42 (#797): restores light/dark/system theme and locale across 2 server restarts, verifies default, Tab focus, large font, modal, and follow-up turn", async ({
  browser,
}) => {
  test.setTimeout(180_000);
  const evidDir = process.env.AF_EVIDENCE_DIR ?? "";
  if (evidDir) mkdirSync(evidDir, { recursive: true });

  const server: E2eServer = await startE2eServer({ useAfStub: true });
  const evidence: Record<string, unknown> = {};

  try {
    await apiJson(server.url, "POST", "/setup/complete", server.token, {});
    const { project } = await apiJson<{ project: { id: string } }>(
      server.url,
      "POST",
      "/projects",
      server.token,
      { source: { type: "local", path: server.repo } },
    );
    const created = await apiJson<{ session?: { id: string }; sessionId?: string }>(
      server.url,
      "POST",
      "/sessions",
      server.token,
      {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: "C42 theme restart verification",
        workKey: `task:c42-${Date.now()}`,
      },
    );
    const sid = created.session?.id ?? created.sessionId ?? "";
    expect(sid).toBeTruthy();

    const ctxDefault = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      colorScheme: "light",
      locale: "ko-KR",
    });
    const pageDefault = await ctxDefault.newPage();
    await pageDefault.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await pageDefault.goto(`${server.url}/settings/general`, { waitUntil: "networkidle" });
    await expect
      .poll(() =>
        pageDefault.evaluate(() => ({
          hasDark: document.documentElement.classList.contains("dark"),
          lang: document.documentElement.lang,
        })),
      )
      .toEqual({ hasDark: false, lang: "ko" });
    evidence.unsavedInitialDefaultSystemLight = {
      hasDark: false,
      lang: "ko",
      origin: new URL(pageDefault.url()).origin,
    };

    const lightBtn = pageDefault.getByRole("button", { name: /^(라이트|Light)$/i });
    await expect(lightBtn).toBeVisible();
    await lightBtn.click();
    await expect
      .poll(async () => {
        const s = await apiJson<{ appearance: { theme: string; language: string } }>(
          server.url,
          "GET",
          "/settings",
          server.token,
        );
        return `${s.appearance.theme}:${s.appearance.language}`;
      })
      .toBe("light:ko");
    const originBeforeRestart1 = new URL(pageDefault.url()).origin;
    await ctxDefault.close();

    await server.restart();

    const ctxR1 = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      colorScheme: "dark",
      locale: "ko-KR",
    });
    const pageR1 = await ctxR1.newPage();
    await pageR1.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await pageR1.goto(`${server.url}/settings/general`, { waitUntil: "networkidle" });
    await expect
      .poll(() =>
        pageR1.evaluate(() => ({
          hasDark: document.documentElement.classList.contains("dark"),
          lang: document.documentElement.lang,
        })),
      )
      .toEqual({ hasDark: false, lang: "ko" });
    const originAfterRestart1 = new URL(pageR1.url()).origin;
    if (evidDir) {
      await pageR1.screenshot({
        path: join(evidDir, "c42-restart1-light-restored.png"),
        animations: "disabled",
      });
    }
    evidence.restart1LightRestored = {
      originBeforeRestart1,
      originAfterRestart1,
      hasDark: false,
      lang: "ko",
    };

    const darkBtn = pageR1.getByRole("button", { name: /^(다크|Dark)$/i });
    await darkBtn.click();
    await expect
      .poll(() => pageR1.evaluate(() => document.documentElement.classList.contains("dark")))
      .toBe(true);
    await expect
      .poll(async () => {
        const s = await apiJson<{ appearance: { theme: string } }>(
          server.url,
          "GET",
          "/settings",
          server.token,
        );
        return s.appearance.theme;
      })
      .toBe("dark");
    await ctxR1.close();

    await server.restart();

    const ctxR2 = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      colorScheme: "light",
      locale: "ko-KR",
    });
    const pageR2 = await ctxR2.newPage();
    await pageR2.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await pageR2.goto(`${server.url}/settings/general`, { waitUntil: "networkidle" });
    await expect
      .poll(() => pageR2.evaluate(() => document.documentElement.classList.contains("dark")))
      .toBe(true);
    const originAfterRestart2 = new URL(pageR2.url()).origin;
    if (evidDir) {
      await pageR2.screenshot({
        path: join(evidDir, "c42-restart2-dark-restored.png"),
        animations: "disabled",
      });
    }

    const systemBtn = pageR2.getByRole("button", { name: /^(시스템|System)$/i });
    await systemBtn.click();
    await expect
      .poll(() => pageR2.evaluate(() => document.documentElement.classList.contains("dark")))
      .toBe(false);
    await pageR2.emulateMedia({ colorScheme: "dark" });
    await expect
      .poll(() => pageR2.evaluate(() => document.documentElement.classList.contains("dark")))
      .toBe(true);
    await pageR2.emulateMedia({ colorScheme: "light" });
    await expect
      .poll(() => pageR2.evaluate(() => document.documentElement.classList.contains("dark")))
      .toBe(false);
    evidence.restart2DarkAndSystemLive = {
      originAfterRestart2,
      darkRestoredAcrossRestart2: true,
      systemFollowsPrefersColorScheme: true,
    };

    await pageR2.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`, {
      waitUntil: "networkidle",
    });

    await pageR2.keyboard.press("Tab");
    await pageR2.keyboard.press("Tab");
    const tabFocus = await pageR2.evaluate(() => {
      const el = document.activeElement as HTMLElement | null;
      const rect = el?.getBoundingClientRect();
      return {
        tag: el?.tagName ?? null,
        focusVisible: Boolean(el?.matches(":focus-visible")),
        x: rect ? Math.round(rect.x) : -1,
        y: rect ? Math.round(rect.y) : -1,
        w: rect ? Math.round(rect.width) : 0,
        h: rect ? Math.round(rect.height) : 0,
      };
    });
    expect(tabFocus.tag).not.toBeNull();
    expect(tabFocus.w).toBeGreaterThan(0);
    evidence.tabFocus = tabFocus;

    await pageR2.evaluate(() => {
      document.documentElement.style.fontSize = "20px";
    });
    await pageR2.waitForTimeout(150);
    const largeFontOverflowX = await pageR2.evaluate(() =>
      Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
    );
    expect(largeFontOverflowX).toBe(0);
    if (evidDir) {
      await pageR2.screenshot({
        path: join(evidDir, "c42-large-font-20px.png"),
        animations: "disabled",
      });
    }
    await pageR2.evaluate(() => {
      document.documentElement.style.fontSize = "";
    });
    evidence.largeFontOverflowX = largeFontOverflowX;

    const shortcutsBtn = pageR2
      .getByRole("button", { name: /키보드 단축키|단축키|Shortcuts/i })
      .first();
    await expect(shortcutsBtn).toBeVisible();
    await shortcutsBtn.click();
    const dialog = pageR2.getByRole("dialog").first();
    await expect(dialog).toBeVisible();
    await pageR2.evaluate(
      () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
    );
    if (evidDir) {
      await pageR2.screenshot({
        path: join(evidDir, "c42-modal-after-paint.png"),
        animations: "disabled",
      });
    }
    await pageR2.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    evidence.modalCapturedAfterPaint = true;

    const composer = pageR2.getByLabel(/^(Message|메시지)$/);
    await expect(composer).toBeEditable();
    await composer.fill("C42 post-restart follow-up turn");
    await composer.press("Enter");
    await expect
      .poll(
        async () => {
          const snap = await apiJson<{ turns: Array<{ status: string }> }>(
            server.url,
            "GET",
            `/sessions/${encodeURIComponent(sid)}/snapshot`,
            server.token,
          );
          return snap.turns.map((t) => t.status);
        },
        { timeout: 25_000 },
      )
      .toEqual(["completed"]);
    evidence.followUpTurnCompleted = true;

    if (evidDir) {
      writeFileSync(join(evidDir, "c42-evidence.json"), `${JSON.stringify(evidence, null, 2)}\n`);
    }
    await ctxR2.close();
  } finally {
    await server.stop();
  }
});
