import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

async function completeSetup(page: Page, server: Awaited<ReturnType<typeof startE2eServer>>) {
  const api = async (path: string, data?: object, method = data ? "POST" : "GET") => {
    const response = await page.request.fetch(`${server.url}/api/${path}`, {
      method,
      data,
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(response.ok(), `${path}: ${response.status()} ${await response.text()}`).toBe(true);
    return response.json();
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
}

test("desktop usage overlay opens over chat, switches tabs, keeps menus inside viewport, and closes on Esc", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await completeSetup(page, server);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);

    const startUrl = page.url();
    await page.getByTestId("sidebar-usage-btn").click();
    const overlay = page.getByTestId("usage-overlay");
    await expect(overlay).toBeVisible();
    expect(page.url()).toBe(startUrl);

    await overlay.getByTestId("usage-tab-cost").click();
    await expect(overlay.getByTestId("usage-tab-cost")).toHaveAttribute("aria-selected", "true");
    await overlay.getByTestId("usage-tab-tokens").click();
    await expect(overlay.getByTestId("usage-tab-tokens")).toHaveAttribute("aria-selected", "true");
    await overlay.getByTestId("usage-tab-limits").click();
    await expect(overlay.getByTestId("usage-tab-limits")).toHaveAttribute("aria-selected", "true");

    const hostBtn = overlay.getByTestId("usage-filter-host");
    await hostBtn.click();
    const hostMenu = overlay.getByTestId("usage-filter-host-menu");
    await expect(hostMenu).toBeVisible();
    const hostMenuBox = await hostMenu.boundingBox();
    const overlayBox = await overlay.boundingBox();
    expect(hostMenuBox).not.toBeNull();
    expect(overlayBox).not.toBeNull();
    if (hostMenuBox && overlayBox) {
      expect(hostMenuBox.x).toBeGreaterThanOrEqual(0);
      expect(hostMenuBox.x + hostMenuBox.width).toBeLessThanOrEqual(1280);
      expect(hostMenuBox.x).toBeGreaterThanOrEqual(overlayBox.x - 1);
    }

    await page.keyboard.press("Escape");
    await expect(hostMenu).toBeHidden();
    await expect(overlay).toBeVisible();

    const aiBtn = overlay.getByTestId("usage-filter-provider");
    await aiBtn.click();
    const aiMenu = overlay.getByTestId("usage-filter-provider-menu");
    await expect(aiMenu).toBeVisible();
    const aiMenuBox = await aiMenu.boundingBox();
    expect(aiMenuBox).not.toBeNull();
    if (aiMenuBox) {
      expect(aiMenuBox.x).toBeGreaterThanOrEqual(0);
      expect(aiMenuBox.x + aiMenuBox.width).toBeLessThanOrEqual(1280);
    }

    await page.keyboard.press("Escape");
    await expect(aiMenu).toBeHidden();
    await page.keyboard.press("Escape");
    await expect(overlay).toBeHidden();
    expect(page.url()).toBe(startUrl);
  } finally {
    await server.stop();
  }
});

test("mobile 390x844 usage sheet keeps AI filter menu inside viewport with zero overflow", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await completeSetup(page, server);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(server.launchUrl);

    await page.getByTestId("mobile-nav-button").click();
    await page.getByTestId("mobile-nav").getByTestId("sidebar-usage-btn").click();
    const overlay = page.getByTestId("usage-overlay");
    await expect(overlay).toBeVisible();
    await expect(overlay).toHaveAttribute("data-mobile", "true");

    await overlay.getByTestId("usage-mobile-filter-toggle").click();
    await expect(overlay.getByTestId("usage-mobile-filters")).toBeVisible();

    await overlay.getByTestId("usage-filter-provider").click();
    const aiMenu = overlay.getByTestId("usage-filter-provider-menu");
    await expect(aiMenu).toBeVisible();
    const aiBox = await aiMenu.boundingBox();
    expect(aiBox).not.toBeNull();
    if (aiBox) {
      expect(aiBox.x).toBeGreaterThanOrEqual(0);
      expect(aiBox.x + aiBox.width).toBeLessThanOrEqual(390);
    }
    const overflowX = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowX).toBeLessThanOrEqual(0);

    await page.keyboard.press("Escape");
    await overlay.getByTestId("usage-filter-host").click();
    const hostMenu = overlay.getByTestId("usage-filter-host-menu");
    await expect(hostMenu).toBeVisible();
    const hostBox = await hostMenu.boundingBox();
    expect(hostBox).not.toBeNull();
    if (hostBox) {
      expect(hostBox.x).toBeGreaterThanOrEqual(0);
      expect(hostBox.x + hostBox.width).toBeLessThanOrEqual(390);
    }
    await page.keyboard.press("Escape");

    await overlay.getByTestId("usage-tab-cost").click();
    await expect(overlay.getByTestId("usage-tab-cost")).toHaveAttribute("aria-selected", "true");
    await overlay.getByTestId("usage-tab-tokens").click();
    await expect(overlay.getByTestId("usage-tab-tokens")).toHaveAttribute("aria-selected", "true");
  } finally {
    await server.stop();
  }
});

test("landscape phone 667x375 keeps both host and AI filter menus inside viewport", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await completeSetup(page, server);
    await page.setViewportSize({ width: 667, height: 375 });
    await page.goto(server.launchUrl);

    await page.getByTestId("mobile-nav-button").click();
    await page.getByTestId("mobile-nav").getByTestId("sidebar-usage-btn").click();
    const overlay = page.getByTestId("usage-overlay");
    await expect(overlay).toBeVisible();
    await expect(overlay).toHaveAttribute("data-mobile", "true");

    await overlay.getByTestId("usage-mobile-filter-toggle").click();
    await expect(overlay.getByTestId("usage-mobile-filters")).toBeVisible();

    await overlay.getByTestId("usage-filter-host").click();
    const hostMenu = overlay.getByTestId("usage-filter-host-menu");
    await expect(hostMenu).toBeVisible();
    const hostBox = await hostMenu.boundingBox();
    expect(hostBox).not.toBeNull();
    if (hostBox) {
      expect(hostBox.x).toBeGreaterThanOrEqual(0);
      expect(hostBox.x + hostBox.width).toBeLessThanOrEqual(667);
    }

    await page.keyboard.press("Escape");
    await overlay.getByTestId("usage-filter-provider").click();
    const aiMenu = overlay.getByTestId("usage-filter-provider-menu");
    await expect(aiMenu).toBeVisible();
    const aiBox = await aiMenu.boundingBox();
    expect(aiBox).not.toBeNull();
    if (aiBox) {
      expect(aiBox.x).toBeGreaterThanOrEqual(0);
      expect(aiBox.x + aiBox.width).toBeLessThanOrEqual(667);
    }
    const overflowX = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowX).toBeLessThanOrEqual(0);
  } finally {
    await server.stop();
  }
});

test("/usage direct route mounts a single overlay and navigates cleanly without reopening", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await completeSetup(page, server);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/usage`);

    await expect(page.getByTestId("usage-overlay")).toHaveCount(1);
    await expect(page.getByTestId("usage-overlay")).toBeVisible();

    await page.getByTestId("usage-overlay").getByRole("button", { name: "어디에 썼나요" }).click();
    await expect(page).toHaveURL(/\/reports/);
    await expect(page.getByTestId("usage-overlay")).toHaveCount(0);

    await page.goto(`${server.url}/usage`);
    await expect(page.getByTestId("usage-overlay")).toHaveCount(1);
    await page.context().setOffline(true);
    await expect(page.getByTestId("host-disconnect-banner")).toHaveCount(0);
    await expect(page.getByTestId("usage-connection-notice")).toBeVisible();
    await expect(page.getByTestId("usage-connection-retry")).toBeVisible();
    await expect(page.getByTestId("usage-stale-banner")).toHaveCount(0);
    await expect(page.getByTestId("usage-refresh-btn")).toBeDisabled();
    await page.getByTestId("usage-connection-retry").click();
    await expect(page.getByTestId("usage-connection-notice")).toBeVisible();
    await page.context().setOffline(false);
    await expect(page.getByTestId("usage-connection-notice")).toHaveCount(0);
    await expect(page.getByTestId("usage-refresh-btn")).toBeEnabled();
    await page.getByTestId("usage-overlay-close").click();
    await expect(page.getByTestId("usage-overlay")).toHaveCount(0);
    await expect(page).not.toHaveURL(/\/usage/);
  } finally {
    await server.stop();
  }
});

test("BrandLogo keeps square aspect ratio in both light and dark themes", async ({ page }) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await completeSetup(page, server);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);

    for (const theme of ["light", "dark"] as const) {
      await page.evaluate((nextTheme) => {
        document.documentElement.classList.toggle("dark", nextTheme === "dark");
        document.documentElement.setAttribute("data-theme", nextTheme);
      }, theme);
      await page.evaluate(
        () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())),
      );

      const geometry = await page
        .locator('[data-slot="brand-mark"]')
        .first()
        .evaluate((el) => {
          const markRect = el.getBoundingClientRect();
          const img = el.querySelector('img[data-slot="brand-logo"]');
          const imgRect = img?.getBoundingClientRect();
          const afterStyle = getComputedStyle(el, "::after");
          const probe = document.createElement("div");
          probe.style.backgroundColor = "var(--mkl)";
          probe.style.display = "none";
          document.body.appendChild(probe);
          const expectedMkl = getComputedStyle(probe).backgroundColor;
          probe.remove();
          return {
            markW: markRect.width,
            markH: markRect.height,
            imgW: imgRect?.width ?? 0,
            imgH: imgRect?.height ?? 0,
            afterW: Number.parseFloat(afterStyle.width),
            afterH: Number.parseFloat(afterStyle.height),
            afterBg: afterStyle.backgroundColor,
            expectedMkl,
          };
        });

      expect(geometry.markW).toBeGreaterThan(0);
      expect(geometry.markW).toBeCloseTo(geometry.markH, 1);
      expect(geometry.imgW).toBeCloseTo(geometry.imgH, 1);
      expect(geometry.imgW).toBeCloseTo(geometry.markW, 1);
      expect(geometry.afterW).toBeCloseTo(geometry.markW, 1);
      expect(geometry.afterH).toBeCloseTo(geometry.markH, 1);
      expect(geometry.afterBg).toBe(geometry.expectedMkl);
      if (theme === "light") {
        expect(geometry.afterBg).not.toBe("rgba(0, 0, 0, 0)");
      }
    }

    await page.getByTestId("sidebar-tools-btn").click();
    await page.getByRole("button", { name: /사이드바 접기|Collapse sidebar/i }).click();
    const rail = page.getByTestId("app-sidebar-rail");
    await expect(rail).toBeVisible();
    const railGeometry = await rail
      .locator('[data-slot="brand-mark"]')
      .first()
      .evaluate((el) => {
        const markRect = el.getBoundingClientRect();
        const img = el.querySelector('img[data-slot="brand-logo"]');
        const imgRect = img?.getBoundingClientRect();
        const afterStyle = getComputedStyle(el, "::after");
        return {
          markW: markRect.width,
          markH: markRect.height,
          imgW: imgRect?.width ?? 0,
          imgH: imgRect?.height ?? 0,
          afterW: Number.parseFloat(afterStyle.width),
          afterH: Number.parseFloat(afterStyle.height),
        };
      });

    expect(railGeometry.markW).toBeCloseTo(22, 1);
    expect(railGeometry.markH).toBeCloseTo(22, 1);
    expect(railGeometry.imgW).toBeCloseTo(22, 1);
    expect(railGeometry.imgH).toBeCloseTo(22, 1);
    expect(railGeometry.afterW).toBeCloseTo(22, 1);
    expect(railGeometry.afterH).toBeCloseTo(22, 1);
  } finally {
    await server.stop();
  }
});
