import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const mode = process.env.SHOT_MODE ?? "after";
const out = process.env.SHOT_DIR ?? "";

const CHANGES = [
  {
    path: "src/greet.ts",
    kind: "update",
    diff: '@@ -1,3 +1,3 @@\n export function greet(name: string) {\n-  return "hi " + name;\n+  return `hello ${name}`;\n }\n',
  },
  { path: "docs/meeting notes.md", kind: "update", diff: "@@ -1 +1 @@\n-draft\n+final\n" },
  { path: "notes/empty.txt", kind: "add", diff: "" },
];

function headerlessProvider(base: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const script = join(base, "provider.mjs");
  const events = [
    { type: "thread.started", thread_id: "headerless" },
    { type: "item.completed", item: { id: "f1", type: "file_change", status: "completed", changes: CHANGES } },
    { type: "item.completed", item: { id: "m1", type: "agent_message", text: "Edited." } },
    { type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } },
  ];
  writeFileSync(script, `for (const event of ${JSON.stringify(events)}) console.log(JSON.stringify(event));\n`);
  const bin = join(base, "af-bin", "headerless-provider");
  writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, { mode: 0o755 });
  return { ...env, AFDESK_HOME: env.CODEDEN_HOME, AFDESK_TEST_PROVIDER_BIN: bin };
}

async function openDiff(page: Page) {
  const panel = page.getByTestId("diff-panel");
  await page.keyboard.press("Alt+1");
  try {
    await panel.waitFor({ state: "visible", timeout: 5_000 });
  } catch {
    await page.locator("button:has(svg.lucide-panel-right)").first().click();
  }
  await expect(panel).toBeVisible();
  return panel;
}

test(`headerless diff card ${mode}`, async ({ page }) => {
  test.setTimeout(240_000);
  const server = await startE2eServer({ env: headerlessProvider });
  const report: Record<string, unknown> = { server: process.env.AFDESK_SERVER_BIN, url: server.url };
  try {
    const call = async <T>(method: "GET" | "POST" | "PATCH", path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${method} ${path} ${response.status()} ${await response.text()}`).toBe(true);
      return (await response.json()) as T;
    };
    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await call<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { sessionId } = await call<{ sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      role: "agent",
      purpose: "Headerless patch",
      input: { text: "Edit the files" },
    });
    await expect
      .poll(async () => JSON.stringify(await call<object>("GET", `/sessions/${sessionId}/snapshot`)), {
        timeout: 30_000,
      })
      .toContain("Edited.");
    const diff = await call<{ files: { path: string; change: string; patch: string }[] }>(
      "POST",
      `/sessions/${sessionId}/diff`,
      { kind: "session" },
    );
    report.files = diff.files.map(({ path, change, patch }) => ({ path, change, patch }));

    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [size, width, height] of [["wide", 1440, 900], ["narrow", 360, 800]] as const) {
        await page.setViewportSize({ width, height });
        await page.goto(`${server.url}/sessions/${sessionId}`);
        const name = `${mode}-${size}-${scheme}`;
        if (mode === "before") {
          const crashed = page.getByText("Something went wrong!");
          try {
            await crashed.waitFor({ timeout: 8_000 });
          } catch {
            await page.keyboard.press("Alt+1");
            try {
              await crashed.waitFor({ timeout: 8_000 });
            } catch {
              await page.locator("button:has(svg.lucide-panel-right)").first().click();
              await crashed.waitFor({ timeout: 8_000 });
            }
          }
          await page.screenshot({ path: join(out, `${name}.png`) });
          report[name] = { crashed: await crashed.count() };
          continue;
        }
        const panel = await openDiff(page);
        for (const file of CHANGES) await expect(panel.locator(`[data-file="${file.path}"]`)).toBeVisible();
        await expect(panel.getByText("hello", { exact: false }).first()).toBeVisible();
        await expect(page.getByText("Something went wrong!")).toHaveCount(0);
        await page.waitForTimeout(1_500);
        await page.screenshot({ path: join(out, `${name}-session.png`) });
        await panel.getByRole("button", { name: "All changes" }).click();
        await page.getByRole("menuitem", { name: /1턴/ }).click();
        await expect(panel.getByRole("button", { name: /1턴/ })).toBeVisible();
        await expect(panel.locator('[data-file="src/greet.ts"]')).toBeVisible();
        await expect(panel.getByText("hello", { exact: false }).first()).toBeVisible();
        await page.waitForTimeout(1_500);
        await page.screenshot({ path: join(out, `${name}-turn.png`) });
        report[name] = await page.evaluate(() => ({
          theme: document.documentElement.className,
          overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
          crashed: document.body.innerText.includes("Something went wrong!"),
        }));
      }
    }
  } finally {
    writeFileSync(join(out, `${mode}-result.json`), `${JSON.stringify(report, null, 2)}\n`);
    await server.stop();
  }
});
