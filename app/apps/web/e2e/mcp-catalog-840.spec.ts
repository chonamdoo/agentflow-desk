import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type LoopbackProxy, startLoopbackProxy } from "./support/loopback-proxy";
import { type E2eServer, startE2eServer } from "./support/server";

async function pairReadonlyDevice(
  serverUrl: string,
  hostToken: string,
): Promise<{ base: string; token: string }> {
  const createRes = await fetch(`${serverUrl}/api/network/mobile-pair`, {
    method: "POST",
    headers: {
      authorization: `Bearer ${hostToken}`,
      "content-type": "application/json",
    },
    body: JSON.stringify({
      scope: "mobile:readonly",
      allowLoopback: true,
    }),
  });
  expect(createRes.status).toBe(200);
  const created = (await createRes.json()) as { code: string };
  const exchangeRes = await fetch(`${serverUrl}/api/auth/pair/exchange`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      code: created.code,
      scope: "mobile:readonly",
      deviceName: "c30-840-readonly",
    }),
  });
  expect(exchangeRes.status).toBe(200);
  const exchanged = (await exchangeRes.json()) as { sessionToken: string; boundHost: string };
  return { base: `http://${exchanged.boundHost}`, token: exchanged.sessionToken };
}

interface InstallsFaultProxy {
  proxy: LoopbackProxy;
  inject: boolean;
}

async function startInstallsFaultProxy(
  server: E2eServer,
  message: string,
  proxies: LoopbackProxy[],
): Promise<InstallsFaultProxy> {
  const fault = { inject: false };
  const proxy = await startLoopbackProxy({
    target: server.url,
    onRequest: (ctx) => {
      if (!fault.inject || ctx.method !== "GET") return undefined;
      if (ctx.pathname !== "/api/mcp-marketplace/installs") return undefined;
      return {
        status: 503,
        json: { error: { code: "mcp_installs_unavailable", message } },
      };
    },
  });
  proxies.push(proxy);
  return Object.assign(fault, { proxy });
}

test("C30 (#840 / #1292): real server builtin catalog + installed row, /installs 503 preserves prior row & recovers, and 403 readonly separation across wide and 390px touch", async ({
  browser,
}) => {
  const server = await startE2eServer();
  const evidDir = process.env.AF_EVIDENCE_DIR ?? "";
  const proxies: LoopbackProxy[] = [];

  try {
    const wideFault = await startInstallsFaultProxy(
      server,
      "Injected /installs 503 test fault",
      proxies,
    );
    const touchFault = await startInstallsFaultProxy(
      server,
      "Injected touch /installs 503 test fault",
      proxies,
    );
    const measureLayout = async (
      page: import("@playwright/test").Page,
      theme: "dark" | "light",
      scrollRowIntoView = false,
    ) => {
      await page.evaluate((mode) => {
        document.documentElement.classList.toggle("dark", mode === "dark");
        document.documentElement.style.colorScheme = mode;
      }, theme);
      if (scrollRowIntoView) {
        const rowLoc = page.getByTestId("mcp-installed-row-playwright");
        await rowLoc.scrollIntoViewIfNeeded();
        await rowLoc.evaluate((el) => el.scrollIntoView({ block: "center", inline: "nearest" }));
      }
      await page.waitForTimeout(150);
      return page.evaluate(() => {
        const overflowX = document.documentElement.scrollWidth - window.innerWidth;
        const view = document.querySelector<HTMLElement>('[data-testid="mcp-marketplace-view"]');
        const errBox = document.querySelector<HTMLElement>('[data-testid="mcp-marketplace-error"]');
        const errStyle = errBox ? getComputedStyle(errBox) : null;
        const row = document.querySelector<HTMLElement>(
          '[data-testid="mcp-installed-row-playwright"]',
        );
        const infoCol = row?.firstElementChild as HTMLElement | null;
        const actionsCol = row?.lastElementChild as HTMLElement | null;
        const providers = document.querySelector<HTMLElement>(
          '[data-testid="mcp-install-providers-playwright"]',
        );
        const versionEl = providers?.previousElementSibling as HTMLElement | null;
        const rowRect = row?.getBoundingClientRect();
        const infoRect = infoCol?.getBoundingClientRect();
        const actRect = actionsCol?.getBoundingClientRect();
        return {
          overflowX,
          viewportHeight: window.innerHeight,
          viewVisible: Boolean(view && view.getBoundingClientRect().width > 0),
          errPadDiffX: errStyle
            ? Math.abs(
                Number.parseFloat(errStyle.paddingLeft) - Number.parseFloat(errStyle.paddingRight),
              )
            : 0,
          errPadDiffY: errStyle
            ? Math.abs(
                Number.parseFloat(errStyle.paddingTop) - Number.parseFloat(errStyle.paddingBottom),
              )
            : 0,
          rowTop: rowRect ? Math.round(rowRect.top * 10) / 10 : -1,
          rowBottom: rowRect ? Math.round(rowRect.bottom * 10) / 10 : -1,
          rowFullyInViewport: Boolean(
            rowRect && rowRect.top >= 0 && rowRect.bottom <= window.innerHeight,
          ),
          infoColWidth: infoRect ? Math.round(infoRect.width * 10) / 10 : 0,
          infoColClippedX: Boolean(infoCol && infoCol.scrollWidth > infoCol.clientWidth + 1),
          versionClippedX: Boolean(versionEl && versionEl.scrollWidth > versionEl.clientWidth + 1),
          providersWidth: providers
            ? Math.round(providers.getBoundingClientRect().width * 10) / 10
            : 0,
          infoActionsOverlap: Boolean(
            infoRect &&
              actRect &&
              infoRect.left < actRect.right &&
              infoRect.right > actRect.left &&
              infoRect.top < actRect.bottom &&
              infoRect.bottom > actRect.top,
          ),
          actionsStackedBelowInfo: Boolean(
            infoRect && actRect && actRect.top >= infoRect.bottom - 1,
          ),
          bodyBg: getComputedStyle(document.body).backgroundColor,
        };
      });
    };

    const wideCtx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const widePage = await wideCtx.newPage();
    await widePage.goto(wideFault.proxy.rewriteUrl(server.launchUrl), {
      waitUntil: "domcontentloaded",
    });
    await widePage.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });

    const catalogResPromise = widePage.waitForResponse(
      (res) =>
        res.url().includes("/api/mcp-marketplace/catalog") && res.request().method() === "GET",
    );
    await widePage.goto(`${wideFault.proxy.url}/agents?tab=mcp`, { waitUntil: "domcontentloaded" });
    const catalogRes = await catalogResPromise;
    expect(catalogRes.status()).toBe(200);
    const rawCatalog = (await catalogRes.json()) as {
      source: string;
      entries: { id: string }[];
    };
    expect(rawCatalog.source).toBe("builtin");

    await expect(widePage.getByTestId("mcp-marketplace-view")).toBeVisible({ timeout: 15_000 });
    await expect(widePage.getByTestId("mcp-marketplace-error")).toHaveCount(0);

    const expectedIds = ["filesystem", "github", "notion", "slack", "postgres", "playwright"];
    for (const id of expectedIds) {
      await expect(widePage.getByTestId(`mcp-card-${id}`)).toBeVisible();
    }

    await widePage.getByTestId("mcp-install-open-filesystem").click();
    await expect(widePage.getByTestId("mcp-install-drawer")).toBeVisible();
    await expect(widePage.getByTestId("mcp-cfg-rootDir")).toHaveValue("");
    await widePage.getByTestId("mcp-install-cancel-btn").click();
    await expect(widePage.getByTestId("mcp-install-drawer")).toHaveCount(0);

    await widePage.getByTestId("mcp-install-open-playwright").click();
    await expect(widePage.getByTestId("mcp-install-drawer")).toBeVisible();
    const syncCheckbox = widePage.getByTestId("mcp-sync-native-checkbox");
    if (await syncCheckbox.isChecked()) {
      await syncCheckbox.uncheck();
    }
    await widePage.getByTestId("mcp-install-preview-btn").click();
    await expect(widePage.getByTestId("mcp-authority-preview")).toContainText(
      "browser_read, browser_interact",
    );
    await widePage.getByTestId("mcp-owner-confirm-checkbox").check();
    await widePage.getByTestId("mcp-install-confirm-btn").click();
    await expect(widePage.getByTestId("mcp-install-drawer")).toHaveCount(0, { timeout: 15_000 });
    await expect(widePage.getByTestId("mcp-installed-row-playwright")).toBeVisible({
      timeout: 15_000,
    });
    await expect(widePage.getByTestId("mcp-install-id-playwright")).toHaveText("playwright");

    const readonlyDev = await pairReadonlyDevice(server.url, server.token);
    const readonlyCatalogRes = await fetch(`${readonlyDev.base}/api/mcp-marketplace/catalog`, {
      headers: { authorization: `Bearer ${readonlyDev.token}` },
    });
    expect(readonlyCatalogRes.status).toBe(200);
    const readonlyInstallsRes = await fetch(`${readonlyDev.base}/api/mcp-marketplace/installs`, {
      headers: { authorization: `Bearer ${readonlyDev.token}` },
    });
    expect(readonlyInstallsRes.status).toBe(200);
    const readonlyPreviewRes = await fetch(`${readonlyDev.base}/api/mcp-marketplace/preview`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${readonlyDev.token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({
        catalogId: "playwright",
        configValues: {},
        targetProviders: ["claude"],
        targetBotIds: [],
      }),
    });
    expect(readonlyPreviewRes.status).toBe(403);

    wideFault.inject = true;

    await widePage.getByRole("button", { name: "새로고침" }).click();
    await expect(widePage.getByTestId("mcp-marketplace-installs-error")).toContainText(
      "Injected /installs 503 test fault",
      { timeout: 15_000 },
    );
    await expect(widePage.getByTestId("mcp-marketplace-catalog-error")).toHaveCount(0);
    await expect(widePage.getByTestId("mcp-installed-row-playwright")).toBeVisible();
    await expect(widePage.getByTestId("mcp-card-github")).toBeVisible();

    const wideDarkErr = await measureLayout(widePage, "dark");
    expect(wideDarkErr.overflowX).toBeLessThanOrEqual(0);
    expect(wideDarkErr.errPadDiffX).toBeLessThanOrEqual(1.5);
    expect(wideDarkErr.errPadDiffY).toBeLessThanOrEqual(1.5);
    expect(wideDarkErr.infoColClippedX).toBe(false);
    expect(wideDarkErr.versionClippedX).toBe(false);
    expect(wideDarkErr.infoActionsOverlap).toBe(false);
    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "c30-840-wide1280-dark-installs503.png") });
    }

    const wideLightErr = await measureLayout(widePage, "light");
    expect(wideLightErr.overflowX).toBeLessThanOrEqual(0);
    expect(wideLightErr.infoColClippedX).toBe(false);
    expect(wideLightErr.versionClippedX).toBe(false);
    expect(wideLightErr.infoActionsOverlap).toBe(false);
    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "c30-840-wide1280-light-installs503.png") });
    }

    wideFault.inject = false;
    await widePage.getByRole("button", { name: "새로고침" }).click();
    await expect(widePage.getByTestId("mcp-marketplace-error")).toHaveCount(0, { timeout: 15_000 });
    await expect(widePage.getByTestId("mcp-installed-row-playwright")).toBeVisible();
    await expect(widePage.getByTestId("mcp-card-playwright")).toBeVisible();
    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "c30-840-wide1280-recovered.png") });
    }

    const touchCtx = await browser.newContext({
      viewport: { width: 390, height: 844 },
      hasTouch: true,
    });
    const touchPage = await touchCtx.newPage();
    await touchPage.goto(touchFault.proxy.rewriteUrl(server.launchUrl), {
      waitUntil: "domcontentloaded",
    });
    await touchPage.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), {
      timeout: 15_000,
    });
    await touchPage.goto(`${touchFault.proxy.url}/agents?tab=mcp`, {
      waitUntil: "domcontentloaded",
    });
    await expect(touchPage.getByTestId("mcp-marketplace-view")).toBeVisible({ timeout: 15_000 });
    await expect(touchPage.getByTestId("mcp-marketplace-error")).toHaveCount(0);
    await expect(touchPage.getByTestId("mcp-installed-row-playwright")).toBeVisible();
    for (const id of expectedIds) {
      await expect(touchPage.getByTestId(`mcp-card-${id}`)).toBeVisible();
    }

    touchFault.inject = true;
    await touchPage.getByRole("button", { name: "새로고침" }).click();
    await expect(touchPage.getByTestId("mcp-marketplace-installs-error")).toContainText(
      "Injected touch /installs 503 test fault",
      { timeout: 15_000 },
    );
    await expect(touchPage.getByTestId("mcp-marketplace-catalog-error")).toHaveCount(0);
    await expect(touchPage.getByTestId("mcp-installed-row-playwright")).toBeVisible();

    const touchDarkErr = await measureLayout(touchPage, "dark", true);
    expect(touchDarkErr.overflowX).toBeLessThanOrEqual(0);
    expect(touchDarkErr.errPadDiffX).toBeLessThanOrEqual(1.5);
    expect(touchDarkErr.errPadDiffY).toBeLessThanOrEqual(1.5);
    expect(touchDarkErr.rowTop).toBeGreaterThanOrEqual(0);
    expect(touchDarkErr.rowBottom).toBeLessThanOrEqual(touchDarkErr.viewportHeight);
    expect(touchDarkErr.rowFullyInViewport).toBe(true);
    expect(touchDarkErr.infoColWidth).toBeGreaterThanOrEqual(250);
    expect(touchDarkErr.infoColClippedX).toBe(false);
    expect(touchDarkErr.versionClippedX).toBe(false);
    expect(touchDarkErr.infoActionsOverlap).toBe(false);
    expect(touchDarkErr.actionsStackedBelowInfo).toBe(true);
    if (evidDir) {
      await touchPage.screenshot({ path: join(evidDir, "452c-touch390-dark-row-in-view.png") });
    }

    const touchLightErr = await measureLayout(touchPage, "light", true);
    expect(touchLightErr.overflowX).toBeLessThanOrEqual(0);
    expect(touchLightErr.rowTop).toBeGreaterThanOrEqual(0);
    expect(touchLightErr.rowBottom).toBeLessThanOrEqual(touchLightErr.viewportHeight);
    expect(touchLightErr.rowFullyInViewport).toBe(true);
    expect(touchLightErr.infoColWidth).toBeGreaterThanOrEqual(250);
    expect(touchLightErr.infoColClippedX).toBe(false);
    expect(touchLightErr.versionClippedX).toBe(false);
    expect(touchLightErr.infoActionsOverlap).toBe(false);
    expect(touchLightErr.actionsStackedBelowInfo).toBe(true);
    if (evidDir) {
      await touchPage.screenshot({ path: join(evidDir, "452c-touch390-light-row-in-view.png") });
    }

    touchFault.inject = false;
    await touchPage.getByRole("button", { name: "새로고침" }).tap();
    await expect(touchPage.getByTestId("mcp-marketplace-error")).toHaveCount(0, {
      timeout: 15_000,
    });
    await expect(touchPage.getByTestId("mcp-installed-row-playwright")).toBeVisible();
    const toggleBtn = touchPage.getByTestId("mcp-toggle-playwright");
    await toggleBtn.scrollIntoViewIfNeeded();
    await expect(toggleBtn).toHaveText("끄기");
    await toggleBtn.tap();
    await expect(toggleBtn).toHaveText("켜기", { timeout: 15_000 });
    await toggleBtn.tap();
    await expect(toggleBtn).toHaveText("끄기", { timeout: 15_000 });
    const touchRecoveredInView = await measureLayout(touchPage, "dark", true);
    expect(touchRecoveredInView.rowFullyInViewport).toBe(true);
    expect(touchRecoveredInView.infoColClippedX).toBe(false);
    expect(touchRecoveredInView.versionClippedX).toBe(false);
    expect(touchRecoveredInView.actionsStackedBelowInfo).toBe(true);
    if (evidDir) {
      await touchPage.screenshot({ path: join(evidDir, "c30-840-touch390-recovered.png") });
      writeFileSync(
        join(evidDir, "c30-840-evidence.json"),
        `${JSON.stringify(
          {
            realServerBuiltinCatalogStatus: 200,
            realServerCatalogSource: rawCatalog.source,
            realServerCatalogEntryIds: rawCatalog.entries.map((e) => e.id),
            realInstalledRowId: "playwright",
            playwrightPreviewActionClassesVisible: true,
            readonlyDeviceSeparation: {
              catalogStatus: readonlyCatalogRes.status,
              installsStatus: readonlyInstallsRes.status,
              previewMutateStatus: readonlyPreviewRes.status,
            },
            injectedInstalls503FaultType: "loopback_proxy_503_ui_fault_injection",
            wideInstalls503VisibleWithPriorRowPreserved: true,
            wideRecoveredAfterRefresh: true,
            touchInstalls503VisibleWithPriorRowPreserved: true,
            touchRecoveredAfterRefresh: true,
            measurements: {
              wideDarkErr,
              wideLightErr,
              touchDarkErr,
              touchLightErr,
            },
            paidModelCalls: 0,
          },
          null,
          2,
        )}\n`,
      );
    }

    await wideCtx.close();
    await touchCtx.close();
  } finally {
    await Promise.allSettled(proxies.map((proxy) => proxy.close()));
    await server.stop();
  }
});
