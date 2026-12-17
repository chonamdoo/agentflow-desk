import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";
import { openSidebarActions } from "./support/sidebar-actions";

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

test("C42 (#797): restores light/dark/system and non-default language across same-profile reload and 2 server restarts, plus Tab focus, large-font modal, and first+follow-up turns", async ({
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
    const systemDefaultBtn = pageDefault.getByRole("button", { name: /^(시스템|System)$/i });
    await expect(systemDefaultBtn).toHaveAttribute("aria-pressed", "true");
    await expect
      .poll(() =>
        pageDefault.evaluate(() => ({
          hasDark: document.documentElement.classList.contains("dark"),
          lang: document.documentElement.lang,
        })),
      )
      .toEqual({ hasDark: false, lang: "ko" });
    evidence.unsavedInitialDefault = {
      systemButtonPressed: true,
      hasDark: false,
      lang: "ko",
      origin: new URL(pageDefault.url()).origin,
    };

    const lightBtn = pageDefault.getByRole("button", { name: /^(라이트|Light)$/i });
    const enBtn = pageDefault.getByRole("button", { name: "English", exact: true });
    await lightBtn.click();
    await expect(lightBtn).toHaveAttribute("aria-pressed", "true");
    await enBtn.click();
    await expect(enBtn).toHaveAttribute("aria-pressed", "true");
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
      .toBe("light:en");

    await pageDefault.reload({ waitUntil: "networkidle" });
    await expect(pageDefault.getByRole("button", { name: "Light", exact: true })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect(pageDefault.getByRole("button", { name: "English", exact: true })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect
      .poll(() =>
        pageDefault.evaluate(() => ({
          hasDark: document.documentElement.classList.contains("dark"),
          lang: document.documentElement.lang,
        })),
      )
      .toEqual({ hasDark: false, lang: "en" });
    const originBeforeRestart1 = new URL(pageDefault.url()).origin;
    evidence.sameProfileReloadRestore = {
      origin: originBeforeRestart1,
      theme: "light",
      lang: "en",
      hasDark: false,
    };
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
      .toEqual({ hasDark: false, lang: "en" });
    await expect(pageR1.getByRole("button", { name: "Light", exact: true })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect(pageR1.getByRole("button", { name: "English", exact: true })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    const originAfterRestart1 = new URL(pageR1.url()).origin;
    expect(originAfterRestart1).not.toBe(originBeforeRestart1);
    if (evidDir) {
      await pageR1.screenshot({
        path: join(evidDir, "c42-restart1-fresh-context-light-en.png"),
        animations: "disabled",
      });
    }
    evidence.freshContextRestart1ServerRestore = {
      originBeforeRestart1,
      originAfterRestart1,
      distinctOrigin: originAfterRestart1 !== originBeforeRestart1,
      restoredTheme: "light",
      restoredNonDefaultLang: "en",
      hasDark: false,
    };

    const darkBtn = pageR1.getByRole("button", { name: /^(다크|Dark)$/i });
    const koBtn = pageR1.getByRole("button", { name: "한국어", exact: true });
    await darkBtn.click();
    await expect(darkBtn).toHaveAttribute("aria-pressed", "true");
    await koBtn.click();
    await expect(koBtn).toHaveAttribute("aria-pressed", "true");
    await expect
      .poll(() => pageR1.evaluate(() => document.documentElement.classList.contains("dark")))
      .toBe(true);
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
      .toBe("dark:ko");
    await ctxR1.close();

    await server.restart();

    const ctxR2 = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      colorScheme: "light",
      locale: "en-US",
    });
    const pageR2 = await ctxR2.newPage();
    await pageR2.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await pageR2.goto(`${server.url}/settings/general`, { waitUntil: "networkidle" });
    await expect
      .poll(() =>
        pageR2.evaluate(() => ({
          hasDark: document.documentElement.classList.contains("dark"),
          lang: document.documentElement.lang,
        })),
      )
      .toEqual({ hasDark: true, lang: "ko" });
    await expect(pageR2.getByRole("button", { name: "다크", exact: true })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect(pageR2.getByRole("button", { name: "한국어", exact: true })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    const originAfterRestart2 = new URL(pageR2.url()).origin;
    expect(originAfterRestart2).not.toBe(originAfterRestart1);
    if (evidDir) {
      await pageR2.screenshot({
        path: join(evidDir, "c42-restart2-fresh-context-dark-ko.png"),
        animations: "disabled",
      });
    }

    const systemBtn = pageR2.getByRole("button", { name: /^(시스템|System)$/i });
    await systemBtn.click();
    await expect(systemBtn).toHaveAttribute("aria-pressed", "true");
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
    evidence.freshContextRestart2ServerRestoreAndSystem = {
      originAfterRestart2,
      distinctOrigin: originAfterRestart2 !== originAfterRestart1,
      restoredTheme: "dark",
      restoredLang: "ko",
      systemButtonPressed: true,
      systemFollowsPrefersColorScheme: true,
    };

    await pageR2.goto(`${server.url}/sessions/${encodeURIComponent(sid)}`, {
      waitUntil: "networkidle",
    });

    const beforeTab = await pageR2.evaluate(() => {
      const el = document.activeElement as HTMLElement | null;
      return {
        tag: el?.tagName ?? null,
        label: el?.getAttribute("aria-label") ?? el?.textContent?.trim().slice(0, 40) ?? "",
      };
    });
    await pageR2.keyboard.press("Tab");
    const afterTab = await pageR2.evaluate(() => {
      const el = document.activeElement as HTMLElement | null;
      const rect = el?.getBoundingClientRect();
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      return {
        tag: el?.tagName ?? null,
        label: el?.getAttribute("aria-label") ?? el?.textContent?.trim().slice(0, 40) ?? "",
        focusVisible: Boolean(el?.matches(":focus-visible")),
        x: rect ? Math.round(rect.x) : -1,
        y: rect ? Math.round(rect.y) : -1,
        w: rect ? Math.round(rect.width) : 0,
        h: rect ? Math.round(rect.height) : 0,
        inViewport: Boolean(
          rect && rect.x >= 0 && rect.y >= 0 && rect.right <= vw + 1 && rect.bottom <= vh + 1,
        ),
      };
    });
    expect(afterTab.tag).not.toBeNull();
    expect(afterTab.label !== beforeTab.label || afterTab.tag !== beforeTab.tag).toBe(true);
    expect(afterTab.focusVisible).toBe(true);
    expect(afterTab.inViewport).toBe(true);
    evidence.tabFocusBeforeAfter = { beforeTab, afterTab };

    await pageR2.evaluate(() => {
      document.documentElement.style.fontSize = "20px";
    });
    await pageR2.waitForTimeout(150);
    const largeFontOverflowX = await pageR2.evaluate(() =>
      Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
    );
    expect(largeFontOverflowX).toBe(0);

    const shortcutsBtn = (await openSidebarActions(pageR2))
      .getByRole("button", { name: /키보드 단축키|단축키|Shortcuts/i })
      .first();
    await expect(shortcutsBtn).toBeVisible();
    await shortcutsBtn.click();
    const dialog = pageR2.getByRole("dialog").first();
    await expect(dialog).toBeVisible();
    await pageR2.evaluate(
      () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
    );
    const modalWhileLargeFont = await pageR2.evaluate(() => {
      const d = document.querySelector('[role="dialog"]');
      const r = d?.getBoundingClientRect();
      return {
        rootFontSize: getComputedStyle(document.documentElement).fontSize,
        overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
        dialogInViewport: Boolean(
          r && r.width > 0 && r.height > 0 && r.left >= 0 && r.right <= window.innerWidth + 1,
        ),
      };
    });
    expect(modalWhileLargeFont.rootFontSize).toBe("20px");
    expect(modalWhileLargeFont.overflowX).toBe(0);
    expect(modalWhileLargeFont.dialogInViewport).toBe(true);
    if (evidDir) {
      await pageR2.screenshot({
        path: join(evidDir, "c42-large-font-20px-modal-after-paint.png"),
        animations: "disabled",
      });
    }
    await pageR2.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await pageR2.evaluate(() => {
      document.documentElement.style.fontSize = "";
    });
    evidence.largeFontAndModal = {
      largeFontOverflowX,
      modalWhileLargeFont,
      modalClosedAndRecovered: true,
    };

    const composer = pageR2.getByLabel(/^(Message|메시지)$/);
    await expect(composer).toBeEditable();
    await composer.fill("C42 initial turn 1");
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

    await composer.fill("C42 follow-up turn 2");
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
      .toEqual(["completed", "completed"]);

    evidence.turnsSeparated = {
      firstTurnCompleted: true,
      followUpTurnCompleted: true,
      finalTurnStatuses: ["completed", "completed"],
    };

    if (evidDir) {
      writeFileSync(join(evidDir, "c42-evidence.json"), `${JSON.stringify(evidence, null, 2)}\n`);
    }
    await ctxR2.close();
  } finally {
    await server.stop();
  }
});
