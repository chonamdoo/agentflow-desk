import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const buildSanitizedEnv = (_base: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv => {
  const next: NodeJS.ProcessEnv = { ...env };
  delete next.AF_BIN;
  return next;
};

async function openAddProjectDialog(
  page: import("@playwright/test").Page,
  server: E2eServer,
): Promise<import("@playwright/test").Locator> {
  await page.goto(server.launchUrl);
  await expect(page).toHaveURL(/\/setup$/);
  await page.getByRole("button", { name: /Skip setup|설정 건너뛰기/ }).click();
  await page
    .getByRole("button", { name: /Add project|프로젝트 추가/ })
    .first()
    .click();
  return page.getByRole("dialog");
}

function installProjectionWritingAfStub(server: E2eServer): void {
  const helperPath = join(server.home, "af-proj-e2e.mjs");
  const projDbPath = join(server.home, "projection.db");
  const kit = {
    action: "installed",
    version: "2.0.0",
    capabilities: ["afdesk/5"],
    differs_from_machine: false,
    digest: "a".repeat(64),
  };
  const helperSource = `import { DatabaseSync } from "node:sqlite";
const args = process.argv.slice(2);
if (args[0] === "state-root") {
  process.stdout.write(JSON.stringify({ resolved: ${JSON.stringify(server.afStateDir)} }) + "\\n");
  process.exit(0);
}
if (args[0] === "project" && args[1] === "add") {
  const projectPath = args[2];
  const projectId = "proj-demo-repo";
  const kit = ${JSON.stringify(kit)};
  const db = new DatabaseSync(${JSON.stringify(projDbPath)});
  db.exec(\`
    CREATE TABLE IF NOT EXISTS projects (id TEXT PRIMARY KEY, path TEXT NOT NULL, kit_json TEXT);
    CREATE TABLE IF NOT EXISTS runs (origin TEXT, project TEXT NOT NULL, run TEXT NOT NULL, card_state TEXT, desired TEXT, row_json TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS cards (project TEXT NOT NULL, key TEXT NOT NULL, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT);
    CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
  \`);
  db.prepare("INSERT OR REPLACE INTO projects (id, path, kit_json) VALUES (?, ?, ?)").run(
    projectId,
    projectPath,
    JSON.stringify(kit),
  );
  db.close();
  process.stdout.write(JSON.stringify({ project: { id: projectId, path: projectPath }, added: true, kit }) + "\\n");
  process.exit(0);
}
process.stdout.write(JSON.stringify({ ok: true }) + "\\n");
`;
  writeFileSync(helperPath, helperSource, "utf8");
  const script = [process.execPath, helperPath]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(server.afBin, `#!/bin/sh\nexec ${script} "$@"\n`, { mode: 0o755 });
}

test.describe("project-add tools.lock.json remediation", () => {
  test("fails closed with inline remediation when tools.lock.json is missing", async ({ page }) => {
    test.setTimeout(120_000);
    const server = await startE2eServer({ useAfStub: true, env: buildSanitizedEnv });
    try {
      const homeLockPath = join(server.home, "tools.lock.json");
      const stateLockPath = join(server.afStateDir, "tools.lock.json");
      rmSync(homeLockPath, { force: true });
      rmSync(stateLockPath, { force: true });

      const origin = new URL(server.launchUrl).origin;
      const dialog = await openAddProjectDialog(page, server);
      const folderInput = dialog.getByLabel("Folder path");
      await folderInput.fill(server.repo);
      await folderInput.press("Enter");
      await dialog.getByTestId("add-project-submit").click();

      const alert = dialog.getByTestId("project-add-remediation-alert");
      await expect(alert).toBeVisible();
      await expect(alert).toHaveAttribute("role", "alert");
      await expect(alert).toHaveAttribute("data-remediation-code", "tools_lock_missing");
      await expect(alert).toContainText("af tools resolve");
      await expect(alert).toContainText("AF_BIN");
      await expect(alert).toContainText(homeLockPath);
      await expect(dialog).toBeVisible();
      expect(page.url()).not.toMatch(/\/projects\/[^/]+\/new$/);

      const projectsBefore = await page.request.get(`${origin}/api/projects`);
      expect(projectsBefore.ok()).toBe(true);
      expect(await projectsBefore.json()).toEqual([]);
    } finally {
      await server.stop();
    }
  });

  test("succeeds and projects into snapshot when tools.lock.json is present", async ({ page }) => {
    test.setTimeout(120_000);
    const server = await startE2eServer({ useAfStub: true, env: buildSanitizedEnv });
    try {
      installProjectionWritingAfStub(server);
      const origin = new URL(server.launchUrl).origin;
      const dialog = await openAddProjectDialog(page, server);
      const folderInput = dialog.getByLabel("Folder path");
      await folderInput.fill(server.repo);
      await folderInput.press("Enter");
      await dialog.getByTestId("add-project-submit").click();

      await expect(page).toHaveURL(/\/projects\/proj-demo-repo\/new$/);
      await expect(page.getByTestId("new-session")).toBeVisible();

      const projectsAfter = await page.request.get(`${origin}/api/projects`);
      expect(projectsAfter.ok()).toBe(true);
      const list = (await projectsAfter.json()) as Array<{ id: string; path: string }>;
      expect(list.some((p) => p.id === "proj-demo-repo" && p.path === server.repo)).toBe(true);
    } finally {
      await server.stop();
    }
  });

  test("does not clip horizontally at 1440x900 or 390x844 with long folder path and tools_lock_missing alert", async ({
    page,
  }) => {
    test.setTimeout(120_000);
    const server = await startE2eServer({ useAfStub: true, env: buildSanitizedEnv });
    try {
      const homeLockPath = join(server.home, "tools.lock.json");
      const stateLockPath = join(server.afStateDir, "tools.lock.json");
      rmSync(homeLockPath, { force: true });
      rmSync(stateLockPath, { force: true });

      const deepRepoPath = join(
        server.repo,
        "packages",
        "very-long-workspace-segment-alpha",
        "nested-subproject-directory-beta",
        "codebase-gardener-integration-gamma",
      );
      mkdirSync(deepRepoPath, { recursive: true });

      await page.setViewportSize({ width: 1440, height: 900 });
      const dialog = await openAddProjectDialog(page, server);
      const folderInput = dialog.getByLabel("Folder path");
      await folderInput.fill(deepRepoPath);
      await folderInput.press("Enter");
      await dialog.getByTestId("add-project-submit").click();

      const alert = dialog.getByTestId("project-add-remediation-alert");
      await expect(alert).toBeVisible();
      await expect(alert).toHaveAttribute("data-remediation-code", "tools_lock_missing");

      await alert.locator("summary").click();
      await expect(alert.locator("pre")).toBeVisible();

      for (const theme of ["dark", "light"] as const) {
        await page.evaluate((mode) => {
          document.documentElement.classList.toggle("dark", mode === "dark");
        }, theme);
        for (const viewport of [
          { width: 1440, height: 900 },
          { width: 390, height: 844 },
        ]) {
          await page.setViewportSize(viewport);
          const metrics = await dialog.evaluate((el) => {
            const rect = el.getBoundingClientRect();
            const alertEl = el.querySelector<HTMLElement>(
              '[data-testid="project-add-remediation-alert"]',
            );
            const submitEl = el.querySelector<HTMLElement>('[data-testid="add-project-submit"]');
            const alertRect = alertEl?.getBoundingClientRect();
            const submitRect = submitEl?.getBoundingClientRect();
            const hasScrollableXAncestor = (node: HTMLElement): boolean => {
              let cur = node.parentElement;
              while (cur && cur !== el) {
                const st = getComputedStyle(cur);
                if (st.overflowX === "auto" || st.overflowX === "scroll") return true;
                cur = cur.parentElement;
              }
              return false;
            };
            const overflowing: Array<{ tag: string; rightDelta: number; scrollOverflow: number }> =
              [];
            for (const child of el.querySelectorAll<HTMLElement>("*")) {
              if (hasScrollableXAncestor(child)) continue;
              const cRect = child.getBoundingClientRect();
              if (cRect.width <= 1 || cRect.height <= 1) continue;
              const style = getComputedStyle(child);
              const isScrollableX =
                style.overflowX === "auto" ||
                style.overflowX === "scroll" ||
                child.tagName === "INPUT" ||
                style.textOverflow === "ellipsis";
              const rightDelta = Math.round((cRect.right - rect.right) * 10) / 10;
              const scrollOverflow = isScrollableX
                ? 0
                : Math.round((child.scrollWidth - child.clientWidth) * 10) / 10;
              if (rightDelta > 1 || scrollOverflow > 1) {
                overflowing.push({
                  tag: `${child.tagName.toLowerCase()}${child.dataset.testid ? `[${child.dataset.testid}]` : ""}`,
                  rightDelta,
                  scrollOverflow,
                });
              }
            }
            const alertLeftPad = alertRect ? Math.round((alertRect.left - rect.left) * 10) / 10 : 0;
            const alertRightPad = alertRect
              ? Math.round((rect.right - alertRect.right) * 10) / 10
              : 0;
            return {
              dialogWidth: Math.round(rect.width * 10) / 10,
              dialogScrollWidth: el.scrollWidth,
              dialogClientWidth: el.clientWidth,
              alertLeftPad,
              alertRightPad,
              alertRightDelta: alertRect
                ? Math.round((alertRect.right - rect.right) * 10) / 10
                : null,
              submitRightDelta: submitRect
                ? Math.round((submitRect.right - rect.right) * 10) / 10
                : null,
              overflowingCount: overflowing.length,
              overflowingSample: overflowing.slice(0, 5),
            };
          });
          expect(
            metrics.dialogScrollWidth,
            `${theme} ${viewport.width}x${viewport.height} metrics=${JSON.stringify(metrics)}`,
          ).toBeLessThanOrEqual(metrics.dialogClientWidth);
          expect(metrics.alertRightDelta).not.toBeNull();
          expect(metrics.alertRightDelta ?? 999).toBeLessThanOrEqual(0);
          expect(Math.abs(metrics.alertLeftPad - metrics.alertRightPad)).toBeLessThanOrEqual(1.5);
          expect(metrics.submitRightDelta).not.toBeNull();
          expect(metrics.submitRightDelta ?? 999).toBeLessThanOrEqual(0);
          expect(
            metrics.overflowingCount,
            `${theme} ${viewport.width}x${viewport.height} overflowing=${JSON.stringify(metrics.overflowingSample)}`,
          ).toBe(0);
        }
      }
    } finally {
      await server.stop();
    }
  });
});
