import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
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
  await page.getByRole("button", { name: /Skip setup|건너뛰기/ }).click();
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
      const folderInput = dialog.getByLabel(/^(Folder path|폴더 경로)$/);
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
      const folderInput = dialog.getByLabel(/^(Folder path|폴더 경로)$/);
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

  test("keeps the project added during setup when saving fails and opens it after a retry", async ({
    page,
  }) => {
    test.setTimeout(120_000);
    const server = await startE2eServer({
      builtin: true,
      useAfStub: true,
      env: (base, env) => {
        const bin = join(base, "setup-bin");
        mkdirSync(bin, { recursive: true });
        writeFileSync(
          join(bin, "codex"),
          '#!/bin/sh\nif [ "$1" = login ]; then echo "Logged in using ChatGPT"; else echo codex-cli 0.160.0; fi\n',
          { mode: 0o755 },
        );
        return {
          ...buildSanitizedEnv(base, env),
          AFDESK_TEST: "1",
          AFDESK_ISOLATED_BIN_DIR: bin,
          AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
        };
      },
    });
    try {
      installProjectionWritingAfStub(server);
      let saves = 0;
      await page.route("**/api/setup/complete", (route) => {
        saves += 1;
        return saves === 1 ? route.abort() : route.continue();
      });
      await page.goto(server.launchUrl);
      const primary = page.getByTestId("setup-primary");
      await expect(primary).toBeEnabled({ timeout: 60_000 });
      await primary.click();
      await expect(page.getByTestId("setup-voice-list")).toBeVisible();
      await primary.click();
      await expect(page.getByTestId("setup-project")).toBeVisible();
      await primary.click();
      const dialog = page.getByRole("dialog");
      const folderInput = dialog.getByLabel(/^(Folder path|폴더 경로)$/);
      await folderInput.fill(server.repo);
      await folderInput.press("Enter");
      await dialog.getByTestId("add-project-submit").click();

      await expect(page.getByTestId("setup-save-error")).toBeVisible({ timeout: 30_000 });
      await expect(page).toHaveURL(/\/setup$/);
      await expect(page.getByTestId("setup-project")).toContainText(server.repo);
      expect(saves).toBe(1);

      await page.getByTestId("setup-save-retry").click();
      await expect(page).toHaveURL(/\/projects\/proj-demo-repo\/new$/);
      await expect(page.getByTestId("new-session")).toHaveAttribute(
        "data-project-id",
        "proj-demo-repo",
      );
      expect(saves).toBe(2);
    } finally {
      await server.stop();
    }
  });

  test("creates an empty project by name and reports an existing project on duplicate", async ({
    page,
  }) => {
    test.setTimeout(120_000);
    const server = await startE2eServer({ useAfStub: true, env: buildSanitizedEnv });
    try {
      installProjectionWritingAfStub(server);
      const origin = new URL(server.launchUrl).origin;
      const expectedPath = join(server.userHome, "AgentFlow", "empty-notes");
      const dialog = await openAddProjectDialog(page, server);
      await dialog.getByTestId("empty-project-name-input").fill("empty-notes");
      await dialog.getByTestId("create-empty-project-submit").click();

      await expect(page).toHaveURL(/\/projects\/proj-demo-repo\/new$/);
      await expect(page.getByTestId("new-session")).toBeVisible();
      expect(existsSync(join(expectedPath, ".git"))).toBe(true);

      const projectsAfter = await page.request.get(`${origin}/api/projects`);
      expect(projectsAfter.ok()).toBe(true);
      const list = (await projectsAfter.json()) as Array<{ id: string; path: string }>;
      expect(list.some((p) => p.id === "proj-demo-repo" && p.path === expectedPath)).toBe(true);

      await page
        .getByRole("button", { name: /Add project|프로젝트 추가/ })
        .first()
        .click();
      const reopen = page.getByRole("dialog");
      const nameInput = reopen.getByTestId("empty-project-name-input");
      await nameInput.fill("empty-notes");
      await reopen.getByTestId("create-empty-project-submit").click();

      const errorAlert = reopen.getByTestId("empty-project-error");
      await expect(errorAlert).toBeVisible();
      await expect(errorAlert).toHaveAttribute("data-error-code", "project_folder_exists");
      await expect(nameInput).toHaveValue("empty-notes");
      await expect(reopen.getByTestId("empty-project-open-existing")).toBeVisible();
    } finally {
      await server.stop();
    }
  });

  test("tells why an empty project failed after the dialog was closed", async ({ page }) => {
    test.setTimeout(120_000);
    const server = await startE2eServer({ useAfStub: true, env: buildSanitizedEnv });
    try {
      const started = join(server.home, "add-started");
      const release = join(server.home, "add-release");
      const root = JSON.stringify({ resolved: server.afStateDir });
      writeFileSync(
        server.afBin,
        `#!/bin/sh
if [ "$1" = "state-root" ]; then printf '%s\\n' '${root}'; exit 0; fi
if [ "$1 $2" = "project add" ]; then
  : > '${started}'
  n=0
  while [ ! -f '${release}' ] && [ $n -lt 200 ]; do sleep 0.1; n=$((n + 1)); done
  echo 'add failed' >&2
  exit 1
fi
printf '{"ok":true}\\n'
`,
        { mode: 0o755 },
      );
      const dialog = await openAddProjectDialog(page, server);
      await dialog.getByTestId("empty-project-name-input").fill("closed-notes");
      await dialog.getByTestId("create-empty-project-submit").click();
      await expect.poll(() => existsSync(started)).toBe(true);
      await page.keyboard.press("Escape");
      await expect(dialog).toBeHidden();
      writeFileSync(release, "");
      const toast = page.locator("[data-sonner-toast]").first();
      await expect(toast).toContainText(/Couldn't add the project|프로젝트를 추가하지 못했습니다/);
      await expect(toast).toContainText("add failed");
    } finally {
      await server.stop();
    }
  });
});
