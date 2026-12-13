import { createServer, type Server } from "node:http";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

interface FeedState {
  mode: "available" | "current" | "error";
  latest: string;
  requests: number;
  delayMs: number;
}

function nextPatchVersion(base: string): string {
  const clean = base.trim().replace(/^v/, "").split("-")[0] ?? "0.7.14";
  const parts = clean.split(".").map((n) => Number.parseInt(n, 10) || 0);
  const major = parts[0] ?? 0;
  const minor = parts[1] ?? 7;
  const patch = (parts[2] ?? 14) + 1;
  return `${major}.${minor}.${patch}`;
}

async function startFeedServer(state: FeedState): Promise<{ server: Server; url: string }> {
  const server = createServer((_req, res) => {
    state.requests += 1;
    const reply = () => {
      if (state.mode === "error") {
        res.writeHead(500, { "content-type": "application/json" });
        res.end(JSON.stringify({ error: "feed unavailable" }));
        return;
      }
      const version = state.mode === "available" ? state.latest : CODEDEN_VERSION;
      res.writeHead(200, { "content-type": "application/json" });
      res.end(
        JSON.stringify({
          latest: version,
          notes: [
            "답장 칸에 커서를 놓으면 바깥 테두리만 강조됩니다.",
            "프로젝트를 펼쳐 대화를 바로 찾을 수 있습니다.",
          ],
        }),
      );
    };
    if (state.delayMs > 0) {
      setTimeout(reply, state.delayMs);
    } else {
      reply();
    }
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", () => resolve()));
  const address = server.address();
  if (!address || typeof address === "string") {
    throw new Error("Feed server failed to bind");
  }
  return { server, url: `http://127.0.0.1:${address.port}/updates.json` };
}

test.describe("Web update flow and reply composer (#1045)", () => {
  let srv: E2eServer;
  let feedServer: Server;
  const feedState: FeedState = {
    mode: "available",
    latest: nextPatchVersion(CODEDEN_VERSION),
    requests: 0,
    delayMs: 0,
  };

  test.beforeAll(async () => {
    const feed = await startFeedServer(feedState);
    feedServer = feed.server;
    srv = await startE2eServer({
      env: (_base, env) => ({
        ...env,
        CODEDEN_UPDATE_CHECK: "1",
        AFDESK_UPDATE_CHECK: "1",
        AFDESK_UPDATE_CHECK_URL: feed.url,
        AFDESK_INSTALL_SOURCE: "packaged",
      }),
    });
  });

  test.afterAll(async () => {
    await srv?.stop();
    await new Promise<void>((resolve) => feedServer?.close(() => resolve()));
  });

  test("verifies sidebar notice, update states, explicit refresh guide without reload, draft preservation, and composer geometry", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.request.post(`${srv.url}/api/setup/complete`, {
      headers: { authorization: `Bearer ${srv.token}` },
    });
    await page.request.patch(`${srv.url}/api/settings`, {
      headers: {
        authorization: `Bearer ${srv.token}`,
        "content-type": "application/json",
      },
      data: { appearance: { language: "ko" } },
    });
    const refreshRes = await page.request.get(`${srv.url}/api/updates?refresh=1`, {
      headers: { authorization: `Bearer ${srv.token}` },
    });
    expect(refreshRes.ok()).toBe(true);

    const addProjectRes = await page.request.post(`${srv.url}/api/projects`, {
      headers: {
        authorization: `Bearer ${srv.token}`,
        "content-type": "application/json",
      },
      data: { source: { type: "local", path: srv.repo } },
    });
    expect(addProjectRes.ok()).toBe(true);
    const projectJson = (await addProjectRes.json()) as { project: { id: string } };

    await page.goto(srv.launchUrl);
    await page.waitForSelector('[data-testid="app-sidebar"]');

    const notice = page.getByTestId("sidebar-update-notice");
    await expect(notice).toBeVisible();
    await expect(notice).toContainText(`새 버전 ${feedState.latest}`);
    await expect(page.getByTestId("update-banner")).toHaveCount(0);

    const noticeMetrics = await notice.evaluate((el) => {
      const rect = el.getBoundingClientRect();
      const cs = getComputedStyle(el);
      return {
        height: Math.round(rect.height),
        borderRadius: cs.borderRadius,
        gap: cs.gap,
      };
    });
    expect(noticeMetrics.height).toBeGreaterThanOrEqual(44);
    expect(noticeMetrics.borderRadius).toBe("12px");
    expect(noticeMetrics.gap).toBe("9px");

    await page.goto(`${srv.url}/projects/${projectJson.project.id}/new`);
    await page.waitForSelector('[data-testid="composer-box"]');

    const textarea = page.locator('[data-testid="composer-box"] textarea');
    await textarea.focus();
    await textarea.fill("첫째 줄 초안\n둘째 줄 초안\n셋째 줄 초안");

    await page.keyboard.press("Tab");
    const attachFocused = await page.evaluate(() => {
      const btn = document.querySelector('[data-testid="composer-attach-btn"]');
      if (!btn || document.activeElement !== btn) return null;
      const cs = getComputedStyle(btn);
      return {
        matchesFocusVisible: btn.matches(":focus-visible"),
        outlineStyle: cs.outlineStyle,
        outlineWidth: cs.outlineWidth,
        boxShadow: cs.boxShadow,
      };
    });
    expect(attachFocused).not.toBeNull();
    expect(attachFocused?.matchesFocusVisible).toBe(true);
    expect(attachFocused?.outlineStyle).toBe("solid");
    expect(attachFocused?.outlineWidth).toBe("2px");
    expect(attachFocused?.boxShadow ?? "none").not.toMatch(/[1-9]\d*(?:\.\d+)?px/);
    await textarea.focus();

    const beforeAttach = await page.evaluate(() => {
      const box = document.querySelector('[data-testid="composer-box"]');
      const ta = box?.querySelector("textarea");
      const attachBtn = box?.querySelector('[data-testid="composer-attach-btn"]');
      const attachSvg = attachBtn?.querySelector("svg");
      const modelChevron = box?.querySelector('[data-testid="model-picker-chevron"]');
      const modelBtn = modelChevron?.closest("button");
      const permChevron = box?.querySelector('[data-testid="autonomy-picker-chevron"]');
      const permBtn = permChevron?.closest("button");
      if (!box || !ta || !attachSvg || !modelChevron || !modelBtn || !permChevron || !permBtn) {
        return null;
      }
      const taCs = getComputedStyle(ta);
      const taRect = ta.getBoundingClientRect();
      const taTextLeft = taRect.left + Number.parseFloat(taCs.paddingLeft);
      const attachSvgLeft = attachSvg.getBoundingClientRect().left;
      const mBtn = modelBtn.getBoundingClientRect();
      const mSvg = modelChevron.getBoundingClientRect();
      const pBtn = permBtn.getBoundingClientRect();
      const pSvg = permChevron.getBoundingClientRect();
      return {
        taHeight: Math.round(taRect.height),
        taBorderTop: taCs.borderTopWidth,
        taOutlineStyle: taCs.outlineStyle,
        taTextLeft: Math.round(taTextLeft),
        attachSvgLeft: Math.round(attachSvgLeft),
        modelArrowRightGap: Math.round((mBtn.right - mSvg.right) * 10) / 10,
        modelArrowCenterDelta:
          Math.round((mBtn.top + mBtn.height / 2 - (mSvg.top + mSvg.height / 2)) * 10) / 10,
        permArrowRightGap: Math.round((pBtn.right - pSvg.right) * 10) / 10,
        permArrowCenterDelta:
          Math.round((pBtn.top + pBtn.height / 2 - (pSvg.top + pSvg.height / 2)) * 10) / 10,
      };
    });

    expect(beforeAttach).not.toBeNull();
    expect(beforeAttach?.taHeight).toBeGreaterThanOrEqual(76);
    expect(beforeAttach?.taBorderTop).toBe("0px");
    expect(beforeAttach?.taOutlineStyle).toBe("none");
    expect(beforeAttach?.taTextLeft).toBe(beforeAttach?.attachSvgLeft);
    expect(beforeAttach?.modelArrowRightGap).toBe(10);
    expect(beforeAttach?.modelArrowCenterDelta).toBe(0);
    expect(beforeAttach?.permArrowRightGap).toBe(12);
    expect(beforeAttach?.permArrowCenterDelta).toBe(0);

    const fileInput = page.locator('[data-testid="composer-box"] input[type="file"]');
    await fileInput.setInputFiles({
      name: "login.ts",
      mimeType: "text/typescript",
      buffer: Buffer.from("export const ok = true;\n"),
    });
    await expect(page.getByTestId("composer-attachment-strip")).toBeVisible();

    const afterAttach = await page.evaluate(() => {
      const box = document.querySelector('[data-testid="composer-box"]');
      const ta = box?.querySelector("textarea");
      const strip = box?.querySelector('[data-testid="composer-attachment-strip"]');
      const chip = strip?.firstElementChild;
      const attachSvg = box?.querySelector('[data-testid="composer-attach-btn"] svg');
      if (!ta || !chip || !attachSvg) return null;
      const taCs = getComputedStyle(ta);
      const taRect = ta.getBoundingClientRect();
      return {
        taHeight: Math.round(taRect.height),
        taTextLeft: Math.round(taRect.left + Number.parseFloat(taCs.paddingLeft)),
        chipLeft: Math.round(chip.getBoundingClientRect().left),
        attachSvgLeft: Math.round(attachSvg.getBoundingClientRect().left),
      };
    });
    expect(afterAttach).not.toBeNull();
    expect(afterAttach?.taHeight).toBeGreaterThanOrEqual(76);
    expect(afterAttach?.taTextLeft).toBe(afterAttach?.chipLeft);
    expect(afterAttach?.taTextLeft).toBe(afterAttach?.attachSvgLeft);

    await textarea.focus();
    await page.keyboard.press("Tab");
    const removeFocused = await page.evaluate(() => {
      const btn = document.activeElement;
      if (!btn || !(btn instanceof HTMLElement)) return null;
      const cs = getComputedStyle(btn);
      return {
        ariaLabel: btn.getAttribute("aria-label"),
        focusVisible: btn.matches(":focus-visible"),
        opacity: cs.opacity,
        outlineStyle: cs.outlineStyle,
        outlineWidth: cs.outlineWidth,
      };
    });
    expect(removeFocused?.ariaLabel).toBe("Remove login.ts");
    expect(removeFocused?.focusVisible).toBe(true);
    expect(removeFocused?.opacity).toBe("1");
    expect(removeFocused?.outlineStyle).toBe("solid");
    expect(removeFocused?.outlineWidth).toBe("2px");

    await page.evaluate(() => {
      (window as unknown as { __noReloadToken: string }).__noReloadToken = "alive";
    });

    await page.getByTestId("sidebar-update-notice").click();
    await expect(page.getByTestId("web-update-card")).toBeVisible();
    await expect(page.getByTestId("web-update-title")).toHaveText("새 버전이 있습니다");
    await expect(page.getByTestId("update-banner")).toHaveCount(0);

    await page.getByTestId("web-update-notes-details").locator("summary").click();
    await expect(page.getByTestId("web-update-notes-details")).toHaveAttribute("open", "");
    await expect(page.getByTestId("web-update-notes-list")).toContainText(
      "답장 칸에 커서를 놓으면 바깥 테두리만 강조됩니다.",
    );
    await expect(page.getByTestId("web-update-notes-list")).toContainText(
      "프로젝트를 펼쳐 대화를 바로 찾을 수 있습니다.",
    );

    await page.getByTestId("web-update-guide-btn").click();
    await expect(page.getByTestId("web-refresh-guide-dialog")).toBeVisible();
    await expect(page.getByTestId("web-refresh-guide-unsaved")).toBeVisible();
    await page.getByTestId("web-refresh-guide-confirm").click();
    await expect(page.getByTestId("web-refresh-guide-dialog")).toBeHidden();

    const tokenAfterGuide = await page.evaluate(
      () => (window as unknown as { __noReloadToken?: string }).__noReloadToken,
    );
    expect(tokenAfterGuide).toBe("alive");

    await page.getByTestId("web-update-later-btn").click();
    await expect(page.getByTestId("sidebar-update-notice")).toBeHidden();
    await expect(page.getByTestId("web-update-deferred-note")).toBeVisible();
    await page.getByTestId("web-update-later-btn").click();
    await expect(page.getByTestId("sidebar-update-notice")).toBeVisible();

    const noticeToggle = page.getByTestId("web-update-notice-toggle");
    await noticeToggle.click();
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "disabled");
    await expect(page.getByTestId("sidebar-update-notice")).toBeHidden();
    await noticeToggle.click();
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "available");
    await expect(page.getByTestId("sidebar-update-notice")).toBeVisible();

    await page.goBack();
    await expect(page.locator('[data-testid="composer-box"] textarea')).toHaveValue(
      "첫째 줄 초안\n둘째 줄 초안\n셋째 줄 초안",
    );
    await expect(page.getByTestId("composer-attachment-strip")).toContainText("login.ts");

    await page.getByTestId("sidebar-update-notice").click();
    await expect(page.getByTestId("web-update-card")).toBeVisible();

    feedState.mode = "error";
    await page.request.get(`${srv.url}/api/updates?refresh=1`, {
      headers: { authorization: `Bearer ${srv.token}` },
    });
    await page.reload();
    await page.waitForSelector('[data-testid="web-update-card"]');
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "error");
    await expect(page.getByTestId("web-update-title")).toHaveText("버전을 확인하지 못했어요");

    feedState.mode = "current";
    await page.getByTestId("web-update-check-btn").click();
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "current");
    await expect(page.getByTestId("web-update-title")).toHaveText("최신 버전입니다");
    await expect(page.getByTestId("web-update-guide-btn")).toHaveCount(0);
  });
});
