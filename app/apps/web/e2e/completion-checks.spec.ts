import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startLoopbackProxy } from "./support/loopback-proxy";
import { type E2eServer, startE2eServer } from "./support/server";

const LONG_COMMAND =
  "pnpm --filter @codeden/web exec vitest run test/completion-checks.test.tsx --reporter=verbose --coverage.enabled=true";

function makeApi(page: Page, server: E2eServer) {
  const headers = { authorization: `Bearer ${server.token}` };
  return async (method: string, path: string, data?: unknown) =>
    page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
}

async function applyTheme(page: Page, theme: "light" | "dark") {
  await page.evaluate((nextTheme) => {
    window.localStorage.setItem(
      "codeden.theme",
      JSON.stringify({ state: { preference: nextTheme }, version: 0 }),
    );
    document.documentElement.classList.toggle("dark", nextTheme === "dark");
    document.documentElement.setAttribute("data-theme", nextTheme);
    document.documentElement.style.colorScheme = nextTheme;
  }, theme);
}

async function assertNoHorizontalOverflow(page: Page) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow).toBeLessThanOrEqual(0);
}

test.describe("Completion checks fail-closed gate and enabled UI", () => {
  test("hides settings and results while disabled on real server at 320px and 1440px, and renders enabled cards/settings via loopback proxy", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const server = await startE2eServer({
      env: (base, e2eEnv) => {
        const script = join(base, "provider.mjs");
        writeFileSync(
          script,
          'const out=(v)=>process.stdout.write(JSON.stringify(v)+"\\n");out({type:"thread.started",thread_id:"u"});out({type:"item.completed",item:{id:"m1",type:"agent_message",text:"REPLY_ONE"}});out({type:"turn.completed",usage:{input_tokens:1,output_tokens:1}});',
        );
        const bin = join(base, "af-bin", "cc-provider");
        writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
          mode: 0o755,
        });
        return { ...e2eEnv, AFDESK_TEST: "1", AFDESK_TEST_PROVIDER_BIN: bin };
      },
    });

    let proxyEnabled = true;
    let projectId = "";
    const makeCheck = (n: number, overrides: object) => ({
      id: `cc_${n}`,
      kind: "completion_check",
      chainId: `cc_${n}`,
      sessionId: "s",
      projectId,
      originTurnId: "t",
      state: "reported",
      status: "failed",
      reason: "limit_reached",
      stoppedBy: null,
      stopDetail: null,
      returnedCount: 3,
      maxReturns: 3,
      commandsHash: "a".repeat(64),
      failures: [
        { index: 0, command: LONG_COMMAND, exitCode: 1, timedOut: false, logTailBytes: 10 },
      ],
      autoTurnIds: ["a", "b", "c"],
      behaviorCheck: "unconfirmed",
      updatedAt: "2026-12-26T10:00:00Z",
      ...overrides,
    });

    const proxy = await startLoopbackProxy({
      target: server.url,
      keepAlive: false,
      onRequest: async (ctx) => {
        if (/\/completion-checks$/.test(ctx.pathname) && proxyEnabled) {
          return {
            status: 200,
            json: {
              schema: 1,
              projectId,
              enabled: true,
              approval: { state: "changed", approvedHash: "a".repeat(64), approvedAt: null },
              current: {
                source: ".codeden/project.json",
                hash: "b".repeat(64),
                checks: [
                  { index: 0, command: LONG_COMMAND, timeoutSec: 600 },
                  { index: 1, command: "pnpm build", timeoutSec: 600 },
                ],
              },
              unavailableReason: null,
              maxReturns: 3,
              duplicateHookNotice: true,
            },
          };
        }
        if (ctx.pathname === "/api/snapshot") {
          const up = await ctx.forward();
          const snap = up.json<{ capabilities: { items: Record<string, object> } }>();
          if (proxyEnabled) {
            snap.capabilities.items["sessions.completion_checks"] = { state: "available" };
          }
          const { "content-length": _len, ...headers } = up.headers;
          return { status: up.status, headers, body: JSON.stringify(snap) };
        }
        if (/^\/api\/sessions\/[^/]+\/snapshot$/.test(ctx.pathname)) {
          const up = await ctx.forward();
          const snap = up.json<{ items: { position: number; item: object }[] }>();
          const last = snap.items.at(-1);
          if (!last) return up;
          const items = [
            makeCheck(1, {}),
            makeCheck(2, {
              status: "passed",
              reason: null,
              failures: [],
              returnedCount: 1,
              autoTurnIds: ["a"],
              behaviorCheck: "confirmed",
            }),
            makeCheck(3, {
              status: "not_run",
              reason: "approval_required",
              failures: [],
              returnedCount: 0,
              autoTurnIds: [],
            }),
            makeCheck(4, {
              state: "check_running",
              status: null,
              behaviorCheck: null,
              reason: null,
              failures: [],
              returnedCount: 0,
              autoTurnIds: [],
            }),
          ];
          items.forEach((item, index) => {
            snap.items.push({ ...last, position: last.position + 1 + index, item });
          });
          const { "content-length": _len, ...headers } = up.headers;
          return { status: up.status, headers, body: JSON.stringify(snap) };
        }
        return undefined;
      },
    });

    try {
      const api = makeApi(page, server);
      await page.goto(server.launchUrl);
      expect((await api("POST", "/setup/complete", {})).ok()).toBe(true);
      expect((await api("PATCH", "/settings", { appearance: { language: "ko" } })).ok()).toBe(true);

      const createProject = await api("POST", "/projects", {
        source: { type: "local", path: server.repo },
      });
      expect(createProject.ok()).toBe(true);
      const { project } = (await createProject.json()) as { project: { id: string } };
      projectId = project.id;

      const getRes = await api("GET", `/projects/${projectId}/completion-checks`);
      expect(getRes.status()).toBe(503);
      expect(((await getRes.json()) as { error?: { code?: string } }).error?.code).toBe(
        "capability_unavailable",
      );

      const delRes = await api("DELETE", `/projects/${projectId}/completion-checks`);
      expect(delRes.status()).toBe(200);
      expect(await delRes.json()).toMatchObject({
        enabled: false,
        approval: { state: "not_approved", approvedHash: null },
      });

      const createSession = await api("POST", "/sessions", {
        projectId,
        provider: "codex",
        purpose: "p",
        input: { text: "hello" },
      });
      expect(createSession.ok()).toBe(true);
      const { sessionId } = (await createSession.json()) as { sessionId: string };
      await expect
        .poll(async () =>
          JSON.stringify(await (await api("GET", `/sessions/${sessionId}/snapshot`)).json()),
        )
        .toContain("REPLY_ONE");

      const evidenceDir = process.env.AF_EVIDENCE_DIR?.trim() || testInfo.outputDir;
      mkdirSync(evidenceDir, { recursive: true });

      for (const theme of ["light", "dark"] as const) {
        await page.setViewportSize({ width: 320, height: 740 });
        await page.goto(`${server.url}/projects/${projectId}?tab=settings`);
        await applyTheme(page, theme);
        await expect(page.getByTestId("project-settings-view")).toBeVisible({ timeout: 10_000 });
        await expect(page.getByTestId("completion-checks-settings")).toHaveCount(0);
        await assertNoHorizontalOverflow(page);
        await page.screenshot({ path: join(evidenceDir, `off-settings-${theme}-320.png`) });
      }

      await page.setViewportSize({ width: 1440, height: 900 });
      await page.goto(`${server.url}/sessions/${sessionId}`);
      await expect(page.getByText("REPLY_ONE", { exact: true })).toBeVisible();
      await expect(page.getByTestId("completion-check-card")).toHaveCount(0);

      await page.goto(proxy.rewriteUrl(server.launchUrl));
      for (const theme of ["light", "dark"] as const) {
        for (const vp of [
          { width: 1440, height: 900, label: "1440" },
          { width: 320, height: 740, label: "320" },
        ] as const) {
          await page.setViewportSize({ width: vp.width, height: vp.height });
          await page.goto(`${proxy.url}/sessions/${sessionId}`);
          await applyTheme(page, theme);
          const cards = page.getByTestId("completion-check-card");
          await expect(cards.first()).toBeVisible({ timeout: 10_000 });
          expect(await cards.count()).toBe(4);
          await expect(cards.getByTestId("completion-check-status")).toHaveText([
            "검사 실패",
            "검사 명령 통과",
            "실행하지 못함",
            "검사 실행 중",
          ]);
          await expect(cards.getByTestId("completion-check-behavior")).toHaveText([
            "동작 확인 안 됨",
            "동작 확인",
            "동작 확인 안 됨",
          ]);
          await assertNoHorizontalOverflow(page);
          await page.screenshot({ path: join(evidenceDir, `cards-${theme}-${vp.label}.png`) });

          await page.goto(`${proxy.url}/projects/${projectId}?tab=settings`);
          await applyTheme(page, theme);
          const sec = page.getByTestId("completion-checks-settings");
          await expect(sec).toBeVisible({ timeout: 10_000 });
          await sec.scrollIntoViewIfNeeded();
          await assertNoHorizontalOverflow(page);
          await page.screenshot({ path: join(evidenceDir, `settings-${theme}-${vp.label}.png`) });
        }
      }

      proxyEnabled = false;
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.goto(`${proxy.url}/sessions/${sessionId}`);
      await expect(page.getByText("REPLY_ONE", { exact: true })).toBeVisible();
      await expect(page.getByTestId("completion-check-card")).toHaveCount(0);
      const emptyRows = await page.evaluate(
        () =>
          [...document.querySelectorAll("[data-index]")].filter(
            (el) => !(el.textContent ?? "").trim(),
          ).length,
      );
      expect(emptyRows).toBe(0);
      await page.screenshot({ path: join(evidenceDir, "off-session.png") });

      expect(pageErrors).toEqual([]);
    } finally {
      await proxy.close();
      await server.stop();
    }
  });
});

test("the New session checks switch is sent both off and on to the real server", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({
    env: (base, e2eEnv) => {
      const script = join(base, "provider.mjs");
      writeFileSync(
        script,
        'const out=(v)=>process.stdout.write(JSON.stringify(v)+"\\n");out({type:"thread.started",thread_id:"u"});out({type:"item.completed",item:{id:"m1",type:"agent_message",text:"REPLY_ONE"}});out({type:"turn.completed",usage:{input_tokens:1,output_tokens:1}});',
      );
      const bin = join(base, "af-bin", "cc-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...e2eEnv, AFDESK_TEST: "1", AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  try {
    const api = makeApi(page, server);
    mkdirSync(join(server.repo, ".codeden"), { recursive: true });
    writeFileSync(
      join(server.repo, ".codeden", "config.json"),
      JSON.stringify({ checks: [{ command: "true" }] }),
    );
    await page.goto(server.launchUrl);
    expect((await api("POST", "/setup/complete", {})).ok()).toBe(true);
    const created = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const projectId = (await created.json()).project.id;

    for (const untilChecksPass of [false, true]) {
      await page.goto(`${server.url}/projects/${projectId}/new`);
      const draft = page.getByTestId("new-session");
      const toggle = draft.getByRole("button", { name: "Keep going until checks pass" });
      await expect(toggle).toHaveAttribute("aria-pressed", "false");
      if (untilChecksPass) {
        await toggle.click();
        await page.getByRole("menuitemcheckbox", { name: /Keep going until checks pass/ }).click();
        await page.keyboard.press("Escape");
        await expect(toggle).toHaveAttribute("aria-pressed", "true");
      }
      const started = page.waitForResponse(
        (r) => r.request().method() === "POST" && r.url() === `${server.url}/api/sessions`,
      );
      const input = draft.locator("[data-composer-editor]").first();
      await input.fill(`checks switch ${untilChecksPass}`);
      await input.press("Enter");
      const response = await started;
      expect(response.ok(), await response.text()).toBe(true);
      expect(response.request().postDataJSON()).toMatchObject({ untilChecksPass });
    }
  } finally {
    await server.stop();
  }
});
