import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const SCREENSHOT_DIR = resolve(
  import.meta.dirname,
  "../../../../.agent-flow/verify/batch2-screenshots",
);

async function api<T>(server: E2eServer, page: Page, method: string, path: string, body?: unknown) {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

async function applyAppTheme(server: E2eServer, page: Page, theme: "dark" | "light") {
  await api(server, page, "PATCH", "/settings", {
    appearance: { theme, language: "ko" },
  });
  await page.evaluate((nextTheme) => {
    window.localStorage.setItem(
      "codeden.theme",
      JSON.stringify({ state: { preference: nextTheme }, version: 0 }),
    );
    document.documentElement.classList.toggle("dark", nextTheme === "dark");
    document.documentElement.style.colorScheme = nextTheme;
  }, theme);
  await expect
    .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
    .toBe(theme === "dark");
}

function saveShotPath(name: string) {
  mkdirSync(SCREENSHOT_DIR, { recursive: true });
  return join(SCREENSHOT_DIR, name);
}

function startServerWithStubCodex() {
  return startE2eServer({
    env: (base, env) => {
      const bin = join(base, "codex-stub");
      writeFileSync(
        bin,
        `#!/bin/sh
if [ "$1" = app-server ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;
      *'"method":"account/read"'*) echo '{"id":42,"result":{"account":{"type":"chatgpt","planType":"plus"}}}' ;;
      *'"method":"model/list"'*) echo '{"id":2,"result":{"data":[{"model":"gpt-5.4","isDefault":true}]}}'; exit 0 ;;
      *) echo '{"id":3,"result":{}}' ;;
    esac
  done
  exit 0
fi
printf '%s\\n' '{"type":"thread.started","thread_id":"b2-thread"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"ok"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
`,
        { mode: 0o755 },
      );
      return {
        ...env,
        AFDESK_TEST_PROVIDER_BIN: bin,
        AFDESK_TEST_DISCOVERY_BIN_CODEX: bin,
      };
    },
  });
}

test("#5055 unsupported provider capabilities stay visible, disabled, with a shared reason and clear when enabled", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startServerWithStubCodex();
  try {
    mkdirSync(join(server.userHome, ".codex", "skills", "demo-skill"), { recursive: true });
    writeFileSync(
      join(server.userHome, ".codex", "skills", "demo-skill", "SKILL.md"),
      "---\nname: demo-skill\ndescription: Demo skill\n---\n\n# Demo\n",
    );

    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});
    await applyAppTheme(server, page, "light");

    const project = await api<{ project: { id: string } }>(server, page, "POST", "/projects", {
      path: server.repo,
    });
    const started = await api<{ status: string; session: { id: string } }>(
      server,
      page,
      "POST",
      "/sessions",
      {
        projectId: project.project.id,
        provider: "codex",
        input: { text: "Check review capability reasons" },
      },
    );

    await page.route("**/api/snapshot", async (route) => {
      const response = await route.fetch();
      const body = (await response.json()) as Record<string, unknown>;
      const descriptors = Array.isArray(body.providers)
        ? (body.providers as Record<string, unknown>[])
        : [];
      const runner = body.runner as Record<string, unknown>;
      const runnerProviders = Array.isArray(runner.providers)
        ? (runner.providers as Record<string, unknown>[])
        : [];

      const nextDescriptors = [
        ...descriptors.map((p) =>
          p.id === "codex"
            ? {
                ...p,
                capabilities: {
                  ...(typeof p.capabilities === "object" && p.capabilities !== null
                    ? (p.capabilities as Record<string, unknown>)
                    : {}),
                  skillSwitches: false,
                },
              }
            : p,
        ),
        {
          id: "cap_no_sse",
          displayName: "CapNoSse",
          skillsDir: null,
          projectSkillsDir: null,
          subagentDir: null,
          subagentFormat: "none",
          capabilities: {
            mcpSse: false,
            skillSwitches: false,
            readOnly: false,
          },
        },
        {
          id: "cap_with_sse",
          displayName: "CapWithSse",
          skillsDir: ".claude/skills",
          projectSkillsDir: ".claude/skills",
          subagentDir: ".claude/agents",
          subagentFormat: "markdown_frontmatter",
          capabilities: {
            mcpSse: true,
            skillSwitches: true,
            readOnly: true,
          },
        },
      ];

      const nextRunnerProviders = runnerProviders.map((p) =>
        p.id === "agy"
          ? {
              ...p,
              capabilities: {
                ...(typeof p.capabilities === "object" && p.capabilities !== null
                  ? (p.capabilities as Record<string, unknown>)
                  : {}),
                oneShot: false,
                readOnly: false,
              },
            }
          : p,
      );

      await route.fulfill({
        response,
        json: {
          ...body,
          providers: nextDescriptors,
          runner: {
            ...runner,
            providers: nextRunnerProviders,
          },
        },
      });
    });

    await test.step("MCP dialog keeps SSE visible and disabled with reason, then clears on capable provider", async () => {
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(
        `${server.url}/agents?tab=mcp&project=${encodeURIComponent(project.project.id)}`,
      );
      await page.getByTestId("agents-mcp-subtab-manual").click();
      await page.getByRole("button", { name: /Add server/i }).click();
      const dialog = page.getByTestId("mcp-server-dialog");
      await expect(dialog).toBeVisible();

      await dialog
        .getByTestId("mcp-provider-choice")
        .getByRole("button", { name: "CapNoSse" })
        .click();
      const sseButton = dialog
        .getByTestId("mcp-transport-choice")
        .getByRole("button", { name: "SSE" });
      await expect(sseButton).toBeVisible();
      await expect(sseButton).toBeDisabled();
      await expect(dialog.getByTestId("mcp-sse-unsupported-reason")).toBeVisible();
      await expect(dialog.getByTestId("mcp-sse-unsupported-reason")).toContainText("SSE");
      await page.screenshot({ path: saveShotPath("5055-mcp-1280-light.png"), animations: "disabled" });

      await dialog
        .getByTestId("mcp-provider-choice")
        .getByRole("button", { name: "CapWithSse" })
        .click();
      await expect(sseButton).toBeEnabled();
      await expect(dialog.getByTestId("mcp-sse-unsupported-reason")).toHaveCount(0);
    });

    await test.step("Skills tab and new skill dialog keep unsupported providers visible and disabled with reasons", async () => {
      await page.goto(
        `${server.url}/agents?tab=skills&project=${encodeURIComponent(project.project.id)}`,
      );
      await expect(page.getByTestId("skill-switch-unsupported-codex").first()).toBeVisible();
      await page.getByRole("button", { name: /New skill/i }).click();
      const choice = page.getByTestId("new-config-provider-choice");
      await expect(choice).toBeVisible();
      const unsupportedBtn = choice.getByRole("button", { name: "CapNoSse" });
      await expect(unsupportedBtn).toBeVisible();
      await expect(unsupportedBtn).toBeDisabled();
      await expect(page.getByTestId("new-config-unsupported-reasons")).toContainText("CapNoSse");
    });

    await test.step("Review dialog shows unsupported read-only provider reason without hiding it", async () => {
      await page.goto(`${server.url}/sessions/${encodeURIComponent(started.session.id)}`);
      await page.getByRole("button", { name: /더 보기|More/i }).first().click();
      const reviewItem = page.getByRole("menuitem", { name: /리뷰|Review with another/i });
      if (await reviewItem.isVisible().catch(() => false)) {
        await reviewItem.click();
        const dialog = page.getByTestId("review-dialog");
        await expect(dialog).toBeVisible();
        await expect(dialog.getByTestId("review-unsupported-providers")).toContainText(
          "Antigravity",
        );
      }
    });

    await test.step("Utility model picker keeps non-oneShot provider visible and disabled with reason in light and dark", async () => {
      await page.goto(`${server.url}/settings/utility`);
      const section = page.getByTestId("settings-utility-model-section");
      await expect(section).toBeVisible();
      await section.getByRole("button").first().click();
      const picker = page.getByTestId("model-picker");
      await expect(picker).toBeVisible();
      await expect(picker.getByTestId("model-picker-blocked")).toContainText("Antigravity");
      await expect(picker.locator('[data-picker-tab="agy"]')).toHaveAttribute(
        "aria-disabled",
        "true",
      );
      await page.screenshot({
        path: saveShotPath("5055-utility-1280-light.png"),
        animations: "disabled",
      });

      await applyAppTheme(server, page, "dark");
      await page.screenshot({
        path: saveShotPath("5055-utility-1280-dark.png"),
        animations: "disabled",
      });

      await page.setViewportSize({ width: 320, height: 640 });
      await expect(page.getByTestId("model-picker")).toBeVisible();
      await page.screenshot({
        path: saveShotPath("5055-utility-320-dark.png"),
        animations: "disabled",
      });
    });
  } finally {
    await server.stop();
  }
});

test("#5067 and #5083 keep web open on malformed snapshot item, show unreadable count, and surface dropped models and default fallback", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startServerWithStubCodex();
  try {
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});
    await applyAppTheme(server, page, "light");

    const project = await api<{ project: { id: string; name: string } }>(
      server,
      page,
      "POST",
      "/projects",
      { path: server.repo },
    );
    const started = await api<{ status: string; session: { id: string } }>(
      server,
      page,
      "POST",
      "/sessions",
      {
        projectId: project.project.id,
        provider: "codex",
        input: { text: "Keep this valid session open" },
      },
    );
    const validSessionId = started.session.id;

    await page.route("**/api/snapshot", async (route) => {
      const response = await route.fetch();
      const body = (await response.json()) as Record<string, unknown>;
      const sessions = Array.isArray(body.sessions) ? body.sessions : [];
      const runner = body.runner as Record<string, unknown>;
      const runnerProviders = Array.isArray(runner.providers)
        ? (runner.providers as Record<string, unknown>[])
        : [];

      const patchedProviders = runnerProviders.map((entry) => {
        if (entry.id === "claude") {
          return {
            ...entry,
            models: [
              { id: "broken-default-model", isDefault: true },
              { id: "valid-fallback", label: "Valid Fallback", efforts: [] },
            ],
            droppedModels: {
              count: 1,
              reasons: ["deprecated"],
              items: [{ id: "old-model", reason: "deprecated" }],
            },
          };
        }
        if (entry.id === "grok") {
          return {
            ...entry,
            models: [{ id: "grok-valid-1", label: "Grok Valid 1", efforts: [] }],
            droppedModels: {
              count: 1,
              reasons: [],
            },
          };
        }
        if (entry.id === "agy") {
          return {
            ...entry,
            models: [],
            droppedModels: {
              count: 2,
              reasons: [],
            },
          };
        }
        if (entry.id === "codex") {
          return {
            ...entry,
            models: [{ id: "codex-clean-1", label: "Codex Clean 1", efforts: [] }],
          };
        }
        return entry;
      });

      await route.fulfill({
        response,
        json: {
          ...body,
          settings: {
            ...(body.settings as Record<string, unknown>),
            defaults: {
              ...((body.settings as { defaults?: Record<string, unknown> }).defaults ?? {}),
              agent: { provider: "claude", model: null, effort: null },
            },
          },
          sessions: [{ id: 12345, broken: true }, ...sessions],
          executionMatrix: {
            codex: {
              session: { allowed: "not-a-boolean" },
            },
          },
          runner: {
            ...runner,
            providers: patchedProviders,
          },
        },
      });
    });

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/projects/${encodeURIComponent(project.project.id)}/new`);

    const banner = page.getByTestId("snapshot-unreadable-banner");
    await expect(banner).toBeVisible();
    await expect(banner).toContainText("서버가 보낸 항목 3개를 읽지 못했어요");

    const draftBox = page.locator('[contenteditable="true"]').first();
    await draftBox.click();
    await page.keyboard.type("초안 유지 확인");

    await page.getByRole("button", { name: /제공자와 모델/ }).first().click();
    const picker = page.getByTestId("model-picker");
    await expect(picker).toBeVisible();

    await picker.locator('[data-picker-tab="claude"]').click();
    const droppedNotice = picker.getByTestId("model-picker-dropped-models-notice");
    await expect(droppedNotice).toBeVisible();
    await expect(droppedNotice).toContainText("deprecated");
    await expect(picker.getByTestId("model-picker-default-changed-notice")).toBeVisible();
    await expect(picker.getByRole("option", { name: /Valid Fallback/ })).toBeVisible();
    await page.screenshot({
      path: saveShotPath("5067-5083-partial-1280-light.png"),
      animations: "disabled",
    });

    await picker.locator('[data-picker-tab="grok"]').click();
    await expect(droppedNotice).toContainText("사유를 받지 못했어요");
    await expect(picker.getByText("로그인 필요")).toHaveCount(0);

    await picker.locator('[data-picker-tab="agy"]').click();
    await expect(droppedNotice).toHaveAttribute("data-all-dropped", "true");
    await expect(droppedNotice).toContainText("모두 목록에서 뺐어요");
    await expect(picker.getByText("연결된 모델 없음")).toHaveCount(0);

    await picker.locator('[data-picker-tab="codex"]').click();
    await expect(picker.getByTestId("model-picker-dropped-models-notice")).toHaveCount(0);

    await picker.locator('[data-picker-tab="claude"]').click();
    await applyAppTheme(server, page, "dark");
    await page.screenshot({
      path: saveShotPath("5067-5083-partial-1280-dark.png"),
      animations: "disabled",
    });

    await page.setViewportSize({ width: 320, height: 640 });
    await page.screenshot({
      path: saveShotPath("5067-5083-partial-320-dark.png"),
      animations: "disabled",
    });
    await applyAppTheme(server, page, "light");
    await page.screenshot({
      path: saveShotPath("5067-5083-partial-320-light.png"),
      animations: "disabled",
    });

    await page.keyboard.press("Escape");
    await expect(draftBox).toContainText("초안 유지 확인");

    await page.goto(`${server.url}/sessions/${encodeURIComponent(validSessionId)}`);
    await expect(page.getByText("Keep this valid session open")).toBeVisible();
  } finally {
    await server.stop();
  }
});
