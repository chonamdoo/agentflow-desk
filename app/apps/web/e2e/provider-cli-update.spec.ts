import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;
let fakeBin = "";
let versionFile = "";
let callLogFile = "";

function writeFakeClaude(bin: string, verFile: string, logFile: string): void {
  mkdirSync(bin, { recursive: true });
  writeFileSync(verFile, "1.0.0\n");
  writeFileSync(logFile, "");
  const script = `#!/bin/sh
printf '%s\n' "$*" >> "${logFile}"
if [ "$1" = "--version" ]; then
  read -r ver < "${verFile}"
  printf '%s (Claude Code)\n' "$ver"
  exit 0
fi
if [ "$1" = "update" ]; then
  printf '2.0.0\n' > "${verFile}"
  printf 'Updated to 2.0.0\n'
  exit 0
fi
exit 0
`;
  writeFileSync(join(bin, "claude"), script, { mode: 0o755 });
}

function limitedPath(bin: string): string {
  return [bin, "/usr/bin", "/bin"].join(":");
}

test.describe("provider CLI manual update (§32)", () => {
  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      builtin: true,
      pinPath: true,
      env: (base, env) => {
        fakeBin = join(base, "fake-bin");
        versionFile = join(base, "claude-version.txt");
        callLogFile = join(base, "claude-calls.log");
        writeFakeClaude(fakeBin, versionFile, callLogFile);
        rmSync(join(base, "home", "tools.lock.json"), { force: true });
        rmSync(join(base, "af-state", "tools.lock.json"), { force: true });
        const out: NodeJS.ProcessEnv = {};
        for (const [key, value] of Object.entries(env)) {
          if (key.toLowerCase() === "path" || key === "AF_STATE_ROOT" || key === "AF_HOME") {
            continue;
          }
          out[key] = value;
        }
        return {
          ...out,
          HOME: base,
          XDG_CONFIG_HOME: join(base, "xdg-config"),
          XDG_STATE_HOME: join(base, "xdg-state"),
          PATH: limitedPath(fakeBin),
          AFDESK_ISOLATED_BIN_DIR: fakeBin,
          AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
        };
      },
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("shows CLI update button, runs manual update on click, and transitions version", async ({
    page,
  }) => {
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/setup`);
    await expect(page).toHaveURL(/\/setup$/);
    await page.locator("[data-check=claude]").getByTestId("setup-tool-toggle").click();

    const row = page.getByTestId("provider-cli-update-row-claude");
    await expect(row).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("provider-cli-current-version-claude")).toContainText("1.0.0");
    await expect(page.getByTestId("provider-cli-latest-unknown-claude")).toHaveText(
      "새 판 확인 불가",
    );

    const callsBefore = readFileSync(callLogFile, "utf8");
    expect(callsBefore).not.toContain("update");

    await page.getByTestId("provider-cli-update-btn-claude").click();
    await expect(page.getByTestId("provider-cli-confirm-install-dialog-claude")).toBeVisible();
    expect(readFileSync(callLogFile, "utf8")).not.toContain("update");
    await page.getByTestId("provider-cli-confirm-install-confirm-claude").click();

    await expect(page.getByTestId("provider-cli-outcome-badge-claude")).toHaveText("업데이트됨", {
      timeout: 30_000,
    });
    await expect(page.getByTestId("provider-cli-current-version-claude")).toContainText("2.0.0");
    await expect(page.getByTestId("provider-cli-version-transition-claude")).toContainText(
      "1.0.0 → 2.0.0",
    );

    const callsAfter = readFileSync(callLogFile, "utf8");
    expect(callsAfter.split("\n").filter((l) => l.trim() === "update")).toHaveLength(1);

    await page.setViewportSize({ width: 320, height: 720 });
    await expect
      .poll(() =>
        row.evaluate((el) => {
          const box = el.getBoundingClientRect();
          const text = el.querySelector(":scope > div")?.getBoundingClientRect();
          return box.width > 0 && box.width <= window.innerWidth && text ? text.width / box.width : 0;
        }),
      )
      .toBeGreaterThanOrEqual(0.6);

    await test.step("check the updated version in settings without another install", async () => {
      const settings = await page.context().newPage();
      await checkUpdatedSettings(settings);
    });
  });

  async function checkUpdatedSettings(page: Page) {
    const callsBefore = readFileSync(callLogFile, "utf8")
      .split("\n")
      .filter((l) => l.trim() === "update").length;

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/updates`);
    await expect(page.getByTestId("provider-cli-updates-panel")).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("provider-cli-update-row-claude")).toBeVisible({
      timeout: 30_000,
    });
    await page.goto(`${server.url}/settings/providers?tab=cli-updates`);
    await expect(page.getByTestId("provider-tab-cli-updates")).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(page.getByTestId("provider-cli-updates-panel")).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("provider-cli-update-row-claude")).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.getByTestId("provider-cli-current-version-claude")).toContainText("2.0.0");
    await expect(page.getByTestId("provider-cli-post-check-claude")).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.getByTestId("provider-cli-auto-toggle-claude")).toHaveCount(0);

    const updatesPayload = await page.evaluate(async () => {
      const res = await fetch("/api/updates");
      return res.json();
    });
    const claudeSummary = Array.isArray(updatesPayload?.cliUpdateSummary)
      ? updatesPayload.cliUpdateSummary.find(
          (item: { provider?: string }) => item.provider === "claude",
        )
      : null;
    expect(claudeSummary).toBeTruthy();
    expect(claudeSummary.currentVersion).toBe("2.0.0");
    expect(Object.keys(claudeSummary).sort()).toEqual([
      "checkedAt",
      "currentVersion",
      "displayState",
      "latestVersion",
      "provider",
    ]);

    const callsAfter = readFileSync(callLogFile, "utf8")
      .split("\n")
      .filter((l) => l.trim() === "update").length;
    expect(callsAfter).toBe(callsBefore);
  }
});
