import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

async function api<T>(server: E2eServer, method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(`${server.url}/api${path}`, {
    method,
    headers: {
      authorization: `Bearer ${server.token}`,
      ...(body === undefined ? {} : { "content-type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  expect(res.ok, `${method} ${path} -> ${res.status}: ${text}`).toBe(true);
  return (text.length > 0 ? JSON.parse(text) : undefined) as T;
}

function secondRepo(dir: string): string {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "README.md"), "# second-repo\n", "utf8");
  const git = (...args: string[]) => execFileSync("git", args, { cwd: dir, stdio: "ignore" });
  git("init", "-q", "-b", "main");
  git("config", "user.email", "e2e@codeden.test");
  git("config", "user.name", "CodeDen E2E");
  git("add", "README.md");
  git("commit", "-q", "-m", "init");
  return dir;
}

async function switchProject(page: Page, name: string, projectId: string): Promise<void> {
  const menu = page.locator('[data-testid="project-title-menu"]:visible');
  await expect(menu).toHaveCount(1);
  await menu.click();
  await page.getByTestId("project-title-menu-list").getByRole("menuitem", { name }).click();
  await expect(page).toHaveURL(new RegExp(`/projects/${projectId}(\\?.*)?$`));
}

test("the top title switches projects on phone and desktop, once per screen", async ({
  browser,
}, info) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, env) => {
      const bin = join(base, "title-switch-stub");
      writeFileSync(
        bin,
        `#!/bin/sh
printf '%s\\n' '{"type":"result","subtype":"success","session_id":"title-'"$$"'","result":"ok","usage":{"input_tokens":1,"output_tokens":1}}'
`,
        { mode: 0o755 },
      );
      return { ...env, AFDESK_TEST_PROVIDER_BIN: bin, AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1" };
    },
  });
  const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, locale: "ko-KR" });
  const page = await ctx.newPage();
  try {
    await api(server, "POST", "/setup/complete", {});
    await api(server, "PATCH", "/settings", { appearance: { language: "ko" } });
    const first = await api<{ project: { id: string; name: string } }>(
      server,
      "POST",
      "/projects",
      {
        source: { type: "local", path: server.repo },
      },
    );
    const second = await api<{ project: { id: string; name: string } }>(
      server,
      "POST",
      "/projects",
      {
        source: { type: "local", path: secondRepo(join(server.repo, "..", "second-repo")) },
      },
    );
    const a = first.project;
    const b = second.project;
    await page.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`, {
      waitUntil: "networkidle",
    });

    await page.goto(`${server.url}/projects/${a.id}/pm`);
    await switchProject(page, b.name, b.id);

    const created = await api<{ session: { id: string } }>(server, "POST", "/sessions", {
      projectId: a.id,
      provider: "claude",
      role: "pm",
      input: { text: "오늘 할 일을 알려줘" },
    });

    for (const [width, height] of [
      [390, 844],
      [1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      for (const path of [
        `/projects/${a.id}`,
        `/projects/${a.id}/pm`,
        `/sessions/${created.session.id}`,
      ]) {
        await page.goto(`${server.url}${path}`);
        await expect(page.getByRole("combobox", { name: "메시지" })).toBeVisible();
        await page.screenshot({
          path: info.outputPath(
            `title-${width}-${path.split("/")[1]}-${path.endsWith("pm") ? "pm" : "main"}.png`,
          ),
        });
        await switchProject(page, b.name, b.id);
      }
    }
  } finally {
    await ctx.close();
    await server.stop();
  }
});
