import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

const screenshotDir = process.env.AF_EVENTS_SCREENSHOT_DIR ?? "";

async function capture(page: Page, name: string) {
  if (!screenshotDir) return;
  await page.emulateMedia({ colorScheme: "light" });
  await page.screenshot({ path: join(screenshotDir, `${name}-light.png`), fullPage: true });
  await page.emulateMedia({ colorScheme: "dark" });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.screenshot({ path: join(screenshotDir, `${name}-dark-390.png`), fullPage: true });
  await page.setViewportSize({ width: 1440, height: 900 });
}

test("an automation built in the web messages the running PM when a session ends", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({
    env: (base, env) => {
      const bin = join(base, "fake-provider");
      const reply = JSON.stringify({ type: "result", subtype: "success", result: "ok" });
      writeFileSync(bin, `#!/bin/sh\necho '${reply}'\n`, { mode: 0o755 });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  const api = async <T>(method: string, path: string, data?: unknown) => {
    const res = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    const body = (await res.json().catch(() => null)) as T;
    expect(res.status(), `${method} ${path}: ${JSON.stringify(body)}`).toBeLessThan(300);
    return body;
  };
  try {
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      path: server.repo,
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/automations/new`);
    await page.getByRole("textbox", { name: "Name" }).fill("Tell the PM");

    const messagePm = page.getByRole("button", { name: "Message the PM" });
    await expect(page.getByRole("button", { name: "Start an agent session" })).toBeVisible();
    await expect(messagePm).toHaveCount(0);
    await page.getByRole("button", { name: /When something happens/ }).click();
    await expect(messagePm).toHaveCount(0);
    await page.getByRole("combobox", { name: "Event" }).click();
    await expect(page.getByRole("option")).toHaveCount(10);
    await page.getByRole("option", { name: "When a session finishes its work" }).click();
    await messagePm.click();
    await page.getByRole("combobox", { name: "Event" }).click();
    await expect(page.getByRole("option")).toHaveCount(3);
    await page.keyboard.press("Escape");
    await page.locator('[contenteditable="true"]').first().click();
    await page.keyboard.type("A worker finished");
    await capture(page, "message-pm");
    await page.getByRole("button", { name: /^Save$/i }).click();
    await expect(page).toHaveURL(new RegExp(`/projects/${project.id}/automations/(?!new$)[^/]+$`));
    const automationUrl = page.url();
    const automationId = automationUrl.split("/").at(-1) ?? "";
    const saved = await api<{ trigger: unknown; action: unknown }>(
      "PATCH",
      `/automations/${automationId}`,
      { enabled: true },
    );
    expect(saved.trigger).toEqual({ type: "event", event: "session.finished" });
    expect(saved.action).toEqual({ type: "message_pm", message: "A worker finished" });

    const pm = await api<{ session: { id: string } }>(
      "GET",
      `/orchestration/projects/${project.id}/pm`,
    );
    const worker = await api<{ sessionId: string }>("POST", "/sessions", {
      provider: "claude",
      role: "worker",
      projectId: project.id,
      cwd: server.repo,
    });
    await api("POST", `/sessions/${worker.sessionId}/messages`, { text: "do the work" });

    await page.goto(automationUrl);
    await expect(page.getByTestId("run-row")).toHaveCount(1);
    await expect(page.getByTestId("run-row")).toContainText("Completed");
    await expect(page.getByTestId("run-session-link")).toHaveCount(0);
    await capture(page, "run-history");
    const { runs } = await api<{ runs: { status: string }[] }>(
      "GET",
      `/automations/runs?automationId=${automationId}`,
    );
    expect(runs.map((run) => run.status)).toEqual(["completed"]);
    const pmLog = await api<unknown>("GET", `/sessions/${pm.session.id}`);
    expect(JSON.stringify(pmLog)).toContain("A worker finished");
  } finally {
    await server.stop();
  }
});

test("issue triage offers issue events and only the switches the server applies", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const created = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    const { project } = (await created.json()) as { project: { id: string } };
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/automations/new`);
    await page.getByRole("button", { name: /When something happens/ }).click();
    await page.getByRole("button", { name: "Triage the issue" }).click();
    await page.getByRole("combobox", { name: "Event" }).click();
    await page.getByRole("option", { name: "When an issue is opened" }).click();
    await expect(
      page.getByRole("switch", { name: "Start a session for ready issues without asking" }),
    ).toBeVisible();
    await expect(page.getByRole("switch", { name: /Comment on the issue/ })).toHaveCount(0);
    await expect(page.getByRole("switch", { name: /Close duplicates/ })).toHaveCount(0);
    await capture(page, "triage");
  } finally {
    await server.stop();
  }
});
