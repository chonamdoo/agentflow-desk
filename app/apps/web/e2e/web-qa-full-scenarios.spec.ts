import { mkdirSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { proxyPageTraffic } from "./support/proxied-server";
import { startE2eServer } from "./support/server";

type Box = { x: number; y: number; width: number; height: number };

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function apiAt<T>(
  page: Page,
  baseUrl: string,
  token: string,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${baseUrl}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${token}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  return apiAt<T>(page, env("CODEDEN_E2E_URL"), env("CODEDEN_E2E_TOKEN"), method, path, body);
}

const EXPECTED_OPTIONAL_STATUS_PATHS: ReadonlyArray<{ status: number; pattern: RegExp }> = [
  { status: 404, pattern: /^\/api\/updates$/ },
  { status: 404, pattern: /^\/api\/projects\/[^/]+\/vision$/ },
  { status: 404, pattern: /^\/api\/automations(\/upcoming)?$/ },
  { status: 409, pattern: /^\/api\/sessions\/[^/]+\/diff$/ },
];

const CHROMIUM_RESOURCE_STATUS_MESSAGES = new Set([
  "Failed to load resource: the server responded with a status of 404 (Not Found)",
  "Failed to load resource: the server responded with a status of 409 (Conflict)",
]);

function trackErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("pageerror", (err) => {
    errors.push(`pageerror: ${err.message}`);
  });
  page.on("response", (res) => {
    const status = res.status();
    if (status < 400) return;
    const pathname = new URL(res.url()).pathname;
    if (
      EXPECTED_OPTIONAL_STATUS_PATHS.some(
        (rule) => rule.status === status && rule.pattern.test(pathname),
      )
    ) {
      return;
    }
    errors.push(`http.${status}: ${res.request().method()} ${pathname}`);
  });
  page.on("console", (msg) => {
    if (msg.type() !== "error") return;
    const text = msg.text();
    if (CHROMIUM_RESOURCE_STATUS_MESSAGES.has(text)) {
      return;
    }
    errors.push(`console.error: ${text}`);
  });
  return errors;
}

async function requireBox(locator: Locator, label: string): Promise<Box> {
  await expect(locator, `${label} should be visible`).toBeVisible();
  const box = await locator.boundingBox();
  expect(box, `${label} should have a boundingBox`).not.toBeNull();
  return box as Box;
}

async function authenticateAndCompleteSetup(page: Page): Promise<void> {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
}

const koQA = test.extend({ locale: "ko-KR" });

koQA("S-01: first-run setup checklist and full navigation across core routes", async ({ page }) => {
  const errors = trackErrors(page);

  await test.step("verify setup checklist and skip setup into orchestrator home", async () => {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    if (!page.url().endsWith("/setup")) {
      await page.goto(`${env("CODEDEN_E2E_URL")}/setup`);
    }
    const checklist = page.getByTestId("setup-checklist");
    await expect(checklist).toBeVisible();
    await expect(checklist.getByText(/확인 중…|Checking…/)).toHaveCount(0, { timeout: 60_000 });
    for (const id of ["claude", "codex", "agy", "gh", "git", "node"]) {
      await expect(checklist.locator(`[data-check=${id}]`)).toBeVisible();
    }
    await page.getByRole("button", { name: /건너뛰기|Skip setup|닫기|Close/ }).click();
    await expect(page).not.toHaveURL(/\/setup$/);
    await page.goto(`${env("CODEDEN_E2E_URL")}/home`);
    await expect(page).not.toHaveURL(/\/home$/);
  });

  const routes: ReadonlyArray<{ path: string; verify: () => Promise<Locator> }> = [
    {
      path: "/home",
      verify: async () => {
        const start = page
          .getByLabel("메시지", { exact: true })
          .or(page.getByTestId("first-project"));
        await expect(start.first()).toBeVisible();
        await expect(page).not.toHaveURL(/\/home$/);
        return start.first();
      },
    },
    {
      path: "/inbox",
      verify: async () => {
        const el = page.getByTestId("inbox-filter-bar");
        await expect(el).toBeVisible();
        return el;
      },
    },
    {
      path: "/bots",
      verify: async () => {
        const el = page.getByTestId("bots-roster-section");
        await expect(el).toBeVisible();
        return el;
      },
    },
    {
      path: "/channels",
      verify: async () => {
        const el = page.getByTestId("connections-hub");
        await expect(el).toBeVisible();
        return el;
      },
    },
    {
      path: "/reports",
      verify: async () => {
        const el = page.getByTestId("reports-page");
        await expect(el).toBeVisible();
        return el;
      },
    },
    {
      path: "/incidents",
      verify: async () => {
        const el = page.getByTestId("incidents-page");
        await expect(el).toBeVisible();
        await expect(page.getByTestId("incidents-policy-notice")).toBeVisible();
        await expect(page.getByText(/초안 \d+건 · 민감 \d+건/)).toBeVisible();
        await expect(page.getByTestId("incidents-shareable-list")).toBeVisible();
        await expect(el).not.toContainText("Invalid input");
        return el;
      },
    },
    {
      path: "/think",
      verify: async () => {
        const el = page.getByTestId("think-studio-page");
        await expect(el).toBeVisible();
        return el;
      },
    },
    {
      path: "/settings/general",
      verify: async () => {
        const heading = page.getByRole("heading", { name: "설정" });
        await expect(heading).toBeVisible();
        await expect(page.getByText("화면 표시")).toBeVisible();
        return page.locator("main").first();
      },
    },
  ];

  await test.step("navigate all 8 core routes with zero errors and positive layout boxes", async () => {
    for (const entry of routes) {
      await page.goto(`${env("CODEDEN_E2E_URL")}${entry.path}`);
      const target = await entry.verify();
      const box = await requireBox(target, entry.path);
      expect(box.height, `${entry.path} height`).toBeGreaterThan(0);
    }
    expect(errors).toEqual([]);
  });
});

test("S-03: Bot Platform full flow (pack install, routine toggle, L0->L2, direct run, reload persistence, E-Stop)", async ({
  page,
}) => {
  const errors = trackErrors(page);
  await authenticateAndCompleteSetup(page);
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots`);

  const botsPage = page.getByTestId("bots-page");

  await test.step("verify bots list renders with positive height", async () => {
    const box = await requireBox(botsPage, "bots-page");
    expect(box.height).toBeGreaterThan(0);
  });

  const installPack = async (packId: string, expectedName: string) => {
    if ((await page.getByTestId("bot-back-to-list-btn").count()) > 0) {
      await page.getByTestId("bot-back-to-list-btn").click();
    }
    const installBtn = page.getByTestId(`install-pack-btn-${packId}`);
    await installBtn.scrollIntoViewIfNeeded();
    await installBtn.click();
    const modal = page.getByTestId("bot-pack-installer-modal");
    await expect(modal).toBeVisible();
    await modal.getByRole("checkbox").check();
    await modal.getByRole("button", { name: "안전 모드로 추가" }).click();
    await expect(modal).toBeHidden();
    const thread = page.getByTestId("bot-thread-view");
    await expect(thread).toBeVisible();
    await expect(thread.getByRole("heading", { name: expectedName })).toBeVisible();
  };

  await test.step("install Coding Coordinator Bot and confirm auto-focus on bot-thread-view", async () => {
    await installPack("coding_coordinator", "Coding Coordinator Bot");
    await expect(page.getByTestId("bot-setup-guidance")).toBeVisible();
  });

  await test.step("install Research & Watch Bot and toggle its routine via routine-toggle-*", async () => {
    await installPack("research_watch", "Research & Watch Bot");
    await page.getByTestId("ambient-actions").click();
    await page.getByTestId("toggle-inspector-btn").click();
    const inspector = page.getByTestId("bot-inspector");
    await expect(inspector).toBeVisible();
    const routinesDisclosure = inspector.getByTestId("inspector-disclosure-routines");
    await routinesDisclosure.locator("summary").click();
    const routinesPanel = page.getByTestId("inspector-panel-routines");
    await expect(routinesPanel).toBeVisible();
    const toggleBtn = routinesPanel.getByTestId(/^routine-toggle-(?:.+:)?daily_watch_brief$/);
    await expect(toggleBtn).toBeVisible();
    await expect(toggleBtn).toHaveText("다시 켜기");
    await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().includes("/api/bots/") &&
          res.url().includes("/routines/") &&
          res.request().method() === "PATCH" &&
          res.status() === 200,
      ),
      toggleBtn.click(),
    ]);
    await expect(toggleBtn).toHaveText("멈춤");
    await expect(routinesPanel.getByText("활성", { exact: true }).first()).toBeVisible();
  });

  await test.step("adjust autonomy mode from L0 to L2", async () => {
    const inspector = page.getByTestId("bot-inspector");
    await inspector.getByRole("tab", { name: "확인 기준" }).click();
    const mode2Btn = inspector.getByTestId("autonomy-mode-btn-2");
    await expect(mode2Btn).toBeVisible();
    await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().includes("/api/bots/") &&
          res.request().method() === "PATCH" &&
          res.status() === 200,
      ),
      mode2Btn.click(),
    ]);
    await expect(mode2Btn).toContainText("선택됨");
    await expect(inspector.getByRole("button", { name: "바로 실행", exact: true })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });

  const promptText = `QA direct run ${Date.now()} ${"scroll-check-segment ".repeat(180).trim()}`;

  await test.step("submit direct prompt via bot-run-form and verify run persistence across reload", async () => {
    const form = page.getByTestId("bot-run-form");
    await expect(form).toBeVisible();
    const input = page.getByTestId("bot-run-prompt-input");
    const submitBtn = page.getByTestId("bot-run-submit-btn");
    await input.fill(promptText);
    await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().includes("/api/bots/") &&
          (res.url().endsWith("/messages") || res.url().endsWith("/runs")) &&
          res.request().method() === "POST" &&
          res.ok(),
      ),
      submitBtn.click(),
    ]);

    const threadView = page.getByTestId("bot-thread-view");
    await expect(threadView).toContainText(promptText);
    await expect(threadView).toContainText("ok");

    await page.reload();
    await expect(page.getByTestId("bot-workspace")).toBeVisible();
    const botSidebarLink = page
      .getByTestId("sidebar-bots-section")
      .getByRole("link", { name: /Research & Watch Bot/ })
      .first();
    await botSidebarLink.click();
    await expect(page.getByTestId("bot-thread-view")).toContainText(promptText);
    await page.getByTestId("ambient-actions").click();
    await page.getByTestId("toggle-inspector-btn").click();
    const inspector = page.getByTestId("bot-inspector");
    await inspector.getByRole("tab", { name: "확인 기준" }).click();
    await expect(inspector.getByRole("button", { name: "바로 실행", exact: true })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });

  await test.step("hides global E-Stop engage controls and recovers when already halted", async () => {
    const estopBtn = page.getByTestId("estop-toggle-btn");
    const statusBar = page.getByTestId("bots-status-bar");
    const header = page.getByTestId("bots-page").locator("header").first();
    await expect(header.getByRole("heading", { level: 1 })).toHaveClass(/sr-only/);
    await expect(statusBar).toHaveCount(0);
    await expect(estopBtn).toHaveCount(0);
    await expect(page.getByLabel("운영 상태 더보기")).toHaveCount(0);

    const engageRes = await page.request.post(`${env("CODEDEN_E2E_URL")}/api/bots/estop`, {
      data: { active: true, reason: "qa_seed_estop" },
    });
    expect(engageRes.ok()).toBe(true);
    await expect(statusBar).toContainText("전체 봇 멈춤 활성");
    await expect(estopBtn).toHaveAccessibleName("전체 봇 다시 켜기");
    await expect(estopBtn).toBeVisible();
    await expect(page.getByTestId("bot-run-prompt-input")).toBeDisabled();

    const content = page.getByTestId("bots-content-scroll");
    const bar = await statusBar.boundingBox();
    const pane = await content.boundingBox();
    if (!bar || !pane) throw new Error("Missing bot page bounds");
    expect(pane.y).toBeGreaterThanOrEqual(bar.y + bar.height);

    await estopBtn.focus();
    await estopBtn.press("Enter");
    await expect(statusBar).toHaveCount(0);
    await expect(estopBtn).toHaveCount(0);
    await expect
      .poll(() =>
        page.evaluate(() => {
          const active = document.activeElement;
          return Boolean(active && active !== document.body && active !== document.documentElement);
        }),
      )
      .toBe(true);
    await expect(page.getByTestId(/^bot-header-avatar-/)).toHaveAttribute("data-bot-state", "IDLE");
    await expect(page.getByTestId("bot-run-prompt-input")).toBeEnabled();
  });

  expect(errors).toEqual([]);
});

test("S-04: custom bot creation, pause/resume, and archive lifecycle", async ({ page }) => {
  const errors = trackErrors(page);
  await authenticateAndCompleteSetup(page);
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots`);

  const botName = `QA Custom Bot ${Date.now()}`;

  await test.step("create a custom bot via open-create-bot-btn", async () => {
    await page.getByTestId("open-create-bot-btn").click();
    const modal = page.getByTestId("bot-create-modal");
    await expect(modal).toBeVisible();
    await modal.getByLabel("Bot display name").fill(botName);
    await modal.getByLabel("Bot role").fill("Deterministic QA verification specialist");
    await modal.getByRole("button", { name: "Create Bot" }).click();
    await expect(modal).toBeHidden();
    await expect(
      page.getByTestId("bot-thread-view").getByRole("heading", { name: botName }),
    ).toBeVisible();
  });

  await test.step("pause and resume the custom bot via inspector-toggle-bot-state", async () => {
    await page.getByTestId("ambient-actions").click();
    await page.getByTestId("toggle-inspector-btn").click();
    await expect(page.getByTestId("bot-inspector")).toBeVisible();
    const toggleBtn = page.getByTestId("inspector-toggle-bot-state");
    await expect(toggleBtn).toHaveText("봇 일시 정지");
    await toggleBtn.click();
    const pauseDialog = page.getByTestId("bot-pause-dialog");
    await expect(pauseDialog).toContainText(botName);
    await pauseDialog.getByRole("button", { name: /^(취소|Cancel)$/ }).click();
    await expect(pauseDialog).toBeHidden();
    await expect(toggleBtn).toHaveText("봇 일시 정지");
    await toggleBtn.click();
    await pauseDialog.getByTestId("bot-pause-confirm").click();
    await expect(toggleBtn).toHaveText("봇 재개");
    await expect(page.getByTestId("bot-thread-view")).toContainText("멈춤");
    await expect(page.getByTestId("bot-run-prompt-input")).toHaveAttribute(
      "data-placeholder",
      /봇 설정에서 다시 켤 수 있습니다/,
    );

    await toggleBtn.click();
    await expect(toggleBtn).toHaveText("봇 일시 정지");
    await expect(page.getByTestId("bot-thread-view")).toContainText("대기");
    await expect(page.getByTestId("bot-run-prompt-input")).toBeEnabled();
    await expect(page.getByTestId("bot-run-prompt-input")).not.toHaveAttribute(
      "data-placeholder",
      /봇 설정에서 다시 켤 수 있습니다/,
    );
  });

  await test.step("archive the custom bot via inspector-archive-bot with cancel then confirm and verify removal after reload", async () => {
    await page.getByTestId("inspector-archive-bot").click();
    const archiveDialog = page.getByTestId("bot-archive-dialog");
    await expect(archiveDialog).toContainText(botName);
    await archiveDialog.getByTestId("bot-archive-cancel").click();
    await expect(archiveDialog).toBeHidden();
    await expect(
      page.getByTestId("sidebar-bots-section").getByRole("link", { name: new RegExp(botName) }),
    ).toHaveCount(1);

    await page.getByTestId("inspector-archive-bot").click();
    const [deleteRes] = await Promise.all([
      page.waitForResponse(
        (res) =>
          res.url().includes("/api/bots/") &&
          res.request().method() === "DELETE" &&
          res.status() === 200,
      ),
      archiveDialog.getByTestId("bot-archive-confirm").click(),
    ]);
    const deleteJson = (await deleteRes.json()) as {
      ok?: boolean;
      bot?: { state?: string };
    };
    expect(deleteJson.ok).toBe(true);
    expect(deleteJson.bot?.state).toBe("archived");
    await expect(
      page.getByTestId("sidebar-bots-section").getByRole("link", { name: new RegExp(botName) }),
    ).toHaveCount(0);
    await page.reload();
    await expect(
      page.getByTestId("sidebar-bots-section").getByRole("link", { name: new RegExp(botName) }),
    ).toHaveCount(0);
  });

  expect(errors).toEqual([]);
});

koQA("S-06: Channels and Inbox filters have no console or page errors", async ({ page }) => {
  const errors = trackErrors(page);
  await authenticateAndCompleteSetup(page);

  await test.step("exercise all 5 tabs on /channels", async () => {
    await page.goto(`${env("CODEDEN_E2E_URL")}/channels`);
    await expect(page.getByTestId("connections-hub")).toBeVisible();
    await expect(page.getByTestId("connections-channels-panel")).toBeVisible();
    await expect(page.getByTestId("channels-active-section")).toBeVisible();
    await expect(page.getByTestId("channels-open-wizard-btn")).toBeVisible();
    await page.getByTestId("channels-advanced-toggle").click();
    await page.getByTestId("channels-tab-connectors").click();
    await expect(page.getByTestId("channels-connectors-section")).toBeVisible();
    await expect(page.getByTestId("connector-card-telegram")).toBeVisible();
    await page.getByTestId("channels-tab-pairings").click();
    await expect(page.getByTestId("pairing-request-submit")).toBeVisible();
    await page.getByTestId("channels-tab-tickets").click();
    await expect(page.getByTestId("ticket-issue-submit")).toBeVisible();
    await page.getByTestId("channels-tab-inbound").click();
    await expect(page.getByTestId("channels-inbound-section")).toBeVisible();
    const posts: string[] = [];
    page.on("request", (request) => {
      const path = new URL(request.url()).pathname;
      if (request.method() === "POST" && path.startsWith("/api/channels/")) posts.push(path);
    });
    await page.getByTestId("inbound-test-sender").fill("unpaired-web-check");
    await page.getByTestId("inbound-test-text").fill("/board");
    await page.getByTestId("inbound-preview").click();
    await expect(page.getByTestId("inbound-preview-text")).toHaveText("/board");
    expect(posts).toEqual([]);
    await page.getByTestId("inbound-test-run-btn").click();
    await expect(page.getByTestId("inbound-test-verdict")).toHaveText(/^(차단|Blocked)$/);
    await page.getByTestId("inbound-test-provider").selectOption("email");
    await expect(page.getByTestId("inbound-test-result")).toHaveCount(0);
    await expect(page.getByTestId("inbound-test-run-btn")).toHaveCount(0);
    await page.getByTestId("inbound-open-email").click();
    await expect(page.getByTestId("catalog-email-from-input")).toBeFocused();
    expect(posts).toEqual(["/api/channels/inbound/test"]);
    await page.getByTestId("channels-tab-catalog").click();
    await expect(page.getByTestId("channels-catalog-section")).toBeVisible();
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflow).toBeLessThanOrEqual(0);
  });

  await test.step("exercise all 5 filter pills on /inbox", async () => {
    await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);
    const filterBar = page.getByTestId("inbox-filter-bar");
    await expect(filterBar).toBeVisible();
    for (const label of ["모두", "승인", "질문", "모아 정하기", "머지"]) {
      const btn = filterBar.getByRole("button", { name: new RegExp(`^${label}`) });
      await btn.click();
      await expect(btn).toHaveAttribute("aria-pressed", "true");
    }
  });

  expect(errors).toEqual([]);
});

koQA("S-07: incident contract and deterministic codex session", async ({ page }) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({
    legacyFixture: true,
    pinPath: true,
    env: (base, serverEnv) => {
      const { AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: _, ...baseEnv } = serverEnv;
      const fakeBin = join(base, "fake-bin");
      mkdirSync(fakeBin, { recursive: true });
      const codexBin = join(fakeBin, "codex");
      writeFileSync(
        codexBin,
        [
          "#!/bin/sh",
          'if [ "$1" = "--version" ]; then',
          "  echo 'codex-cli 0.160.0'",
          "  exit 0",
          "fi",
          'if [ "$1" = "login" ] && [ "$2" = "status" ]; then',
          "  echo 'Logged in using ChatGPT'",
          "  exit 0",
          "fi",
          'if [ "$1" = "app-server" ]; then',
          "  while IFS= read -r line; do",
          '    case "$line" in',
          `      *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;`,
          `      *'"method":"account/read"'*) echo '{"id":42,"result":{"account":{"type":"chatgpt","planType":"plus"}}}' ;;`,
          `      *'"method":"model/list"'*) echo '{"id":2,"result":{"data":[{"model":"gpt-5.4","displayName":"GPT-5.4","isDefault":true}]}}'; exit 0 ;;`,
          `      *) echo '{"id":3,"result":{}}' ;;`,
          "    esac",
          "  done",
          "  exit 0",
          "fi",
          'while [ "$#" -gt 0 ] && [ "$1" != "exec" ]; do shift; done',
          'if [ "$#" -gt 0 ]; then',
          `  printf '%s\\n' '{"type":"thread.started","thread_id":"e2e-fake-thread"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"ok"}}' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'`,
          "fi",
          "",
        ].join("\n"),
        { mode: 0o755 },
      );
      const existingPath = Object.entries(baseEnv).find(([k]) => k.toLowerCase() === "path")?.[1];
      const out: NodeJS.ProcessEnv = {};
      for (const [k, v] of Object.entries(baseEnv)) {
        if (k.toLowerCase() !== "path") out[k] = v;
      }
      return {
        ...out,
        PATH: [fakeBin, existingPath].filter(Boolean).join(delimiter),
        AFDESK_TEST_PROVIDER_BIN: codexBin,
        AFDESK_TEST_DISCOVERY_BIN_CODEX: codexBin,
        AFDESK_TEST_DISCOVERY_BIN_CLAUDE: join(base, "absent"),
        AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "absent"),
      };
    },
  });

  try {
    const req = <T>(method: string, path: string, body?: unknown) =>
      apiAt<T>(page, server.url, server.token, method, path, body);
    const errors = trackErrors(page);
    await page.goto(server.launchUrl);
    await req("POST", "/setup/complete", {});
    await req("PATCH", "/settings", {
      providers: {
        orchestrator: { provider: "codex", model: "gpt-5.4" },
        pm: { provider: "codex", model: "gpt-5.4" },
        agent: { provider: "codex", model: "gpt-5.4" },
        allowlist: [{ provider: "codex", model: "gpt-5.4", account: "default" }],
      },
    });
    const createdProject = await req<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const project = createdProject.project.id;

    await expect
      .poll(
        async () => {
          const snap = await req<{
            runner: {
              providers: Array<{ id: string; capabilities: { discoveryStatus: string } }>;
            };
          }>("GET", "/snapshot");
          return snap.runner.providers.find((p) => p.id === "codex")?.capabilities.discoveryStatus;
        },
        { timeout: 20_000 },
      )
      .toBe("live");

    await test.step("verify real-server /incidents overview and tracking contract without route mocks", async () => {
      const overview = await req<Record<string, unknown>>("GET", "/af/incidents");
      expect(Array.isArray(overview.drafts), "GET /af/incidents drafts must be an array").toBe(
        true,
      );
      expect(
        Array.isArray(overview.privateDrafts),
        "GET /af/incidents privateDrafts must be an array",
      ).toBe(true);
      expect(typeof overview.publishSupported).toBe("boolean");
      expect(overview.tracking && typeof overview.tracking === "object").toBe(true);

      await page.goto(`${server.url}/incidents`);
      const incidentsPage = page.getByTestId("incidents-page");
      await expect(incidentsPage).toBeVisible();
      await expect(page.getByText(/초안 \d+건 · 민감 \d+건/)).toBeVisible();
      await expect(page.getByTestId("incidents-shareable-list")).toBeVisible();
      await expect(incidentsPage).not.toContainText("Invalid input");
    });

    await test.step("resolve work on CODEDEN_E2E_REPO with real server codex session", async () => {
      await page.goto(`${server.url}/projects/${project}/new`);
      const draft = page.getByTestId("new-session");
      await expect(draft).toBeVisible();
      await expect(
        draft.getByRole("button", { name: /^(제공자와 모델|Provider and model):/ }),
      ).toBeVisible();
      const resolutionPrompt = "Resolve synthetic incident inc-e2e-001 on demo-repo";
      await draft.getByLabel("메시지", { exact: true }).fill(resolutionPrompt);
      await draft.getByLabel("메시지", { exact: true }).press("Enter");
      await expect(page).toHaveURL(/\/sessions\/([^/?]+)/);
      const sessionId = page.url().match(/\/sessions\/([^/?]+)/)?.[1] ?? "";
      expect(sessionId.length).toBeGreaterThan(0);

      const threadBody = page.locator(
        'main [data-testid="first-message"], main [data-testid="transcript-scroll"]',
      );
      await expect(threadBody.getByText(resolutionPrompt)).toBeVisible({
        timeout: 30_000,
      });
      await expect(
        page.getByTestId("transcript-scroll").getByText("ok", { exact: true }),
      ).toBeVisible({
        timeout: 30_000,
      });
      await expect(page.getByRole("button", { name: "답변 멈추기", exact: true })).toHaveCount(0, {
        timeout: 30_000,
      });
      expect(errors).toEqual([]);
      await page.goto(`${server.url}/`);
      await req("POST", `/sessions/${sessionId}/stop`, {});
    });
  } finally {
    await server.stop();
  }
});

async function paletteModifier(page: Page) {
  return (await page.evaluate(() => {
    const nav = navigator as Navigator & { userAgentData?: { platform?: string } };
    const candidate = nav.userAgentData?.platform || nav.platform || nav.userAgent || "";
    return /Mac|iPhone|iPad|iPod/i.test(candidate);
  }))
    ? "Meta"
    : "Control";
}

async function expectPaletteReady(page: Page) {
  const search = page.getByTestId("app-sidebar").getByRole("link", { name: "검색", exact: true });
  await expect(search).toBeVisible();
  await expect(search).toBeEnabled();
}

koQA(
  "S-08: home keyboard search becomes available after a delayed first snapshot",
  async ({ page }) => {
    await authenticateAndCompleteSetup(page);
    const hold = Promise.withResolvers<void>();
    const palette = page.getByRole("dialog", { name: "명령 팔레트" });
    const waiting = page.getByTestId("initial-connection");
    const { proxy, onPageRequest } = await proxyPageTraffic(env("CODEDEN_E2E_URL"));
    try {
      await page.goto(proxy.rewriteUrl(env("CODEDEN_E2E_LAUNCH_URL")));
      await expect(page.getByTestId("app-sidebar")).toBeVisible();
      onPageRequest("/api/snapshot", async () => {
        await hold.promise;
        return undefined;
      });
      await page.goto(`${proxy.url}/`);
      await expect(waiting).toBeVisible();
      await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
      await page.keyboard.press(`${await paletteModifier(page)}+k`);
      await expect(palette).toHaveCount(0);
      hold.resolve();
      await expectPaletteReady(page);
      await expect(waiting).toHaveCount(0);
      await expect(palette).toHaveCount(0);
      await page.keyboard.press(`${await paletteModifier(page)}+k`);
      await expect(palette).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(palette).toBeHidden();
    } finally {
      hold.resolve();
      await proxy.close();
    }
  },
);
