import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { COMPOSER_EDITOR_SELECTOR, expectComposerValue } from "./support/composer";
import { startE2eServer } from "./support/server";

test("blocked discovered default stays visible and a policy change preserves the draft", async ({
  page,
}, testInfo) => {
  const blocked = "gpt-6.3-astra";
  const allowed = "gpt-6.2-sol";
  const profile = "qa-codex-choice";
  const log = testInfo.outputPath("models.txt");
  writeFileSync(log, "");
  const server = await startE2eServer({
    env: (base, env) => {
      const bin = join(base, "session-probe");
      writeFileSync(
        bin,
        `#!/bin/sh
if [ "$1" = app-server ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;
      *'"method":"account/read"'*) echo '{"id":42,"result":{"account":{"type":"chatgpt","planType":"plus"}}}' ;;
      *'"method":"model/list"'*) echo '{"id":2,"result":{"data":[{"model":"${blocked}","isDefault":true},{"model":"${allowed}"}]}}'; exit 0 ;;
      *) echo '{"id":3,"result":{}}' ;;
    esac
  done
  exit 0
fi
while [ "$#" -gt 0 ] && [ "$1" != exec ]; do shift; done
if [ "$#" -gt 0 ]; then
  while [ "$#" -gt 0 ] && [ "$1" != -m ]; do shift; done
  printf '%s:%s\\n' "$2" "\${CODEX_HOME##*/}" >> '${log.replaceAll("'", "'\\''")}'
  printf '%s\\n' '{"type":"thread.started","thread_id":"qa-policy"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"model-confirmed"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
fi
`,
        { mode: 0o755 },
      );
      return {
        ...env,
        AFDESK_TEST_PROVIDER_BIN: bin,
        AFDESK_TEST_DISCOVERY_BIN_CODEX: bin,
        AFDESK_TEST_DISCOVERY_BIN_CLAUDE: join(base, "unavailable"),
        AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "unavailable"),
      };
    },
  });
  try {
    const api = async (method: string, path: string, data: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(res.ok(), `${method} ${path} ${res.status()}`).toBe(true);
      return res.json();
    };
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    expect(project.defaultProvider ?? null).toBeNull();
    expect(project.defaultModel ?? null).toBeNull();
    await api("POST", "/provider-accounts", {
      id: profile,
      label: profile,
      providerKind: "codex",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      profileDir: `profiles/${profile}`,
      enabled: true,
    });
    const allow = (model: string, account = profile) =>
      api("PATCH", "/settings", {
        providers: { allowlist: [{ provider: "codex", model, account }] },
      });
    await allow(allowed);
    const starts: string[] = [];
    const checks: { model: string; role?: string; projectId: string }[] = [];
    page.on("request", (req) => {
      if (req.method() === "POST" && req.url() === `${server.url}/api/policy/evaluate`)
        checks.push(req.postDataJSON());
      if (req.method() === "POST" && req.url() === `${server.url}/api/sessions`)
        starts.push(req.postDataJSON().model);
    });
    await page.goto(`${server.url}/projects/${project.id}/new`);
    const draft = page.getByTestId("new-session");
    const input = draft.locator(COMPOSER_EDITOR_SELECTOR).first();
    const notice = draft.getByTestId("draft-policy");
    const model = draft.locator('[data-preflight="model"]');
    await expect(model).toContainText(blocked);
    const suggestion = notice.getByRole("button", { name: `${allowed} · ${profile}` });
    await expect(suggestion).toBeVisible();
    await input.fill("keep this draft");
    await input.press("Enter");
    await expectComposerValue(input, "keep this draft");
    await draft
      .locator('input[type="file"]')
      .first()
      .setInputFiles({ name: "note.txt", mimeType: "text/plain", buffer: Buffer.from("note") });
    const file = draft.getByText("note.txt", { exact: true }).first();
    await expect(file).toBeVisible();
    await draft.screenshot({ path: testInfo.outputPath("denied.png") });
    expect(starts).toEqual([]);
    await suggestion.click();
    const chosen = draft.getByTestId("new-session-picked-model");
    await expect(chosen).toHaveText(`${allowed} · ${profile}`);
    await expect(chosen).toBeVisible();
    await expect(model).toContainText(allowed);
    await expect(notice).toBeHidden();
    await page.route(
      `${server.url}/api/sessions`,
      async (route) => {
        expect(route.request().method()).toBe("POST");
        await allow(blocked, "default");
        await route.continue();
      },
      { times: 1 },
    );
    const refusal = page.waitForResponse(
      (res) => res.request().method() === "POST" && res.url() === `${server.url}/api/sessions`,
    );
    await input.press("Enter");
    const response = await refusal;
    expect(response.status()).toBe(409);
    expect((await response.json()).error.code).toBe("model_not_allowed");
    await expect(file).toBeVisible();
    await expectComposerValue(input, "keep this draft");
    await expect(model).toContainText(allowed);
    expect(readFileSync(log, "utf8")).toBe("");
    await expect(notice).toContainText(allowed);
    const recheck = notice.getByRole("button", { name: "다시 확인" });
    await expect(recheck).toBeEnabled();
    await page.route(
      "**/api/policy/evaluate",
      async (route) => {
        await allow(allowed);
        await route.continue();
      },
      { times: 1 },
    );
    await recheck.click();
    await expect(notice).toBeHidden();
    await input.press("Enter");
    await expect(page).toHaveURL(/\/sessions\//);
    await expect(page.getByText("model-confirmed", { exact: true }).first()).toBeVisible();
    expect(starts).toEqual([allowed, allowed]);
    const session = (await api("GET", new URL(page.url()).pathname, undefined)).session;
    expect(session).toMatchObject({
      provider: "codex",
      model: allowed,
      accountId: profile,
      role: "agent",
      projectId: project.id,
    });
    const checked = checks.filter(
      (check) => check.projectId === project.id && check.model === allowed,
    );
    expect(checked.length).toBeGreaterThan(0);
    for (const check of checked) expect(check.role ?? session.role).toBe(session.role);
    expect(readFileSync(log, "utf8")).toBe(`${allowed}:${profile}\n`);
  } finally {
    await server.stop();
  }
});

test("blocked draft keeps the reason and actions reachable and preserves input through recovery", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  const auth = { authorization: `Bearer ${server.token}` };
  const starts: string[] = [];
  const reason = `설치 출처 확인이 필요합니다. /recovery/${"긴경로".repeat(80)}`;
  try {
    await page.route("**/api/host/status", async (route) => {
      const response = await route.fetch();
      const status = await response.json();
      await route.fulfill({
        response,
        json: {
          ...status,
          hostResources: {
            ...status.hostResources,
            hostName: "작업용 컴퓨터",
            cpuBusyRatio: 1,
            overloaded: true,
            pressureKind: "cpu",
          },
        },
      });
    });
    await page.goto(server.launchUrl);
    const post = async (path: string, data: unknown) => {
      const res = await page.request.post(server.url + path, { headers: auth, data });
      expect(res.ok(), path).toBe(true);
      return res.json();
    };
    await post("/api/setup/complete", {});
    const { project } = await post("/api/projects", {
      source: { type: "local", path: server.repo },
    });
    const policy = "**/api/policy/evaluate";
    await page.route(policy, (route) =>
      route.fulfill({
        json: { allowed: false, code: "install_origin_unknown", reason, effectiveAutonomy: null },
      }),
    );
    page.on("request", (request) => {
      if (request.method() === "POST" && request.url() === `${server.url}/api/sessions`) {
        starts.push(request.url());
      }
    });
    await page.goto(`${server.url}/projects/${project.id}/new`);
    const draft = page.getByTestId("new-session");
    const input = draft.locator(COMPOSER_EDITOR_SELECTOR).first();
    const notice = draft.getByTestId("draft-policy");
    const details = notice.getByRole("button", { name: "복구 방법" });
    const retry = notice.getByRole("button", { name: "다시 확인" });
    const settings = draft.getByTestId("new-session-settings-toggle");
    const tools = draft.getByTestId("new-session-tools-toggle");
    await expect(page.getByText(/작업용 컴퓨터.*바빠요/)).toBeVisible();
    await expect(notice).toContainText("설치 출처");
    await expect(notice).not.toContainText("/recovery/");
    await expect(draft.getByTestId("dictation-target-notice")).toBeHidden();
    await expect(draft.getByTestId("new-session-preflight")).toBeHidden();
    await expect(draft.getByTestId("new-session-starters-panel")).toBeHidden();
    for (const [width, height] of [
      [1280, 800],
      [568, 320],
      [500, 288],
      [320, 360],
      [320, 480],
    ] as const) {
      await page.setViewportSize({ width, height });
      for (const control of [
        settings,
        tools,
        input,
        details,
        retry,
        draft.locator("[data-composer-submit]").first(),
      ]) {
        await expect(control).toBeInViewport({ ratio: 0.99 });
      }
      await settings.click();
      const preflight = draft.getByTestId("new-session-preflight");
      await preflight.scrollIntoViewIfNeeded();
      await expect(preflight).toBeInViewport({ ratio: 0.99 });
      await settings.click();
    }
    await settings.press("Enter");
    await expect(draft.getByTestId("new-session-preflight")).toBeVisible();
    await tools.click();
    await expect(draft.getByTestId("new-session-preflight")).toBeHidden();
    await expect(draft.getByTestId("starter-card-guide")).toBeEnabled();
    await tools.click();
    await input.fill("고치던 초안");
    await input.press("Enter");
    await expect(draft.locator("[data-composer-submit]").first()).toBeDisabled();
    await details.press("Enter");
    const dialog = page.getByRole("dialog", { name: "복구 방법" });
    await expect(dialog).toContainText(reason);
    expect(await dialog.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
    await page.keyboard.press("Escape");
    await expect(details).toBeFocused();
    await page.unroute(policy);
    await retry.click();
    await expect(notice).toBeHidden();
    await expectComposerValue(input, "고치던 초안");
    await expect(draft.locator("[data-composer-submit]").first()).toBeEnabled();
    expect(starts).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("owner install-origin recovery confirms expectedGeneration once and preserves draft without auto-sending", async ({
  page,
}, testInfo) => {
  const server = await startE2eServer({ useAfStub: true });
  const auth = { authorization: `Bearer ${server.token}` };
  const starts: string[] = [];
  const recoveryPosts: { confirm?: unknown; expectedGeneration?: unknown }[] = [];
  const reason = "설치 출처를 확인할 수 없어 확인 복구가 필요합니다.";
  let blocked = true;
  let recoveryMode: "forbidden" | "stale_once" | "ready" = "forbidden";
  let generation = 3;
  try {
    await page.goto(server.launchUrl);
    const post = async (path: string, data: unknown) => {
      const res = await page.request.post(server.url + path, { headers: auth, data });
      expect(res.ok(), path).toBe(true);
      return res.json();
    };
    await post("/api/setup/complete", {});
    const { project } = await post("/api/projects", {
      source: { type: "local", path: server.repo },
    });

    await page.route("**/api/policy/evaluate", async (route) => {
      if (!blocked) {
        await route.continue();
        return;
      }
      await route.fulfill({
        json: { allowed: false, code: "install_origin_unknown", reason, effectiveAutonomy: null },
      });
    });

    await page.route("**/api/settings/install-origin/recovery", async (route) => {
      if (route.request().method() === "GET") {
        if (recoveryMode === "forbidden") {
          await route.fulfill({
            status: 403,
            json: {
              error: {
                code: "owner_required",
                message: "Only the Nara owner can inspect or confirm installation origin recovery.",
              },
            },
          });
          return;
        }
        await route.fulfill({
          json: {
            origin: "legacy_migrated",
            markerState: "missing",
            rollbackState: "none",
            settingsReadable: true,
            allowlistKeyAbsent: true,
            currentLimitResumeMode: null,
            effectiveLimitResumeMode: null,
            settingsGeneration: generation,
            counts: {
              sessions: 2,
              pendingLimitResumes: 0,
              pendingLimitNotifications: 0,
              pendingRestartContinues: 0,
              pendingBotRestartContinues: 0,
              enabledAutomations: 1,
            },
            canConfirm: true,
            blockedCode: null,
            blockedReason: null,
          },
        });
        return;
      }
      const body = route.request().postDataJSON() as {
        confirm?: unknown;
        expectedGeneration?: unknown;
      };
      recoveryPosts.push(body);
      if (recoveryMode === "stale_once") {
        recoveryMode = "ready";
        generation = 4;
        await route.fulfill({
          status: 409,
          json: {
            error: {
              code: "settings_generation_conflict",
              message: "Settings generation changed.",
            },
          },
        });
        return;
      }
      blocked = false;
      await route.fulfill({
        json: {
          ok: true,
          previousMarkerState: "missing",
          origin: "legacy_migrated",
          previousLimitResumeMode: null,
          savedLimitResumeMode: "notify_only",
          seededAllowlist: true,
          closedResumes: 0,
          closedNotifications: 0,
          closedRestartContinues: 0,
          closedBotRestartContinues: 0,
          settingsGeneration: generation + 1,
          counts: {
            sessions: 2,
            pendingLimitResumes: 0,
            pendingLimitNotifications: 0,
            pendingRestartContinues: 0,
            pendingBotRestartContinues: 0,
            enabledAutomations: 1,
          },
        },
      });
    });

    page.on("request", (request) => {
      if (request.method() === "POST" && request.url() === `${server.url}/api/sessions`) {
        starts.push(request.url());
      }
    });

    await page.goto(`${server.url}/projects/${project.id}/new`);
    const draft = page.getByTestId("new-session");
    const input = draft.locator(COMPOSER_EDITOR_SELECTOR).first();
    const notice = draft.getByTestId("draft-policy");
    const details = notice.getByRole("button", { name: "복구 방법" });
    await expect(notice).toContainText("설치 출처");

    await input.fill("설치 출처 복구 후 유지할 초안");
    await draft
      .locator('input[type="file"]')
      .first()
      .setInputFiles({ name: "recovery.txt", mimeType: "text/plain", buffer: Buffer.from("draft") });
    await expect(draft.getByText("recovery.txt", { exact: true }).first()).toBeVisible();

    await details.click();
    await expect(page.getByTestId("install-origin-recovery-forbidden")).toBeVisible();
    await expect(page.getByTestId("install-origin-confirm-btn")).toHaveCount(0);
    expect(recoveryPosts).toEqual([]);
    await page.keyboard.press("Escape");
    await expect(details).toBeFocused();

    recoveryMode = "stale_once";
    await details.click();
    await expect(page.getByTestId("install-origin-generation")).toHaveText("3");
    const checkbox = page.getByTestId("install-origin-confirm-checkbox");
    const confirmBtn = page.getByTestId("install-origin-confirm-btn");
    await expect(confirmBtn).toBeDisabled();
    await checkbox.check();
    await expect(confirmBtn).toBeEnabled();
    await confirmBtn.click();

    await expect(page.getByTestId("install-origin-submit-error")).toBeVisible();
    await expect(page.getByTestId("install-origin-generation")).toHaveText("4");
    await expect(checkbox).not.toBeChecked();
    await expect(confirmBtn).toBeDisabled();
    expect(recoveryPosts).toEqual([{ confirm: true, expectedGeneration: 3 }]);

    await checkbox.check();
    for (const [label, width, height] of [
      ["1280-dark", 1280, 800],
      ["320-dark", 320, 568],
    ] as const) {
      await page.setViewportSize({ width, height });
      await page.screenshot({ path: testInfo.outputPath(`recovery-${label}.png`) });
    }
    await page.setViewportSize({ width: 1280, height: 800 });
    await confirmBtn.click();
    await expect(page.getByRole("dialog", { name: "복구 방법" })).toBeHidden();
    await expect(notice).toBeHidden();
    await expectComposerValue(input, "설치 출처 복구 후 유지할 초안");
    await expect(draft.getByText("recovery.txt", { exact: true }).first()).toBeVisible();
    await expect(draft.locator("[data-composer-submit]").first()).toBeEnabled();
    await page.screenshot({ path: testInfo.outputPath("recovered-1280-dark.png") });
    await page.request.patch(`${server.url}/api/settings`, {
      headers: auth,
      data: { appearance: { theme: "light" } },
    });
    await page.reload();
    await page.setViewportSize({ width: 320, height: 568 });
    await page.screenshot({ path: testInfo.outputPath("recovered-320-light.png") });
    expect(recoveryPosts).toEqual([
      { confirm: true, expectedGeneration: 3 },
      { confirm: true, expectedGeneration: 4 },
    ]);
    expect(starts).toEqual([]);
  } finally {
    await server.stop();
  }
});
