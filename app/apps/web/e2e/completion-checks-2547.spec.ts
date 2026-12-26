import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

function makeApi(page: Page, server: E2eServer) {
  const headers = { authorization: `Bearer ${server.token}` };
  return async (method: string, path: string, data?: unknown) =>
    page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
}

let server: E2eServer;

test.describe("Completion checks (#2547) fail-closed gate on real server", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      env: (_base, e2eEnv) => ({
        ...e2eEnv,
        AFDESK_TEST: "1",
      }),
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("hides settings and results while sessions.completion_checks is disabled and allows owner DELETE revoke", async ({
    page,
  }, testInfo) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const api = makeApi(page, server);
    await page.goto(server.launchUrl);
    expect((await api("POST", "/setup/complete", {})).ok()).toBe(true);

    const createProject = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    expect(createProject.ok()).toBe(true);
    const { project } = (await createProject.json()) as { project: { id: string } };

    const getRes = await api("GET", `/projects/${project.id}/completion-checks`);
    expect(getRes.status()).toBe(503);
    const getBody = (await getRes.json()) as { error?: { code?: string } };
    expect(getBody.error?.code).toBe("capability_unavailable");

    const delRes = await api("DELETE", `/projects/${project.id}/completion-checks`);
    expect(delRes.status()).toBe(200);
    const delBody = (await delRes.json()) as {
      enabled: boolean;
      approval: { state: string; approvedHash: string | null };
    };
    expect(delBody.enabled).toBe(false);
    expect(delBody.approval.state).toBe("not_approved");
    expect(delBody.approval.approvedHash).toBeNull();

    const evidenceDir = process.env.AF_EVIDENCE_DIR?.trim() || testInfo.outputDir;
    mkdirSync(evidenceDir, { recursive: true });

    for (const theme of ["light", "dark"] as const) {
      await page.evaluate((nextTheme) => {
        window.localStorage.setItem(
          "codeden.theme",
          JSON.stringify({ state: { preference: nextTheme }, version: 0 }),
        );
      }, theme);
      for (const vp of [
        { width: 320, height: 740, label: "320" },
        { width: 1440, height: 900, label: "1440" },
      ] as const) {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await page.goto(`${server.url}/projects/${project.id}`);
        await page.evaluate((nextTheme) => {
          document.documentElement.classList.toggle("dark", nextTheme === "dark");
          document.documentElement.setAttribute("data-theme", nextTheme);
          document.documentElement.style.colorScheme = nextTheme;
        }, theme);
        const settingsBtn = page.getByTestId("project-settings-btn");
        if (await settingsBtn.isVisible().catch(() => false)) {
          await settingsBtn.click();
          await expect(page.getByTestId("project-settings-view")).toBeVisible({ timeout: 10_000 });
        }
        await expect(page.getByTestId("completion-checks-settings")).toHaveCount(0);
        const overflow = await page.evaluate(() => ({
          scrollWidth: document.documentElement.scrollWidth,
          innerWidth: window.innerWidth,
        }));
        expect(overflow.scrollWidth).toBeLessThanOrEqual(overflow.innerWidth);
        await page.screenshot({
          path: join(evidenceDir, `completion-checks-disabled-${theme}-${vp.label}.png`),
          fullPage: false,
        });
      }
    }

    expect(pageErrors).toEqual([]);
  });
});
