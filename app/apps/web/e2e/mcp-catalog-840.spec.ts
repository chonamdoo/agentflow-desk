import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

async function pairReadonlyDevice(serverUrl: string, hostToken: string): Promise<string> {
  const createRes = await fetch(`${serverUrl}/api/network/pairing/create`, {
    method: "POST",
    headers: {
      authorization: `Bearer ${hostToken}`,
      "content-type": "application/json",
    },
    body: JSON.stringify({
      deviceName: "c30-840-readonly",
      clientKind: "mobile",
      permission: "readonly",
    }),
  });
  expect(createRes.status).toBe(201);
  const created = (await createRes.json()) as { pairingToken: string; qrPayload: string };
  const parsed = new URL(created.qrPayload);
  const challenge = parsed.searchParams.get("challenge") ?? "";
  const redeemRes = await fetch(`${serverUrl}/api/network/pairing/redeem`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      pairingToken: created.pairingToken,
      challenge,
      deviceName: "c30-840-readonly",
      clientKind: "mobile",
    }),
  });
  expect(redeemRes.status).toBe(201);
  const redeemed = (await redeemRes.json()) as { token: string };
  return redeemed.token;
}

test("C30 (#840 / #1292): real server builtin catalog + installed row, /installs 503 preserves prior row & recovers, and 403 readonly separation across wide and 390px touch", async ({
  browser,
}) => {
  const server = await startE2eServer();
  const evidDir = process.env.AF_EVIDENCE_DIR ?? "";

  try {
    const measureLayout = async (
      page: import("@playwright/test").Page,
      theme: "dark" | "light",
    ) => {
      await page.evaluate((mode) => {
        document.documentElement.classList.toggle("dark", mode === "dark");
        document.documentElement.style.colorScheme = mode;
      }, theme);
      await page.waitForTimeout(120);
      return page.evaluate(() => {
        const overflowX = document.documentElement.scrollWidth - window.innerWidth;
        const view = document.querySelector<HTMLElement>('[data-testid="mcp-marketplace-view"]');
        const errBox = document.querySelector<HTMLElement>('[data-testid="mcp-marketplace-error"]');
        const errStyle = errBox ? getComputedStyle(errBox) : null;
        return {
          overflowX,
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
          bodyBg: getComputedStyle(document.body).backgroundColor,
        };
      });
    };

    const wideCtx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const widePage = await wideCtx.newPage();
    await widePage.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await widePage.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });

    const catalogResPromise = widePage.waitForResponse(
      (res) =>
        res.url().includes("/api/mcp-marketplace/catalog") && res.request().method() === "GET",
    );
    await widePage.goto(`${server.url}/agents?tab=mcp`, { waitUntil: "domcontentloaded" });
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

    const readonlyToken = await pairReadonlyDevice(server.url, server.token);
    const readonlyCatalogRes = await fetch(`${server.url}/api/mcp-marketplace/catalog`, {
      headers: { authorization: `Bearer ${readonlyToken}` },
    });
    expect(readonlyCatalogRes.status).toBe(200);
    const readonlyInstallsRes = await fetch(`${server.url}/api/mcp-marketplace/installs`, {
      headers: { authorization: `Bearer ${readonlyToken}` },
    });
    expect(readonlyInstallsRes.status).toBe(200);
    const readonlyPreviewRes = await fetch(`${server.url}/api/mcp-marketplace/preview`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${readonlyToken}`,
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

    let injectInstalls503 = true;
    await widePage.route("**/api/mcp-marketplace/installs", async (route) => {
      if (injectInstalls503 && route.request().method() === "GET") {
        await route.fulfill({
          status: 503,
          contentType: "application/json",
          body: JSON.stringify({
            error: {
              code: "mcp_installs_unavailable",
              message: "Injected /installs 503 test fault",
            },
          }),
        });
        return;
      }
      await route.continue();
    });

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
    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "c30-840-wide1280-dark-installs503.png") });
    }

    const wideLightErr = await measureLayout(widePage, "light");
    expect(wideLightErr.overflowX).toBeLessThanOrEqual(0);
    if (evidDir) {
      await widePage.screenshot({ path: join(evidDir, "c30-840-wide1280-light-installs503.png") });
    }

    injectInstalls503 = false;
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
    await touchPage.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await touchPage.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), {
      timeout: 15_000,
    });
    await touchPage.goto(`${server.url}/agents?tab=mcp`, { waitUntil: "domcontentloaded" });
    await expect(touchPage.getByTestId("mcp-marketplace-view")).toBeVisible({ timeout: 15_000 });
    await expect(touchPage.getByTestId("mcp-marketplace-error")).toHaveCount(0);
    await expect(touchPage.getByTestId("mcp-installed-row-playwright")).toBeVisible();
    for (const id of expectedIds) {
      await expect(touchPage.getByTestId(`mcp-card-${id}`)).toBeVisible();
    }

    let touchInject503 = true;
    await touchPage.route("**/api/mcp-marketplace/installs", async (route) => {
      if (touchInject503 && route.request().method() === "GET") {
        await route.fulfill({
          status: 503,
          contentType: "application/json",
          body: JSON.stringify({
            error: {
              code: "mcp_installs_unavailable",
              message: "Injected touch /installs 503 test fault",
            },
          }),
        });
        return;
      }
      await route.continue();
    });
    await touchPage.getByRole("button", { name: "새로고침" }).click();
    await expect(touchPage.getByTestId("mcp-marketplace-installs-error")).toContainText(
      "Injected touch /installs 503 test fault",
      { timeout: 15_000 },
    );
    await expect(touchPage.getByTestId("mcp-marketplace-catalog-error")).toHaveCount(0);
    await expect(touchPage.getByTestId("mcp-installed-row-playwright")).toBeVisible();

    const touchDarkErr = await measureLayout(touchPage, "dark");
    expect(touchDarkErr.overflowX).toBeLessThanOrEqual(0);
    expect(touchDarkErr.errPadDiffX).toBeLessThanOrEqual(1.5);
    expect(touchDarkErr.errPadDiffY).toBeLessThanOrEqual(1.5);
    if (evidDir) {
      await touchPage.screenshot({ path: join(evidDir, "c30-840-touch390-dark-installs503.png") });
    }

    const touchLightErr = await measureLayout(touchPage, "light");
    expect(touchLightErr.overflowX).toBeLessThanOrEqual(0);
    if (evidDir) {
      await touchPage.screenshot({ path: join(evidDir, "c30-840-touch390-light-installs503.png") });
    }

    touchInject503 = false;
    await touchPage.getByRole("button", { name: "새로고침" }).click();
    await expect(touchPage.getByTestId("mcp-marketplace-error")).toHaveCount(0, {
      timeout: 15_000,
    });
    await expect(touchPage.getByTestId("mcp-installed-row-playwright")).toBeVisible();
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
            injectedInstalls503FaultType: "playwright_route_fulfill_503_ui_fault_injection",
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
    await server.stop();
  }
});
