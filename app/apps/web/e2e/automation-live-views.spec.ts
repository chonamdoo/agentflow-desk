import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

const cli = (release: string) => `#!/bin/sh
case " $* " in
  *" --version "*) echo "claude 2.1.300"; exit 0 ;;
  *" auth "*) echo '{"loggedIn":true,"authMethod":"oauth","email":"auto@example.test"}'; exit 0 ;;
esac
n=0
while [ ! -f '${release}' ] && [ $n -lt 1200 ]; do sleep 0.05; n=$((n + 1)); done
echo '{"type":"result","subtype":"success","session_id":"auto","result":"done"}'
`;

test("an open automations page follows what another window creates, changes and runs", async ({
  page,
}) => {
  test.setTimeout(90_000);
  let release = "";
  const server = await startE2eServer({
    pinPath: true,
    env(base, env) {
      const dir = join(base, "auto");
      mkdirSync(dir);
      release = join(dir, "release");
      const bin = join(dir, "claude");
      writeFileSync(bin, cli(release), { mode: 0o755 });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const otherWindow = async (method: string, path: string, data?: unknown) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(response.ok(), `${method} ${path}: ${await response.text()}`).toBe(true);
      return response.json();
    };
    const model = { provider: "claude", model: discoveredModel };
    await otherWindow("PATCH", "/settings", {
      appearance: { language: "en" },
      providers: { allowlist: [{ ...model, account: "default" }], pm: model, orchestrator: model },
    });
    await otherWindow("POST", "/setup/complete", {});
    const { project } = await otherWindow("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/automations`);
    await expect(page.getByText("0 of 0 on")).toBeVisible();

    const { id } = await otherWindow("POST", "/automations", {
      name: "Nightly sweep",
      trigger: { type: "manual" },
      enabled: true,
      action: { type: "start_session", ...model, prompt: "Sweep" },
      target: { type: "project", projectId: project.id },
    });
    const list = page.getByTestId("automations-list");
    await expect(list.getByText("Nightly sweep")).toBeVisible();

    await otherWindow("PATCH", `/automations/${id}`, { name: "Weekly sweep" });
    await expect(list.getByText("Weekly sweep")).toBeVisible();

    await list.getByText("Weekly sweep").click();
    const editor = page.getByTestId("automation-editor");
    const name = editor.getByLabel("Name");
    const description = editor.getByLabel("Description");
    await expect(name).toHaveValue("Weekly sweep");
    await otherWindow("PATCH", `/automations/${id}`, { description: "From the phone" });
    await expect(description).toHaveValue("From the phone");
    await name.fill("My unsaved name");
    await editor.locator(".cm-content").click();
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.type("My unsaved prompt");
    const reread = page.waitForResponse(`${server.url}/api/automations/${id}?format=list`);
    await otherWindow("PATCH", `/automations/${id}`, { description: "Changed again" });
    expect((await (await reread).json()).automation.description).toBe("Changed again");
    await expect(name).toHaveValue("My unsaved name");
    await expect(editor.locator(".cm-content")).toHaveText("My unsaved prompt");
    const save = page.getByRole("button", { name: "Save", exact: true });
    await page.getByRole("button", { name: "Revert", exact: true }).click();
    await expect(name).toHaveValue("Weekly sweep");
    await expect(description).toHaveValue("Changed again");
    await expect(save).toBeDisabled();
    await otherWindow("PATCH", `/automations/${id}`, { description: "After revert" });
    await expect(description).toHaveValue("After revert");
    await expect(save).toBeDisabled();
    await name.fill("  Spaced name  ");
    await editor.locator(".cm-content").click();
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.type("My unsaved prompt");
    await save.click();
    await expect(name).toHaveValue("Spaced name");
    await expect(save).toBeDisabled();
    await otherWindow("PATCH", `/automations/${id}`, { name: "Weekly sweep", enabled: true });
    await expect(name).toHaveValue("Weekly sweep");
    await expect(editor.locator(".cm-content")).toHaveText("My unsaved prompt");
    await page.goto(`${server.url}/projects/${project.id}/automations`);

    await page.getByRole("tab", { name: "Runs", exact: true }).click();
    const runs = page.getByTestId("run-row");
    await expect(page.getByText("No runs yet")).toBeVisible();
    await otherWindow("POST", `/automations/${id}/run`, { projectId: project.id });
    await expect(runs).toHaveCount(1);
    await expect(runs).not.toHaveAttribute("data-status", "completed");
    writeFileSync(release, "ok");
    await expect(runs).toHaveAttribute("data-status", "completed", { timeout: 20_000 });
  } finally {
    if (release) writeFileSync(release, "ok");
    await server.stop();
  }
});

test("starter set adds new automations off, preserves enabled ones, and bot templates distinguish real schedules", async ({
  page,
}, testInfo) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ useAfStub: true });
  try {
    const api = async (method: string, path: string, data?: unknown) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(response.ok(), `${method} ${path}: ${await response.text()}`).toBe(true);
      return response.json();
    };
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    await api("POST", "/setup/complete", {});
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/automations?tab=templates`);
    const addStarterBtn = page.getByTestId("add-starter-set-btn");
    await expect(addStarterBtn).toBeVisible();
    await addStarterBtn.click();
    await expect(page.getByText(/기본 묶음 \d+개를 꺼진 상태로 추가했어요/)).toBeVisible();

    const afterFirst = (await api("GET", `/automations?projectId=${project.id}`)) as {
      automations: Array<{
        automation: { id: string; templateId: string | null; enabled: boolean };
      }>;
    };
    const templateIds = afterFirst.automations.map((entry) => entry.automation.templateId);
    expect(templateIds).toContain("security-audit");
    expect(templateIds).toContain("dependency-updates");
    expect(templateIds).not.toContain("test-coverage");
    for (const entry of afterFirst.automations) {
      expect(entry.automation.enabled).toBe(false);
    }

    const audit = afterFirst.automations.find(
      (entry) => entry.automation.templateId === "security-audit",
    );
    if (!audit) throw new Error("security-audit automation must exist");
    await api("POST", `/automations/${audit.automation.id}/enable`, {});

    await addStarterBtn.click();
    await expect(
      page.getByText(/기본 묶음이 이미 모두 들어 있어요 \(켜 둔 1개 유지\)/),
    ).toBeVisible();
    const afterReadd = (await api("GET", `/automations?projectId=${project.id}`)) as {
      automations: Array<{
        automation: { id: string; templateId: string | null; enabled: boolean };
      }>;
    };
    const auditAfter = afterReadd.automations.find(
      (entry) => entry.automation.templateId === "security-audit",
    );
    const depsAfter = afterReadd.automations.find(
      (entry) => entry.automation.templateId === "dependency-updates",
    );
    expect(auditAfter?.automation.enabled).toBe(true);
    expect(depsAfter?.automation.enabled).toBe(false);

    const shotDir = process.env.AF_B7_SCREENSHOT_DIR;
    const setTheme = async (theme: "light" | "dark") => {
      await api("PATCH", "/settings", { appearance: { language: "ko", theme } });
      await page.evaluate((nextTheme) => {
        window.localStorage.setItem(
          "codeden.theme",
          JSON.stringify({ state: { preference: nextTheme }, version: 0 }),
        );
        document.documentElement.classList.toggle("dark", nextTheme === "dark");
        document.documentElement.dataset.theme = nextTheme;
        document.documentElement.style.colorScheme = nextTheme;
      }, theme);
    };
    if (shotDir) {
      mkdirSync(shotDir, { recursive: true });
      for (const [width, height, label] of [
        [1280, 800, "1280"],
        [320, 640, "320"],
      ] as const) {
        await page.setViewportSize({ width, height });
        for (const theme of ["light", "dark"] as const) {
          await setTheme(theme);
          await expect(addStarterBtn).toBeVisible();
          await page.waitForTimeout(200);
          expect(
            await page.evaluate(
              () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
            ),
          ).toBe(true);
          await page.screenshot({
            path: join(shotDir, `5261-starter-gallery-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
      await page.setViewportSize({ width: 1280, height: 800 });
    }

    const secondRepo = join(server.userHome, "second-auto-repo");
    mkdirSync(secondRepo, { recursive: true });
    const { project: project2 } = (await api("POST", "/projects", {
      source: { type: "local", path: secondRepo },
    })) as { project: { id: string } };
    await page.goto(`${server.url}/projects/${project2.id}/automations`);
    const panelStarterBtn = page.getByTestId("panel-add-starter-set-btn");
    await expect(panelStarterBtn).toBeVisible();
    await panelStarterBtn.click();
    await expect(page.getByText(/기본 묶음 \d+개를 꺼진 상태로 추가했어요/).first()).toBeVisible();
    await expect(page.getByTestId("automations-list")).toBeVisible();

    await page.goto(`${server.url}/bots`);
    const openTemplates = page.getByTestId("open-templates-gallery-btn");
    await expect(openTemplates).toBeVisible();
    await openTemplates.click();
    await expect(page.getByTestId("bot-templates-modal")).toBeVisible();

    await page.getByTestId("template-list-item-codebase_gardener").click();
    await expect(page.getByTestId("template-scheduled-trigger-badge")).toContainText(
      "매주 월요일 오전 9시",
    );
    if (shotDir) {
      for (const [width, height, label] of [
        [1280, 800, "1280"],
        [320, 640, "320"],
      ] as const) {
        await page.setViewportSize({ width, height });
        for (const theme of ["light", "dark"] as const) {
          await setTheme(theme);
          const badge = page.getByTestId("template-scheduled-trigger-badge");
          await badge.evaluate((el) => el.scrollIntoView({ block: "center" }));
          await expect(badge).toBeVisible();
          await expect(badge).toBeInViewport();
          await page.waitForTimeout(200);
          expect(
            await page.evaluate(
              () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
            ),
          ).toBe(true);
          expect(
            await page
              .getByTestId("bot-templates-modal")
              .evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
          ).toBe(true);
          await page.screenshot({
            path: join(shotDir, `5261-bot-templates-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
      await page.setViewportSize({ width: 1280, height: 800 });
    }
    await page.setViewportSize({ width: 1280, height: 820 });
    await page.screenshot({ path: testInfo.outputPath("bot-templates-1280-dark.png") });

    await page.getByTestId("template-list-item-pr_review").click();
    await expect(page.getByTestId("template-no-schedule-badge")).toBeVisible();
    await expect(page.getByTestId("template-scheduled-trigger-badge")).toHaveCount(0);

    await api("PATCH", "/settings", { appearance: { language: "ko", theme: "light" } });
    await page.goto(`${server.url}/settings/providers`);
    await page.setViewportSize({ width: 1280, height: 820 });
    await expect(page.getByTestId("provider-accounts-index")).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath("accounts-1280-light.png") });
    await page.setViewportSize({ width: 320, height: 640 });
    await page.screenshot({ path: testInfo.outputPath("accounts-320-light.png") });

    await page.goto(`${server.url}/usage`);
    await page.setViewportSize({ width: 1280, height: 820 });
    await page.screenshot({ path: testInfo.outputPath("usage-1280-light.png") });
    await page.setViewportSize({ width: 320, height: 640 });
    await page.screenshot({ path: testInfo.outputPath("usage-320-light.png") });
  } finally {
    await server.stop();
  }
});
