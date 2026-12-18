import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";
import { captureLayout, layoutSizes } from "./support/web-layout";

async function measureBannerLayout(page: Page, testId: string) {
  return page.evaluate((id) => {
    const el = document.querySelector(`[data-testid="${id}"]`);
    if (!el) return null;
    const rect = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    const btn = el.querySelector("button");
    const btnRect = btn ? btn.getBoundingClientRect() : null;
    const textEl = el.querySelector("span");
    const textRect = textEl ? textEl.getBoundingClientRect() : null;
    const topPad = Number.parseFloat(cs.paddingTop);
    const bottomPad = Number.parseFloat(cs.paddingBottom);
    const leftPad = Number.parseFloat(cs.paddingLeft);
    const rightPad = Number.parseFloat(cs.paddingRight);
    const wrapped = btnRect !== null && textRect !== null && btnRect.top >= textRect.bottom - 0.5;
    const overlap =
      btnRect !== null &&
      textRect !== null &&
      !wrapped &&
      textRect.right > btnRect.left + 0.5 &&
      textRect.bottom > btnRect.top + 0.5 &&
      btnRect.bottom > textRect.top + 0.5;
    const btnClipped =
      btnRect !== null &&
      (btnRect.left < rect.left - 0.5 ||
        btnRect.right > rect.right + 0.5 ||
        btnRect.top < rect.top - 0.5 ||
        btnRect.bottom > rect.bottom + 0.5);
    const textClipped =
      textRect !== null &&
      (textRect.left < rect.left - 0.5 ||
        textRect.right > rect.right + 0.5 ||
        textRect.top < rect.top - 0.5 ||
        textRect.bottom > rect.bottom + 0.5);
    return {
      viewportWidth: window.innerWidth,
      viewportHeight: window.innerHeight,
      overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
      rect: {
        left: rect.left,
        right: rect.right,
        top: rect.top,
        bottom: rect.bottom,
        width: rect.width,
        height: rect.height,
      },
      padding: { top: topPad, bottom: bottomPad, left: leftPad, right: rightPad },
      symmetricPaddingDiffPx: Math.abs(topPad - bottomPad),
      borderRadius: cs.borderRadius,
      backgroundColor: cs.backgroundColor,
      borderColor: cs.borderColor,
      color: cs.color,
      overlap,
      btnClipped,
      textClipped,
      outsideViewport: rect.right > window.innerWidth + 0.5 || rect.left < -0.5,
    };
  }, testId);
}

async function setupViewer(page: Page, server: Awaited<ReturnType<typeof startE2eServer>>) {
  const api = async <T>(path: string, data: object, method = "POST"): Promise<T> => {
    const res = await page.request.fetch(`${server.url}/api/${path}`, {
      method,
      data,
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(res.ok(), `${path}: ${res.status()}`).toBe(true);
    return (await res.json()) as T;
  };

  await api("setup/complete", {});
  await api(
    "settings",
    {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    },
    "PATCH",
  );

  const botId = "loading-preview-bot";
  await api("bots", {
    botId,
    slug: botId,
    displayName: botId,
    role: "writer",
    agentHarness: "claude",
    model: discoveredModel,
    instructionsMd: "Brief replies.",
  });

  return { api, botId };
}

async function checkNotice(page: Page, info: TestInfo, state: "expired" | "error") {
  const testId = `stored-page-${state}`;
  const card = page.getByTestId(testId);
  for (const theme of ["dark", "light"]) {
    await page.evaluate((mode) => {
      document.documentElement.classList.toggle("dark", mode === "dark");
      document.documentElement.style.colorScheme = mode;
    }, theme);
    for (const [width, height] of [
      ...layoutSizes(1440),
      ...layoutSizes(390),
      ...layoutSizes(320),
    ]) {
      await page.setViewportSize({ width, height });
      await card.scrollIntoViewIfNeeded();
      await captureLayout(card, info, `${state}-${theme}-${width}`);
      const bounds = await measureBannerLayout(page, testId);
      expect(bounds?.symmetricPaddingDiffPx).toBeLessThanOrEqual(1.5);
      expect(bounds).toMatchObject({
        overflowX: 0,
        overlap: false,
        btnClipped: false,
        textClipped: false,
        outsideViewport: false,
      });
    }
  }
}

test("Expired previews stop displaying content until a fresh version is explicitly requested", async ({
  page,
}, info) => {
  const server = await startE2eServer({ env: withClaudeDiscovery });
  try {
    const { api, botId } = await setupViewer(page, server);
    const pages = `bots/${botId}/pages`;
    const title = "Temporary report";
    const report = (body: string) => ({
      sourceKind: "page_blocks_v1",
      title,
      blocks: [{ kind: "Callout", tone: "info", title: "Delivery", body }],
    });
    await page.goto(server.launchUrl);
    const { pageId, expiresAt } = await api<{ pageId: string; expiresAt: number }>(pages, {
      ...report("Temporary body"),
      ttlSeconds: 6,
    });
    const url = `${server.url}/api/${pages}/${pageId}/bundle`;
    const statuses: number[] = [];
    page.on("response", (res) => {
      if (res.url() === url) statuses.push(res.status());
    });
    await page.goto(`${server.url}/bots`);
    await page.getByTestId(`library-row-${pageId}`).getByText(title).click();
    const viewer = page.getByTestId("bot-pages-viewer");
    const expired = page.getByTestId("stored-page-expired");
    const error = page.getByTestId("stored-page-error");
    await expect(viewer).toContainText("Temporary body");
    await expect(viewer).toHaveCount(0);
    await expect(page.getByText("Temporary body")).toHaveCount(0);
    await expect(expired).toContainText("표시 유효 시간이 지났습니다", { timeout: 2000 });
    await expect(error).toHaveCount(0);
    await checkNotice(page, info, "expired");
    expect(statuses).toEqual([200]);
    await expect.poll(() => Date.now()).toBeGreaterThan(expiresAt);
    const denied = page.waitForResponse((res) => res.url() === url);
    await expired.getByRole("button", { name: "다시 열기" }).click();
    expect(await (await denied).json()).toMatchObject({ error: { code: "page_expired" } });
    await expect(error).toContainText("410");
    await expect(viewer).toHaveCount(0);
    await expect(expired).toHaveCount(0);
    await checkNotice(page, info, "error");
    const refreshed = await api<{ expiresAt: number }>(pages, {
      ...report("New version"),
      pageId,
      ttlSeconds: 6,
    });
    await error.getByRole("button", { name: "다시 시도" }).click();
    await expect(viewer).toContainText("New version");
    await expect(page.getByText("Temporary body")).toHaveCount(0);
    await expect(error).toHaveCount(0);
    const cdp = await page.context().newCDPSession(page);
    try {
      await cdp.send("Page.setWebLifecycleState", { state: "frozen" });
      await expect.poll(() => Date.now()).toBeGreaterThan(refreshed.expiresAt);
    } finally {
      await cdp.send("Page.setWebLifecycleState", { state: "active" });
      await cdp.detach();
    }
    await expect(expired).toBeVisible({ timeout: 2000 });
    await expect(viewer).toHaveCount(0);
    await expect(page.getByText("New version")).toHaveCount(0);
    expect(statuses).toEqual([200, 410, 200]);
  } finally {
    await server.stop();
  }
});

test("Stored page viewer renders loading status with cancel control while real server bundle fetch is in flight, handles error/empty states, and passes dark/light layout bounds", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ env: withClaudeDiscovery });
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(err.message));

  try {
    const { api, botId } = await setupViewer(page, server);
    const created = await api<{ pageId: string }>(`bots/${botId}/pages`, {
      sourceKind: "page_blocks_v1",
      title: "Loading check report",
      blocks: [{ kind: "Callout", tone: "info", title: "Delivery", body: "Five confirmed" }],
    });
    const pageId = created.pageId;
    expect(pageId).toBeTruthy();

    const emptyCreated = await api<{ pageId: string }>(`bots/${botId}/pages`, {
      sourceKind: "page_blocks_v1",
      title: "Empty boundary report",
      blocks: [],
    });
    const emptyPageId = emptyCreated.pageId;
    expect(emptyPageId).toBeTruthy();

    const revokedCreated = await api<{ pageId: string }>(`bots/${botId}/pages`, {
      sourceKind: "page_blocks_v1",
      title: "Revoked error report",
      blocks: [{ kind: "Callout", tone: "info", title: "Gone", body: "Will revoke" }],
    });
    const revokedPageId = revokedCreated.pageId;
    expect(revokedPageId).toBeTruthy();

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.goto(`${server.url}/bots`, { waitUntil: "networkidle" });

    const cdp = await page.context().newCDPSession(page);
    const setLatency = (latencyMs: number) =>
      cdp.send("Network.emulateNetworkConditions", {
        offline: false,
        latency: latencyMs,
        downloadThroughput: -1,
        uploadThroughput: -1,
      });

    const row = page.getByTestId(`library-row-${pageId}`);
    const emptyRow = page.getByTestId(`library-row-${emptyPageId}`);
    const revokedRow = page.getByTestId(`library-row-${revokedPageId}`);
    const loadingCard = page.getByTestId("stored-page-loading");
    const errorCard = page.getByTestId("stored-page-error");
    const closeBtn = page.getByTestId("close-page-viewer-btn");
    const viewer = page.getByTestId("bot-pages-viewer");
    await expect(row).toBeVisible();
    await expect(emptyRow).toBeVisible();
    await expect(revokedRow).toBeVisible();

    await setLatency(10_000);
    await row.getByText("Loading check report").click();
    await expect(loadingCard).toBeVisible();
    await expect(loadingCard).toHaveAttribute("role", "status");
    await expect(loadingCard).toContainText("페이지를 불러오는 중...");
    await expect(closeBtn).toBeVisible();
    await expect(viewer).toHaveCount(0);

    const evidenceDir = process.env.AF_EVIDENCE_DIR;
    if (evidenceDir) mkdirSync(evidenceDir, { recursive: true });
    const measurements: Record<string, unknown> = {};

    for (const theme of ["dark", "light"] as const) {
      await page.evaluate((mode) => {
        document.documentElement.classList.toggle("dark", mode === "dark");
        document.documentElement.style.colorScheme = mode;
      }, theme);
      for (const [width, height] of [
        ...layoutSizes(1440),
        ...layoutSizes(390),
        ...layoutSizes(320),
      ]) {
        const vp = { name: `${width}x${height}`, width, height };
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await loadingCard.scrollIntoViewIfNeeded();
        const m = await measureBannerLayout(page, "stored-page-loading");
        expect(m, `loading measurement ${theme} ${vp.name}`).not.toBeNull();
        expect(m?.overflowX).toBe(0);
        expect(m?.overlap).toBe(false);
        expect(m?.btnClipped).toBe(false);
        expect(m?.textClipped).toBe(false);
        expect(m?.outsideViewport).toBe(false);
        expect(m?.symmetricPaddingDiffPx).toBeLessThanOrEqual(1.5);
        expect(m?.borderRadius).toBe("12px");
        measurements[`loading-${theme}-${vp.name}`] = m;
        if (evidenceDir) {
          await page.screenshot({
            path: join(evidenceDir, `loading-${theme}-${vp.name}.png`),
            animations: "disabled",
          });
        }
      }
    }
    const darkMeasure = measurements["loading-dark-1280x800"] as { backgroundColor?: string };
    const lightMeasure = measurements["loading-light-1280x800"] as { backgroundColor?: string };
    expect(darkMeasure.backgroundColor).toBeTruthy();
    expect(lightMeasure.backgroundColor).toBeTruthy();
    expect(darkMeasure.backgroundColor).not.toBe(lightMeasure.backgroundColor);

    await page.setViewportSize({ width: 1280, height: 800 });
    await closeBtn.click();
    await expect(loadingCard).toHaveCount(0);
    await expect(viewer).toHaveCount(0);
    await setLatency(0);
    await page.waitForTimeout(500);
    await expect(loadingCard).toHaveCount(0);
    await expect(viewer).toHaveCount(0);

    await setLatency(1_200);
    await row.getByText("Loading check report").click();
    await expect(loadingCard).toBeVisible();
    await expect(viewer).toHaveCount(0);

    await expect(viewer).toBeVisible({ timeout: 10_000 });
    await expect(viewer).toContainText("Five confirmed");
    await expect(loadingCard).toHaveCount(0);
    await setLatency(0);
    if (evidenceDir) {
      await viewer.scrollIntoViewIfNeeded();
      await page.screenshot({
        path: join(evidenceDir, "settled-viewer-1280x800.png"),
        animations: "disabled",
      });
    }
    await closeBtn.click();
    await expect(viewer).toHaveCount(0);

    await emptyRow.getByText("Empty boundary report").click();
    await expect(viewer).toBeVisible();
    await expect(viewer).toContainText("아직 표시할 내용이 없습니다.");
    await closeBtn.click();
    await expect(viewer).toHaveCount(0);

    await api(`bots/${botId}/pages/${revokedPageId}/revoke`, {});
    const revoked = page.waitForResponse((res) =>
      res.url().endsWith(`/pages/${revokedPageId}/bundle`),
    );
    await revokedRow.getByText("Revoked error report").click();
    expect(await (await revoked).json()).toMatchObject({ error: { code: "page_revoked" } });
    await expect(errorCard).toBeVisible();
    await expect(errorCard).toHaveAttribute("role", "alert");
    await expect(viewer).toHaveCount(0);
    await expect(loadingCard).toHaveCount(0);
    const errMeasure = await measureBannerLayout(page, "stored-page-error");
    expect(errMeasure?.overflowX).toBe(0);
    expect(errMeasure?.overlap).toBe(false);
    expect(errMeasure?.btnClipped).toBe(false);
    expect(errMeasure?.textClipped).toBe(false);
    expect(errMeasure?.symmetricPaddingDiffPx).toBeLessThanOrEqual(1.5);
    measurements["error-light-1280x800"] = errMeasure;
    if (evidenceDir) {
      await page.screenshot({
        path: join(evidenceDir, "error-banner-1280x800.png"),
        animations: "disabled",
      });
      writeFileSync(
        join(evidenceDir, "layout-measurements.json"),
        `${JSON.stringify(measurements, null, 2)}\n`,
      );
    }
    await closeBtn.click();
    await expect(errorCard).toHaveCount(0);
    expect(errors).toEqual([]);
  } finally {
    await server.stop();
  }
});
