import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Settings } from "@codeden/contracts";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { discoveredModel } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";

const DISCOVERED_DISPLAY_NAME = "Discovered Claude";

const AUTO_ROLE = {
  provider: "auto",
  model: null,
  effort: null,
} as const;

const RESET_PM_CHOICE = /프로젝트 기본 설정 따르기|Use default project manager model/;

type RawSettings = {
  providers?: {
    orchestrator?: unknown;
    pm?: unknown;
    projects?: Record<string, { pm?: unknown }>;
  };
};

type SetupStatusResponse = {
  checks: Array<{
    id: string;
    installed: boolean;
    loggedIn: boolean | null;
    state: string;
  }>;
};

type RefreshModelsResponse = {
  id: string;
  models: Array<{
    id: string;
    label: string;
    efforts: string[];
  }>;
  status: string;
  error: string | null;
  fetchedAt: string | null;
};

function writeFakeClaudeCli(binDir: string, displayName: string): string {
  mkdirSync(binDir, { recursive: true });
  const claudePath = join(binDir, "claude");
  const discoveryResponse = JSON.stringify({
    type: "control_response",
    response: {
      subtype: "success",
      request_id: "req_1",
      response: {
        models: [
          {
            value: discoveredModel,
            displayName,
            supportedEffortLevels: ["high", "max"],
          },
        ],
      },
    },
  });
  writeFileSync(
    claudePath,
    [
      "#!/bin/sh",
      'if [ "$1" = "--version" ]; then',
      "  echo '2.1.300 (Claude Code)'",
      "  exit 0",
      "fi",
      'if [ "$1" = "auth" ]; then',
      `  echo '{"loggedIn":true,"authMethod":"oauth","email":"e2e@example.invalid"}'`,
      "  exit 0",
      "fi",
      "read -r line",
      `echo '${discoveryResponse}'`,
      "",
    ].join("\n"),
    { mode: 0o755 },
  );
  return claudePath;
}

function isolatedProviderEnv(
  base: string,
  env: NodeJS.ProcessEnv,
  displayName: string,
): NodeJS.ProcessEnv {
  const fakeBin = join(base, "fake-bin");
  const claudeBin = writeFakeClaudeCli(fakeBin, displayName);
  const out: NodeJS.ProcessEnv = {};
  for (const [key, value] of Object.entries(env)) {
    const lower = key.toLowerCase();
    if (
      lower === "path" ||
      key === "AF_STATE_ROOT" ||
      key === "AF_HOME" ||
      key === "AFDESK_DISABLE_LIVE_MODEL_DISCOVERY"
    ) {
      continue;
    }
    out[key] = value;
  }
  return {
    ...out,
    PATH: [fakeBin, "/usr/bin", "/bin"].join(":"),
    AFDESK_ISOLATED_BIN_DIR: fakeBin,
    AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
    AFDESK_TEST_DISCOVERY_BIN_CLAUDE: claudeBin,
    AFDESK_TEST_DISCOVERY_BIN_CODEX: join(base, "absent"),
    AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "absent"),
  };
}

async function api<T>(
  server: E2eServer,
  page: Page,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

async function readSettings(server: E2eServer, page: Page) {
  const raw = await api<RawSettings>(server, page, "GET", "/settings");
  return { raw, normalized: Settings.parse(raw) };
}

async function readSnapshotSettings(server: E2eServer, page: Page) {
  const snap = await api<{ settings: RawSettings }>(server, page, "GET", "/snapshot");
  return Settings.parse(snap.settings);
}

function modelButton(page: Page): Locator {
  return page.locator('.message-tools button[data-composer-picker="model"]');
}

async function expectModelControl(page: Page): Promise<Locator> {
  await expect(page.locator('.message-tools a[href="/settings/providers"]')).toHaveCount(0);
  const button = modelButton(page);
  await expect(button).toHaveCount(1);
  await expect(button).toBeVisible();
  return button;
}

async function waitForSettingsPatch(page: Page, serverUrl: string, trigger: () => Promise<void>) {
  const [response] = await Promise.all([
    page.waitForResponse((res) => {
      const endpoint = new URL(res.url());
      return (
        endpoint.origin === new URL(serverUrl).origin &&
        endpoint.pathname === "/api/settings" &&
        res.request().method() === "PATCH"
      );
    }),
    trigger(),
  ]);
  expect(response.status()).toBeGreaterThanOrEqual(200);
  expect(response.status()).toBeLessThan(300);
  return response.request().postDataJSON() as Record<string, unknown>;
}

async function createLocalProject(
  server: E2eServer,
  page: Page,
  path: string,
  name: string,
): Promise<{ id: string; name: string }> {
  const res = await api<{ id?: string; project?: { id: string; name: string } }>(
    server,
    page,
    "POST",
    "/projects",
    {
      name,
      source: { type: "local", path },
    },
  );
  const id = res.project?.id ?? res.id;
  if (!id) throw new Error(`Expected project id for ${name}`);
  return { id, name: res.project?.name ?? name };
}

async function openModelPicker(page: Page, openWithKeyboard = false): Promise<Locator> {
  const beforePath = new URL(page.url()).pathname;
  const button = await expectModelControl(page);
  if (openWithKeyboard) {
    await button.focus();
    await page.keyboard.press("Enter");
  } else {
    await button.click();
  }
  const picker = page.getByTestId("model-picker");
  await expect(picker).toBeVisible();
  expect(new URL(page.url()).pathname).toBe(beforePath);
  return picker;
}

async function ensureClaudeReady(server: E2eServer, page: Page) {
  const status = await api<SetupStatusResponse>(server, page, "GET", "/setup/status?refresh=1");
  expect(status.checks.find((check) => check.id === "claude")).toMatchObject({
    id: "claude",
    installed: true,
    loggedIn: true,
    state: "ok",
  });

  const refreshed = await api<RefreshModelsResponse>(
    server,
    page,
    "POST",
    "/providers/claude/refresh-models",
    {},
  );
  expect(refreshed.id).toBe("claude");
  expect(refreshed.models).toContainEqual(
    expect.objectContaining({
      id: discoveredModel,
      label: DISCOVERED_DISPLAY_NAME,
      efforts: expect.arrayContaining(["high", "max"]),
    }),
  );
}

async function chooseDiscoveredModel(
  page: Page,
  serverUrl: string,
  effort: "high" | "max",
  openWithKeyboard = false,
) {
  const picker = await openModelPicker(page, openWithKeyboard);
  await expect(picker.locator("[data-picker-notice]")).toHaveCount(0);
  const search = picker.getByRole("combobox", { name: "Models" });
  await expect(search).toBeVisible();
  if (openWithKeyboard) {
    await expect(search).toBeFocused();
  }
  await search.fill(DISCOVERED_DISPLAY_NAME);
  const option = picker.getByRole("option", { name: /Discovered Claude/ });
  await expect(option).toBeVisible();

  const modelPatch = await waitForSettingsPatch(page, serverUrl, async () => {
    if (openWithKeyboard) {
      await search.press("Enter");
    } else {
      await option.click();
    }
  });

  const effortOption = picker.locator(`[data-effort="${effort}"]`);
  await expect(effortOption).toBeVisible();
  const effortPatch = await waitForSettingsPatch(page, serverUrl, async () => {
    await effortOption.click();
  });
  await expect(picker).toBeHidden();
  return { modelPatch, effortPatch };
}

async function clearProjectPmOverride(page: Page, serverUrl: string) {
  const picker = await openModelPicker(page);
  const resetChoice = picker.getByRole("menuitemradio", { name: RESET_PM_CHOICE });
  await expect(resetChoice).toHaveAttribute("aria-checked", "false");
  const clearPatch = await waitForSettingsPatch(page, serverUrl, async () => {
    await resetChoice.click();
  });
  await expect(picker).toBeHidden();
  return clearPatch;
}

async function withRoleModelEnv(
  prefix: string,
  run: (ctx: { server: E2eServer; secondProjectDir: string }) => Promise<void>,
) {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => isolatedProviderEnv(base, env, DISCOVERED_DISPLAY_NAME),
  });
  const extraRoot = mkdtempSync(join(tmpdir(), prefix));
  const secondProjectDir = join(extraRoot, "second-project");
  mkdirSync(secondProjectDir, { recursive: true });
  writeFileSync(join(secondProjectDir, "README.md"), "# Second Project\n", "utf8");

  try {
    await run({ server, secondProjectDir });
  } finally {
    rmSync(extraRoot, { recursive: true, force: true });
    await server.stop();
  }
}

test("#2241 role composer persists home orchestrator and scoped project PM model choices", async ({
  page,
}) => {
  await withRoleModelEnv("afdesk-2241-e2e-", async ({ server, secondProjectDir }) => {
    await api(server, page, "POST", "/setup/complete", {});
    await api(server, page, "PATCH", "/settings", { appearance: { language: "ko" } });
    await ensureClaudeReady(server, page);

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/home`);

    await test.step("fresh empty home uses unset orchestrator baseline with real model trigger", async () => {
      const model = await expectModelControl(page);
      await expect(model).toHaveAccessibleName(/기본 모델|Auto/);
      const { raw, normalized } = await readSettings(server, page);
      expect(raw.providers?.orchestrator).toBeUndefined();
      expect(raw.providers?.pm).toBeUndefined();
      expect(Object.keys(raw.providers?.projects ?? {})).toEqual([]);
      expect(normalized.providers.orchestrator).toEqual(AUTO_ROLE);
      expect(normalized.providers.pm).toEqual(AUTO_ROLE);
      expect(normalized.providers.projects).toEqual({});
    });

    await test.step("choosing discovered model on home persists via PATCH and survives restart", async () => {
      const { modelPatch, effortPatch } = await chooseDiscoveredModel(
        page,
        server.url,
        "max",
        true,
      );
      expect(modelPatch).toEqual({
        providers: {
          orchestrator: {
            provider: "claude",
            model: discoveredModel,
            effort: null,
          },
        },
      });
      expect(effortPatch).toEqual({
        providers: {
          orchestrator: {
            provider: "claude",
            model: discoveredModel,
            effort: "max",
          },
        },
      });

      const model = modelButton(page);
      await expect(model).toHaveAccessibleName(/Discovered Claude/);
      await expect(model).toHaveAccessibleName(/최대|Max/);

      const { raw, normalized } = await readSettings(server, page);
      expect(raw.providers?.orchestrator).toEqual({
        provider: "claude",
        model: discoveredModel,
        effort: "max",
      });
      expect(raw.providers?.pm).toBeUndefined();
      expect(Object.keys(raw.providers?.projects ?? {})).toEqual([]);
      expect(normalized.providers.pm).toEqual(AUTO_ROLE);

      const snap = await readSnapshotSettings(server, page);
      expect(snap.providers.orchestrator).toEqual({
        provider: "claude",
        model: discoveredModel,
        effort: "max",
      });

      await server.restart();
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/home`);

      const restartedModel = await expectModelControl(page);
      await expect(restartedModel).toHaveAccessibleName(/Discovered Claude/);
      await expect(restartedModel).toHaveAccessibleName(/최대|Max/);

      const afterRestart = await readSettings(server, page);
      expect(afterRestart.raw.providers?.orchestrator).toEqual({
        provider: "claude",
        model: discoveredModel,
        effort: "max",
      });
    });

    await test.step("project PM override scopes only to that project and clears cleanly via UI", async () => {
      const projectA = await createLocalProject(server, page, server.repo, "Alpha Project");
      const projectB = await createLocalProject(server, page, secondProjectDir, "Beta Project");

      await page.goto(`${server.url}/projects/${projectA.id}`);
      const model = await expectModelControl(page);
      await expect(model).toHaveAccessibleName(/기본 모델|Auto/);

      const { modelPatch, effortPatch } = await chooseDiscoveredModel(page, server.url, "high");
      expect(modelPatch).toEqual({
        providers: {
          projects: {
            [projectA.id]: {
              pm: {
                provider: "claude",
                model: discoveredModel,
                effort: null,
              },
            },
          },
        },
      });
      expect(effortPatch).toEqual({
        providers: {
          projects: {
            [projectA.id]: {
              pm: {
                provider: "claude",
                model: discoveredModel,
                effort: "high",
              },
            },
          },
        },
      });
      await expect(model).toHaveAccessibleName(/Discovered Claude/);
      await expect(model).toHaveAccessibleName(/높음|High/);

      const afterOverride = await readSettings(server, page);
      expect(afterOverride.raw.providers?.projects?.[projectA.id]?.pm).toMatchObject({
        provider: "claude",
        model: discoveredModel,
        effort: "high",
      });
      expect(afterOverride.raw.providers?.projects?.[projectB.id]).toBeUndefined();
      expect(afterOverride.raw.providers?.pm).toBeUndefined();
      expect(afterOverride.normalized.providers.pm).toEqual(AUTO_ROLE);
      expect(afterOverride.raw.providers?.orchestrator).toEqual({
        provider: "claude",
        model: discoveredModel,
        effort: "max",
      });

      await page.goto(`${server.url}/projects/${projectB.id}`);
      const projectBModel = await expectModelControl(page);
      await expect(projectBModel).toHaveAccessibleName(/기본 모델|Auto/);
      await expect(projectBModel).not.toHaveAccessibleName(/Discovered Claude/);

      await page.goto(`${server.url}/projects/${projectA.id}/pm`);
      await expect(await expectModelControl(page)).toHaveAccessibleName(/Discovered Claude/);

      await page.goto(`${server.url}/projects/${projectA.id}`);
      await page.reload();
      await expect(await expectModelControl(page)).toHaveAccessibleName(/Discovered Claude/);

      const clearPatch = await clearProjectPmOverride(page, server.url);
      expect(clearPatch).toEqual({
        providers: {
          projects: {
            [projectA.id]: {
              pm: null,
            },
          },
        },
      });

      await page.reload();
      await expect(await expectModelControl(page)).toHaveAccessibleName(/기본 모델|Auto/);

      const afterClear = await readSettings(server, page);
      expect(afterClear.raw.providers?.projects?.[projectA.id]?.pm).toBeUndefined();
      expect(afterClear.raw.providers?.pm).toBeUndefined();
      expect(afterClear.normalized.providers.pm).toEqual(AUTO_ROLE);
      expect(afterClear.raw.providers?.orchestrator).toEqual({
        provider: "claude",
        model: discoveredModel,
        effort: "max",
      });

      const snapAfterClear = await readSnapshotSettings(server, page);
      expect(snapAfterClear.providers.projects[projectA.id]?.pm).toBeUndefined();
      expect(snapAfterClear.providers.orchestrator).toEqual({
        provider: "claude",
        model: discoveredModel,
        effort: "max",
      });
    });
  });
});

test("#2241 role composer catches disconnected trigger, spurious writes, and cross-scope leaks", async ({
  page,
}) => {
  await withRoleModelEnv("afdesk-2241-guard-e2e-", async ({ server, secondProjectDir }) => {
    await api(server, page, "POST", "/setup/complete", {});
    await api(server, page, "PATCH", "/settings", {
      appearance: { language: "ko" },
      providers: {
        pm: {
          provider: "claude",
          model: discoveredModel,
          effort: "high",
        },
      },
    });
    await ensureClaudeReady(server, page);

    const projectA = await createLocalProject(server, page, server.repo, "Guard Alpha");
    const projectB = await createLocalProject(server, page, secondProjectDir, "Guard Beta");

    const patchPayloads: unknown[] = [];
    page.on("request", (req) => {
      if (req.method() !== "PATCH") return;
      const endpoint = new URL(req.url());
      if (endpoint.origin === new URL(server.url).origin && endpoint.pathname === "/api/settings") {
        patchPayloads.push(req.postDataJSON());
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/home`);

    const homeModel = await expectModelControl(page);
    await expect(homeModel).toHaveAccessibleName(/기본 모델|Auto/);
    await expect(homeModel).not.toHaveAccessibleName(/Discovered Claude/);
    const picker = await openModelPicker(page);
    await page.keyboard.press("Escape");
    await expect(picker).toBeHidden();
    expect(patchPayloads).toHaveLength(0);

    await page.goto(`${server.url}/projects/${projectA.id}`);
    const projectAModel = await expectModelControl(page);
    await expect(projectAModel).toHaveAccessibleName(/Discovered Claude/);
    await expect(projectAModel).toHaveAccessibleName(/높음|High/);

    const projectAPicker = await openModelPicker(page);
    const overridePatch = await waitForSettingsPatch(page, server.url, async () => {
      await projectAPicker.locator('[data-effort="max"]').click();
    });
    expect(overridePatch).toEqual({
      providers: {
        projects: {
          [projectA.id]: {
            pm: {
              provider: "claude",
              model: discoveredModel,
              effort: "max",
            },
          },
        },
      },
    });
    expect(patchPayloads).toHaveLength(1);

    await page.goto(`${server.url}/projects/${projectB.id}`);
    const projectBModel = await expectModelControl(page);
    await expect(projectBModel).toHaveAccessibleName(/Discovered Claude/);
    await expect(projectBModel).toHaveAccessibleName(/높음|High/);
    await expect(projectBModel).not.toHaveAccessibleName(/최대|Max/);

    await page.goto(`${server.url}/projects/${projectA.id}`);
    const clearPatch = await clearProjectPmOverride(page, server.url);
    expect(clearPatch).toEqual({
      providers: {
        projects: {
          [projectA.id]: {
            pm: null,
          },
        },
      },
    });

    await page.reload();
    const reloadedModel = await expectModelControl(page);
    await expect(reloadedModel).toHaveAccessibleName(/Discovered Claude/);
    await expect(reloadedModel).toHaveAccessibleName(/높음|High/);

    const finalSettings = await readSettings(server, page);
    expect(finalSettings.raw.providers?.projects?.[projectA.id]?.pm).toBeUndefined();
    expect(finalSettings.raw.providers?.projects?.[projectB.id]).toBeUndefined();
    expect(finalSettings.raw.providers?.pm).toEqual({
      provider: "claude",
      model: discoveredModel,
      effort: "high",
    });
    expect(finalSettings.raw.providers?.orchestrator).toBeUndefined();
    expect(finalSettings.normalized.providers.orchestrator).toEqual(AUTO_ROLE);
    expect(finalSettings.normalized.providers.pm).toEqual({
      provider: "claude",
      model: discoveredModel,
      effort: "high",
    });
  });
});
