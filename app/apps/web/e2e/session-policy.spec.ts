import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { COMPOSER_EDITOR_SELECTOR, expectComposerValue } from "./support/composer";
import { startProxiedServer } from "./support/proxied-server";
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

test("auxiliary mocked edge-case: owner install-origin recovery 403, stale 409, and ready flow preserves draft", async ({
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
      .setInputFiles({
        name: "recovery.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("draft"),
      });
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

test("real-server owner install-origin recovery unblocks live af-desk-server without route mocks", async ({
  page,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, env) => {
      mkdirSync(join(base, "home"), { recursive: true });
      writeFileSync(join(base, "home", "agentflow.db"), "");
      return env;
    },
  });
  const auth = { authorization: `Bearer ${server.token}` };
  try {
    const inspectBefore = await page.request.get(
      `${server.url}/api/settings/install-origin/recovery`,
      { headers: auth },
    );
    expect(inspectBefore.ok()).toBe(true);
    const beforeJson = (await inspectBefore.json()) as {
      markerState?: string;
      canConfirm?: boolean;
      settingsGeneration?: number;
    };
    expect(beforeJson.markerState).toBe("missing");
    expect(beforeJson.canConfirm).toBe(true);

    const evalBefore = await page.request.post(`${server.url}/api/policy/evaluate`, {
      headers: auth,
      data: { provider: "codex", surface: "session" },
    });
    expect(evalBefore.ok()).toBe(true);
    const evalBeforeJson = (await evalBefore.json()) as { allowed?: boolean; code?: string };
    expect(evalBeforeJson.allowed).toBe(false);
    expect(evalBeforeJson.code).toBe("install_origin_unknown");

    await page.goto(server.launchUrl);
    await page.request.post(`${server.url}/api/setup/complete`, { headers: auth, data: {} });
    const projRes = await page.request.post(`${server.url}/api/projects`, {
      headers: auth,
      data: { source: { type: "local", path: server.repo } },
    });
    expect(projRes.ok()).toBe(true);
    const { project } = (await projRes.json()) as { project: { id: string } };

    const starts: string[] = [];
    page.on("request", (request) => {
      if (request.method() === "POST" && request.url() === `${server.url}/api/sessions`) {
        starts.push(request.url());
      }
    });

    await page.goto(`${server.url}/projects/${project.id}/new`);
    const draft = page.getByTestId("new-session");
    const input = draft.locator(COMPOSER_EDITOR_SELECTOR).first();
    await expect(input).toBeVisible();
    await input.fill("실서버 복구 후 유지할 초안");
    await draft
      .locator('input[type="file"]')
      .first()
      .setInputFiles({
        name: "live-recovery.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("live-draft"),
      });
    await expect(draft.getByText("live-recovery.txt", { exact: true }).first()).toBeVisible();
    const notice = draft.getByTestId("draft-policy");
    await expect(notice).toBeVisible();

    await notice.getByRole("button", { name: "복구 방법" }).click();
    const checkbox = page.getByTestId("install-origin-confirm-checkbox");
    const confirmBtn = page.getByTestId("install-origin-confirm-btn");
    await expect(confirmBtn).toBeDisabled();
    await checkbox.check();
    await expect(confirmBtn).toBeEnabled();

    const shotDir = process.env.AF_B7_SCREENSHOT_DIR;
    if (shotDir) {
      mkdirSync(shotDir, { recursive: true });
      for (const [width, height, label] of [
        [1280, 800, "1280"],
        [320, 640, "320"],
      ] as const) {
        await page.setViewportSize({ width, height });
        for (const theme of ["light", "dark"] as const) {
          await page.request.patch(`${server.url}/api/settings`, {
            headers: auth,
            data: { appearance: { theme, language: "ko" } },
          });
          await page.evaluate((nextTheme) => {
            window.localStorage.setItem(
              "codeden.theme",
              JSON.stringify({ state: { preference: nextTheme }, version: 0 }),
            );
            document.documentElement.classList.toggle("dark", nextTheme === "dark");
            document.documentElement.dataset.theme = nextTheme;
            document.documentElement.style.colorScheme = nextTheme;
          }, theme);
          await expect(confirmBtn).toBeVisible();
          await page.waitForTimeout(200);
          expect(
            await page.evaluate(
              () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
            ),
          ).toBe(true);
          await page.screenshot({
            path: join(shotDir, `5259-install-origin-recovery-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
      await page.setViewportSize({ width: 1280, height: 800 });
    }

    await confirmBtn.click();

    await expect(page.getByRole("dialog", { name: "복구 방법" })).toBeHidden();
    await expect(notice).toBeHidden();
    await expectComposerValue(input, "실서버 복구 후 유지할 초안");
    await expect(draft.getByText("live-recovery.txt", { exact: true }).first()).toBeVisible();
    await expect(input).toBeFocused();
    expect(starts).toEqual([]);

    const evalAfter = await fetch(`${server.url}/api/policy/evaluate`, {
      method: "POST",
      headers: { ...auth, "content-type": "application/json" },
      body: JSON.stringify({ provider: "codex", surface: "session" }),
    });
    expect(evalAfter.ok).toBe(true);
    const evalAfterJson = (await evalAfter.json()) as { allowed?: boolean };
    expect(evalAfterJson.allowed).toBe(true);
  } finally {
    await server.stop();
  }
});

test("real-server thread schedules draft confirm, WS session_schedules live update, and manual run", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  const auth = { authorization: `Bearer ${server.token}` };
  try {
    await page.goto(server.launchUrl);
    await page.request.post(`${server.url}/api/setup/complete`, { headers: auth, data: {} });
    const projRes = await page.request.post(`${server.url}/api/projects`, {
      headers: auth,
      data: { source: { type: "local", path: server.repo } },
    });
    expect(projRes.ok()).toBe(true);
    const { project } = (await projRes.json()) as { project: { id: string } };
    const sessRes = await page.request.post(`${server.url}/api/sessions`, {
      headers: auth,
      data: {
        projectId: project.id,
        role: "agent",
        provider: "codex",
        cwd: server.repo,
        text: "스레드 자동화 실서버 점검",
      },
    });
    expect(sessRes.ok()).toBe(true);
    const { session } = (await sessRes.json()) as { session: { id: string } };

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/sessions/${session.id}`);
    const schedTab = page.getByRole("tab", { name: /스레드 자동화|Thread schedules/ });
    await expect(schedTab).toBeVisible();
    await schedTab.click();

    await expect(page.getByTestId("session-schedules-panel")).toBeVisible();
    const fullPrompt = "매주 월요일 오전 9시 저장소 상태와 열린 작업 요약을 정리해 주세요.";
    const extDraftRes = await page.request.post(
      `${server.url}/api/sessions/${session.id}/schedule-drafts`,
      {
        headers: auth,
        data: {
          requestId: "e2e-ext-draft-1",
          title: "주간 점검",
          promptMd: fullPrompt,
          scheduleText: "매주 월요일 오전 9시",
        },
      },
    );
    expect(extDraftRes.ok()).toBe(true);

    const draftsSection = page.getByTestId("session-schedule-drafts");
    await expect(draftsSection).toBeVisible();
    await expect(draftsSection).toContainText("주간 점검");
    await expect(draftsSection).toContainText(fullPrompt);
    await expect(
      draftsSection.locator("[data-testid^='session-schedule-draft-autonomy-']").first(),
    ).toBeVisible();
    const confirmBtn = draftsSection.locator("[data-testid^='session-schedule-confirm-']").first();
    await expect(confirmBtn).toBeVisible();
    await confirmBtn.click();

    const listSection = page.getByTestId("session-schedules-list");
    await expect(listSection).toBeVisible();
    await expect(listSection).toContainText("주간 점검");

    const listRes = await page.request.get(`${server.url}/api/sessions/${session.id}/schedules`, {
      headers: auth,
    });
    expect(listRes.ok()).toBe(true);
    const listJson = (await listRes.json()) as {
      schedules: Array<{ id: string; revision: string }>;
    };
    const createdSchedule = listJson.schedules[0];
    if (!createdSchedule) throw new Error("expected created schedule");

    const stateBadge = page.getByTestId(`session-schedule-state-${createdSchedule.id}`);
    await expect(stateBadge).toHaveText(/켜짐|Active/);

    const extPauseRes = await page.request.post(
      `${server.url}/api/sessions/${session.id}/schedules/${createdSchedule.id}/pause`,
      {
        headers: auth,
        data: {
          requestId: "e2e-ext-pause-1",
          expectedRevision: createdSchedule.revision,
        },
      },
    );
    expect(extPauseRes.ok()).toBe(true);
    await expect(stateBadge).toHaveText(/일시정지|Paused/);
    await expect(listSection.getByRole("button", { name: /재개|Resume/ })).toBeVisible();

    const pausedList = (await (
      await page.request.get(`${server.url}/api/sessions/${session.id}/schedules`, {
        headers: auth,
      })
    ).json()) as { schedules: Array<{ id: string; revision: string }> };
    const pausedSchedule = pausedList.schedules[0];
    if (!pausedSchedule) throw new Error("expected paused schedule");
    const extResumeRes = await page.request.post(
      `${server.url}/api/sessions/${session.id}/schedules/${createdSchedule.id}/resume`,
      {
        headers: auth,
        data: {
          requestId: "e2e-ext-resume-1",
          expectedRevision: pausedSchedule.revision,
        },
      },
    );
    expect(extResumeRes.ok()).toBe(true);
    await expect(stateBadge).toHaveText(/켜짐|Active/);
    await expect(listSection.getByRole("button", { name: /일시정지|Pause/ })).toBeVisible();

    await expect
      .poll(
        async () => {
          const snapRes = await fetch(`${server.url}/api/snapshot`, { headers: auth });
          if (!snapRes.ok) return "";
          const snap = (await snapRes.json()) as {
            sessions?: Array<{ id: string; status?: string }>;
          };
          return snap.sessions?.find((s) => s.id === session.id)?.status ?? "";
        },
        { timeout: 15_000 },
      )
      .toBe("idle");

    const runResponsePromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        res.url().includes(`/api/sessions/${session.id}/schedules/${createdSchedule.id}/run`),
    );
    await listSection
      .getByRole("button", { name: /지금 실행|Run now/ })
      .first()
      .click();
    const runRes = await runResponsePromise;
    expect(runRes.ok()).toBe(true);
    const runBody = (await runRes.json()) as { run?: { decision?: string } };
    expect(runBody.run?.decision).toBe("started");
    await expect(
      page.getByText(/예약 작업을 지금 실행했어요|Triggered schedule run/),
    ).toBeVisible();

    if (process.env.CAPTURE_PR5282_SHOTS) {
      const shotDir = process.env.CAPTURE_PR5282_SHOTS;
      const row = page.getByTestId(`sidebar-project-task-${session.id}`);
      await expect(row).toBeVisible();
      await page.evaluate(() => {
        document.documentElement.classList.add("dark");
        document.documentElement.dataset.theme = "dark";
      });
      await row.hover();
      await page.screenshot({ path: `${shotDir}/01-desktop-pin-dark.png` });
      await row.click({ button: "right" });
      await page.getByRole("menuitem", { name: /삭제|Delete/ }).click();
      await expect(page.getByTestId(`permanent-delete-dialog-${session.id}`)).toBeVisible();
      await page.getByTestId("confirm-permanent-delete-btn").click();
      await expect(page.getByTestId("delete-session-cascade-schedules-warning")).toBeVisible();
      await expect(page.getByTestId("delete-session-cascade-schedules-warning")).toContainText(
        "주간 점검",
      );
      await page.screenshot({ path: `${shotDir}/02-delete-409-warning-dark.png` });
      await page.evaluate(() => {
        document.documentElement.classList.remove("dark");
        document.documentElement.dataset.theme = "light";
      });
      await page.screenshot({ path: `${shotDir}/03-delete-409-warning-light.png` });
      await page.keyboard.press("Escape");
      await row.hover();
      await page.screenshot({ path: `${shotDir}/04-desktop-pin-light.png` });
    }
  } finally {
    await server.stop();
  }
});

test("#5290 (#5272) multi-hop in-thread context handoff A,B,C->D, newline note, secret_detected retry, mobile:readonly 403, and legacy fork tab against real server", async ({
  page,
  browser,
}, testInfo) => {
  test.setTimeout(150_000);
  const promptLog = testInfo.outputPath("b5-handoff-prompts.txt");
  writeFileSync(promptLog, "");
  const server = await startProxiedServer({
    env: (base, env) => {
      const binDir = join(base, "b5-providers");
      mkdirSync(binDir, { recursive: true });
      const codexBin = join(binDir, "codex");
      const claudeBin = join(binDir, "claude");
      const codexScript = [
        `#!${process.execPath}`,
        'const { appendFileSync, readFileSync } = require("node:fs");',
        "const args = process.argv.slice(2);",
        'if (args[0] === "--version") { console.log("codex-cli 0.99.0"); process.exit(0); }',
        'if (args[0] === "login" && args[1] === "status") { console.log("Logged in using ChatGPT"); process.exit(0); }',
        'if (args[0] === "app-server") {',
        '  const rl = require("node:readline").createInterface({ input: process.stdin });',
        '  rl.on("line", (line) => {',
        '    if (line.includes(\'"method":"initialize"\')) console.log(JSON.stringify({ id: 1, result: {} }));',
        '    else if (line.includes(\'"method":"account/read"\')) console.log(JSON.stringify({ id: 42, result: { account: { type: "chatgpt", planType: "plus" } } }));',
        '    else if (line.includes(\'"method":"model/list"\')) { console.log(JSON.stringify({ id: 2, result: { data: [{ model: "gpt-5.4", isDefault: true }, { model: "gpt-5.4-mini" }] } })); process.exit(0); }',
        "    else console.log(JSON.stringify({ id: 3, result: {} }));",
        "  });",
        "} else {",
        '  const stdin = readFileSync(0, "utf8");',
        `  appendFileSync(${JSON.stringify(promptLog)}, "CODEX:" + JSON.stringify({ args, stdin }) + "\\n");`,
        '  console.log(JSON.stringify({ type: "thread.started", thread_id: "b5-codex-thread" }));',
        '  console.log(JSON.stringify({ type: "item.completed", item: { id: "m-codex", type: "agent_message", text: "codex-handoff-ok" } }));',
        '  console.log(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 5, output_tokens: 5 } }));',
        "}",
      ].join("\n");
      const claudeScript = [
        `#!${process.execPath}`,
        'const { appendFileSync, readFileSync } = require("node:fs");',
        "const args = process.argv.slice(2);",
        'if (args[0] === "--version") { console.log("2.1.353 (Claude Code)"); process.exit(0); }',
        'if (args[0] === "auth" && args[1] === "status") { console.log(JSON.stringify({ loggedIn: true, authMethod: "claude.ai", apiProvider: "firstParty", apiKeySource: "none", subscriptionType: "max" })); process.exit(0); }',
        'if (args.includes("--input-format")) {',
        '  const rl = require("node:readline").createInterface({ input: process.stdin });',
        '  rl.on("line", () => {',
        '    console.log(JSON.stringify({ type: "control_response", response: { subtype: "success", request_id: "req_1", response: { models: [{ value: "claude-sonnet-4-5", displayName: "Claude Sonnet 4.5", supportedEffortLevels: ["high"] }] } } }));',
        "    process.exit(0);",
        "  });",
        "} else {",
        '  const pIdx = args.indexOf("-p");',
        '  const nextArg = pIdx >= 0 ? (args[pIdx + 1] ?? "") : "";',
        '  const prompt = !nextArg || nextArg.startsWith("--") ? readFileSync(0, "utf8") : nextArg;',
        `  appendFileSync(${JSON.stringify(promptLog)}, "CLAUDE:" + JSON.stringify({ args, prompt }) + "\\n");`,
        '  console.log(JSON.stringify({ type: "system", subtype: "init", session_id: "b5-claude-sess" }));',
        '  console.log(JSON.stringify({ type: "assistant", message: { id: "m-claude", content: [{ type: "text", text: "claude-handoff-ok" }] } }));',
        '  console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "b5-claude-sess", result: "claude-handoff-ok" }));',
        "}",
      ].join("\n");
      const unifiedBin = join(binDir, "provider-stub");
      const unifiedScript = [
        `#!${process.execPath}`,
        'const { appendFileSync, readFileSync } = require("node:fs");',
        "const args = process.argv.slice(2);",
        'if (args.includes("exec") || args[0] === "app-server" || (args[0] === "login" && args[1] === "status")) {',
        '  if (args[0] === "login" && args[1] === "status") { console.log("Logged in using ChatGPT"); process.exit(0); }',
        '  if (args[0] === "app-server") {',
        '    const rl = require("node:readline").createInterface({ input: process.stdin });',
        '    rl.on("line", (line) => {',
        '      if (line.includes(\'"method":"initialize"\')) console.log(JSON.stringify({ id: 1, result: {} }));',
        '      else if (line.includes(\'"method":"account/read"\')) console.log(JSON.stringify({ id: 42, result: { account: { type: "chatgpt", planType: "plus" } } }));',
        '      else if (line.includes(\'"method":"model/list"\')) { console.log(JSON.stringify({ id: 2, result: { data: [{ model: "gpt-5.4", isDefault: true }, { model: "gpt-5.4-mini" }] } })); process.exit(0); }',
        "      else console.log(JSON.stringify({ id: 3, result: {} }));",
        "    });",
        "  } else {",
        '    const stdin = readFileSync(0, "utf8");',
        `    appendFileSync(${JSON.stringify(promptLog)}, "CODEX:" + JSON.stringify({ args, stdin }) + "\\n");`,
        '    console.log(JSON.stringify({ type: "thread.started", thread_id: "b5-codex-thread" }));',
        '    console.log(JSON.stringify({ type: "item.completed", item: { id: "m-codex", type: "agent_message", text: "codex-handoff-ok" } }));',
        '    console.log(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 5, output_tokens: 5 } }));',
        "  }",
        "} else {",
        '  if (args[0] === "--version") { console.log("2.1.353 (Claude Code)"); process.exit(0); }',
        '  if (args[0] === "auth" && args[1] === "status") { console.log(JSON.stringify({ loggedIn: true, authMethod: "claude.ai", apiProvider: "firstParty", apiKeySource: "none", subscriptionType: "max" })); process.exit(0); }',
        '  if (args.includes("--input-format")) {',
        '    const rl = require("node:readline").createInterface({ input: process.stdin });',
        '    rl.on("line", () => {',
        '      console.log(JSON.stringify({ type: "control_response", response: { subtype: "success", request_id: "req_1", response: { models: [{ value: "claude-sonnet-4-5", displayName: "Claude Sonnet 4.5", supportedEffortLevels: ["high"] }] } } }));',
        "      process.exit(0);",
        "    });",
        "  } else {",
        '    const pIdx = args.indexOf("-p");',
        '    const nextArg = pIdx >= 0 ? (args[pIdx + 1] ?? "") : "";',
        '    const prompt = !nextArg || nextArg.startsWith("--") ? readFileSync(0, "utf8") : nextArg;',
        `    appendFileSync(${JSON.stringify(promptLog)}, "CLAUDE:" + JSON.stringify({ args, prompt }) + "\\n");`,
        '    console.log(JSON.stringify({ type: "system", subtype: "init", session_id: "b5-claude-sess" }));',
        '    console.log(JSON.stringify({ type: "assistant", message: { id: "m-claude", content: [{ type: "text", text: "claude-handoff-ok" }] } }));',
        '    console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "b5-claude-sess", result: "claude-handoff-ok" }));',
        "  }",
        "}",
      ].join("\n");
      writeFileSync(codexBin, `${codexScript}\n`, { mode: 0o755 });
      writeFileSync(claudeBin, `${claudeScript}\n`, { mode: 0o755 });
      writeFileSync(unifiedBin, `${unifiedScript}\n`, { mode: 0o755 });
      return {
        ...env,
        PATH: `${binDir}:${env.PATH}`,
        AFDESK_TEST_PROVIDER_BIN: unifiedBin,
        AFDESK_TEST_DISCOVERY_BIN_CODEX: codexBin,
        AFDESK_TEST_DISCOVERY_BIN_CLAUDE: claudeBin,
        AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "absent-agy"),
      };
    },
  });
  const auth = { authorization: `Bearer ${server.token}` };
  const api = async <T>(method: string, path: string, body?: unknown): Promise<T> => {
    const res = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      headers: auth,
      data: body,
    });
    const text = await res.text();
    expect(res.ok(), `${method} ${path} ${res.status()}: ${text}`).toBe(true);
    return JSON.parse(text) as T;
  };
  const readBodyLuminance = () =>
    page.evaluate(() => {
      const bg = window.getComputedStyle(document.body).backgroundColor;
      const match = bg.match(/\d+/g);
      if (!match || match.length < 3) return { bg, lum: -1 };
      const [r, g, b] = match.slice(0, 3).map(Number);
      return { bg, lum: Math.round(((r ?? 0) + (g ?? 0) + (b ?? 0)) / 3) };
    });
  const applyTheme = async (theme: "light" | "dark") => {
    await api("PATCH", "/settings", { appearance: { theme, language: "ko" } });
    await expect
      .poll(async () => {
        const { lum } = await readBodyLuminance();
        return theme === "dark" ? lum >= 0 && lum < 80 : lum > 180;
      })
      .toBe(true);
  };
  try {
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { theme: "light", language: "ko" } });
    const snap = await api<{ capabilities?: { items?: Record<string, { state?: string }> } }>(
      "GET",
      "/snapshot",
    );
    expect(snap.capabilities?.items?.["sessions.handoff"]?.state).toBe("available");

    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const started = await api<{ session?: { id: string }; sessionId?: string }>(
      "POST",
      "/sessions",
      {
        projectId: project.id,
        provider: "codex",
        model: "gpt-5.4",
        role: "agent",
        purpose: "Batch5 다중 인계",
        input: { text: "인계 시작" },
      },
    );
    const sid = started.session?.id ?? started.sessionId ?? "";
    expect(sid).toBeTruthy();
    await expect
      .poll(
        async () =>
          (await api<{ session: { status: string } }>("GET", `/sessions/${sid}`)).session.status,
        {
          timeout: 20_000,
        },
      )
      .toBe("idle");

    const hop1 = await api<{
      session: { id: string; provider: string; model: string | null };
      contextHandoff: { seqIndex: number; sources: unknown[] };
    }>("POST", `/sessions/${sid}/context-handoff`, {
      provider: "codex",
      model: "gpt-5.4-mini",
    });
    expect(hop1.session.id).toBe(sid);
    expect(hop1.contextHandoff.seqIndex).toBe(1);
    expect(hop1.contextHandoff.sources).toHaveLength(1);

    const hop2 = await api<{
      session: { id: string; provider: string; model: string | null };
      contextHandoff: { seqIndex: number; sources: unknown[] };
    }>("POST", `/sessions/${sid}/context-handoff`, {
      provider: "claude",
      model: "claude-sonnet-4-5",
    });
    expect(hop2.session.id).toBe(sid);
    expect(hop2.contextHandoff.seqIndex).toBe(2);
    expect(hop2.contextHandoff.sources).toHaveLength(2);

    const overLimitRes = await page.request.post(
      `${server.url}/api/sessions/${sid}/context-handoff`,
      {
        headers: auth,
        data: {
          provider: "codex",
          model: "gpt-5.4",
          note: "a".repeat(4_001),
        },
      },
    );
    expect(overLimitRes.status()).toBe(400);

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.setViewportSize({ width: 1280, height: 800 });
    await applyTheme("light");
    await page.goto(`${server.url}/sessions/${sid}`);

    await page.getByRole("button", { name: "더보기" }).click();
    await page.getByRole("menuitem", { name: /인계/ }).click();

    const dialog = page.getByTestId("handoff-dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByTestId("handoff-mode-in-thread")).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(dialog.getByTestId("handoff-mode-fork")).toBeVisible();

    const noteField = dialog.locator("#handoff-note");
    await expect(noteField).toHaveAttribute("maxlength", "4000");

    const syntheticSecret = ["sk", "ant", "api03", "TestSecretValue1234567890abcdefghij"].join("-");
    await noteField.fill(`token=${syntheticSecret}`);
    const secretRespPromise = page.waitForResponse(
      (r) =>
        new URL(r.url()).pathname === `/api/sessions/${sid}/context-handoff` &&
        r.request().method() === "POST",
    );
    await dialog.getByTestId("handoff-submit-btn").click();
    const secretResp = await secretRespPromise;
    expect(secretResp.status()).toBe(400);
    const secretBody = (await secretResp.json()) as { error?: { code?: string } };
    expect(secretBody.error?.code).toBe("secret_detected");

    const failedBanner = dialog.locator(
      '[data-testid="context-handoff-line"][data-state="failed"]',
    );
    await expect(failedBanner).toBeVisible();
    await expect(failedBanner).toContainText("비밀 값");
    await expect(failedBanner.getByTestId("context-handoff-cancel")).toBeVisible();
    await expect(failedBanner.getByTestId("context-handoff-retry")).toBeVisible();

    const shotDir = process.env.AF_B5_SCREENSHOT_DIR;
    if (shotDir) {
      mkdirSync(shotDir, { recursive: true });
      for (const [width, height, label] of [
        [1280, 800, "1280x800"],
        [320, 640, "320x640"],
      ] as const) {
        await page.setViewportSize({ width, height });
        for (const theme of ["light", "dark"] as const) {
          await applyTheme(theme);
          await expect(failedBanner).toBeVisible();
          expect(
            await page.evaluate(
              () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
            ),
          ).toBe(true);
          await page.screenshot({
            path: join(shotDir, `b5-handoff-error-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
      await page.setViewportSize({ width: 1280, height: 800 });
      await applyTheme("light");
    }

    const retrySecretPromise = page.waitForResponse(
      (r) =>
        new URL(r.url()).pathname === `/api/sessions/${sid}/context-handoff` &&
        r.request().method() === "POST",
    );
    await failedBanner.getByTestId("context-handoff-retry").click();
    const retrySecretResp = await retrySecretPromise;
    expect(retrySecretResp.status()).toBe(400);
    await expect(failedBanner).toBeVisible();

    const multilineNote = "1단계 확인 완료\n2단계 테스트 계속 진행";
    await noteField.fill(multilineNote);
    await expect(failedBanner).toHaveCount(0);
    const okRespPromise = page.waitForResponse(
      (r) =>
        new URL(r.url()).pathname === `/api/sessions/${sid}/context-handoff` &&
        r.request().method() === "POST",
    );
    await dialog.getByTestId("handoff-submit-btn").click();
    const okResp = await okRespPromise;
    expect(okResp.status()).toBe(200);
    await expect(dialog).toBeHidden();
    expect(page.url()).toContain(`/sessions/${sid}`);

    const handoffLines = page.getByTestId("context-handoff-line");
    await expect(handoffLines.last()).toBeVisible();
    const lastLineSteps = handoffLines.last().getByTestId("context-handoff-step");
    await expect(lastLineSteps).toHaveCount(4);
    await expect(lastLineSteps.nth(0)).toContainText("gpt-5.4");
    await expect(lastLineSteps.nth(1)).toContainText("gpt-5.4-mini");
    await expect(lastLineSteps.nth(2)).toContainText("claude-sonnet-4-5");
    await expect(lastLineSteps.nth(3)).toContainText(/Codex|gpt-5\.4/);

    await page.reload();
    await expect(
      page.getByTestId("context-handoff-line").last().getByTestId("context-handoff-step"),
    ).toHaveCount(4);

    if (shotDir) {
      for (const [width, height, label] of [
        [1280, 800, "1280x800"],
        [320, 640, "320x640"],
      ] as const) {
        await page.setViewportSize({ width, height });
        for (const theme of ["light", "dark"] as const) {
          await applyTheme(theme);
          await expect(handoffLines.last()).toBeVisible();
          expect(
            await page.evaluate(
              () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
            ),
          ).toBe(true);
          await page.screenshot({
            path: join(shotDir, `b5-handoff-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
      await page.setViewportSize({ width: 1280, height: 800 });
      await applyTheme("light");
    }

    await api("POST", `/sessions/${sid}/messages`, { text: "인계 메모 확인" });
    await expect
      .poll(
        async () =>
          (await api<{ session: { status: string } }>("GET", `/sessions/${sid}`)).session.status,
        {
          timeout: 20_000,
        },
      )
      .toBe("idle");
    const logged = readFileSync(promptLog, "utf8");
    expect(logged).toContain("[Context Handoff Note]");
    expect(logged).toContain("1단계 확인 완료");
    expect(logged).toContain("2단계 테스트 계속 진행");

    const { code } = await api<{ code: string }>("POST", "/network/mobile-pair", {
      scope: "mobile:readonly",
      allowLoopback: true,
    });
    const paired = await api<{ sessionToken: string; scope: string; boundHost: string }>(
      "POST",
      "/auth/pair/exchange",
      {
        code,
        deviceName: "b5-readonly",
        scope: "mobile:readonly",
      },
    );
    expect(paired.scope).toBe("mobile:readonly");
    const roHandoffRes = await fetch(
      `http://${paired.boundHost}/api/sessions/${sid}/context-handoff`,
      {
        method: "POST",
        headers: {
          authorization: `Bearer ${paired.sessionToken}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({ provider: "claude", model: "claude-sonnet-4-5" }),
      },
    );
    expect(roHandoffRes.status).toBe(403);
    const roHandoffJson = (await roHandoffRes.json()) as { error?: { code?: string } };
    expect(["forbidden", "readonly_forbidden"]).toContain(roHandoffJson.error?.code);

    const roSessionRes = await fetch(`http://${paired.boundHost}/api/sessions/${sid}`, {
      headers: { authorization: `Bearer ${paired.sessionToken}` },
    });
    expect(roSessionRes.ok).toBe(true);
    const roSessionJson = (await roSessionRes.json()) as {
      session: {
        contextHandoff?: {
          sources: Array<{ accountDisplayName?: string }>;
          target: { accountDisplayName?: string };
        };
      };
    };
    expect(roSessionJson.session.contextHandoff?.sources.length).toBe(3);
    for (const hop of [
      ...(roSessionJson.session.contextHandoff?.sources ?? []),
      ...(roSessionJson.session.contextHandoff?.target
        ? [roSessionJson.session.contextHandoff.target]
        : []),
    ]) {
      expect(hop.accountDisplayName).toBeUndefined();
    }

    const roContext = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      extraHTTPHeaders: { authorization: `Bearer ${paired.sessionToken}` },
    });
    try {
      const roPage = await roContext.newPage();
      await roPage.goto(`http://${paired.boundHost}/sessions/${sid}`, {
        waitUntil: "networkidle",
      });
      await roPage.getByRole("button", { name: "더보기" }).click();
      const roHandoffMenuItem = roPage.getByRole("menuitem", { name: /인계/ });
      await expect(roHandoffMenuItem).toBeVisible();
      await expect(roHandoffMenuItem).toHaveAttribute("aria-disabled", "true");
    } finally {
      await roContext.close();
    }

    await page.getByRole("button", { name: "더보기" }).click();
    await page.getByRole("menuitem", { name: /인계/ }).click();
    const forkDialog = page.getByTestId("handoff-dialog");
    await expect(forkDialog).toBeVisible();
    await forkDialog.getByTestId("handoff-mode-fork").click();
    await expect(forkDialog.getByTestId("handoff-mode-fork")).toHaveAttribute(
      "aria-selected",
      "true",
    );
    const forkRespPromise = page.waitForResponse(
      (r) =>
        new URL(r.url()).pathname === `/api/sessions/${sid}/handoff` &&
        r.request().method() === "POST",
    );
    await forkDialog.getByTestId("handoff-submit-btn").click();
    const forkResp = await forkRespPromise;
    expect(forkResp.status()).toBe(200);
    const forkJson = (await forkResp.json()) as { sessionId: string };
    expect(forkJson.sessionId).toBeTruthy();
    expect(forkJson.sessionId).not.toBe(sid);
    await expect(forkDialog).toBeHidden();
    await expect(page).toHaveURL(new RegExp(`/sessions/${forkJson.sessionId}`));

    const clearHandoffCap = server.onPageRequest("/api/snapshot", async (ctx) => {
      const upstream = await ctx.forward();
      const body = upstream.json<{
        capabilities?: { items?: Record<string, unknown> };
      }>();
      const items = { ...(body.capabilities?.items ?? {}) };
      delete items["sessions.handoff"];
      return {
        status: upstream.status,
        json: {
          ...body,
          capabilities: {
            ...(body.capabilities ?? { schema: 1 }),
            items,
          },
        },
      };
    });
    try {
      await page.goto(`${server.url}/sessions/${sid}`, { waitUntil: "networkidle" });
      await page.getByRole("button", { name: "더보기" }).click();
      await expect(page.getByRole("menuitem", { name: /인계/ })).toHaveCount(0);
    } finally {
      clearHandoffCap();
    }
  } finally {
    await server.stop();
  }
});
