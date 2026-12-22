import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

async function fetchJson<T>(
  server: E2eServer,
  method: string,
  path: string,
  body?: unknown,
): Promise<{ status: number; json: T }> {
  const headers: Record<string, string> = {
    authorization: `Bearer ${server.token}`,
  };
  if (body !== undefined) {
    headers["content-type"] = "application/json";
  }
  const res = await fetch(`${server.url}/api${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const json = (await res.json().catch(() => null)) as T;
  return { status: res.status, json };
}

test("real-server #1042 web shell parity: Home auto-focus, Cmd+1 filter, topbar menu, /schedules real server, project title link, and tz-aware live today usage", async ({
  browser,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, env) => {
      const bin = join(base, "shell-parity-stub");
      writeFileSync(
        bin,
        `#!/bin/sh
if echo "$*" | grep -q "exec"; then
  printf '%s\\n' '{"type":"thread.started","thread_id":"shell-stub-'"$$"'"}' '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"shell-parity-ok"}}' '{"type":"turn.completed","usage":{"input_tokens":120,"output_tokens":45}}'
else
  printf '%s\\n' '{"type":"result","subtype":"success","session_id":"shell-stub-'"$$"'","result":"shell-parity-ok","usage":{"input_tokens":120,"output_tokens":45}}'
fi
`,
        { mode: 0o755 },
      );
      return { ...env, AFDESK_TEST_PROVIDER_BIN: bin, AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1" };
    },
  });

  const ctx = await browser.newContext({
    viewport: { width: 1280, height: 800 },
    deviceScaleFactor: 1,
    locale: "ko-KR",
  });
  const page = await ctx.newPage();

  try {
    expect((await fetchJson(server, "POST", "/setup/complete", {})).status).toBeLessThan(300);
    expect(
      (
        await fetchJson(server, "PATCH", "/settings", {
          appearance: { language: "ko" },
          automations: { enabled: true },
        })
      ).status,
    ).toBe(200);

    const projRes = await fetchJson<{ project: { id: string } }>(server, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    expect(projRes.status).toBeLessThan(300);
    const projectId = projRes.json.project.id;

    const usageReportRequests: string[] = [];
    page.on("request", (req) => {
      if (req.method() === "GET" && new URL(req.url()).pathname === "/api/usage/report") {
        usageReportRequests.push(req.url());
      }
    });

    await page.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "networkidle",
    });
    if (new URL(page.url()).pathname !== "/") {
      await page.goto(`${server.url}/`, { waitUntil: "networkidle" });
    }
    await expect(page.getByTestId("sidebar-home")).toBeVisible();
    await expect(page.getByTestId("sidebar-inbox")).toBeVisible();
    await expect(page.getByTestId("statusbar-today")).toHaveAttribute("href", "/reports");
    const homeTextarea = page.locator("main textarea").first();
    await expect(homeTextarea).toBeVisible({ timeout: 15_000 });
    await expect(homeTextarea).toBeFocused({ timeout: 10_000 });

    const isMac = await page.evaluate(() => {
      const nav = navigator as Navigator & { userAgentData?: { platform?: string } };
      return /Mac|iPhone|iPad|iPod/i.test(
        nav.userAgentData?.platform || nav.platform || nav.userAgent || "",
      );
    });
    await page.keyboard.press(isMac ? "Meta+Digit1" : "Control+Digit1");
    const filterInput = page.getByTestId("sidebar-filter-input");
    await expect(filterInput).toBeFocused({ timeout: 5_000 });
    await filterInput.fill("demo-repo");
    await expect(filterInput).toHaveValue("demo-repo");
    await filterInput.fill("");

    await page.getByTestId("ambient-connection-menu").click();
    const popover = page.getByTestId("ambient-connection-popover");
    await expect(popover).toBeVisible();
    await expect(popover.locator('a[href="/settings/network"]')).toBeVisible();
    await expect(popover.locator('a[href="/channels"]')).toBeVisible();
    const todayLink = popover.getByTestId("connection-today");
    await expect(todayLink).toBeVisible();
    await expect(todayLink).toHaveAttribute("href", "/reports");
    await expect(todayLink).toHaveAttribute("data-state", "ready", { timeout: 15_000 });
    await expect(todayLink).toHaveAttribute("data-cost-status", "no_data");
    await expect(todayLink).toContainText("오늘 0 · —");
    await expect(todayLink).not.toContainText("$0.00");

    await page.keyboard.press("Escape");
    await expect(popover).toBeHidden();
    await expect(page.getByTestId("statusbar-connection")).toHaveCount(0);
    const expectedTzOffset = await page.evaluate(() => String(-new Date().getTimezoneOffset()));
    expect(
      usageReportRequests.some(
        (reqUrl) => new URL(reqUrl).searchParams.get("tzOffsetMinutes") === expectedTzOffset,
      ),
    ).toBe(true);

    await page.getByTestId("sidebar-schedules").click();
    await expect(page).toHaveURL(/\/schedules$/);
    await expect(page.getByTestId("schedules-page")).toBeVisible();
    await expect(page.getByTestId("schedules-error")).toHaveCount(0);
    await expect(page.getByText("예정된 자동화 일정이 없습니다")).toBeVisible({ timeout: 10_000 });
    await expect(
      page.getByTestId("schedules-page").locator(`a[href="/projects/${projectId}/automations"]`),
    ).toBeVisible();

    await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}/new`, {
      waitUntil: "domcontentloaded",
    });
    const projectTitle = page.getByTestId("ambient-bar").getByTestId("project-title-menu");
    await expect(projectTitle).toBeVisible({ timeout: 10_000 });
    await projectTitle.click();
    await expect(
      page.getByTestId("project-title-menu-list").locator('[data-current="true"]'),
    ).toHaveAttribute("href", `/projects/${projectId}/new`);
    await page.keyboard.press("Escape");
    await page.goto(`${server.url}/`, { waitUntil: "domcontentloaded" });

    const targetModel = "gpt-5.4";
    const configured = await fetchJson(server, "PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "codex", model: targetModel, account: "default" }],
      },
    });
    expect(configured.status).toBe(200);

    const usageRefetchPromise = page.waitForResponse(
      (res) =>
        res.request().method() === "GET" &&
        new URL(res.url()).pathname === "/api/usage/report" &&
        res.status() === 200,
    );
    const createdSession = await fetchJson<{ sessionId: string }>(server, "POST", "/sessions", {
      projectId,
      role: "agent",
      provider: "codex",
      model: targetModel,
      input: { text: "shell parity usage check" },
    });
    expect(createdSession.status).toBeLessThan(300);
    await usageRefetchPromise;
    await page.getByTestId("ambient-connection-menu").click();
    await expect(todayLink).toHaveAttribute("data-state", "ready");
    await expect(todayLink).toContainText("오늘 1 ·");
    await page.keyboard.press("Escape");
  } finally {
    await ctx.close();
    await server.stop();
  }
});
