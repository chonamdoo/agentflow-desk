import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { processesMentioning } from "./support/process-sweep";
import { startE2eServer } from "./support/server";

const childScript = `
import { existsSync } from "node:fs";
const [base, name] = process.argv.slice(2);
const started = Date.now();
setInterval(() => {
  const asked = existsSync(base + "/gate-end-" + name) || existsSync(base + "/gate-end-all");
  if (asked || Date.now() - started > 80_000) process.exit(0);
}, 50);
`;

const shellQuote = (value: string) => `'${value.replaceAll("'", "'\\''")}'`;

function providerScript(base: string) {
  return `
import { existsSync, writeFileSync } from "node:fs";
import { spawn } from "node:child_process";
const base = ${JSON.stringify(base)};
const started = Date.now();
const out = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
const gate = async (name) => {
  while (!existsSync(base + "/gate-" + name)) {
    if (existsSync(base + "/gate-end-all")) process.exit(0);
    if (Date.now() - started > 80_000) process.exit(1);
    await new Promise((done) => setTimeout(done, 50));
  }
};
const start = (name) => {
  const child = spawn(process.execPath, [base + "/child.mjs", base, name], { stdio: "ignore" });
  out({ type: "assistant", message: { content: [{ type: "tool_use", id: name, name: "Agent", input: { description: name, subagent_type: "research", prompt: "p" } }] } });
  out({ type: "system", subtype: "task_started", task_id: "task-" + name, tool_use_id: name, task_type: "local_agent", description: name });
  return child;
};
const todos = (done) => {
  const items = ["one", "two", "three", "four"].map((id, index) => ({ id, content: "Item " + id, status: index < done ? "completed" : "pending" }));
  out({ type: "assistant", message: { content: [{ type: "tool_use", id: "todo-" + done, name: "TodoWrite", input: { todos: items } }] } });
  out({ type: "user", message: { content: [{ type: "tool_result", tool_use_id: "todo-" + done, is_error: false, content: "ok" }] } });
};
todos(1);
const first = start("first-child");
await gate("second");
todos(2);
start("second-child");
const ended = new Promise((done) => first.once("exit", done));
writeFileSync(base + "/gate-end-first-child", "");
await ended;
out({ type: "system", subtype: "task_notification", task_id: "task-first-child", tool_use_id: "first-child", status: "completed", summary: "first result" });
await gate("crash");
process.exit(137);
`;
}

for (const { end, label } of [
  { end: "stop", label: "Cancelled" },
  { end: "crash", label: "Failed" },
] as const) {
  test(`C51 a child ended by ${end} is not shown as finished`, async ({ page, context }) => {
    test.setTimeout(90_000);
    let dir = "";
    const server = await startE2eServer({
      pinPath: true,
      env: (base, env) => {
        dir = base;
        const script = join(base, "children.mjs");
        writeFileSync(script, providerScript(base));
        writeFileSync(join(base, "child.mjs"), childScript);
        const bin = join(base, "af-bin", "children");
        writeFileSync(
          bin,
          `#!/bin/sh\nexec ${shellQuote(process.execPath)} ${shellQuote(script)} "$@"\n`,
          {
            mode: 0o755,
          },
        );
        return {
          ...env,
          AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
          AFDESK_TEST_PROVIDER_BIN: bin,
        };
      },
    });
    const alive = (command: string) => {
      const running = processesMentioning(dir);
      expect(running).not.toEqual([]);
      return running.some((found) => found.command.includes(command));
    };
    const childAlive = (name: string) => alive(`child.mjs ${dir} ${name}`);
    try {
      const api = async (method: string, path: string, data?: object) => {
        const response = await page.request.fetch(`${server.url}/api${path}`, {
          method,
          headers: { authorization: `Bearer ${server.token}` },
          data,
        });
        expect(response.ok(), `${path}: ${await response.text()}`).toBe(true);
        return response.json();
      };
      await page.goto(server.launchUrl);
      await api("POST", "/setup/complete", {});
      const { project } = await api("POST", "/projects", {
        source: { type: "local", path: server.repo },
      });
      await api("PATCH", `/projects/${project.id}`, {
        defaultProvider: "claude",
        autonomy: "auto",
      });
      const { session } = await api("POST", "/sessions", {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        autonomy: "auto",
        input: { text: "go" },
      });
      await page.goto(`${server.url}/sessions/${session.id}`);
      const first = page.getByRole("button", { name: /^first-child/ });
      const second = page.getByRole("button", { name: /^second-child/ });
      await expect(page.getByText("1/4 done")).toBeVisible();
      await expect(first).toContainText("Starting");
      expect([alive("children.mjs"), childAlive("first-child")]).toEqual([true, true]);

      await context.setOffline(true);
      writeFileSync(join(dir, "gate-second"), "");
      await expect
        .poll(() => [childAlive("first-child"), childAlive("second-child")])
        .toEqual([false, true]);
      await context.setOffline(false);
      await expect(page.getByText("2/4 done")).toBeVisible({ timeout: 20_000 });
      await expect(first).toContainText("first result");
      await expect(second).toContainText("Starting");

      if (end === "stop") await page.getByRole("button", { name: "답변 멈추기" }).click();
      else writeFileSync(join(dir, "gate-crash"), "");
      await expect.poll(() => alive("children.mjs")).toBe(false);
      if (end === "stop") await expect.poll(() => childAlive("second-child")).toBe(false);
      await expect(second).toContainText(label);
      await expect(second).not.toContainText("Finished");
      await expect(first).toContainText("first result");
      await expect(page.getByText("2/4 done")).toBeVisible();
      await page.reload();
      await expect(second).toContainText(label);
    } finally {
      const cleanup = async () => {
        try {
          writeFileSync(join(dir, "gate-end-all"), "");
        } finally {
          await server.stop();
        }
      };
      const softly = expect.configure({ soft: true });
      softly(
        await cleanup().then(
          () => null,
          (error) => String(error),
        ),
      ).toBeNull();
      await softly
        .poll(
          () => ({
            left: processesMentioning(dir),
            listed: processesMentioning("playwright").length > 0,
          }),
          { timeout: 10_000 },
        )
        .toEqual({ left: [], listed: true });
    }
  });
}
