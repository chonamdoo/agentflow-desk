import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Settings } from "@codeden/contracts";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { discoveredModel } from "./support/claude-discovery";
import { openOrchestratorChat } from "./support/orchestrator-chat";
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
    await openOrchestratorChat(page, server);

    const homeModel = await expectModelControl(page);
    await expect(homeModel).toHaveAccessibleName(/Claude 기본/);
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

test("custom model add, search, and hide controls connect to the model picker", async ({
  page,
}) => {
  await withRoleModelEnv("afdesk-4282-model-e2e-", async ({ server }) => {
    await api(server, page, "POST", "/setup/complete", {});
    await api(server, page, "PATCH", "/settings", {
      appearance: { language: "ko" },
    });
    await ensureClaudeReady(server, page);
    const project = await createLocalProject(server, page, server.repo, "Catalog Model E2E");
    const customId = "claude-custom-e2e-4282";
    const customLabel = "Custom E2E Model";

    await page.goto(server.launchUrl);
    await openOrchestratorChat(page, server);
    await page.goto(`${server.url}/settings/providers`);
    const customGroup = page.getByTestId("custom-models-claude");
    await expect(customGroup).toBeVisible();
    await customGroup.getByLabel(/모델 ID/).fill(customId);
    await customGroup.getByLabel(/보일 이름/).fill(customLabel);
    await waitForSettingsPatch(page, server.url, async () => {
      await customGroup.getByRole("button", { name: "추가" }).click();
    });

    const search = page.getByTestId("model-visibility-search");
    await search.fill(customLabel);
    const visibilityGroup = page.getByTestId("model-visibility-claude");
    const toggle = visibilityGroup.getByRole("button", { name: new RegExp(customLabel) });
    await expect(toggle).toBeVisible();
    await waitForSettingsPatch(page, server.url, async () => {
      await toggle.click();
    });

    await page.goto(`${server.url}/projects/${project.id}`);
    const picker = await openModelPicker(page);
    await expect(picker.getByText(customLabel)).toHaveCount(0);
    await picker.getByRole("option", { name: /숨긴 모델 1개 보기/ }).click();
    await expect(picker.getByText(customLabel)).toBeVisible();
  });
});
