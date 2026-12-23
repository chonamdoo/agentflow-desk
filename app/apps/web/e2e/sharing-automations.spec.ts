import { readFileSync } from "node:fs";
import { expect, type Page, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

/** The demo repo's project (created by an earlier spec, or here). */
async function projectId(page: Page): Promise<string> {
  const repo = env("CODEDEN_E2E_REPO");
  const snap = await api<{ projects: { id: string; path: string }[] }>(page, "GET", "/snapshot");
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  const found = snap.projects.find((p) => norm(p.path) === norm(repo));
  if (found) return found.id;
  const created = await api<{ project: { id: string } }>(page, "POST", "/projects", {
    source: { type: "local", path: repo },
  });
  return created.project.id;
}

// Named to run after the m1 spec, which needs a server that has not finished setup yet.
test.beforeEach(async ({ page }) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
});

let language: string | undefined;

test.beforeEach(async ({ page }) => {
  const settings = await api<{ appearance: { language: string } }>(page, "GET", "/settings");
  language = settings.appearance.language;
  await api(page, "PATCH", "/settings", { appearance: { language: "en" } });
});

test.afterEach(async ({ page }) => {
  if (language) await api(page, "PATCH", "/settings", { appearance: { language } });
});

type ThemeMode = "system" | "dark" | "light";

async function setTheme(page: Page, theme: "dark" | "light") {
  await api(page, "PATCH", "/settings", { appearance: { theme } });
  const html = page.locator("html");
  if (theme === "dark") {
    await expect(html).toHaveClass(/\bdark\b/);
  } else {
    await expect(html).not.toHaveClass(/\bdark\b/);
  }
  await expect(html).toHaveCSS("color-scheme", theme);
}

test("create an automation in the editor, export it, delete it and import it back, off", async ({
  page,
}, testInfo) => {
  const project = await projectId(page);
  const base = env("CODEDEN_E2E_URL");
  const name = `Nightly lint report ${Date.now().toString(36)}`;
  let file = "";

  await test.step("create it from scratch: schedule, prompt, read-only permissions", async () => {
    await page.goto(`${base}/projects/${project}/automations`);
    await page.getByRole("link", { name: "New automation" }).first().click();
    const editor = page.getByTestId("automation-editor");
    await editor.getByLabel("Name").fill(name);
    await expect(editor.getByTestId("schedule-summary")).toHaveText("Every weekday at 09:00");
    await editor.getByRole("combobox", { name: "How often" }).click();
    await page.getByRole("option", { name: "Daily" }).click();
    await editor.getByLabel("Time", { exact: true }).fill("02:15");
    await expect(editor.getByTestId("schedule-summary")).toHaveText("Every day at 02:15");
    await expect(editor.getByTestId("cron-preview")).toContainText("Next:");
    await editor.locator(".cm-content").click();
    await page.keyboard.type("Run the linter on ");
    await editor.getByRole("button", { name: "Insert placeholder" }).click();
    await page.getByRole("menuitem", { name: /Project name/ }).click();
    await expect(editor.locator(".cm-content")).toContainText("{{project.name}}");
    await editor
      .getByTestId("permissions-field")
      .getByRole("button", { name: /Read-only/ })
      .click();
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect(page).toHaveURL(/\/automations\/(?!new)[^/]+$/);
    await expect(page.getByText(`${name} saved, off`)).toBeVisible();
  });

  await test.step("export it as Markdown", async () => {
    const download = page.waitForEvent("download");
    await page.getByRole("button", { name: /Export/ }).click();
    await page.getByRole("menuitem", { name: "Download .md" }).click();
    const saved = await download;
    expect(saved.suggestedFilename()).toMatch(/^nightly-lint-report-.+\.md$/);
    const path = await saved.path();
    file = readFileSync(path, "utf8");
    expect(file).toContain(`name: ${name}`);
    expect(file).toContain("expression: 15 2 * * *");
    expect(file).toContain("autonomy: read_only");
    expect(file).toContain("Run the linter on {{project.name}}");
  });

  await test.step("delete it", async () => {
    await page.getByRole("button", { name: `Delete ${name}` }).click();
    await page.getByRole("button", { name: "Delete", exact: true }).click();
    await expect(page).toHaveURL(/\/automations$/);
    await expect(page.getByTestId("automation-row").filter({ hasText: name })).toHaveCount(0);
  });

  await test.step("import the file back: previewed, then listed off", async () => {
    await page.getByRole("button", { name: "Import" }).click();
    const dialog = page.getByTestId("import-dialog");
    await dialog.getByTestId("import-file-input").setInputFiles({
      name: "shared.md",
      mimeType: "text/markdown",
      buffer: Buffer.from(file),
    });
    const row = dialog.getByTestId("import-preview-row");
    await expect(row).toContainText(name);
    await expect(row).toContainText("Every day at 02:15");
    await expect(row).toContainText("Read-only");
    await dialog.getByRole("button", { name: /Import 1 of 1, off/ }).click();
    const listed = page.getByTestId("automation-row").filter({ hasText: name });
    await expect(listed).toBeVisible();
    await expect(listed.getByRole("switch")).not.toBeChecked();
    await expect(listed).toContainText("Imported");
  });

  await test.step("capture project automation list in dark and light themes", async () => {
    await expect(page.getByTestId("import-dialog")).toBeHidden();
    const exportAll = page.getByRole("button", { name: "Export all" });
    const listed = page.getByTestId("automation-row").filter({ hasText: name });
    await expect(exportAll).toBeVisible();
    await expect(listed).toBeVisible();
    const initialSettings = await api<{ appearance?: { theme?: ThemeMode } }>(
      page,
      "GET",
      "/settings",
    );
    const previousTheme: ThemeMode = initialSettings.appearance?.theme ?? "dark";
    try {
      for (const theme of ["dark", "light"] as const) {
        await setTheme(page, theme);
        await expect(exportAll).toBeVisible();
        await expect(listed).toBeVisible();
        await page.screenshot({
          path: testInfo.outputPath(`project-automations-reimported-${theme}.png`),
          fullPage: true,
        });
      }
    } finally {
      await api(page, "PATCH", "/settings", { appearance: { theme: previousTheme } });
    }
  });

  await test.step("download the project ZIP and preview the saved automation", async () => {
    const download = page.waitForEvent("download");
    await page.getByRole("button", { name: "Export all" }).click();
    const saved = await download;
    expect(saved.suggestedFilename()).toMatch(/\.zip$/);
    await page.getByRole("button", { name: "Import" }).click();
    const dialog = page.getByTestId("import-dialog");
    await dialog.getByTestId("import-file-input").setInputFiles({
      name: saved.suggestedFilename(),
      mimeType: "application/zip",
      buffer: readFileSync(await saved.path()),
    });
    const row = dialog.getByTestId("import-preview-row").filter({ hasText: name });
    await expect(row).toHaveCount(1);
    await expect(row).toContainText("Every day at 02:15");
    await expect(row).toContainText("Read-only");
    await expect(row.getByRole("checkbox")).toBeEnabled();
  });
});

test("partial project ZIP export warns with skipped count and still downloads the ZIP", async ({
  page,
}) => {
  const project = await projectId(page);
  const base = env("CODEDEN_E2E_URL");
  const suffix = Date.now().toString(36);
  const validName = `Partial export valid ${suffix}`;
  const oversizedName = `Partial export oversized ${suffix}`;
  const createdIds: string[] = [];

  try {
    const valid = await api<{ id: string }>(page, "POST", "/automations", {
      name: validName,
      enabled: false,
      source: "database",
      trigger: { type: "manual" },
      action: { type: "start_session", prompt: "Run smoke checks on {{project.name}}." },
      target: { type: "project", projectId: project },
      guards: {
        overlapPolicy: "skip-if-running",
        maxConcurrent: 1,
        maxPerDay: 1,
        quietHours: null,
        catchUpMissed: false,
      },
    });
    createdIds.push(valid.id);

    const oversized = await api<{ id: string }>(page, "POST", "/automations", {
      name: oversizedName,
      enabled: false,
      source: "database",
      trigger: { type: "manual" },
      action: { type: "start_session", prompt: "Run checks.\n".repeat(12_000) },
      target: { type: "project", projectId: project },
      guards: {
        overlapPolicy: "skip-if-running",
        maxConcurrent: 1,
        maxPerDay: 1,
        quietHours: null,
        catchUpMissed: false,
      },
    });
    createdIds.push(oversized.id);

    await page.goto(`${base}/projects/${project}/automations`);
    const exportAll = page.getByRole("button", { name: "Export all" });
    const rows = page.getByTestId("automation-row");
    await expect(exportAll).toBeVisible();
    await expect(rows.filter({ hasText: validName })).toBeVisible();
    await expect(rows.filter({ hasText: oversizedName })).toBeVisible();

    const download = page.waitForEvent("download");
    const exportResponse = page.waitForResponse(
      (res) => res.request().method() === "GET" && res.url().includes("/api/automations/export"),
    );
    await exportAll.click();

    const [saved, response] = await Promise.all([download, exportResponse]);
    expect(response.status()).toBe(200);
    const payload = (await response.json()) as {
      count: number;
      skipped?: { name: string; reason: string }[];
    };
    const skipped = payload.skipped ?? [];
    expect(payload.count).toBeGreaterThanOrEqual(1);
    expect(skipped).toEqual(
      expect.arrayContaining([{ name: oversizedName, reason: "Invalid or larger than 128 KB" }]),
    );

    expect(saved.suggestedFilename()).toMatch(/\.zip$/);
    const zipBytes = readFileSync(await saved.path());
    expect(zipBytes.byteLength).toBeGreaterThan(22);
    expect(zipBytes.subarray(0, 2).toString("utf8")).toBe("PK");
    expect(zipBytes.includes(Buffer.from(validName))).toBe(true);
    expect(zipBytes.includes(Buffer.from(oversizedName))).toBe(false);

    await expect(
      page.getByText(`Exported ${payload.count}, skipped ${skipped.length}`),
    ).toBeVisible();
    await expect(page.getByText(`${oversizedName} (Invalid or larger than 128 KB)`)).toBeVisible();
  } finally {
    for (const id of createdIds) {
      await api(page, "DELETE", `/automations/${encodeURIComponent(id)}`);
    }
  }
});
