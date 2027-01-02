import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const SCREENSHOT_DIR = resolve(
  import.meta.dirname,
  "../../../../.agent-flow/verify/pr5295-r2-screenshots",
);
const B6_SCREENSHOT_DIR = resolve(
  import.meta.dirname,
  "../../../../.agent-flow/verify/web-b6-screenshots",
);

function saveB6ShotPath(name: string) {
  mkdirSync(B6_SCREENSHOT_DIR, { recursive: true });
  return join(B6_SCREENSHOT_DIR, name);
}

interface RealProviderDescriptor {
  id: string;
  displayName?: string;
  skillsDir?: string | null;
  projectSkillsDir?: string | null;
  subagentDir?: string | null;
  subagentFormat?: string;
  capabilities?: {
    mcpSse?: boolean;
    skillSwitches?: boolean;
    readOnly?: boolean;
  };
}

interface RealRunnerProvider {
  id: string;
  displayName: string;
  capabilities: {
    readOnly?: boolean;
    oneShot?: boolean;
  };
  models: Array<{ id: string; label: string }>;
}

interface RealSnapshotSummary {
  providers?: RealProviderDescriptor[];
  runner: {
    providers: RealRunnerProvider[];
  };
  executionMatrix?: Record<string, Record<string, { allowed: boolean }>>;
}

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

async function expectNoHorizontalOverflow(page: Page) {
  const metrics = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    clientWidth: document.documentElement.clientWidth,
  }));
  expect(metrics.scrollWidth).toBeLessThanOrEqual(metrics.clientWidth);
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
printf '%s\\n' '{"type":"thread.started","thread_id":"b2-thread"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"real-server-turn-ok"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
`,
        { mode: 0o755 },
      );
      const next: NodeJS.ProcessEnv = {
        ...env,
        AFDESK_TEST_PROVIDER_BIN: bin,
        AFDESK_TEST_DISCOVERY_BIN_CODEX: bin,
      };
      delete next.AFDESK_AGY_PM_SANDBOX;
      return next;
    },
  });
}

test("#5055 and #5067 real server keeps unsupported capabilities visible and disabled, opens review dialog, and serves healthy snapshots", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const unexpectedConsoleErrors: string[] = [];
  const pageErrors: string[] = [];
  const unexpectedHttpErrors: string[] = [];
  page.on("console", (msg) => {
    if (msg.type() === "error" && !msg.text().includes("409 (Conflict)")) {
      unexpectedConsoleErrors.push(msg.text());
    }
  });
  page.on("pageerror", (err) => {
    pageErrors.push(String(err));
  });
  page.on("response", (res) => {
    const isExpectedSessionDiff409 =
      res.status() === 409 && /\/api\/sessions\/[^/]+\/diff$/.test(res.url());
    if (res.status() >= 400 && !isExpectedSessionDiff409) {
      unexpectedHttpErrors.push(`${res.status()} ${res.url()}`);
    }
  });

  const server = await startServerWithStubCodex();
  try {
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});
    await applyAppTheme(server, page, "light");

    const snapshot = await api<RealSnapshotSummary>(server, page, "GET", "/snapshot");
    const descriptors = snapshot.providers ?? [];
    const runnerProviders = snapshot.runner.providers;
    expect(descriptors.length).toBeGreaterThan(0);
    expect(runnerProviders.length).toBeGreaterThan(0);

    const sseUnsupported = descriptors.find((p) => p.capabilities?.mcpSse === false);
    const sseSupported = descriptors.find((p) => p.capabilities?.mcpSse === true);
    expect(sseUnsupported).toBeDefined();
    expect(sseSupported).toBeDefined();

    const noSkillSwitchProvider = descriptors.find(
      (p) => p.capabilities?.skillSwitches === false && typeof p.skillsDir === "string",
    );
    expect(noSkillSwitchProvider).toBeDefined();
    const skillDirRel = noSkillSwitchProvider?.skillsDir?.replace(/^~\/?/, "");
    expect(skillDirRel).toBeTruthy();
    const skillDir = join(server.userHome, skillDirRel ?? "", "demo-real-skill");
    mkdirSync(skillDir, { recursive: true });
    writeFileSync(
      join(skillDir, "SKILL.md"),
      "---\nname: demo-real-skill\ndescription: Real server skill check\n---\n\n# Demo\n",
    );

    const project = await api<{ project: { id: string } }>(server, page, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const started = await api<{ status: string; session: { id: string } }>(
      server,
      page,
      "POST",
      "/sessions",
      {
        projectId: project.project.id,
        role: "agent",
        provider: "codex",
        autonomy: "auto",
        workKey: "branch:b2-review-check",
        workspace: { mode: "worktree" },
        input: { text: "Verify real server review capability dialog" },
      },
    );

    await expect
      .poll(
        async () => {
          const detail = await api<{
            session: { status: string; branch: string | null; worktreePath: string | null };
          }>(server, page, "GET", `/sessions/${encodeURIComponent(started.session.id)}`);
          return {
            status: detail.session.status,
            hasBranch: Boolean(detail.session.branch),
          };
        },
        { timeout: 30_000 },
      )
      .toEqual({ status: "idle", hasBranch: true });

    await test.step("MCP dialog keeps SSE visible and disabled with reason on real server, then clears on capable provider", async () => {
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(
        `${server.url}/agents?tab=mcp&project=${encodeURIComponent(project.project.id)}`,
      );
      await expect(page.getByTestId("snapshot-unreadable-banner")).toHaveCount(0);
      await expectNoHorizontalOverflow(page);
      await page.getByTestId("agents-mcp-subtab-manual").click();
      await page.getByRole("button", { name: /Add server/i }).click();
      const dialog = page.getByTestId("mcp-server-dialog");
      await expect(dialog).toBeVisible();

      const unsupportedLabel = sseUnsupported?.displayName ?? sseUnsupported?.id ?? "";
      const supportedLabel = sseSupported?.displayName ?? sseSupported?.id ?? "";
      await dialog
        .getByTestId("mcp-provider-choice")
        .getByRole("button", { name: unsupportedLabel })
        .click();
      const sseButton = dialog
        .getByTestId("mcp-transport-choice")
        .getByRole("button", { name: "SSE" });
      await expect(sseButton).toBeVisible();
      await expect(sseButton).toBeDisabled();
      const reason = dialog.getByTestId("mcp-sse-unsupported-reason");
      await expect(reason).toBeVisible();
      await expect(reason).toHaveAttribute("role", "note");
      await expect(reason).toContainText("SSE");
      await page.screenshot({
        path: saveShotPath("mcp-sse-1280-light.png"),
        animations: "disabled",
      });

      await applyAppTheme(server, page, "dark");
      await page.screenshot({
        path: saveShotPath("mcp-sse-1280-dark.png"),
        animations: "disabled",
      });

      await page.setViewportSize({ width: 320, height: 480 });
      await expect(dialog).toBeVisible();
      await expectNoHorizontalOverflow(page);
      await page.screenshot({
        path: saveShotPath("mcp-sse-320-dark.png"),
        animations: "disabled",
      });

      await applyAppTheme(server, page, "light");
      await page.screenshot({
        path: saveShotPath("mcp-sse-320-light.png"),
        animations: "disabled",
      });

      await page.setViewportSize({ width: 1280, height: 800 });
      await dialog
        .getByTestId("mcp-provider-choice")
        .getByRole("button", { name: supportedLabel })
        .click();
      await expect(sseButton).toBeEnabled();
      await expect(dialog.getByTestId("mcp-sse-unsupported-reason")).toHaveCount(0);
    });

    await test.step("Skills and subagents surfaces keep unsupported providers visible with reasons on real server", async () => {
      await page.goto(
        `${server.url}/agents?tab=skills&project=${encodeURIComponent(project.project.id)}`,
      );
      await expect(
        page.getByTestId(`skill-switch-unsupported-${noSkillSwitchProvider?.id ?? ""}`).first(),
      ).toBeVisible();

      for (const kind of ["skill", "subagent"]) {
        await page.goto(
          `${server.url}/agents?tab=${kind}s&project=${encodeURIComponent(project.project.id)}`,
        );
        await page.getByRole("button", { name: new RegExp(`New ${kind}`, "i") }).click();
        const choice = page.getByTestId("new-config-provider-choice");
        await expect(choice).toBeVisible();
        for (const scope of ["This project", "Everywhere (user)"]) {
          await page.getByRole("button", { name: scope, exact: true }).click();
          for (const provider of descriptors) {
            const supported =
              kind === "skill"
                ? Boolean(scope === "This project" ? provider.projectSkillsDir : provider.skillsDir)
                : Boolean(provider.subagentDir && provider.subagentFormat !== "none");
            const name = provider.displayName ?? provider.id;
            const button = choice.getByRole("button", { name, exact: true });
            await expect(button).toBeVisible();
            await expect(button).toBeEnabled({ enabled: supported });
            if (!supported) {
              const reasons = page.getByTestId("new-config-unsupported-reasons");
              await expect(reasons).toHaveAttribute("role", "note");
              await expect(reasons).toContainText(name);
            }
          }
        }
        await page.keyboard.press("Escape");
      }
    });

    await test.step("Review dialog unconditionally opens from session menu and shows non-readOnly provider reason across widths and themes", async () => {
      const nonReadOnly = runnerProviders.filter((p) => p.capabilities.readOnly !== true);
      expect(nonReadOnly.length).toBeGreaterThan(0);

      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(`${server.url}/sessions/${encodeURIComponent(started.session.id)}`);
      await expect(page.getByText("real-server-turn-ok").first()).toBeVisible();
      await expectNoHorizontalOverflow(page);

      await page.getByTestId("ambient-actions").click();
      const reviewItem = page.getByRole("menuitem", { name: /다른 에이전트로 리뷰|Review with/i });
      await expect(reviewItem).toBeVisible();
      await expect(reviewItem).toBeEnabled();
      await reviewItem.click();

      const dialog = page.getByTestId("review-dialog");
      await expect(dialog).toBeVisible();
      const unsupportedNote = dialog.getByTestId("review-unsupported-providers");
      await expect(unsupportedNote).toBeVisible();
      await expect(unsupportedNote).toHaveAttribute("role", "note");
      for (const provider of nonReadOnly) {
        await expect(unsupportedNote).toContainText(provider.displayName);
      }
      await page.screenshot({
        path: saveShotPath("review-dialog-1280-light.png"),
        animations: "disabled",
      });
      await applyAppTheme(server, page, "dark");
      await page.screenshot({
        path: saveShotPath("review-dialog-1280-dark.png"),
        animations: "disabled",
      });

      await page.setViewportSize({ width: 320, height: 480 });
      await expect(dialog).toBeVisible();
      await expectNoHorizontalOverflow(page);
      await page.screenshot({
        path: saveShotPath("review-dialog-320-dark.png"),
        animations: "disabled",
      });

      await applyAppTheme(server, page, "light");
      await page.screenshot({
        path: saveShotPath("review-dialog-320-light.png"),
        animations: "disabled",
      });

      await page.keyboard.press("Escape");
      await expect(dialog).toHaveCount(0);
    });

    await test.step("Utility model picker keeps non-oneShot providers visible and disabled with reason across themes and widths", async () => {
      const nonOneShot = runnerProviders.filter((p) => p.capabilities.oneShot !== true);
      expect(nonOneShot.length).toBeGreaterThan(0);

      await applyAppTheme(server, page, "light");
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(`${server.url}/settings/utility`);
      await expectNoHorizontalOverflow(page);
      const section = page.getByTestId("settings-utility-model-section");
      await expect(section).toBeVisible();
      await section.getByRole("button").first().click();

      const picker = page.getByTestId("model-picker");
      await expect(picker).toBeVisible();
      const blockedNote = picker.getByTestId("model-picker-blocked");
      await expect(blockedNote).toBeVisible();
      await expect(blockedNote).toHaveAttribute("role", "note");
      for (const provider of nonOneShot) {
        await expect(blockedNote).toContainText(provider.displayName);
        await expect(picker.locator(`[data-picker-tab="${provider.id}"]`).first()).toHaveAttribute(
          "aria-disabled",
          "true",
        );
      }
      await page.screenshot({
        path: saveShotPath("utility-picker-1280-light.png"),
        animations: "disabled",
      });

      await applyAppTheme(server, page, "dark");
      await page.screenshot({
        path: saveShotPath("utility-picker-1280-dark.png"),
        animations: "disabled",
      });

      await page.setViewportSize({ width: 320, height: 480 });
      await expect(picker).toBeVisible();
      await expectNoHorizontalOverflow(page);
      await page.screenshot({
        path: saveShotPath("utility-picker-320-dark.png"),
        animations: "disabled",
      });

      await applyAppTheme(server, page, "light");
      await page.screenshot({
        path: saveShotPath("utility-picker-320-light.png"),
        animations: "disabled",
      });

      const oneShotIds = runnerProviders
        .filter((p) => p.capabilities.oneShot === true)
        .map((p) => p.id);
      expect(oneShotIds.length).toBeGreaterThan(0);

      await page.keyboard.press("Escape");
      await expect(picker).toHaveCount(0);
      await page.setViewportSize({ width: 1280, height: 800 });
      await api(server, page, "PATCH", "/settings", {
        providers: { disabled: oneShotIds },
      });
      await page.reload();
      await expect(section).toBeVisible();
      await section.getByRole("button").first().click();
      await expect(picker).toBeVisible();
      await expect(picker.getByTestId("model-picker-blocked")).toBeVisible();
      const firstNonOneShot = nonOneShot[0];
      expect(firstNonOneShot).toBeDefined();
      for (const provider of nonOneShot) {
        const tabBtn = picker.locator(`[data-picker-tab="${provider.id}"]`).first();
        await expect(tabBtn).toBeVisible();
        await expect(tabBtn).toHaveAttribute("aria-disabled", "true");
      }
      await expect(
        picker.locator(`[data-picker-tab="${firstNonOneShot?.id ?? ""}"]`).first(),
      ).toHaveAttribute("tabindex", "0");
      await page.keyboard.press("Escape");
      await api(server, page, "PATCH", "/settings", {
        providers: { disabled: [] },
      });
    });

    await test.step("Composer draft and healthy real-server snapshot stay clean with zero false warnings", async () => {
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(`${server.url}/projects/${encodeURIComponent(project.project.id)}/new`);
      await expect(page.getByTestId("snapshot-unreadable-banner")).toHaveCount(0);
      await expectNoHorizontalOverflow(page);

      const draftBox = page.locator('[contenteditable="true"]').first();
      await draftBox.click();
      await page.keyboard.type("실서버 초안 유지 확인");
      await page
        .getByRole("button", { name: /제공자와 모델/ })
        .first()
        .click();
      const picker = page.getByTestId("model-picker");
      await expect(picker).toBeVisible();
      await expect(picker.getByTestId("model-picker-dropped-models-notice")).toHaveCount(0);
      await page.keyboard.press("Escape");
      await expect(draftBox).toContainText("실서버 초안 유지 확인");
    });

    expect(unexpectedConsoleErrors).toEqual([]);
    expect(pageErrors).toEqual([]);
    expect(unexpectedHttpErrors).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("#5083 real server distinguishes partial omission, all_omitted, auth_required, unavailable, and clean discovery without double counting", async ({
  page,
}) => {
  test.setTimeout(150_000);
  let modeFile = "";
  const server = await startE2eServer({
    env: (base, env) => {
      modeFile = join(base, "codex-discovery-mode");
      writeFileSync(modeFile, "partial");
      const bin = join(base, "codex-b6-discovery-stub");
      writeFileSync(
        bin,
        `#!/bin/sh
MODE=$(cat '${modeFile}' 2>/dev/null || echo partial)
if [ "$1" = app-server ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;
      *'"method":"account/read"'*)
        if [ "$MODE" = "auth_required" ]; then
          echo '{"id":42,"result":{"account":null}}'
        else
          echo '{"id":42,"result":{"account":{"type":"chatgpt","planType":"plus"}}}'
        fi ;;
      *'"method":"model/list"'*)
        if [ "$MODE" = "partial" ]; then
          echo '{"id":2,"result":{"data":[{"model":"gpt-5.4","isDefault":true},{"model":"gpt-5.4"},{"model":""},{"model":"../bad/model"}]}}'
          exit 0
        elif [ "$MODE" = "all_omitted" ]; then
          echo '{"id":2,"result":{"data":[{"model":""},{"model":"MODEL_PLACEHOLDER_1"},{"model":"../bad/model"}]}}'
          exit 0
        elif [ "$MODE" = "auth_required" ]; then
          echo '{"id":2,"error":{"code":-32000,"message":"Authentication required: not logged in"}}'
          exit 0
        elif [ "$MODE" = "unavailable" ]; then
          echo 'discovery transport failed' >&2
          exit 1
        else
          echo '{"id":2,"result":{"data":[{"model":"gpt-5.4","isDefault":true}]}}'
          exit 0
        fi ;;
      *) echo '{"id":3,"result":{}}' ;;
    esac
  done
  exit 0
fi
printf '%s\\n' '{"type":"thread.started","thread_id":"b6-thread"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"ok"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
`,
        { mode: 0o755 },
      );
      const next: NodeJS.ProcessEnv = {
        ...env,
        AFDESK_TEST_PROVIDER_BIN: bin,
        AFDESK_TEST_DISCOVERY_BIN_CODEX: bin,
      };
      delete next.AFDESK_AGY_PM_SANDBOX;
      return next;
    },
  });
  try {
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});
    await applyAppTheme(server, page, "light");

    const project = await api<{ project: { id: string } }>(server, page, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    interface RefreshResultWire {
      id: string;
      status: string;
      error: string | null;
      omittedModelCount?: number;
      omittedModelReasons?: Array<{ reason: string; count: number; samples?: string[] }>;
      discoveryFailureKind?: string;
      models: Array<{ id: string }>;
    }
    interface ProvidersModelsWire {
      providers: Array<{
        id: string;
        capabilities: {
          discoveryStatus?: string;
          discoveryError?: string | null;
          discoveryFailureKind?: string;
          omittedModelCount?: number;
          omittedModelReasons?: Array<{ reason: string; count: number; samples?: string[] }>;
        };
      }>;
    }

    const partialRefresh = await api<RefreshResultWire>(
      server,
      page,
      "POST",
      "/providers/codex/refresh-models",
      {},
    );
    expect(partialRefresh.status).toBe("live");
    expect(partialRefresh.models.map((m) => m.id)).toEqual(["gpt-5.4"]);
    expect(partialRefresh.omittedModelCount).toBe(3);
    expect(partialRefresh.discoveryFailureKind).toBeUndefined();
    const dupReason = partialRefresh.omittedModelReasons?.find((r) => r.reason === "duplicate_id");
    expect(dupReason?.count).toBe(1);
    expect(dupReason?.samples).toContain("gpt-5.4");

    const modelsResp = await api<ProvidersModelsWire>(server, page, "GET", "/providers/models");
    const codexCaps = modelsResp.providers.find((p) => p.id === "codex")?.capabilities;
    expect(codexCaps?.omittedModelCount).toBe(3);
    expect(codexCaps?.discoveryStatus).toBe("live");

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/projects/${encodeURIComponent(project.project.id)}/new`);
    await page
      .getByRole("button", { name: /제공자와 모델/ })
      .first()
      .click();
    const picker = page.getByTestId("model-picker");
    await expect(picker).toBeVisible();
    await picker.locator('[data-picker-tab="codex"]').click();
    const partialNotice = picker.getByTestId("model-picker-omitted-models-notice");
    await expect(partialNotice).toBeVisible();
    await expect(partialNotice).toHaveAttribute("data-omitted-count", "3");
    await expect(partialNotice).toContainText("3개");
    await expect(partialNotice).toContainText("중복 모델 ID");
    await expect(partialNotice).toContainText("gpt-5.4");
    await expect(picker.getByTestId("model-picker-dropped-models-notice")).toHaveCount(0);
    await page.screenshot({
      path: saveB6ShotPath("5083-partial-omitted-picker-1280-light.png"),
      animations: "disabled",
    });

    await applyAppTheme(server, page, "dark");
    await page.screenshot({
      path: saveB6ShotPath("5083-partial-omitted-picker-1280-dark.png"),
      animations: "disabled",
    });

    await page.setViewportSize({ width: 320, height: 568 });
    await expect(partialNotice).toBeVisible();
    await expectNoHorizontalOverflow(page);
    await page.screenshot({
      path: saveB6ShotPath("5083-partial-omitted-picker-320-dark.png"),
      animations: "disabled",
    });

    await applyAppTheme(server, page, "light");
    await page.keyboard.press("Escape");

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/settings/providers`);
    const visPartial = page.getByTestId("model-visibility-discovery-codex");
    await expect(visPartial).toBeVisible();
    await expect(visPartial).toHaveAttribute("data-discovery-kind", "partial_omitted");
    await expect(visPartial).toContainText("gpt-5.4");

    writeFileSync(modeFile, "all_omitted");
    const allOmittedRefresh = await api<RefreshResultWire>(
      server,
      page,
      "POST",
      "/providers/codex/refresh-models",
      {},
    );
    expect(allOmittedRefresh.status).toBe("failed");
    expect(allOmittedRefresh.discoveryFailureKind).toBe("all_omitted");
    expect(allOmittedRefresh.error).toBe("All discovered models were filtered");
    expect(allOmittedRefresh.omittedModelCount).toBe(3);

    await page.reload();
    const visAllOmitted = page.getByTestId("model-visibility-discovery-codex");
    await expect(visAllOmitted).toBeVisible();
    await visAllOmitted.scrollIntoViewIfNeeded();
    await expect(visAllOmitted).toHaveAttribute("data-discovery-kind", "all_omitted");
    await expect(visAllOmitted).toHaveAttribute("data-discovery-failure-kind", "all_omitted");
    await expect(visAllOmitted).toContainText("모두 제외");
    await page.screenshot({
      path: saveB6ShotPath("5083-all-omitted-settings-1280-light.png"),
      animations: "disabled",
    });
    await applyAppTheme(server, page, "dark");
    await visAllOmitted.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: saveB6ShotPath("5083-all-omitted-settings-1280-dark.png"),
      animations: "disabled",
    });

    await applyAppTheme(server, page, "light");
    await page.goto(`${server.url}/projects/${encodeURIComponent(project.project.id)}/new`);
    await page
      .getByRole("button", { name: /제공자와 모델/ })
      .first()
      .click();
    const allOmittedPicker = page.getByTestId("model-picker");
    await expect(allOmittedPicker).toBeVisible();
    await allOmittedPicker.locator('[data-picker-tab="codex"]').click();
    const pickerAllOmittedNotice = allOmittedPicker.locator(
      '[data-testid="model-picker-omitted-models-notice"], [data-discovery-failure-kind="all_omitted"][data-omitted-count]',
    );
    await expect(pickerAllOmittedNotice.first()).toBeVisible();
    await expect(pickerAllOmittedNotice.first()).toHaveAttribute("data-omitted-count", "3");
    await expect(allOmittedPicker).toContainText("모두 제외");
    await expect(allOmittedPicker).toContainText("지원하지 않는 모델 1건");
    await page.screenshot({
      path: saveB6ShotPath("5083-all-omitted-picker-1280-light.png"),
      animations: "disabled",
    });
    await applyAppTheme(server, page, "dark");
    await page.screenshot({
      path: saveB6ShotPath("5083-all-omitted-picker-1280-dark.png"),
      animations: "disabled",
    });
    await page.keyboard.press("Escape");
    await page.goto(`${server.url}/settings/providers`);

    writeFileSync(modeFile, "auth_required");
    await page.getByRole("button", { name: /Codex 모델 다시 불러오기/ }).click();
    await expect(page.getByTestId("model-visibility-discovery-codex")).toHaveAttribute(
      "data-discovery-kind",
      "auth_required",
    );
    await expect(page.getByTestId("model-visibility-discovery-codex")).toContainText("로그인 필요");
    await page.screenshot({
      path: saveB6ShotPath("5083-auth-required-settings-1280-dark.png"),
      animations: "disabled",
    });

    writeFileSync(modeFile, "unavailable");
    const unavailableRefresh = await api<RefreshResultWire>(
      server,
      page,
      "POST",
      "/providers/codex/refresh-models",
      {},
    );
    expect(unavailableRefresh.status).toBe("failed");
    expect(unavailableRefresh.discoveryFailureKind).toBe("unavailable");
    expect(unavailableRefresh.omittedModelCount).toBeUndefined();
    await page.reload();
    await expect(page.getByTestId("model-visibility-discovery-codex")).toHaveAttribute(
      "data-discovery-kind",
      "unavailable",
    );

    writeFileSync(modeFile, "clean");
    const cleanRefresh = await api<RefreshResultWire>(
      server,
      page,
      "POST",
      "/providers/codex/refresh-models",
      {},
    );
    expect(cleanRefresh.status).toBe("live");
    expect(cleanRefresh.omittedModelCount).toBe(0);
    await page.reload();
    await expect(page.getByTestId("model-visibility-discovery-codex")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
