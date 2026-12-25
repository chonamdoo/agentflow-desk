import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";

function echoProvider(base: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const dir = join(base, "providers");
  mkdirSync(dir, { recursive: true });
  const bin = join(dir, "claude");
  writeFileSync(
    bin,
    [
      `#!${process.execPath}`,
      'const { readFileSync } = require("node:fs");',
      'const raw = readFileSync(0, "utf8");',
      'const marker = "[User Message]";',
      "const markerIdx = raw.lastIndexOf(marker);",
      "const prompt = (markerIdx >= 0 ? raw.slice(markerIdx + marker.length) : raw).trim();",
      'console.log(JSON.stringify({ type: "result", subtype: "success", session_id: "e2e-m2", result: "Echo: " + prompt }));',
    ].join("\n"),
    { mode: 0o755 },
  );
  return {
    ...withClaudeDiscovery(base, env),
    PATH: `${dir}:${env.PATH ?? ""}`,
    AFDESK_TEST_PROVIDER_BIN: bin,
  };
}

async function api<T>(
  page: Page,
  server: E2eServer,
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

async function projectId(page: Page, server: E2eServer): Promise<string> {
  const repo = server.repo;
  const snap = await api<{ projects: { id: string; path: string }[] }>(
    page,
    server,
    "GET",
    "/snapshot",
  );
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  const found = snap.projects.find((p) => norm(p.path) === norm(repo));
  if (found) return found.id;
  const created = await api<{ project: { id: string } }>(page, server, "POST", "/projects", {
    source: { type: "local", path: repo },
  });
  return created.project.id;
}

async function setupM2Server(page: Page): Promise<{ server: E2eServer; project: string }> {
  const server = await startE2eServer({ pinPath: true, env: echoProvider });
  try {
    await page.goto(server.launchUrl);
    await api(page, server, "POST", "/setup/complete", {});
    await api(page, server, "PATCH", "/settings", {
      appearance: { language: "en" },
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
        orchestrator: { provider: "claude", model: discoveredModel },
        pm: { provider: "claude", model: discoveredModel },
      },
    });
    const project = await projectId(page, server);
    return { server, project };
  } catch (error) {
    await server.stop();
    throw error;
  }
}

test("orchestrator and PM chats reply", async ({ page }) => {
  const { server, project } = await setupM2Server(page);
  try {
    await test.step("the first message starts the orchestrator and gets a reply", async () => {
      await page.goto(`${server.url}/home`);
      await expect(page.getByText("How can I help?")).toBeVisible();
      const composer = page.getByLabel("Message", { exact: true });
      await composer.fill("What's going on across my projects?");
      await composer.press("Enter");
      await expect(page.getByText(/^Echo: /).first()).toBeVisible({ timeout: 30_000 });
      await expect(page.getByTestId("read-only-badge")).toHaveCount(0);
    });

    await test.step("follow-ups from the session composer keep their text", async () => {
      const approve = page.getByRole("button", { name: "Approve", exact: true });
      await expect(async () => {
        if (await approve.isVisible()) await approve.click();
        await expect(page.getByRole("button", { name: "Stop", exact: true })).toHaveCount(0, {
          timeout: 1000,
        });
      }).toPass({ timeout: 30_000 });
      const composer = page.getByLabel("Message", { exact: true });
      await composer.fill("And what is waiting on me?");
      await composer.press("Enter");
      await expect(
        page.getByText("And what is waiting on me?", { exact: true }).first(),
      ).toBeVisible();
      await expect(page.getByText(/^Echo: /)).toHaveCount(2, { timeout: 30_000 });
    });

    await test.step("the PM chat works the same way", async () => {
      await page.goto(`${server.url}/projects/${project}/pm`);
      const composer = page.getByLabel("Message", { exact: true });
      await composer.fill("What's running?");
      await composer.press("Enter");
      await expect(page.getByText(/^Echo: /).first()).toBeVisible({ timeout: 30_000 });
      await expect(page.getByText("What's running?", { exact: true }).first()).toBeVisible();
      await expect(page.locator('[data-role="pm"]').first()).toBeVisible();
    });
  } finally {
    await server.stop();
  }
});

test("orchestrator status digest is folded away", async ({ page }) => {
  const { server } = await setupM2Server(page);
  try {
    await page.goto(`${server.url}/home`);
    await expect(page.getByText("How can I help?")).toBeVisible();
    const composer = page.getByLabel("Message", { exact: true });
    await composer.fill("What's going on across my projects?");
    await composer.press("Enter");
    await expect(page.getByText(/^Echo: /).first()).toBeVisible({ timeout: 30_000 });

    await test.step("the digest is a collapsed disclosure, not raw text", async () => {
      const disclosure = page.getByTestId("digest-disclosure").first();
      const toggle = disclosure.getByRole("button", { name: /Status sent to agent/ });
      await expect(toggle).toHaveAttribute("aria-expanded", "false");
      await expect(
        page.getByText("What's going on across my projects?", { exact: true }).first(),
      ).toBeVisible();
      await expect(disclosure.locator("pre")).toHaveCount(0);
      await toggle.click();
      await expect(disclosure.locator("pre")).toContainText("codeden_status");
    });

    await test.step("follow-ups also fold their digest", async () => {
      const approve = page.getByRole("button", { name: "Approve", exact: true });
      await expect(async () => {
        if (await approve.isVisible()) await approve.click();
        await expect(page.getByRole("button", { name: "Stop", exact: true })).toHaveCount(0, {
          timeout: 1000,
        });
      }).toPass({ timeout: 30_000 });
      const followUp = page.getByLabel("Message", { exact: true });
      await followUp.fill("And what is waiting on me?");
      await followUp.press("Enter");
      await expect(
        page.getByText("And what is waiting on me?", { exact: true }).first(),
      ).toBeVisible();
      await expect(page.getByTestId("digest-disclosure")).toHaveCount(2);
    });
  } finally {
    await server.stop();
  }
});
