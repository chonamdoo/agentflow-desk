import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

async function api<T>(server: E2eServer, page: Page, method: string, path: string, body?: unknown) {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

test("Home 1280-dark/light-general canonical geometry, draft protection, and touch tap on real af-desk-server", async ({
  browser,
}, testInfo) => {
  const server: E2eServer = await startE2eServer({ useAfStub: true });
  const attachDir = mkdtempSync(join(tmpdir(), "af-1170-attach-"));
  const attachPath = join(attachDir, "draft-note.txt");
  writeFileSync(attachPath, "draft attachment preserved across starter choices\n", "utf8");
  const outDir = join(testInfo.outputDir, "home-1170-general");
  mkdirSync(outDir, { recursive: true });

  try {
    const seedCtx = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      deviceScaleFactor: 1,
      locale: "ko-KR",
    });
    const seedPage = await seedCtx.newPage();
    await seedPage.goto(`${server.url}/auth/callback?token=${server.token}`, {
      waitUntil: "domcontentloaded",
    });
    await api(server, seedPage, "POST", "/setup/complete", {});
    await api(server, seedPage, "PATCH", "/settings", { appearance: { language: "ko" } });
    await api(server, seedPage, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await seedCtx.close();

    const coordsReport: Record<string, unknown> = {};

    for (const theme of ["dark", "light"] as const) {
      const ctx = await browser.newContext({
        viewport: { width: 1280, height: 800 },
        deviceScaleFactor: 1,
        colorScheme: theme,
        locale: "ko-KR",
      });
      const page = await ctx.newPage();
      const autoSendRequests: string[] = [];
      page.on("request", (req) => {
        if (
          req.method() === "POST" &&
          (req.url().includes("/api/sessions") ||
            req.url().includes("/messages") ||
            req.url().includes("/api/orchestration/home/project-request"))
        ) {
          autoSendRequests.push(req.url());
        }
      });

      await page.goto(`${server.url}/auth/callback?token=${server.token}`, {
        waitUntil: "domcontentloaded",
      });
      await page.evaluate((pref) => {
        localStorage.setItem(
          "agentflow.locale",
          JSON.stringify({ state: { language: "ko" }, version: 0 }),
        );
        localStorage.setItem(
          "codeden.locale",
          JSON.stringify({ state: { lang: "ko" }, version: 0 }),
        );
        localStorage.setItem(
          "codeden.theme",
          JSON.stringify({ state: { preference: pref }, version: 0 }),
        );
      }, theme);
      await page.goto(`${server.url}/`, { waitUntil: "domcontentloaded" });
      await page.evaluate(() => document.fonts.ready);

      await expect(page.getByRole("heading", { name: "무엇을 맡길까요?" })).toBeVisible();
      await expect(
        page.getByText("예시를 누르면 입력창에서 내용을 수정할 수 있어요."),
      ).toBeVisible();
      const textarea = page.locator("textarea").first();
      await expect(textarea).toHaveAttribute("placeholder", "홈 에이전트에게 요청하세요");

      const domCheck = await page.evaluate(() => {
        const rectOf = (el: Element | null) => {
          if (!el) return null;
          const r = el.getBoundingClientRect();
          return {
            x: Math.round(r.x),
            y: Math.round(r.y),
            w: Math.round(r.width),
            h: Math.round(r.height),
          };
        };
        const guide = document.querySelector(".request-guide");
        const grid = document.querySelector(".request-grid");
        const cards = [...document.querySelectorAll(".request-example")];
        const logo = document.querySelector(".request-heading > span");
        const icon = document.querySelector(".request-example > span:first-child");
        const composer = document.querySelector('[data-testid="role-chat-start"] fieldset');
        const startHeaders = document.querySelectorAll('[data-testid="role-chat-start"] > header');
        const rootCs = getComputedStyle(document.documentElement);
        const bodyCs = getComputedStyle(document.body);
        const gridCs = grid ? getComputedStyle(grid) : null;
        return {
          htmlClass: document.documentElement.className,
          bodyBg: bodyCs.backgroundColor,
          bodyColor: bodyCs.color,
          paperToken: rootCs.getPropertyValue("--paper").trim(),
          startHeaderCount: startHeaders.length,
          guideRect: rectOf(guide),
          guideWidth: guide ? Math.round(guide.getBoundingClientRect().width) : 0,
          gridRect: rectOf(grid),
          composerRect: rectOf(composer),
          logoSize: logo
            ? [
                Math.round(logo.getBoundingClientRect().width),
                Math.round(logo.getBoundingClientRect().height),
              ]
            : [0, 0],
          iconSize: icon
            ? [
                Math.round(icon.getBoundingClientRect().width),
                Math.round(icon.getBoundingClientRect().height),
              ]
            : [0, 0],
          gridGap: gridCs ? gridCs.columnGap || gridCs.gap : "",
          cardRects: cards.map((c) => {
            const r = c.getBoundingClientRect();
            return {
              x: Math.round(r.x),
              y: Math.round(r.y),
              w: Math.round(r.width),
              h: Math.round(r.height),
            };
          }),
          canonicalReference: {
            grid: { x: 365, y: 297, w: 780, h: 130 },
            cardWidth: 252,
            composer: { x: 365, y: 583, w: 780, h: 163 },
            residualDeltaNotes: [
              "sidebar lists 1 demo-repo project vs canonical 24 projects",
              "composer dock width (828px/780px) is owned by #1089 .message-dock",
              "initial #draft focus and home warning card vertical offset are tracked separately",
            ],
          },
        };
      });

      if (theme === "dark") {
        expect(domCheck.htmlClass).toContain("dark");
      } else {
        expect(domCheck.htmlClass).not.toContain("dark");
      }
      expect(domCheck.startHeaderCount).toBe(0);
      expect(domCheck.guideWidth).toBe(780);
      expect(domCheck.logoSize).toEqual([44, 44]);
      expect(domCheck.iconSize).toEqual([34, 34]);
      expect(domCheck.gridGap).toBe("12px");
      expect(domCheck.cardRects).toHaveLength(3);
      expect(domCheck.cardRects.map((c) => c.w)).toEqual([252, 252, 252]);
      expect(domCheck.cardRects[0]?.x).toBe(domCheck.guideRect?.x);
      expect((domCheck.cardRects[2]?.x ?? 0) + (domCheck.cardRects[2]?.w ?? 0)).toBe(
        (domCheck.guideRect?.x ?? 0) + 780,
      );
      expect(domCheck.cardRects[0]?.y).toBe(domCheck.cardRects[1]?.y);
      expect(domCheck.cardRects[1]?.y).toBe(domCheck.cardRects[2]?.y);

      const pngPath = join(outDir, `1280-${theme}-general.png`);
      await page.screenshot({ path: pngPath, fullPage: false });
      coordsReport[theme] = { ...domCheck, pngPath, canonicalKey: `1280-${theme}-general` };

      const rawDraft = "  초안 공백 유지  ";
      await textarea.fill(rawDraft);
      const fileInput = page.locator('input[type="file"]').first();
      await expect(fileInput).toHaveCount(1);
      await fileInput.setInputFiles(attachPath);
      await expect(page.getByText("draft-note.txt")).toBeVisible();
      await page.getByTestId("home-starter-bot").click();
      await expect(page.getByTestId("starter-overwrite-dialog")).toBeVisible();
      await expect(page.getByTestId("starter-overwrite-attachments")).toBeVisible();
      await page.getByTestId("starter-overwrite-append").click();
      const expectedAppended = `${rawDraft}\n문서와 코드를 함께 검토하려고 해. 내 봇 중 누구에게 어떤 일을 부탁하면 좋을까?`;
      await expect(textarea).toHaveValue(expectedAppended);
      await expect(page.getByText("draft-note.txt")).toBeVisible();
      const caretPos = await textarea.evaluate((el) => {
        const node = el as HTMLTextAreaElement;
        return [node.selectionStart, node.selectionEnd];
      });
      expect(caretPos).toEqual([expectedAppended.length, expectedAppended.length]);
      await page.getByTestId("starter-undo-replace").click();
      await expect(textarea).toHaveValue(rawDraft);
      await expect(page.getByText("draft-note.txt")).toBeVisible();
      expect(autoSendRequests).toEqual([]);

      await ctx.close();
    }

    writeFileSync(join(outDir, "coordinates.json"), JSON.stringify(coordsReport, null, 2), "utf8");

    const touchCtx = await browser.newContext({
      viewport: { width: 390, height: 844 },
      deviceScaleFactor: 1,
      hasTouch: true,
      isMobile: true,
      colorScheme: "dark",
      locale: "ko-KR",
    });
    const touchPage = await touchCtx.newPage();
    const touchAutoSends: string[] = [];
    touchPage.on("request", (req) => {
      if (
        req.method() === "POST" &&
        (req.url().includes("/api/sessions") ||
          req.url().includes("/messages") ||
          req.url().includes("/api/orchestration/home/project-request"))
      ) {
        touchAutoSends.push(req.url());
      }
    });
    await touchPage.goto(`${server.url}/auth/callback?token=${server.token}`, {
      waitUntil: "domcontentloaded",
    });
    await touchPage.evaluate(() => {
      localStorage.setItem(
        "agentflow.locale",
        JSON.stringify({ state: { language: "ko" }, version: 0 }),
      );
      localStorage.setItem("codeden.locale", JSON.stringify({ state: { lang: "ko" }, version: 0 }));
    });
    await touchPage.goto(`${server.url}/`, { waitUntil: "domcontentloaded" });
    const firstCard = touchPage.getByTestId("home-starter-weekly");
    const secondCard = touchPage.getByTestId("home-starter-bot");
    await expect(firstCard).toBeVisible();
    await expect(secondCard).toBeVisible();
    const firstBox = await firstCard.boundingBox();
    const secondBox = await secondCard.boundingBox();
    expect(firstBox && secondBox && secondBox.y > firstBox.y).toBe(true);

    await firstCard.tap();
    await expect(touchPage.locator("textarea").first()).toHaveValue(
      "지난주 작업을 프로젝트별로 묶고, 아직 끝나지 않은 일을 먼저 보여 줘.",
    );
    expect(touchAutoSends).toEqual([]);
    await touchCtx.close();
  } finally {
    await server.stop();
    rmSync(attachDir, { recursive: true, force: true });
  }
});
